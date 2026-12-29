// Sample data for working on the interface in an ordinary browser, without the
// Rust side: `npm run dev`, then open http://localhost:1420/?mock
// Only loaded in development (see main.tsx); never part of a build.

import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

import type { AutoBackupStatus } from "../bindings/AutoBackupStatus";
import type { HotkeyStatusDto } from "../bindings/HotkeyStatusDto";
import type { RemovalDto } from "../bindings/RemovalDto";
import type { RestoredBackup } from "../bindings/RestoredBackup";
import type {
  AppInfo,
  BrowserStatus,
  CleanupConfig,
  CleanupPhase,
  CleanupPlan,
  CleanupReport,
  CleanupTarget,
  CommandError,
  DeskPictures,
  DeskPreview,
  LayoutRestoreReport,
  KeptBecause,
  LeaveReport,
  OldVersions,
  ParkedWorkspace,
  PlanItem,
  RestoreReport,
  RestoreRunEntry,
  SaveMode,
  Settings,
  SnapshotDetail,
  SnapshotEntry,
  WorkspaceCommandsDto,
  WorkspaceSummary,
  WorkspaceUpdate,
} from "../ipc/client";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const entry = (version: number, minutes: number, auto = false): SnapshotEntry => ({
  auto,
  setAside: false,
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
  hotkey: null,
  ...extra,
});

const workspaces: WorkspaceSummary[] = [
  workspace("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", "Spider", { isActive: true, description: "The crawler project" }),
  workspace("a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", "Uni", { saveMode: "notify", hotkey: "Ctrl+Alt+2" }),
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
const folder = (window: number, path: string, more: string[] = []) => ({
  window,
  name: path.split("\\").pop()!,
  path,
  more,
});
const sampleFolders: Record<string, ReturnType<typeof folder>[]> = {
  code: [folder(0, "C:\\work\\spider"), folder(1, "C:\\work\\docs")],
  windowsterminal: [folder(0, "C:\\work\\spider", ["C:\\work\\spider\\logs"])],
  explorer: [folder(0, "C:\\Users\\me\\Downloads")],
};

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
    const f = (sampleFolders[applicationId] ?? []).filter(
      (x) => !gone.some((r) => r.kind === "folder" && r.applicationId === applicationId && r.window === x.window),
    );
    return { applicationId, windowCount, tabCount: t.length, folderCount: f.reduce((n, x) => n + 1 + x.more.length, 0), tabs: t, folders: f };
  };
  return {
    ...e,
    notes: gone.length ? [...notes, "Removed some things"] : notes,
    ownNote: notes.at(-1) ?? null,
    monitorCount: 2,
    applications: [
      app("code", 2, false),
      app("chrome", 1, true),
      app("windowsterminal", 1, false),
      app("explorer", 1, false),
      app("spotify", 1, false),
    ].filter((a) => !goneApps.has(a.applicationId)),
    repositories: gone.some((r) => r.kind === "repo")
      ? []
      : [{ path: "C:\\work\\spider", branch: "retry-fix", staged: 1, modified: 3, untracked: 0 }],
  };
};

const area = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });
const display = (x: number, y: number, width: number, height: number) => ({
  rect: area(x, y, width, height),
  workArea: area(x, y, width, height - 48),
});
type Placed = DeskPreview["windows"][number];
const placed = (applicationId: string, monitor: number, rect: Placed["rect"], state: Placed["state"] = "normal"): Placed => ({
  applicationId,
  monitor,
  rect,
  state,
});
/** How the sample desks looked: a laptop, a wide pair, and three displays with one on its side and one left of zero. */
const desks: Record<string, Pick<DeskPreview, "monitors" | "windows">> = {
  "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90": {
    monitors: [display(0, 0, 2560, 1440), display(2560, 200, 1920, 1080)],
    windows: [
      placed("windowsterminal", 0, area(1500, 780, 1000, 560)),
      placed("code", 0, area(-8, 0, 1700, 1400)),
      placed("chrome", 1, area(2700, 300, 1100, 900), "maximized"),
      placed("code", 0, area(1200, 60, 1300, 1000)),
      placed("explorer", 1, area(2900, 400, 900, 600)),
      placed("spotify", 1, area(3000, 400, 900, 600), "minimized"),
    ],
  },
  "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18": {
    monitors: [display(0, 0, 1920, 1080)],
    windows: [
      placed("onenote", 0, area(953, 0, 974, 1040)),
      placed("msedge", 0, area(-7, 0, 974, 1040)),
      placed("explorer", 0, area(300, 200, 900, 600)),
      placed("slack", 0, area(200, 100, 900, 600), "minimized"),
    ],
  },
  "1e7b4c90-d6a3-4f25-8b1e-93c0a5f2d764": {
    monitors: [display(0, 0, 3840, 2160), display(-1200, 100, 1200, 1920), display(3840, 900, 1920, 1080)],
    windows: [
      placed("chrome", 0, area(120, 90, 2100, 1700)),
      placed("obs64", 0, area(1900, 500, 1700, 1300)),
      placed("discord", 1, area(-1200, 100, 1200, 940)),
      placed("spotify", 1, area(-1200, 1060, 1200, 900)),
      placed("notepad", 2, area(3980, 1050, 900, 620)),
      placed("calculatorapp", 2, area(5100, 1200, 420, 620)),
      placed("steam", 0, area(300, 300, 1200, 800), "minimized"),
      placed("explorer", 0, area(9000, 300, 900, 600)),
    ],
  },
};

const settings: Settings = {
  capture: {
    includeWindows: true,
    excludedProcesses: [],
    excludedTitlePatterns: [],
    alwaysOn: ["spotify"],
    hiddenTitlePatterns: [],
    officeDocuments: false,
    windowPictures: false,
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
    restoreLayoutOnDisplayChange: false,
    minimizeOnSwitch: true,
    automaticBackups: true,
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

const SPIDER_ID = "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90";

const defaultCleanup: CleanupConfig = {
  onEnter: [
    { process: "discord", mode: "graceful" },
    { process: "steam", mode: "force" },
  ],
  onExit: [],
};

const runningMock: Record<string, { displayName: string; processCount: number; ramBytes: number; cpuPercent: number; exe: string }> = {
  discord: {
    displayName: "Discord.exe",
    processCount: 6,
    ramBytes: 412 * 1024 * 1024,
    cpuPercent: 1.2,
    exe: "C:\\Users\\me\\AppData\\Local\\Discord\\app-1.0.9\\Discord.exe",
  },
  slack: {
    displayName: "slack.exe",
    processCount: 4,
    ramBytes: 280 * 1024 * 1024,
    cpuPercent: 0.8,
    exe: "C:\\Users\\me\\AppData\\Local\\slack\\slack.exe",
  },
};

function buildCleanupPlan(targets: CleanupTarget[]): CleanupPlan {
  let ramBytes = 0;
  let cpuPercent = 0;
  const items: PlanItem[] = targets.map((t) => {
    const info = runningMock[t.process.toLowerCase()];
    if (info) {
      ramBytes += info.ramBytes;
      cpuPercent += info.cpuPercent;
      return {
        process: t.process,
        displayName: info.displayName,
        mode: t.mode,
        action: {
          kind: "close",
          processCount: info.processCount,
          ramBytes: info.ramBytes,
          cpuPercent: info.cpuPercent,
        },
        executables: [info.exe],
      };
    }
    return {
      process: t.process,
      displayName: `${t.process}.exe`,
      mode: t.mode,
      action: { kind: "not_running" },
      executables: [],
    };
  });
  return { items, ramBytes, cpuPercent };
}

function mockErr(code: CommandError["code"], message: string): CommandError {
  return { code, message };
}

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
/** Per-workspace cleanup configs (in-memory only, reset per test). */
const cleanupConfigs = new Map<string, CleanupConfig>();
/** Currently active workspace id (reset per test). */
let activeWorkspaceId: string | null = SPIDER_ID;
/** Parked workspace stack (newest first, reset per test). */
let parkedStack: ParkedWorkspace[] = [];
const park = ({ id, name }: WorkspaceSummary) => {
  parkedStack = [{ id, name }, ...parkedStack.filter((p) => p.id !== id)];
  return name;
};
/** Recorded IPC calls for assertions in UI tests (reset per test). */
export const mockCalls: Array<{ cmd: string; args: Record<string, unknown> }> = [];
/** Per-workspace sample env vars (in-memory only, reset per test). */
const workspaceEnvs = new Map<string, Map<string, string>>();
const envEntries = (wsId: string) =>
  [...(workspaceEnvs.get(wsId)?.entries() ?? [])].map(([name, value]) => ({
    name,
    hasValue: value.length > 0,
  }));
const withMode = (w: WorkspaceSummary): WorkspaceSummary => ({
  ...w,
  isActive: w.id === activeWorkspaceId,
  saveMode: saveModes.get(w.id) ?? w.saveMode,
  latest: versions(w.id)[0] ?? null,
});

const getCleanup = (wsId: string): CleanupConfig =>
  cleanupConfigs.get(wsId) ?? (wsId === SPIDER_ID ? defaultCleanup : { onEnter: [], onExit: [] });

const find = (id: unknown) => workspaces.find((w) => w.id === id || w.name === id) ?? workspaces[0]!;

/** Answers for the commands the screens read; changes are accepted and echoed. */
function answer(cmd: string, args: Record<string, unknown>): unknown {
  mockCalls.push({ cmd, args });
  switch (cmd) {
    case "app_info":
      return info;
    case "list_workspaces":
      return workspaces.filter((w) => args.includeArchived || !w.isArchived).map(withMode);
    case "list_snapshots":
      return versions(find(args.workspace).id);
    case "get_snapshot": {
      const w = find(args.workspace);
      if (!versions(w.id).length) throw mockErr("not_found", "this workspace has no snapshots yet");
      return detail(w.id, (args.version as number | null) ?? undefined);
    }
    case "get_desk_preview": {
      const w = find(args.workspace);
      const saved = versions(w.id);
      if (!saved.length) throw mockErr("not_found", "this workspace has no snapshots yet");
      const version = (args.version as number | null) ?? w.pinnedVersion ?? saved[0]!.version;
      return { version, fitsDisplays: false, ...desks[w.id]! } satisfies DeskPreview;
    }
    case "get_desk_pictures": {
      const on = settings.capture.windowPictures;
      return { on, taken: false, windows: [] } satisfies DeskPictures;
    }
    case "set_window_pictures":
      settings.capture.windowPictures = args.on as boolean;
      return null;
    case "discover_capture":
      return {
        apps: [
          { applicationId: "code", windowCount: 1, windows: [{ key: "101:1:app", title: "fetch.rs" }], tabCount: 0, folderCount: 1 },
          { applicationId: "chrome", windowCount: 1, windows: [{ key: "102:2:app", title: "Docs" }], tabCount: 4, folderCount: 0 },
        ],
        otherWindows: [],
        repositories: [],
        monitorCount: 1,
        warnings: [],
        excludedWindows: 0,
        minimizedWindows: 0,
      };
    case "list_restore_runs":
      return find(args.workspace).id === SPIDER_ID ? runs : [];
    case "get_cleanup_config":
      return getCleanup(find(args.workspace).id);
    case "set_cleanup_config": {
      const w = find(args.workspace);
      const cfg = args.config as CleanupConfig;
      cleanupConfigs.set(w.id, {
        onEnter: [...cfg.onEnter],
        onExit: [...cfg.onExit],
      });
      return getCleanup(w.id);
    }
    case "preview_cleanup": {
      const w = find(args.workspace);
      const cfg = getCleanup(w.id);
      const phase = args.phase as CleanupPhase;
      const targets = phase === "leaving" ? cfg.onExit : cfg.onEnter;
      return buildCleanupPlan(targets);
    }
    case "run_cleanup_now": {
      const w = find(args.workspace);
      const phase = args.phase as CleanupPhase;
      const cfg = getCleanup(w.id);
      const saved = phase === "leaving" ? cfg.onExit : cfg.onEnter;
      const expected = args.expected as CleanupTarget[] | null | undefined;
      if (expected != null) {
        const same =
          expected.length === saved.length &&
          expected.every((e, idx) => e.process === saved[idx]?.process && e.mode === saved[idx]?.mode);
        if (!same) {
          throw mockErr("conflict", "the rules changed since you looked; nothing was closed");
        }
      }
      const only = args.only as string[] | null | undefined;
      const targets = only ? saved.filter((t) => only.includes(t.process)) : saved;
      const report: CleanupReport = {
        phase,
        workspace: w.name,
        results: targets.map((t) => ({
          process: t.process,
          mode: t.mode,
          outcome: runningMock[t.process.toLowerCase()]
            ? t.mode === "force"
              ? "terminated"
              : "closed"
            : "not_running",
          message: runningMock[t.process.toLowerCase()]
            ? t.mode === "force"
              ? "force closed"
              : "closed"
            : "not running",
        })),
      };
      return report;
    }
    case "leave_workspace": {
      const active = workspaces.find((w) => w.id === activeWorkspaceId);
      if (!active) {
        const empty: LeaveReport = {
          workspace: null,
          cleanup: null,
          savedVersion: null,
          saveNote: null,
          saveProblem: false,
          parked: false,
          commands: [],
        };
        return empty;
      }
      const expected = args.expected as string | null | undefined;
      if (expected && expected !== active.id) {
        throw mockErr("conflict", "the active workspace changed; nothing was left or closed");
      }
      const cfg = getCleanup(active.id);
      const confirmed = args.confirmed as CleanupTarget[] | null | undefined;
      const onExit =
        confirmed == null
          ? cfg.onExit
          : cfg.onExit.filter((t) => confirmed.some((c) => c.process === t.process && c.mode === t.mode));
      activeWorkspaceId = null;
      if (args.park) park(active);
      const report: LeaveReport = {
        workspace: active.name,
        cleanup: onExit.length
          ? {
              phase: "leaving",
              workspace: active.name,
              results: onExit.map((t) => ({
                process: t.process,
                mode: t.mode,
                outcome: runningMock[t.process.toLowerCase()]
                  ? t.mode === "force"
                    ? "terminated"
                    : "closed"
                  : "not_running",
                message: runningMock[t.process.toLowerCase()]
                  ? t.mode === "force"
                    ? "force closed"
                    : "closed"
                  : "not running",
              })),
            }
          : null,
        savedVersion: null,
        saveNote: null,
        saveProblem: false,
        parked: !!args.park,
        commands: [],
      };
      return report;
    }
    case "get_workspace_commands":
      return find(args.workspace).id === SPIDER_ID ? commands : { onEnter: [], onLeave: [] };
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
      throw mockErr("not_found", `no environment variable named “${String(args.name ?? "")}”`);
    }
    case "set_workspace_env_var": {
      const w = find(args.workspace);
      const name = String(args.name ?? "").trim();
      const value = String(args.value ?? "");
      if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) {
        throw mockErr("conflict", `“${name}” is not a valid environment variable name`);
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
      return { capture: null, switcher: null, workspaces: [] } satisfies HotkeyStatusDto;
    case "record_hotkey":
      return null;
    case "update_workspace": {
      const w = find(args.workspace);
      const updated = {
        ...w,
        name: args.name as string,
        description: args.description as string | null,
        hotkey: args.hotkey === undefined ? w.hotkey : (args.hotkey as string) || null,
      };
      return { workspace: withMode(updated), iconError: null } satisfies WorkspaceUpdate;
    }
    case "get_browser_status":
      return browser;
    case "health_check":
      return [
        { name: "Database", status: "ok", message: "healthy, 26 snapshots" },
        { name: "Browser extension", status: "warn", message: "Edge: not connected" },
      ];
    case "list_parked":
      return parkedStack;
    case "search_workspaces":
      return [];
    case "list_timeline":
      return [
        { at: ago(3), kind: "switch", workspaceId: "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", workspace: "Spider", fromId: "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", from: "Uni", version: 3, note: null },
        { at: ago(60 * 25), kind: "leave", workspaceId: "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18", workspace: "Uni", fromId: null, from: null, version: 2, note: "Essay draft half done" },
      ];
    case "take_ui_action":
    case "answer_close_question":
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
    case "get_auto_backup_status":
      return { lastMade: ago(60 * 5), problem: null } satisfies AutoBackupStatus;
    case "restore_backup":
      return {
        workspaces: workspaces.length,
        previous: "C:\\Users\\me\\AppData\\Roaming\\ContextFlow\\data\\backups\\contextflow-before-restore.db",
        needsApproval: false,
      } satisfies RestoredBackup;
    case "preview_delete_old_snapshots": {
      const w = find(args.workspace);
      const plan: OldVersions = { delete: [], keep: [] };
      let byHand = false;
      versions(w.id).forEach((s, i) => {
        const because: KeptBecause | undefined =
          i === 0 ? "newest" : s.version === w.pinnedVersion ? "pinned" : s.auto ? "automatic" : byHand ? undefined : "savedByHand";
        byHand ||= !s.auto;
        if (because) plan.keep.push({ version: s.version, because });
        else plan.delete.push(s.version);
      });
      return plan;
    }
    case "delete_old_snapshots":
      return args.versions;
    case "put_windows_back": {
      const active = workspaces.find((w) => w.id === activeWorkspaceId);
      if (!active) throw mockErr("conflict", "There is no active workspace right now.");
      const report: LayoutRestoreReport = {
        workspace: active.name,
        version: history[active.id]?.[0]?.version ?? 1,
        movedWindows: 3,
        layoutNote: null,
        problems: [],
      };
      return report;
    }
    case "restore_workspace":
    case "switch_workspace": {
      const request = args.request as { workspace: string; dryRun?: boolean; park?: string };
      const w = find(request.workspace);
      const left = request.dryRun ? undefined : workspaces.find((x) => x.id === request.park);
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
      const report: RestoreReport = {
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
        switchedFrom: cmd === "switch_workspace" ? (workspaces.find((x) => x.id === activeWorkspaceId)?.name ?? null) : null,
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
        parked: left ? park(left) : null,
        commands: [],
      };
      return report;
    }
    case "cancel_restore":
    case "finish_restore":
      return false;
    case "outside_restore":
    case "refresh_tray_menu":
    case "delete_snapshot":
    case "plugin:window|set_theme":
      return null;
    default:
      console.warn(`[mock] no sample answer for "${cmd}"`, args);
      throw mockErr("internal", `"${cmd}" isn't available in the preview`);
  }
}

export function installMockBackend() {
  saveModes.clear();
  removed.clear();
  cleanupConfigs.clear();
  activeWorkspaceId = SPIDER_ID;
  parkedStack = [];
  mockCalls.length = 0;
  workspaceEnvs.clear();
  workspaceEnvs.set(SPIDER_ID, new Map([["RUST_LOG", "info"]]));
  mockWindows("main");
  mockIPC((cmd, payload) => answer(cmd, (payload ?? {}) as Record<string, unknown>), { shouldMockEvents: true });
  console.info("[mock] ContextFlow preview with sample data");
}
