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
  },
  tabs: {
    update: async (id, props) => {
      updates.push([id, props.pinned]);
      tabs.find((t) => t.id === id).pinned = true;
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
  // pinned tab: ContextFlow's copy of that address is closed, not pinned too.
  // A pinned tab with the address in another window doesn't count.
  tabs.length = 0;
  tabs.push(
    { id: 61, windowId: 3, url: "https://github.com/me/repo", pinned: true, groupId: -1 },
    { id: 62, windowId: 3, url: "https://github.com/me/repo", pinned: false, groupId: -1 },
    { id: 63, windowId: 4, url: "https://elsewhere.example/", pinned: true, groupId: -1 },
    { id: 64, windowId: 3, url: "https://elsewhere.example/", pinned: false, groupId: -1 },
  );
  updates.length = 0;
  portListener({
    type: "pin",
    id: "twin",
    browser: "chrome",
    urls: ["https://github.com/me/repo", "https://elsewhere.example/"],
  });
  await new Promise((r) => setTimeout(r, 450));
  assert.deepStrictEqual(removed, [62], JSON.stringify(removed));
  assert.deepStrictEqual(updates, [[64, true]], JSON.stringify(updates));
  assert.deepStrictEqual(tabs.filter((t) => t.windowId === 3).map((t) => [t.id, t.pinned]), [[61, true], [64, true]]);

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
      windows: { getAll: async () => [{ incognito: false, tabs: swTabs }], onCreated: ev("wc2"), onRemoved: ev("wr2") },
      tabs: {
        update: async (id, props) => {
          swUpdates.push([id, props.pinned]);
          swTabs.find((t) => t.id === id).pinned = true;
        },
        move: async (id, { index }) => {
          swMoves.push([id, index]);
          const t = swTabs.find((x) => x.id === id);
          if (t) t.index = index;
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
  }

  console.log("extension pinning and groups: all checks passed");
})().catch((e) => { console.error(e); process.exit(1); });
