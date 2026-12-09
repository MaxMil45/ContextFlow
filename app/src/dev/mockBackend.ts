// Sample data for working on the interface in an ordinary browser, without the
// Rust side: `npm run dev`, then open http://localhost:1420/?mock
// Only loaded in development (see main.tsx); never part of a build.

import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

import type { RemovalDto } from "../bindings/RemovalDto";
import type {
  AppInfo,
  BrowserStatus,
  CleanupConfig,
  CleanupPlan,
  RestoreRunEntry,
  SaveMode,
  Settings,
  SnapshotDetail,
  SnapshotEntry,
  WorkspaceCommandsDto,
  WorkspaceSummary,
} from "../ipc/client";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const entry = (version: number, minutes: number, auto = false): SnapshotEntry => ({
  auto,
  version,
  createdAt: ago(minutes),
  shortHash: `9f3c2a${version}d81be`,
  captureStatus: "complete",
});

const history: Record<string, SnapshotEntry[]> = {
  "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90": [entry(4, 2, true), entry(3, 90), entry(2, 60 * 26), entry(1, 60 * 24 * 6)],
  "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18": [entry(2, 60 * 20), entry(1, 60 * 24 * 2)],
  "1e7b4c90-d6a3-4f25-8b1e-93c0a5f2d764": [entry(1, 60 * 23)],
  "c4f2e8a1-7d3b-49c6-a5e0-2b8d1f6c9a37": [],
};

const workspace = (id: string, name: string, extra: Partial<WorkspaceSummary> = {}): WorkspaceSummary => ({
  id,
  name,
  description: null,
  updatedAt: history[id]?.[0]?.createdAt ?? ago(5),
  isArchived: false,
  isTrusted: true,
  pinnedVersion: null,
  latest: history[id]?.[0] ?? null,
  isActive: false,
  saveMode: "auto",
  ...extra,
});

const workspaces: WorkspaceSummary[] = [
  workspace("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", "Spider", { isActive: true, description: "The crawler project" }),
  workspace("a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", "Uni", { saveMode: "notify" }),
  workspace("1e7b4c90-d6a3-4f25-8b1e-93c0a5f2d764", "Chess", { pinnedVersion: 1, saveMode: "fixed" }),
  workspace("c4f2e8a1-7d3b-49c6-a5e0-2b8d1f6c9a37", "Brand new workspace"),
];

/** What was taken out in this session, one entry per new version (see `remove_from_workspace`). */
const removed = new Map<string, RemovalDto[][]>();

/** The sample history plus the versions saved by removing things, newest first. */
const versions = (id: string): SnapshotEntry[] => {
  const base = history[id] ?? [];
  const top = base[0]?.version ?? 0;
  const added = (removed.get(id) ?? []).map((_, i) => entry(top + i + 1, 0));
  return [...added.reverse(), ...base];
};

const sampleTabs = ["Docs", "Issue tracker", "Pull request", "Search", "Mail", "Calendar", "Notes"].map((title, tab) => ({
  window: 0,
  tab,
  title,
  url: `https://example.com/${tab}`,
}));
const sampleFolders = (a: string) =>
  a === "code"
    ? [
        { window: 0, name: "spider", path: "C:\\work\\spider" },
        { window: 1, name: "docs", path: "C:\\work\\docs" },
      ]
    : [];

const detail = (id: string, version?: number): SnapshotDetail => {
  const all = versions(id);
  const e = (version ? all.find((s) => s.version === version) : all[0]) ?? entry(1, 5);
  const top = history[id]?.[0]?.version ?? 0;
  const gone = (removed.get(id) ?? []).slice(0, Math.max(0, e.version - top)).flat();
  const goneApps = new Set(gone.flatMap((r) => (r.kind === "app" ? [r.applicationId] : [])));
  const notes = id === "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" ? ["Fixing the retry logic in the fetcher"] : [];
  const app = (applicationId: string, windowCount: number, tabs: boolean) => {
    const t = tabs
      ? sampleTabs.filter((x) => !gone.some((r) => r.kind === "tab" && r.applicationId === applicationId && r.tab === x.tab))
      : [];
    const f = sampleFolders(applicationId).filter(
      (x) => !gone.some((r) => r.kind === "folder" && r.applicationId === applicationId && r.window === x.window),
    );
    return { applicationId, windowCount, tabCount: t.length, folderCount: f.length, tabs: t, folders: f };
  };
  return {
    ...e,
    notes: gone.length ? [...notes, "Removed some things"] : notes,
    monitorCount: 2,
    applications: [
      app("code", 2, false),
      app("chrome", 1, true),
      { ...app("windowsterminal", 1, false), folderCount: 2 },
      { ...app("explorer", 1, false), folderCount: 1 },
      app("spotify", 1, false),
    ].filter((a) => !goneApps.has(a.applicationId)),
    repositories: gone.some((r) => r.kind === "repo")
      ? []
      : [{ path: "C:\\work\\spider", branch: "retry-fix", staged: 1, modified: 3, untracked: 0 }],
  };
};

const settings: Settings = {
  capture: {
    includeWindows: true,
    excludedProcesses: [],
    excludedTitlePatterns: [],
    alwaysOn: ["spotify"],
    hiddenTitlePatterns: [],
  },
  browser: { captureTabs: true, excludedUrlPatterns: [], maxTabsPerWindow: 50 },
  retention: { keepLast: 20, maxAgeDays: null, autoPrune: false },
  timeouts: { gitMs: 5000, restoreOverallSecs: 120 },
  app: {
    notifications: true,
    closeToTray: true,
    startWithWindows: true,
    captureHotkey: "Ctrl+Alt+X",
    switcherHotkey: "Ctrl+Alt+W",
    autoSaveOnSwitch: true,
    offerResume: true,
    checkpointMinutes: 20,
    matchDisplaySetup: true,
  },
  logLevel: "info",
};

const runs: RestoreRunEntry[] = [
  { startedAt: ago(3), version: 3, overall: "success", steps: 5, problems: [] },
  {
    startedAt: ago(60 * 25),
    version: 2,
    overall: "partial_success",
    steps: 5,
    problems: [{ applicationId: "spotify", status: "failed", message: "its window did not appear within 30 seconds" }],
  },
];

const cleanup: CleanupConfig = {
  onEnter: [
    { process: "discord", mode: "graceful" },
    { process: "steam", mode: "force" },
  ],
  onExit: [],
};

const plan: CleanupPlan = {
  items: [
    {
      process: "discord",
      displayName: "Discord.exe",
      mode: "graceful",
      action: { kind: "close", processCount: 6, ramBytes: 412 * 1024 * 1024, cpuPercent: 1.2 },
      executables: ["C:\\Users\\me\\AppData\\Local\\Discord\\app-1.0.9\\Discord.exe"],
    },
    { process: "steam", displayName: "steam.exe", mode: "force", action: { kind: "not_running" }, executables: [] },
  ],
  ramBytes: 412 * 1024 * 1024,
  cpuPercent: 1.2,
};

const browser: BrowserStatus = {
  browsers: [
    { name: "Google Chrome", registered: true, connected: true, windows: 1, tabs: 7 },
    { name: "Microsoft Edge", registered: true, connected: false, windows: 0, tabs: 0 },
  ],
  manifestPresent: true,
  extensionUnpacked: true,
  extensionDir: "C:\\Users\\me\\AppData\\Roaming\\ContextFlow\\ContextFlow\\data\\browser\\extension",
};

const commands: WorkspaceCommandsDto = {
  onEnter: [{ program: "npm", args: ["run", "dev"], folder: "C:\\work\\spider", wait: false }],
  onLeave: [],
};

const info: AppInfo = {
  version: "0.1.0",
  databasePath: "C:\\Users\\me\\AppData\\Roaming\\ContextFlow\\data\\contextflow.db",
  configPath: "C:\\Users\\me\\AppData\\Roaming\\ContextFlow\\config\\config.toml",
  logsPath: "C:\\Users\\me\\AppData\\Roaming\\ContextFlow\\data\\logs",
};

/** Save settings changed in this session (the sample data itself is never edited). */
const saveModes = new Map<string, SaveMode>();
/** Per-workspace sample env vars (in-memory only, reset per test). */
const workspaceEnvs = new Map<string, Map<string, string>>();
const envEntries = (wsId: string) =>
  [...(workspaceEnvs.get(wsId)?.entries() ?? [])].map(([name, value]) => ({
    name,
    hasValue: value.length > 0,
  }));
const withMode = (w: WorkspaceSummary): WorkspaceSummary => ({
  ...w,
  saveMode: saveModes.get(w.id) ?? w.saveMode,
  latest: versions(w.id)[0] ?? null,
});

const find = (id: unknown) => workspaces.find((w) => w.id === id || w.name === id) ?? workspaces[0]!;

/** Answers for the commands the screens read; changes are accepted and echoed. */
function answer(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "app_info":
      return info;
    case "list_workspaces":
      return workspaces.filter((w) => args.includeArchived || !w.isArchived).map(withMode);
    case "list_snapshots":
      return versions(find(args.workspace).id);
    case "get_snapshot": {
      const w = find(args.workspace);
      if (!versions(w.id).length) throw { code: "not_found", message: "this workspace has no snapshots yet" };
      return detail(w.id, (args.version as number | null) ?? undefined);
    }
    case "list_restore_runs":
      return find(args.workspace).id === "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" ? runs : [];
    case "get_cleanup_config":
      return find(args.workspace).id === "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" ? cleanup : { onEnter: [], onExit: [] };
    case "set_cleanup_config":
      return args.config;
    case "preview_cleanup":
      return find(args.workspace).id === "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" && args.phase === "entering" ? plan : { items: [], ramBytes: 0, cpuPercent: 0 };
    case "get_workspace_commands":
      return find(args.workspace).id === "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" ? commands : { onEnter: [], onLeave: [] };
    case "set_workspace_commands":
      return args.commands;
    case "get_workspace_env":
      return envEntries(find(args.workspace).id);
    case "reveal_workspace_env_value": {
      const w = find(args.workspace);
      const target = String(args.name ?? "").trim().toUpperCase();
      const map = workspaceEnvs.get(w.id);
      for (const [k, v] of map?.entries() ?? []) {
        if (k.toUpperCase() === target) return v;
      }
      throw { code: "not_found", message: `no environment variable named “${String(args.name ?? "")}”` };
    }
    case "set_workspace_env_var": {
      const w = find(args.workspace);
      const name = String(args.name ?? "").trim();
      const value = String(args.value ?? "");
      if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) {
        throw { code: "invalid", message: `“${name}” is not a valid environment variable name` };
      }
      let map = workspaceEnvs.get(w.id);
      if (!map) {
        map = new Map();
        workspaceEnvs.set(w.id, map);
      }
      for (const existing of [...map.keys()]) {
        if (existing.toUpperCase() === name.toUpperCase()) map.delete(existing);
      }
      map.set(name, value);
      return envEntries(w.id);
    }
    case "remove_workspace_env_var": {
      const w = find(args.workspace);
      const target = String(args.name ?? "").trim().toUpperCase();
      const map = workspaceEnvs.get(w.id);
      if (map) {
        for (const existing of [...map.keys()]) {
          if (existing.toUpperCase() === target) map.delete(existing);
        }
      }
      return envEntries(w.id);
    }
    case "get_workspace_icon":
      return { custom: false, dataUrl: null };
    case "get_workspace_shortcuts":
      return [];
    case "get_settings":
    case "save_settings":
      return (args.settings as Settings | undefined) ?? settings;
    case "get_hotkey_status":
      return { capture: null, switcher: null };
    case "get_browser_status":
      return browser;
    case "health_check":
      return [
        { name: "Database", status: "ok", message: "healthy, 26 snapshots" },
        { name: "Browser extension", status: "warn", message: "Edge: not connected" },
      ];
    case "list_parked":
    case "search_workspaces":
      return [];
    case "list_timeline":
      return [
        { at: ago(3), kind: "switch", workspaceId: "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", workspace: "Spider", fromId: "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", from: "Uni", version: 3, note: null },
        { at: ago(60 * 25), kind: "leave", workspaceId: "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", workspace: "Uni", fromId: null, from: null, version: 2, note: "Essay draft half done" },
      ];
    case "take_ui_action":
    case "take_resume":
      return null;
    case "set_save_mode":
      saveModes.set(find(args.workspace).id, args.mode as SaveMode);
      return withMode(find(args.workspace));
    case "set_pinned_version":
      return { ...find(args.workspace), pinnedVersion: args.version };
    case "remove_from_workspace": {
      const w = find(args.workspace);
      const list = removed.get(w.id) ?? [];
      const what = args.removals as RemovalDto[];
      const from = versions(w.id)[0]?.version ?? 0;
      removed.set(w.id, [...list, what]);
      const note = what.map((r) => `Removed ${r.kind === "app" ? r.applicationId : r.kind}`).join("; ");
      return { version: from + 1, fromVersion: (args.version as number | null) ?? from, note, pinned: w.pinnedVersion };
    }
    case "delete_old_snapshots":
      return [1, 2];
    case "restore_workspace":
    case "switch_workspace": {
      const request = args.request as { workspace: string; dryRun?: boolean };
      const w = find(request.workspace);
      const steps = detail(w.id).applications.map((app, i) => ({
        applicationId: app.applicationId,
        status: request.dryRun ? ("skipped" as const) : i === 4 ? ("failed" as const) : ("success" as const),
        code: request.dryRun ? "DRY_RUN" : i === 4 ? "WINDOW_TIMEOUT" : null,
        message: request.dryRun
          ? i % 2
            ? "would be started"
            : "already running; its windows would be repositioned"
          : i === 4
            ? "its window did not appear within 30 seconds"
            : "is back",
        durationMs: 300 + i * 120,
      }));
      return {
        workspace: w.name,
        workspaceId: w.id,
        version: history[w.id]?.[0]?.version ?? 1,
        dryRun: !!request.dryRun,
        cancelled: false,
        note: detail(w.id).notes[0] ?? null,
        overall: request.dryRun ? "skipped" : "partial_success",
        steps,
        cleanups: [],
        durationMs: 1650,
        savedAt: history[w.id]?.[0]?.createdAt ?? ago(5),
        repositories: [],
        // The workspace being left is the active one, not a fixed name.
        switchedFrom: cmd === "switch_workspace" ? (workspaces.find((x) => x.isActive)?.name ?? null) : null,
        // What happened to the workspace that was left: saved; not saved for an
        // ordinary reason (nothing to report); or a save that failed.
        autoSavedVersion: cmd === "switch_workspace" && w.name !== "Chess" && w.name !== "Uni" ? 3 : null,
        autoSaveNote:
          w.name === "Chess"
            ? "It is set to always restore as you captured it, so it was not saved."
            : w.name === "Uni"
              ? "It could not be saved: the disk is full."
              : null,
        autoSaveProblem: w.name === "Uni",
        layoutNote: null,
        commands: [],
      };
    }
    case "cancel_restore":
      return false;
    case "refresh_tray_menu":
    case "delete_snapshot":
    case "plugin:window|set_theme":
      return null;
    default:
      console.warn(`[mock] no sample answer for "${cmd}"`, args);
      throw { code: "internal", message: `"${cmd}" isn't available in the preview` };
  }
}

export function installMockBackend() {
  saveModes.clear();
  removed.clear();
  workspaceEnvs.clear();
  workspaceEnvs.set("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", new Map([["RUST_LOG", "info"]]));
  mockWindows("main");
  mockIPC((cmd, payload) => answer(cmd, (payload ?? {}) as Record<string, unknown>), { shouldMockEvents: true });
  console.info("[mock] ContextFlow preview with sample data");
}
