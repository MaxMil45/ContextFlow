// Loads the extension's background.js with a fake `chrome` and checks that pin
// and group requests from ContextFlow pin and group the right tabs, and that
// tab groups are reported. No browser needed.
// Run: node extensions/browser/test/pinning.test.js
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

const src = fs.readFileSync(path.join(__dirname, "..", "background.js"), "utf8");
const listeners = {};
const ev = (name) => ({ addListener: (f) => (listeners[name] = (listeners[name] || []).concat(f)) });
let tabs = [];
const updates = [];
const removed = [];
const grouped = []; // [tabIds, groupId or null] for each chrome.tabs.group call (as plain data)
const groupInfo = {}; // groupId -> { title, color }
let nextGroup = 100;
let portListener;
const posted = [];
const chrome = {
  storage: { local: { get: async () => ({ profileId: "p" }), set: async () => {} } },
  windows: {
    getAll: async () => [{ incognito: false, tabs }],
    onCreated: ev("wc"),
    onRemoved: ev("wr"),
    onBoundsChanged: ev("wb"),
  },
  tabs: {
    get: async (id) => {
      const t = tabs.find((x) => x.id === id);
      if (!t) throw new Error("no such tab");
      return { ...t };
    },
    update: async (id, props) => {
      updates.push([id, props.pinned]);
      tabs.find((t) => t.id === id).pinned = true;
    },
    // Like the browser: the tab leaves its place and the others close up.
    move: async (id, { index }) => {
      const t = tabs.find((x) => x.id === id);
      const row = tabs.filter((x) => x.windowId === t.windowId).sort((a, b) => a.index - b.index);
      row.splice(row.indexOf(t), 1);
      row.splice(index, 0, t);
      row.forEach((x, i) => (x.index = i));
    },
    remove: async (id) => {
      removed.push(id);
      tabs.splice(tabs.findIndex((t) => t.id === id), 1);
    },
    group: async ({ tabIds, groupId }) => {
      grouped.push([[...tabIds], groupId ?? null]);
      const id = groupId ?? nextGroup++;
      for (const t of tabs) if (tabIds.includes(t.id)) t.groupId = id;
      return id;
    },
    onCreated: ev("tc"), onRemoved: ev("tr"), onMoved: ev("tm"), onAttached: ev("ta"),
    onDetached: ev("td"), onActivated: ev("tac"), onReplaced: ev("trp"), onUpdated: ev("tu"),
  },
  runtime: {
    connectNative: () => ({
      postMessage: (m) => posted.push(m),
      onMessage: { addListener: (f) => (portListener = f) },
      onDisconnect: { addListener: () => {} },
    }),
    onStartup: ev("s"), onInstalled: ev("i"), lastError: undefined,
  },
  tabGroups: {
    get: async (id) => {
      if (!groupInfo[id]) throw new Error("no such group");
      return groupInfo[id];
    },
    update: async (id, props) => {
      groupInfo[id] = { ...(groupInfo[id] || {}), ...props };
    },
    onCreated: ev("gc"),
    onUpdated: ev("gu"),
    onRemoved: ev("gr"),
  },
  alarms: { create: () => {}, onAlarm: ev("a") },
};
const ctx = { chrome, navigator: { userAgent: "Chrome/130" }, crypto: { randomUUID: () => "x" },
  setTimeout, clearTimeout, setInterval: () => 0, console, Date };
vm.createContext(ctx);
vm.runInContext(src, ctx);

(async () => {
  // Normalisation matches cf_browser::normalize_url.
  const n = (u) => vm.runInContext(`normalizeUrl(${JSON.stringify(u)})`, ctx);
  assert.strictEqual(n("HTTPS://Mail.Example.com/"), "https://mail.example.com");
  assert.strictEqual(n("https://a.com/x/#frag"), "https://a.com/x");
  assert.strictEqual(n("https://a.com/x/?q=1"), "https://a.com/x/?q=1");
  assert.strictEqual(n("https://a.com?q"), "https://a.com?q");

  // An old unpinned tab elsewhere and the two new ones; a third is still loading.
  tabs = [
    { id: 1, url: "https://chat.example.com/", pinned: true },
    { id: 2, url: "https://mail.example.com/#inbox", pinned: false },
    { id: 3, url: "", pendingUrl: "https://chat.example.com/room", pinned: false },
  ];
  // Wrong browser and bad messages are ignored.
  portListener({ type: "pin", id: "e", browser: "msedge", urls: ["https://mail.example.com/"] });
  portListener({ type: "pin", id: "bad", browser: "chrome", urls: "nope" });
  portListener({ type: "pin", id: "r1", browser: "chrome",
    urls: ["https://mail.example.com/", "https://chat.example.com/room", "https://docs.example.com/", "javascript:x"] });
  await new Promise((r) => setTimeout(r, 400));
  await new Promise((r) => setTimeout(r, 50));
  assert.deepStrictEqual(updates, [[2, true], [3, true]], JSON.stringify(updates));

  // The third tab appears later: pinned when it is created.
  tabs.push({ id: 4, url: "https://docs.example.com/", pinned: false });
  listeners.tc.forEach((f) => f());
  await new Promise((r) => setTimeout(r, 400));
  await new Promise((r) => setTimeout(r, 50));
  assert.deepStrictEqual(updates.at(-1), [4, true]);

  // The same request again does nothing; nothing left to pin.
  const before = updates.length;
  tabs.push({ id: 5, url: "https://mail.example.com/", pinned: false });
  portListener({ type: "pin", id: "r1", browser: "chrome", urls: ["https://mail.example.com/"] });
  listeners.tc.forEach((f) => f());
  await new Promise((r) => setTimeout(r, 450));
  assert.strictEqual(updates.length, before, "a request is applied once");
  // ---------------------------------------------------------- groups

  // Capture: tabs report their group (title and colour), others null.
  groupInfo[7] = { title: "Work", color: "blue" };
  tabs.length = 0;
  tabs.push(
    { id: 21, windowId: 1, index: 0, url: "https://a.example/", title: "A", pinned: false, active: true, groupId: 7 },
    { id: 22, windowId: 1, index: 1, url: "https://b.example/", title: "B", pinned: false, active: false, groupId: -1 },
    { id: 23, windowId: 1, index: 2, url: "https://c.example/", title: "C", pinned: false, active: false, groupId: 99 }, // group gone
  );
  posted.length = 0;
  await vm.runInContext("push()", ctx);
  // (Objects made inside the loaded script belong to another realm: compare as JSON.)
  const sent = JSON.parse(JSON.stringify(posted.at(-1).windows[0].tabs.map((t) => t.group)));
  assert.deepStrictEqual(sent, [{ title: "Work", color: "blue" }, null, null]);

  // Restore: a group request groups the right tabs, with title and colour,
  // in one window, skipping tabs that are pinned, already grouped or elsewhere.
  tabs.length = 0;
  tabs.push(
    { id: 31, windowId: 1, url: "https://a.example/", pinned: false, groupId: -1 },
    { id: 32, windowId: 2, url: "https://a.example/", pinned: false, groupId: -1 }, // same address, other window
    { id: 33, windowId: 1, url: "https://b.example/", pinned: false, groupId: -1 },
    { id: 34, windowId: 1, url: "https://mine.example/", pinned: false, groupId: 5 }, // the user's own group
    { id: 35, windowId: 1, url: "https://pinned.example/", pinned: true, groupId: -1 },
  );
  grouped.length = 0;
  portListener({
    type: "pin",
    id: "g1",
    browser: "chrome",
    urls: [],
    groups: [
      { title: "Docs", color: "green", urls: ["https://a.example/", "https://b.example/", "https://later.example/"] },
      { title: "Mine", color: "red", urls: ["https://mine.example/"] }, // already grouped: left alone
      { title: "Odd", color: "ultraviolet", urls: ["https://a.example/"] }, // bad colour: refused
      { title: "Pinned", color: "red", urls: ["https://pinned.example/"] }, // pinned: left alone
    ],
  });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(grouped, [[[31], null], [[33], 100]], JSON.stringify(grouped));
  assert.deepStrictEqual(groupInfo[100], { title: "Docs", color: "green" });
  assert.strictEqual(tabs.find((t) => t.id === 32).groupId, -1, "a tab of another window is not pulled in");
  assert.strictEqual(tabs.find((t) => t.id === 34).groupId, 5);

  // The third address opens later: it joins the group already made.
  tabs.push({ id: 36, windowId: 1, url: "https://later.example/", pinned: false, groupId: -1 });
  listeners.tc.forEach((f) => f());
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(grouped.at(-1), [[36], 100]);

  // A request that asks for pins and a group does both, pins first.
  tabs.length = 0;
  tabs.push(
    { id: 41, windowId: 1, url: "https://p.example/", pinned: false, groupId: -1 },
    { id: 42, windowId: 1, url: "https://g.example/", pinned: false, groupId: -1 },
  );
  updates.length = 0;
  grouped.length = 0;
  portListener({
    type: "pin",
    id: "g2",
    browser: "chrome",
    urls: ["https://p.example/"],
    groups: [{ title: "G", color: "cyan", urls: ["https://g.example/"] }],
  });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(updates, [[41, true]]);
  assert.deepStrictEqual(grouped, [[[42], null]]);

  // Overlapping applyPins calls are serialized and never create duplicate groups.
  tabs.length = 0;
  tabs.push(
    { id: 51, windowId: 1, url: "https://race1.example/", pinned: false, groupId: -1 },
    { id: 52, windowId: 1, url: "https://race2.example/", pinned: false, groupId: -1 },
  );
  grouped.length = 0;
  portListener({
    type: "pin",
    id: "g-race",
    browser: "chrome",
    urls: [],
    groups: [{ title: "Race", color: "purple", urls: ["https://race1.example/", "https://race2.example/"] }],
  });
  await Promise.all([vm.runInContext("applyPins()", ctx), vm.runInContext("applyPins()", ctx)]);
  assert.deepStrictEqual(grouped, [[[51], null], [[52], 102]], JSON.stringify(grouped));

  // The browser started with no window in this profile and put back its own
  // pinned tab: ContextFlow's copy of that address is neither pinned too nor
  // closed (it can't be told for sure from a tab the person was using).
  // A pinned tab with the address in another window doesn't count.
  tabs.length = 0;
  tabs.push(
    { id: 61, windowId: 3, url: "https://github.com/me/repo", pinned: true, groupId: -1 },
    { id: 62, windowId: 3, url: "https://github.com/me/repo", pinned: false, groupId: -1 },
    { id: 63, windowId: 4, url: "https://elsewhere.example/", pinned: true, groupId: -1 },
    { id: 64, windowId: 3, url: "https://elsewhere.example/", pinned: false, groupId: -1 },
    // Same address once normalised, but a different page or the tab in front:
    // never closed (nor pinned twice).
    { id: 65, windowId: 3, url: "https://app.example/#/b", pinned: false, groupId: -1 },
    { id: 66, windowId: 3, url: "https://app.example/#/a", pinned: true, groupId: -1 },
    { id: 67, windowId: 3, url: "https://front.example/", pinned: false, active: true, groupId: -1 },
    { id: 68, windowId: 3, url: "https://front.example/", pinned: true, groupId: -1 },
    // Asked for #new, but both tabs show #old: an existing page, left alone.
    { id: 69, windowId: 3, url: "https://spa.example/#old", pinned: false, groupId: -1 },
    { id: 70, windowId: 3, url: "https://spa.example/#old", pinned: true, groupId: -1 },
  );
  updates.length = 0;
  portListener({
    type: "pin",
    id: "twin",
    browser: "chrome",
    urls: [
      "https://github.com/me/repo",
      "https://elsewhere.example/",
      "https://app.example/",
      "https://front.example/",
      "https://spa.example/#new",
    ],
  });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(removed, [], JSON.stringify(removed));
  assert.deepStrictEqual(updates, [[64, true]], JSON.stringify(updates));
  assert.deepStrictEqual(
    tabs.filter((t) => t.windowId === 3).map((t) => [t.id, t.pinned]),
    [[61, true], [62, false], [64, true], [65, false], [66, true], [67, false], [68, true], [69, false], [70, true]],
  );

  // An identical pinned/unpinned pair that was already open is the person's:
  // nothing is closed, even though the address matches exactly.
  tabs.length = 0;
  tabs.push(
    { id: 71, windowId: 6, url: "https://old.example/", pinned: true, groupId: -1 },
    { id: 72, windowId: 6, url: "https://old.example/", pinned: false, groupId: -1 },
  );
  removed.length = 0;
  portListener({ type: "pin", id: "old-pair", browser: "chrome", urls: ["https://old.example/"] });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(removed, [], JSON.stringify(removed));

  // Two pages of one web app (`#a` and `#b`): each is pinned, none closed.
  tabs.length = 0;
  tabs.push(
    { id: 81, windowId: 5, index: 0, url: "https://spa2.example/#a", pinned: false, groupId: -1 },
    { id: 82, windowId: 5, index: 1, url: "https://spa2.example/#b", pinned: false, groupId: -1 },
  );
  updates.length = 0;
  removed.length = 0;
  portListener({ type: "pin", id: "frags", browser: "chrome", urls: ["https://spa2.example/#a", "https://spa2.example/#b"] });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(updates, [[81, true], [82, true]], JSON.stringify(updates));
  assert.deepStrictEqual(removed, [], JSON.stringify(removed));

  // An address saved without a fragment takes the tab without one, not a
  // `#a` page of the same app.
  tabs.length = 0;
  tabs.push(
    { id: 111, windowId: 8, index: 0, url: "https://g.example/#a", pinned: false, groupId: -1 },
    { id: 112, windowId: 8, index: 1, url: "https://g.example/", pinned: false, groupId: -1 },
  );
  updates.length = 0;
  portListener({ type: "pin", id: "plain", browser: "chrome", urls: ["https://g.example/"] });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(updates, [[112, true]], JSON.stringify(updates));

  // Reordering keeps the person's own pinned tabs (X, Y) where they are and
  // puts the restored ones in the saved order around them.
  tabs.length = 0;
  tabs.push(
    { id: 101, windowId: 7, index: 0, url: "https://a.example/", pinned: false, groupId: -1 },
    { id: 102, windowId: 7, index: 1, url: "https://x.example/", pinned: true, groupId: -1 },
    { id: 103, windowId: 7, index: 2, url: "https://b.example/", pinned: false, groupId: -1 },
    { id: 104, windowId: 7, index: 3, url: "https://y.example/", pinned: true, groupId: -1 },
    { id: 105, windowId: 7, index: 4, url: "https://c.example/", pinned: false, groupId: -1 },
  );
  portListener({
    type: "pin",
    id: "order",
    browser: "chrome",
    urls: ["https://c.example/", "https://b.example/", "https://a.example/"],
  });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(
    [...tabs].sort((a, b) => a.index - b.index).map((t) => t.id),
    [105, 102, 103, 104, 101],
  );

  // ----------------------------------------------- fragments, groups, moves
  const settle = () => new Promise((r) => setTimeout(r, 450));
  const state = (expr) => JSON.parse(vm.runInContext(`JSON.stringify(${expr})`, ctx));

  // The pinned tab of `/#a` that another entry asks for by name is not the
  // "twin" of the bare `/`: `/` pins its own tab and `/#a` keeps waiting.
  tabs.length = 0;
  tabs.push(
    { id: 401, windowId: 9, index: 0, url: "https://t.example/#a", pinned: true, groupId: -1 },
    { id: 402, windowId: 9, index: 1, url: "https://t.example/", pinned: false, groupId: -1 },
  );
  updates.length = 0;
  portListener({ type: "pin", id: "frag-twin", browser: "chrome", urls: ["https://t.example/", "https://t.example/#a"] });
  await settle();
  assert.deepStrictEqual(updates, [[402, true]], JSON.stringify(updates));
  // `/#a` is still waited for: it was not marked as done by the twin.
  assert.deepStrictEqual(
    state("pinRequests.filter((r) => r.id === 'frag-twin').map((r) => r.exactUrls)"),
    [["https://t.example/#a"]],
  );

  // A tab that is in a group is the person's own: it is not pinned (that would
  // pull it out of its group); the ungrouped tab that appears later is.
  tabs.length = 0;
  tabs.push({ id: 411, windowId: 9, index: 0, url: "https://gg.example/", pinned: false, groupId: 55 });
  updates.length = 0;
  portListener({ type: "pin", id: "grouped-pin", browser: "chrome", urls: ["https://gg.example/"] });
  await settle();
  assert.deepStrictEqual(updates, [], JSON.stringify(updates));
  tabs.push({ id: 412, windowId: 9, index: 1, url: "https://gg.example/", pinned: false, groupId: -1 });
  listeners.tc.forEach((f) => f());
  await settle();
  assert.deepStrictEqual(updates, [[412, true]], JSON.stringify(updates));

  // Groups: the bare address does not take the tab of `/#a` that the group
  // also asks for by name; `/#a` gets its tab and `/` keeps waiting.
  tabs.length = 0;
  tabs.push({ id: 701, windowId: 9, index: 0, url: "https://grp.example/#a", pinned: false, groupId: -1 });
  grouped.length = 0;
  portListener({
    type: "pin", id: "frag-group", browser: "chrome", urls: [],
    groups: [{ title: "G", color: "blue", urls: ["https://grp.example/", "https://grp.example/#a"] }],
  });
  await settle();
  assert.deepStrictEqual(grouped, [[[701], null]], JSON.stringify(grouped));
  assert.deepStrictEqual(
    state("pinRequests.filter((r) => r.id === 'frag-group').map((r) => r.groups[0].exactUrls)"),
    [["https://grp.example/"]],
  );

  // Tabs that are already in their places are not moved, and a request that is
  // finished is dropped.
  const moves = [];
  let failMoves = 0;
  const realMove = chrome.tabs.move;
  chrome.tabs.move = async (id, opts) => {
    moves.push([id, opts.index]);
    if (failMoves > 0) {
      failMoves--;
      throw new Error("tab busy");
    }
    return realMove(id, opts);
  };
  tabs.length = 0;
  tabs.push(
    { id: 501, windowId: 6, index: 0, url: "https://one.example/", pinned: false, groupId: -1 },
    { id: 502, windowId: 6, index: 1, url: "https://two.example/", pinned: false, groupId: -1 },
  );
  portListener({ type: "pin", id: "in-place", browser: "chrome", urls: ["https://one.example/", "https://two.example/"] });
  await settle();
  assert.deepStrictEqual(moves, [], "tabs already in order are not moved");
  assert.deepStrictEqual(state("pinRequests.filter((r) => r.id === 'in-place').length"), 0, "a finished request is dropped");

  // A failed move stops the arrangement and it is tried again from what is
  // there, until the tabs are in order.
  tabs.length = 0;
  tabs.push(
    { id: 601, windowId: 5, index: 0, url: "https://second.example/", pinned: false, groupId: -1 },
    { id: 602, windowId: 5, index: 1, url: "https://first.example/", pinned: false, groupId: -1 },
  );
  moves.length = 0;
  failMoves = 1;
  portListener({ type: "pin", id: "retry-move", browser: "chrome", urls: ["https://first.example/", "https://second.example/"] });
  await settle();
  assert.strictEqual(moves.length, 1, JSON.stringify(moves));
  assert.deepStrictEqual(
    state("pinRequests.filter((r) => r.id === 'retry-move').map((r) => r.needsReorder)"),
    [true],
    "the arrangement is kept to try again",
  );
  assert.strictEqual(tabs.find((t) => t.id === 602).index, 1, "nothing moved yet");
  await vm.runInContext("applyPins()", ctx);
  assert.strictEqual(tabs.find((t) => t.id === 602).index, 0, "first URL moved to slot 0");
  assert.strictEqual(tabs.find((t) => t.id === 601).index, 1);
  assert.deepStrictEqual(state("pinRequests.filter((r) => r.id === 'retry-move').length"), 0);
  chrome.tabs.move = realMove;

  // MV3 service worker restart: persisted session state is restored on startup,
  // re-sent seen requests don't wipe storage, and deleted groups recover cleanly.
  {
    const sessionStore = {
      pinRequests: [
        {
          id: "persisted-1",
          urls: ["https://resume.example"],
          allPinUrls: ["https://resume.example"],
          groups: [],
          until: Date.now() + 30000,
        },
      ],
      seenRequests: ["persisted-1", "already-done"],
    };
    const swTabs = [
      { id: 91, windowId: 1, index: 0, url: "https://resume.example/", pinned: false, groupId: -1 },
      { id: 92, windowId: 1, index: 1, url: "https://dup.example/", pinned: false, groupId: -1 },
    ];
    const swUpdates = [];
    const swMoves = [];
    let swPortListener;
    const swChrome = {
      storage: {
        local: { get: async () => ({ profileId: "p" }), set: async () => {} },
        session: {
          get: async () => JSON.parse(JSON.stringify(sessionStore)),
          set: async (obj) => Object.assign(sessionStore, JSON.parse(JSON.stringify(obj))),
        },
      },
      windows: { getAll: async () => [{ incognito: false, tabs: swTabs }], onCreated: ev("wc2"), onRemoved: ev("wr2"), onBoundsChanged: ev("wb2") },
      tabs: {
        update: async (id, props) => {
          swUpdates.push([id, props.pinned]);
          swTabs.find((t) => t.id === id).pinned = true;
        },
        move: async (id, { index }) => {
          swMoves.push([id, index]);
          // Like the browser: the tab leaves its place and the others close up.
          const t = swTabs.find((x) => x.id === id);
          if (!t) return;
          const row = swTabs.filter((x) => x.windowId === t.windowId).sort((a, b) => a.index - b.index);
          row.splice(row.indexOf(t), 1);
          row.splice(index, 0, t);
          row.forEach((x, i) => (x.index = i));
        },
        group: async () => 200,
        onCreated: ev("tc2"), onRemoved: ev("tr2"), onMoved: ev("tm2"), onAttached: ev("ta2"),
        onDetached: ev("td2"), onActivated: ev("tac2"), onReplaced: ev("trp2"), onUpdated: ev("tu2"),
      },
      runtime: {
        connectNative: () => ({
          postMessage: () => {},
          onMessage: { addListener: (f) => (swPortListener = f) },
          onDisconnect: { addListener: () => {} },
        }),
        onStartup: ev("s2"), onInstalled: ev("i2"), lastError: undefined,
      },
      tabGroups: {
        get: async () => { throw new Error("gone"); },
        update: async () => {},
        onCreated: ev("gc2"), onUpdated: ev("gu2"), onRemoved: ev("gr2"),
      },
      alarms: { create: () => {}, onAlarm: ev("a2") },
    };
    const swCtx = {
      chrome: swChrome,
      navigator: { userAgent: "Chrome/130" },
      crypto: { randomUUID: () => "y" },
      setTimeout, clearTimeout, setInterval: () => 0, console, Date,
    };
    vm.createContext(swCtx);
    vm.runInContext(src, swCtx);
    // Immediately re-send an already-seen request before session load finishes:
    // it must be deduplicated instead of wiping sessionStore.
    swPortListener({ type: "pin", id: "already-done", browser: "chrome", urls: ["https://dup.example/"] });
    await new Promise((r) => setTimeout(r, 450));
    assert.deepStrictEqual(swUpdates, [[91, true]], "persisted request ran and already-done was skipped");

    // Out-of-order pin loading reorders tabs to match saved order.
    swTabs.length = 0;
    swTabs.push(
      { id: 101, windowId: 1, index: 0, url: "https://second.example/", pinned: false, groupId: -1 },
    );
    swUpdates.length = 0;
    swMoves.length = 0;
    swPortListener({
      type: "pin",
      id: "order-1",
      browser: "chrome",
      urls: ["https://first.example/", "https://second.example/"],
    });
    await new Promise((r) => setTimeout(r, 450));
    swTabs.push({ id: 102, windowId: 1, index: 1, url: "https://first.example/", pinned: false, groupId: -1 });
    await vm.runInContext("applyPins()", swCtx);
    assert.deepStrictEqual(swUpdates, [[101, true], [102, true]]);
    assert.strictEqual(swTabs.find((t) => t.id === 102).index, 0, "first URL moved to slot 0");
    assert.strictEqual(swTabs.find((t) => t.id === 101).index, 1, "second URL moved to slot 1");
  }

  // Leading-edge + trailing throttle: a tab change after quiet pushes
  // immediately (no 800 ms lost-tab window), and a burst flushes once more.
  {
    await new Promise((r) => setTimeout(r, 300));
    posted.length = 0;
    tabs.push({ id: 201, windowId: 1, index: 3, url: "https://immediate.example/", title: "Now", pinned: false, active: true, groupId: -1 });
    listeners.tc.forEach((f) => f());
    await new Promise((r) => setTimeout(r, 40));
    assert.strictEqual(posted.length, 1, "first change pushes immediately without waiting");
    tabs.push({ id: 202, windowId: 1, index: 4, url: "https://burst.example/", title: "Burst", pinned: false, active: true, groupId: -1 });
    listeners.tc.forEach((f) => f());
    listeners.tc.forEach((f) => f());
    await new Promise((r) => setTimeout(r, 320));
    assert.strictEqual(posted.length, 2, "burst coalesces into one trailing push");
    assert.ok(
      posted[1].windows[0].tabs.some((t) => t.url === "https://burst.example/"),
      "trailing push includes latest burst tab",
    );
    await new Promise((r) => setTimeout(r, 300));
    listeners.wb.forEach((f) => f());
    await new Promise((r) => setTimeout(r, 40));
    assert.strictEqual(posted.length, 3, "a moved window is reported at once");
  }

  console.log("extension pinning and groups: all checks passed");
  // Unfinished requests keep a retry timer alive until they expire.
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
