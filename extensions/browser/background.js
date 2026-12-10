// ContextFlow browser extension.
//
// Sends the list of open windows and tabs (address, title, order, pinned,
// active) to the local ContextFlow native host. It never reads cookies,
// passwords, history, page content or form data, and it skips private
// (incognito) windows. Data goes only to the program on this computer.
//
// The one thing it receives is a request to pin tabs and group tabs: after
// ContextFlow reopens a window whose tabs were pinned or in groups (the
// browser's command line can do neither), it asks for them again.

const HOST = "dev.contextflow.host";
const BROWSER = /Edg\//.test(navigator.userAgent) ? "msedge" : "chrome";
// Leading-edge + trailing throttle: the first tab change pushes immediately
// (so switching right after opening a tab never misses it), while bursts
// coalesce to at most one push per THROTTLE_MS.
const THROTTLE_MS = 250;
const HEARTBEAT_MS = 20000;
// A pin request is tried for this long: tabs may still be loading.
const PIN_FOR_MS = 60000;
const MAX_PINS = 100;
const MAX_GROUPS = 20;
const GROUP_COLORS = ["grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange"];
const NO_GROUP = -1; // chrome.tabs.TAB_GROUP_ID_NONE

let port = null;
let debounce = null;
let lastPushAt = 0;
let profileIdPromise = null;
let pushing = false;
let pushAgain = false;

async function profileId() {
  if (!profileIdPromise) {
    profileIdPromise = (async () => {
      const stored = await chrome.storage.local.get("profileId");
      if (stored.profileId) return stored.profileId;
      const id = crypto.randomUUID();
      await chrome.storage.local.set({ profileId: id });
      return id;
    })().catch((e) => {
      profileIdPromise = null;
      throw e;
    });
  }
  return profileIdPromise;
}

// The title and colour of each group the tabs are in (one lookup per group).
async function groupsOf(windows) {
  const found = new Map();
  for (const w of windows) {
    for (const t of w.tabs || []) {
      const id = t.groupId ?? NO_GROUP;
      if (id === NO_GROUP || found.has(id)) continue;
      try {
        const g = await chrome.tabGroups.get(id);
        found.set(id, { title: g.title || "", color: g.color || "grey" });
      } catch (e) {
        found.set(id, null); // closed while we looked
      }
    }
  }
  return found;
}

async function collect() {
  const windows = await chrome.windows.getAll({
    populate: true,
    windowTypes: ["normal"],
  });
  // Filter incognito windows before querying tabGroups so private groups are
  // never touched.
  const visible = windows.filter((w) => !w.incognito);
  const groups = await groupsOf(visible);
  return visible.map((w) => ({
      focused: !!w.focused,
      state: w.state || "normal",
      // Position and size in CSS pixels; lets ContextFlow tell apart two
      // windows whose titles are identical.
      bounds: {
        left: w.left ?? 0,
        top: w.top ?? 0,
        width: w.width ?? 0,
        height: w.height ?? 0,
      },
      tabs: (w.tabs || []).map((t) => ({
        index: t.index,
        url: t.url || t.pendingUrl || "",
        title: t.title || "",
        pinned: !!t.pinned,
        active: !!t.active,
        group: groups.get(t.groupId ?? NO_GROUP) ?? null,
      })),
    }));
}

async function push() {
  if (!port) return;
  if (pushing) {
    pushAgain = true;
    return;
  }
  pushing = true;
  try {
    do {
      pushAgain = false;
      if (!port) return;
      const pid = await profileId();
      const windows = await collect();
      if (!port) return;
      lastPushAt = Date.now();
      port.postMessage({
        type: "state",
        browser: BROWSER,
        profile_id: pid,
        sent_at: Date.now(),
        windows,
      });
    } while (pushAgain);
  } catch (e) {
    // The port closed between the check and the send; onDisconnect handles it.
  } finally {
    pushing = false;
  }
}

// ---------------------------------------------------------------- pinning

// Requests not finished yet: { id, urls (normalised, in order), groups, until }.
// Each group: { title, color, urls (still to place), windowId, groupId }.
let pinRequests = [];
const seenRequests = new Set();
const MAX_SEEN_REQUESTS = 200;
let pinTimer = null;
// Promise-chain mutex so overlapping tab events never run applyPins() at the
// same time and race on group creation or request.urls mutation.
let pinChain = Promise.resolve();
let restoredSession = false;

function hasSessionStorage() {
  return Boolean(chrome.storage && chrome.storage.session && typeof chrome.storage.session.get === "function");
}

async function loadPinSession() {
  if (restoredSession || !hasSessionStorage()) {
    restoredSession = true;
    return;
  }
  restoredSession = true;
  try {
    const stored = await chrome.storage.session.get(["pinRequests", "seenRequests"]);
    if (Array.isArray(stored.pinRequests)) {
      const now = Date.now();
      const existingIds = new Set(pinRequests.map((r) => r.id));
      const restored = stored.pinRequests.filter(
        (r) => r && r.until > now && typeof r.id === "string" && !existingIds.has(r.id),
      );
      if (restored.length) {
        pinRequests = [...restored, ...pinRequests];
      }
    }
    if (Array.isArray(stored.seenRequests)) {
      for (const id of stored.seenRequests) seenRequests.add(id);
    }
  } catch (e) {
    // Ignore storage errors; in-memory state still works for this wakeup.
  }
}

async function savePinSession() {
  if (!hasSessionStorage()) return;
  try {
    await chrome.storage.session.set({
      pinRequests,
      seenRequests: Array.from(seenRequests).slice(-MAX_SEEN_REQUESTS),
    });
  } catch (e) {
    // Ignore quota/storage errors.
  }
}

function rememberRequest(id) {
  seenRequests.add(id);
  while (seenRequests.size > MAX_SEEN_REQUESTS) {
    const oldest = seenRequests.values().next().value;
    seenRequests.delete(oldest);
  }
}

// The same normalisation ContextFlow uses (`cf_browser::normalize_url`), so an
// address matches however the browser spells it: no fragment, lower-case
// scheme and host, no trailing slash on the path.
function normalizeUrl(url) {
  url = (url || "").trim().split("#")[0];
  const at = url.indexOf("://");
  if (at < 0) return url;
  const scheme = url.slice(0, at).toLowerCase();
  const rest = url.slice(at + 3);
  const cut = rest.search(/[/?]/);
  const host = (cut < 0 ? rest : rest.slice(0, cut)).toLowerCase();
  let path = cut < 0 ? "" : rest.slice(cut);
  if (path === "/") path = "";
  if (path.length > 1 && path.endsWith("/") && !path.includes("?")) path = path.slice(0, -1);
  return `${scheme}://${host}${path}`;
}

async function acceptPinRequestAsync(msg) {
  await loadPinSession();
  if (seenRequests.has(msg.id)) return;
  rememberRequest(msg.id);
  const web = (list) =>
    (Array.isArray(list) ? list : [])
      .filter((u) => typeof u === "string" && /^https?:\/\//i.test(u))
      .slice(0, MAX_PINS)
      .map(normalizeUrl);
  const urls = web(msg.urls);
  const groups = (Array.isArray(msg.groups) ? msg.groups : [])
    .filter((g) => g && typeof g.title === "string" && GROUP_COLORS.includes(g.color))
    .slice(0, MAX_GROUPS)
    .map((g) => ({
      title: g.title.slice(0, 100),
      color: g.color,
      urls: web(g.urls),
      windowId: null,
      groupId: null,
      needsMeta: false,
    }))
    .filter((g) => g.urls.length);
  if (urls.length || groups.length) {
    pinRequests.push({
      id: msg.id,
      urls,
      allPinUrls: [...urls],
      groups,
      until: Date.now() + PIN_FOR_MS,
    });
  }
  await savePinSession();
  schedulePins();
}

function acceptPinRequest(msg) {
  if (!msg || msg.type !== "pin" || msg.browser !== BROWSER) return;
  if (typeof msg.id !== "string" || !Array.isArray(msg.urls)) return;
  pinChain = pinChain.then(
    () => acceptPinRequestAsync(msg),
    () => acceptPinRequestAsync(msg),
  );
  return pinChain;
}

// Put the tabs of one group together. Like pins, only tabs that are not pinned
// and not in a group yet are used, and only addresses ContextFlow has just
// opened are asked for. All tabs of a group must be in one window (the one of
// the first tab found); later tabs join the group that was made.
async function applyGroup(group, tabs, taken) {
  if (group.groupId !== null && group.needsMeta) {
    try {
      await chrome.tabGroups.update(group.groupId, { title: group.title, color: group.color });
      group.needsMeta = false;
    } catch (e) {
      // Retry next pass (or if the group was closed, grouping below will reset it).
    }
  }
  const left = [];
  for (const want of group.urls) {
    const tab = tabs.find(
      (t) =>
        !t.pinned &&
        !taken.has(t.id) &&
        (t.groupId ?? NO_GROUP) === NO_GROUP &&
        (group.windowId === null || t.windowId === group.windowId) &&
        normalizeUrl(t.pendingUrl || t.url) === want,
    );
    if (!tab) {
      left.push(want);
      continue;
    }
    taken.add(tab.id);
    if (group.groupId === null) {
      try {
        group.groupId = await chrome.tabs.group({ tabIds: [tab.id] });
        group.windowId = tab.windowId;
      } catch (e) {
        left.push(want); // closed or busy: try again on the next change
        continue;
      }
      try {
        await chrome.tabGroups.update(group.groupId, { title: group.title, color: group.color });
        group.needsMeta = false;
      } catch (e) {
        // Tab is already grouped; retry setting title/color without re-queuing `want`.
        group.needsMeta = true;
      }
    } else {
      try {
        await chrome.tabs.group({ tabIds: [tab.id], groupId: group.groupId });
      } catch (e) {
        // If the previously created group was closed by the user, reset so
        // the next pass creates a fresh group instead of failing forever.
        let exists = true;
        try {
          await chrome.tabGroups.get(group.groupId);
        } catch (_missing) {
          exists = false;
        }
        if (!exists) {
          group.groupId = null;
          group.windowId = null;
          group.needsMeta = false;
        }
        left.push(want);
      }
    }
  }
  group.urls = left;
}

// Reorder pinned tabs belonging to `request` within each window so they match
// the saved `allPinUrls` order even when tabs finished loading out of order.
async function reorderPinnedTabs(request) {
  if (!chrome.tabs || typeof chrome.tabs.move !== "function") return;
  const order = Array.isArray(request.allPinUrls) ? request.allPinUrls : [];
  if (order.length < 2) return;
  let windows;
  try {
    windows = await chrome.windows.getAll({ populate: true, windowTypes: ["normal"] });
  } catch (e) {
    return;
  }
  for (const w of windows) {
    if (w.incognito) continue;
    const pinned = (w.tabs || []).filter((t) => t.pinned);
    if (pinned.length < 2) continue;
    const used = new Set();
    const matched = [];
    for (const want of order) {
      const tab = pinned.find(
        (t) => !used.has(t.id) && normalizeUrl(t.pendingUrl || t.url) === want,
      );
      if (tab) {
        used.add(tab.id);
        matched.push(tab);
      }
    }
    if (matched.length < 2) continue;
    // Place matched tabs into the sorted slots they already occupy so existing
    // user-pinned tabs keep their positions. Every tab is moved, even one whose
    // index above already looks right: each move shifts the tabs between, so
    // the indices read before the first move no longer tell where a tab is
    // (moving a tab to where it is does nothing).
    const slots = matched.map((t) => t.index).sort((a, b) => a - b);
    for (let i = 0; i < matched.length; i++) {
      try {
        await chrome.tabs.move(matched[i].id, { index: slots[i] });
      } catch (e) {
        // Tab closed or busy.
      }
    }
  }
}

// Pin, for each request, one unpinned tab per address, in the saved order.
// Only addresses ContextFlow has just opened are ever asked for (it reopens
// only the tabs that were not open), so an unpinned tab with that address is
// the one it opened.
async function applyPinsOnce() {
  await loadPinSession();
  pinRequests = pinRequests.filter(
    (r) =>
      (r.urls.length || r.groups.some((g) => g.urls.length || g.needsMeta)) &&
      r.until > Date.now(),
  );
  if (!pinRequests.length) {
    await savePinSession();
    return;
  }
  let windows;
  try {
    windows = await chrome.windows.getAll({ populate: true, windowTypes: ["normal"] });
  } catch (e) {
    return;
  }
  const tabs = windows.filter((w) => !w.incognito).flatMap((w) => w.tabs || []);
  const taken = new Set();
  for (const request of pinRequests) {
    const left = [];
    let pinnedAny = false;
    for (const want of request.urls) {
      const tab = tabs.find(
        (t) => !t.pinned && !taken.has(t.id) && normalizeUrl(t.pendingUrl || t.url) === want,
      );
      if (!tab) {
        left.push(want);
        continue;
      }
      taken.add(tab.id);
      // A browser that starts with no window open in this profile puts back its
      // own pinned tabs first, so the window can already have this address
      // pinned. Pinning ContextFlow's copy as well would add another one on
      // every restore: close the copy instead.
      const twin = tabs.find(
        (t) =>
          t.pinned &&
          t.windowId === tab.windowId &&
          !taken.has(t.id) &&
          normalizeUrl(t.pendingUrl || t.url) === want,
      );
      if (twin) {
        taken.add(twin.id);
        try {
          await chrome.tabs.remove(tab.id);
        } catch (e) {
          // Already gone: nothing to clean up.
        }
        continue;
      }
      try {
        await chrome.tabs.update(tab.id, { pinned: true });
        pinnedAny = true;
      } catch (e) {
        left.push(want); // closed or busy: try again on the next change
      }
    }
    request.urls = left;
    if (pinnedAny) {
      await reorderPinnedTabs(request);
    }
    // Groups after pins, so a tab pinned by this request is never grouped.
    for (const group of request.groups) {
      if (group.urls.length || group.needsMeta) await applyGroup(group, tabs, taken);
    }
  }
  await savePinSession();
}

function applyPins() {
  pinChain = pinChain.then(applyPinsOnce, applyPinsOnce);
  return pinChain;
}

function schedulePins() {
  if (restoredSession && !pinRequests.length) return;
  clearTimeout(pinTimer);
  pinTimer = setTimeout(applyPins, 300);
}

function schedulePush() {
  const elapsed = Date.now() - lastPushAt;
  if (!debounce && !pushing && elapsed >= THROTTLE_MS) {
    lastPushAt = Date.now();
    void push();
    return;
  }
  if (!debounce) {
    const wait = Math.max(0, THROTTLE_MS - elapsed);
    debounce = setTimeout(() => {
      debounce = null;
      void push();
    }, wait);
  }
}

function connect() {
  if (port) return;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    return;
  }
  port.onMessage.addListener(acceptPinRequest);
  port.onDisconnect.addListener(() => {
    void chrome.runtime.lastError; // host not installed or exited; retry later
    port = null;
  });
  push();
}

for (const ev of [
  chrome.tabs.onCreated,
  chrome.tabs.onRemoved,
  chrome.tabs.onMoved,
  chrome.tabs.onAttached,
  chrome.tabs.onDetached,
  chrome.tabs.onActivated,
  chrome.tabs.onReplaced,
  chrome.windows.onCreated,
  chrome.windows.onRemoved,
]) {
  ev.addListener(schedulePush);
}
// A group changing is something to save too.
for (const ev of [chrome.tabGroups.onCreated, chrome.tabGroups.onUpdated, chrome.tabGroups.onRemoved]) {
  ev.addListener(schedulePush);
}

// New tabs, and tabs that finish loading, may be the ones a request is for.
chrome.tabs.onCreated.addListener(schedulePins);
chrome.tabs.onUpdated.addListener((_id, change) => {
  if (change.url || change.status === "complete") schedulePins();
});
chrome.tabs.onUpdated.addListener((_id, change) => {
  if (change.url || change.title || change.pinned !== undefined || change.groupId !== undefined || change.status === "complete") {
    schedulePush();
  }
});

// While the connection is open the service worker stays alive; this keeps the
// host's copy fresh even when nothing changes, so it can tell "stale" from "idle".
setInterval(push, HEARTBEAT_MS);

// Reconnect if the host was missing or went away. Check first so service-worker
// wakeups don't reset the 1-minute alarm timer.
if (chrome.alarms && typeof chrome.alarms.get === "function") {
  chrome.alarms.get("reconnect", (existing) => {
    if (!existing) chrome.alarms.create("reconnect", { periodInMinutes: 1 });
  });
} else {
  chrome.alarms.create("reconnect", { periodInMinutes: 1 });
}
chrome.alarms.onAlarm.addListener(connect);
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
// Restore any pending pin/group requests persisted before MV3 service worker suspension.
pinChain = pinChain.then(async () => {
  await loadPinSession();
  if (pinRequests.length) schedulePins();
});
connect();
