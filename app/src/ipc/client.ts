// Typed wrappers around the Tauri commands in app/src-tauri/src/commands.rs.
// Payload types are generated from Rust (src/bindings, `npm run bindings`);
// only the command names and argument shapes are written by hand here.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { AppInfo } from "../bindings/AppInfo";
import type { CaptureReport } from "../bindings/CaptureReport";
import type { CaptureRequest } from "../bindings/CaptureRequest";
import type { AutoBackupStatus } from "../bindings/AutoBackupStatus";
import type { BrowserStatus } from "../bindings/BrowserStatus";
import type { CaptureDiscovery } from "../bindings/CaptureDiscovery";
import type { DiscoveredApp } from "../bindings/DiscoveredApp";
import type { CleanupConfig } from "../bindings/CleanupConfig";
import type { CleanupPhase } from "../bindings/CleanupPhase";
import type { CleanupPlan } from "../bindings/CleanupPlan";
import type { CleanupReport } from "../bindings/CleanupReport";
import type { CleanupTarget } from "../bindings/CleanupTarget";
import type { CloseMode } from "../bindings/CloseMode";
import type { CommandError } from "../bindings/CommandError";
import type { CompareResult } from "../bindings/CompareResult";
import type { DeskPictures } from "../bindings/DeskPictures";
import type { DeskPreview } from "../bindings/DeskPreview";
import type { DiffStatus } from "../bindings/DiffStatus";
import type { FileResult } from "../bindings/FileResult";
import type { ImportedWorkspace } from "../bindings/ImportedWorkspace";
import type { PlanItem } from "../bindings/PlanItem";
import type { PruneItem } from "../bindings/PruneItem";
import type { RetentionResult } from "../bindings/RetentionResult";
import type { RunningApp } from "../bindings/RunningApp";
import type { Settings } from "../bindings/Settings";
import type { VerifyResult } from "../bindings/VerifyResult";
import type { RemovalDto } from "../bindings/RemovalDto";
import type { RemovedOutcome } from "../bindings/RemovedOutcome";
import type { DeleteOutcome } from "../bindings/DeleteOutcome";
import type { LayoutRestoreReport } from "../bindings/LayoutRestoreReport";
import type { KeptBecause } from "../bindings/KeptBecause";
import type { OldVersions } from "../bindings/OldVersions";
import type { LeaveReport } from "../bindings/LeaveReport";
import type { SaveMode } from "../bindings/SaveMode";
import type { UiAction } from "../bindings/UiAction";
import type { HealthCheck } from "../bindings/HealthCheck";
import type { CleanupRuleEntry } from "../bindings/CleanupRuleEntry";
import type { CommandEntry } from "../bindings/CommandEntry";
import type { CommandSpecDto } from "../bindings/CommandSpecDto";
import type { EnvEntryDto } from "../bindings/EnvEntryDto";
import type { WorkspaceCommandsDto } from "../bindings/WorkspaceCommandsDto";
import type { TimelineEntry } from "../bindings/TimelineEntry";
import type { ParkedWorkspace } from "../bindings/ParkedWorkspace";
import type { CommandRun } from "../bindings/CommandRun";
import type { SearchHit } from "../bindings/SearchHit";
import type { ImportOutcome } from "../bindings/ImportOutcome";
import type { HotkeyStatusDto } from "../bindings/HotkeyStatusDto";
import type { RestoreRunEntry } from "../bindings/RestoreRunEntry";
import type { WorkspaceUpdate } from "../bindings/WorkspaceUpdate";
import type { IconUpdate } from "../bindings/IconUpdate";
import type { RestoreProgress } from "../bindings/RestoreProgress";
import type { OutsideRestore } from "../bindings/OutsideRestore";
import type { RestoreWaiting } from "../bindings/RestoreWaiting";
import type { RestoredBackup } from "../bindings/RestoredBackup";
import type { RestoreReport } from "../bindings/RestoreReport";
import type { RestoreRequest } from "../bindings/RestoreRequest";
import type { ShortcutCreated } from "../bindings/ShortcutCreated";
import type { OpenedEntry } from "../bindings/OpenedEntry";
import type { TrustReview } from "../bindings/TrustReview";
import type { SnapshotDetail } from "../bindings/SnapshotDetail";
import type { SnapshotEntry } from "../bindings/SnapshotEntry";
import type { WorkspaceIcon } from "../bindings/WorkspaceIcon";
import type { WorkspaceSummary } from "../bindings/WorkspaceSummary";

export const RESTORE_PROGRESS_EVENT = "restore://progress";
export const RESTORE_WAITING_EVENT = "restore://waiting";
export const RESTORE_OUTSIDE_EVENT = "restore://outside";
export const UI_PENDING_EVENT = "ui://pending";
export const CLOSE_ASKED_EVENT = "ui://close-asked";
export const CAPTURE_SAVED_EVENT = "capture://saved";

/** Every rejected command is normalised to a `CommandError`. */
export function toCommandError(e: unknown): CommandError {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as CommandError;
  }
  return { code: "internal", message: e instanceof Error ? e.message : String(e) };
}

async function call<T>(
  cmd: string,
  args?: Record<string, unknown> | Uint8Array,
  options?: { headers: Record<string, string> },
): Promise<T> {
  try {
    return await invoke<T>(cmd, args, options);
  } catch (e) {
    throw toCommandError(e);
  }
}

export const api = {
  appInfo: () => call<AppInfo>("app_info"),

  listWorkspaces: (includeArchived = false) =>
    call<WorkspaceSummary[]>("list_workspaces", { includeArchived }),

  createWorkspace: (name: string, description?: string) =>
    call<WorkspaceSummary>("create_workspace", { name, description: description ?? null }),

  listSnapshots: (workspace: string) =>
    call<SnapshotEntry[]>("list_snapshots", { workspace }),

  getSnapshot: (workspace: string, version?: number) =>
    call<SnapshotDetail>("get_snapshot", { workspace, version: version ?? null }),

  /** Where the windows were in the version a restore would use (`version` only when one is picked). */
  getDeskPreview: (workspace: string, version?: number) =>
    call<DeskPreview>("get_desk_preview", { workspace, version: version ?? null }),

  /** The pictures of a version's windows, if they are turned on. */
  getDeskPictures: (workspace: string, version: number) =>
    call<DeskPictures>("get_desk_pictures", { workspace, version }),

  /** Keep a small picture of each saved window from now on, or stop and delete them all. */
  setWindowPictures: (on: boolean) => call<void>("set_window_pictures", { on }),

  capture: (request: CaptureRequest) =>
    call<CaptureReport>("capture_workspace", { request }),

  restore: (request: RestoreRequest) =>
    call<RestoreReport>("restore_workspace", { request }),

  /** Put open windows of the active workspace back to their saved layout without launching or closing anything. */
  putWindowsBack: () => call<LayoutRestoreReport>("put_windows_back"),

  /** Save the workspace you're in, leave it, then restore this one. */
  switchWorkspace: (request: RestoreRequest) =>
    call<RestoreReport>("switch_workspace", { request }),

  cancelRestore: () => call<boolean>("cancel_restore"),
  /** Keep what is in place and stop waiting for the windows that haven't appeared. */
  finishRestore: () => call<boolean>("finish_restore"),
  /** The running restore that this window didn't start (the switcher, a desktop icon or the command line did). */
  outsideRestore: () => call<OutsideRestore | null>("outside_restore"),

  /** Desktop icon that restores the workspace; rejects with `already_exists` unless `overwrite`. */
  createShortcut: (workspace: string, overwrite = false) =>
    call<ShortcutCreated>("create_shortcut", { workspace, overwrite }),

  getWorkspaceIcon: (workspace: string) => call<WorkspaceIcon>("get_workspace_icon", { workspace }),

  /** Sent as raw bytes; Rust converts it to a multi-size .ico and updates the desktop icon. */
  setWorkspaceIcon: (workspace: string, picture: Uint8Array) =>
    call<IconUpdate>("set_workspace_icon", picture, {
      headers: { "x-workspace": encodeURIComponent(workspace) },
    }),

  resetWorkspaceIcon: (workspace: string) => call<IconUpdate>("reset_workspace_icon", { workspace }),

  /** Change name and description together; desktop icons follow a rename. */
  updateWorkspace: (
    workspace: string,
    name: string,
    description: string | null,
    /** The shortcut that opens it from anywhere; "" for none. Left out: kept as it is. */
    hotkey?: string,
  ) => call<WorkspaceUpdate>("update_workspace", { workspace, name, description, hotkey }),

  /** What happens to the workspace when you switch away: save, save and tell me, or keep as captured. */
  setSaveMode: (workspace: string, mode: SaveMode) => call<WorkspaceSummary>("set_save_mode", { workspace, mode }),

  /** Something the tray or switcher asked the window to do, if it is waiting. */
  takeUiAction: () => call<UiAction | null>("take_ui_action"),
  /** An action is waiting (the window was already open). */
  /** The window was closed for the first time: ask what closing should do. */
  onCloseAsked: (handler: () => void): Promise<UnlistenFn> => listen(CLOSE_ASKED_EVENT, () => handler()),

  /** Keep running in the tray, quit, or `null` to leave the window open. */
  answerCloseQuestion: (keepRunning: boolean | null) => call<void>("answer_close_question", { keepRunning }),

  onUiPending: (handler: () => void): Promise<UnlistenFn> => listen(UI_PENDING_EVENT, () => handler()),

  getWorkspaceCommands: (workspace: string) => call<WorkspaceCommandsDto>("get_workspace_commands", { workspace }),
  setWorkspaceCommands: (workspace: string, commands: WorkspaceCommandsDto) =>
    call<WorkspaceCommandsDto>("set_workspace_commands", { workspace, commands }),
  /** List a workspace's environment variable names (values stay on disk until revealed). */
  getWorkspaceEnv: (workspace: string) => call<EnvEntryDto[]>("get_workspace_env", { workspace }),
  revealWorkspaceEnvValue: (workspace: string, name: string) =>
    call<string>("reveal_workspace_env_value", { workspace, name }),
  setWorkspaceEnvVar: (workspace: string, name: string, value: string) =>
    call<EnvEntryDto[]>("set_workspace_env_var", { workspace, name, value }),
  removeWorkspaceEnvVar: (workspace: string, name: string) =>
    call<EnvEntryDto[]>("remove_workspace_env_var", { workspace, name }),
  /** The workspace to come back to (taken off the stack); `null` when nothing is parked. */
  takeResume: () => call<ParkedWorkspace | null>("take_resume"),
  listParked: () => call<ParkedWorkspace[]>("list_parked"),
  /** Search what every workspace saved (tabs, folders, notes...). */
  searchWorkspaces: (query: string) => call<SearchHit[]>("search_workspaces", { query }),
  listTimeline: (limit?: number) => call<TimelineEntry[]>("list_timeline", { limit: limit ?? null }),

  /** The workspace's recent restores, newest first. */
  listRestoreRuns: (workspace: string) => call<RestoreRunEntry[]>("list_restore_runs", { workspace }),

  setWorkspaceArchived: (workspace: string, archived: boolean) =>
    call<WorkspaceSummary>("set_workspace_archived", { workspace, archived }),

  /** Desktop icons (full paths) that restore this workspace. */
  getWorkspaceShortcuts: (workspace: string) =>
    call<string[]>("get_workspace_shortcuts", { workspace }),

  /** Permanently deletes the workspace and all its snapshots; icons go to the Recycle Bin if asked. */
  deleteWorkspace: (workspace: string, deleteShortcuts: boolean) =>
    call<DeleteOutcome>("delete_workspace", { workspace, deleteShortcuts }),

  /** `null` = restore the latest snapshot again. */
  setPinnedVersion: (workspace: string, version: number | null) =>
    call<WorkspaceSummary>("set_pinned_version", { workspace, version }),

  deleteSnapshot: (workspace: string, version: number) =>
    call<void>("delete_snapshot", { workspace, version }),

  /** Previews which versions would be deleted and why each remaining version stays. */
  previewDeleteOldSnapshots: (workspace: string) =>
    call<OldVersions>("preview_delete_old_snapshots", { workspace }),
  /** Deletes only `versions`, the ones shown; returns those that were deleted. */
  deleteOldSnapshots: (workspace: string, versions: number[]) =>
    call<number[]>("delete_old_snapshots", { workspace, versions }),

  /**
   * Saves a new version without the given apps, tabs, folders or repositories;
   * the version it starts from (default: newest) is kept.
   */
  removeFromWorkspace: (workspace: string, version: number | null, removals: RemovalDto[]) =>
    call<RemovedOutcome>("remove_from_workspace", { workspace, version, removals }),

  getTrustReview: (workspace: string) => call<TrustReview>("get_trust_review", { workspace }),

  approveWorkspace: (workspace: string, allowNetwork = false) =>
    call<WorkspaceSummary>("approve_workspace", { workspace, allowNetwork }),

  /** Programs running now with memory and CPU (takes about a second). */
  listRunningApps: () => call<RunningApp[]>("list_running_apps"),

  getCleanupConfig: (workspace: string) => call<CleanupConfig>("get_cleanup_config", { workspace }),

  setCleanupConfig: (workspace: string, config: CleanupConfig) =>
    call<CleanupConfig>("set_cleanup_config", { workspace, config }),

  /** What one side of the cleanup would close right now, and what that frees. */
  previewCleanup: (workspace: string, phase: CleanupPhase, fresh = false) =>
    call<CleanupPlan>("preview_cleanup", { workspace, phase, fresh }),
  /** What restoring `version` would close, both the workspace left and this one: what the restore itself runs. */
  previewSwitchCleanup: (workspace: string, version: number) =>
    call<CleanupPlan>("preview_cleanup", { workspace, phase: "entering", switching: true, version }),

  /** Closes the programs now (the UI confirms first). */
  /** With `expected` (the rules shown), refuses if the saved rules differ; with
   * `only` (the programs the confirmation listed), closes no others. */
  runCleanupNow: (workspace: string, phase: CleanupPhase, expected?: CleanupTarget[], only?: string[]) =>
    call<CleanupReport>("run_cleanup_now", {
      workspace,
      phase,
      expected: expected ?? null,
      only: only ?? null,
    }),

  /** Leave the active workspace, running its "when leaving" cleanup. With
   * `expected`, refuses if the active workspace is no longer that one; with
   * `confirmed` (what the dialog listed), closes only those programs, that way;
   * with `park`, puts it aside for Resume once it has been left. */
  leaveWorkspace: (note?: string, expected?: string, confirmed?: CleanupTarget[], park = false) =>
    call<LeaveReport>("leave_workspace", {
      note: note?.trim() || null,
      expected: expected ?? null,
      confirmed: confirmed ?? null,
      park,
    }),

  // --- capture review and compare
  discoverCapture: (workspace: string) => call<CaptureDiscovery>("discover_capture", { workspace }),

  /** `to` omitted = compare with the screen right now. */
  compareSnapshots: (workspace: string, from: number, to?: number) =>
    call<CompareResult>("compare_snapshots", { workspace, from, to: to ?? null }),

  // --- settings and data
  getSettings: () => call<Settings>("get_settings"),
  /** Which global shortcuts work; a message for each one that is taken. */
  getHotkeyStatus: () => call<HotkeyStatusDto>("get_hotkey_status"),
  /** While on, a ContextFlow shortcut pressed in this window goes to `onHotkeyRecorded` instead of acting. */
  recordHotkey: (on: boolean) => call<void>("record_hotkey", { on }),
  onHotkeyRecorded: (handler: (keys: string) => void): Promise<UnlistenFn> =>
    listen<string>("hotkey://recorded", (e) => handler(e.payload)),
  saveSettings: (settings: Settings) => call<Settings>("save_settings", { settings }),
  getBrowserStatus: () => call<BrowserStatus>("get_browser_status"),
  installBrowserIntegration: () => call<BrowserStatus>("install_browser_integration"),
  removeBrowserIntegration: () => call<BrowserStatus>("remove_browser_integration"),
  openFolder: (which: "extension" | "data" | "logs" | "backups") => call<void>("open_folder", { which }),
  /** Each of these opens a Windows file dialog; `null` = the user cancelled it. */
  backupNow: () => call<FileResult | null>("backup_now"),
  /** Replaces all data with the backup chosen; the data from before is kept. */
  restoreBackup: (automatic = false) => call<RestoredBackup | null>("restore_backup", { automatic }),
  getAutoBackupStatus: () => call<AutoBackupStatus>("get_auto_backup_status"),
  /** An automatic backup was made or failed. */
  onAutoBackup: (handler: () => void): Promise<UnlistenFn> => listen("backup://automatic", () => handler()),
  /** Optionally protected with a passphrase; `null` = cancelled. */
  exportWorkspaces: (workspaces?: string[], passphrase?: string) =>
    call<FileResult | null>("export_workspaces", { workspaces: workspaces ?? null, passphrase: passphrase ?? null }),
  /** Pick a file (or retry `token` with its passphrase); `null` = cancelled. */
  importWorkspaces: (token?: string, passphrase?: string) =>
    call<ImportOutcome | null>("import_workspaces", { token: token ?? null, passphrase: passphrase ?? null }),
  verifyData: () => call<VerifyResult>("verify_data"),
  /** What commonly stops ContextFlow from working, and how to fix it. */
  healthCheck: () => call<HealthCheck[]>("health_check"),
  /** Write a plain-text report for a bug report; `null` = cancelled. */
  saveDiagnostics: () => call<FileResult | null>("save_diagnostics"),
  previewRetention: () => call<RetentionResult>("preview_retention"),
  /** Deletes only the snapshots in `reviewed` (the preview shown) that the rules still select. */
  applyRetention: (reviewed: PruneItem[]) => call<RetentionResult>("apply_retention", { reviewed }),
  refreshTrayMenu: () => call<void>("refresh_tray_menu"),

  /** A quick capture (the shortcut, or the tray's Capture now) saved a snapshot of this workspace. */
  onCaptureSaved: (handler: (workspace: string) => void): Promise<UnlistenFn> =>
    listen<string>(CAPTURE_SAVED_EVENT, (e) => handler(e.payload)),



  onRestoreProgress: (handler: (p: RestoreProgress) => void): Promise<UnlistenFn> =>
    listen<RestoreProgress>(RESTORE_PROGRESS_EVENT, (e) => handler(e.payload)),

  onRestoreWaiting: (handler: (w: RestoreWaiting) => void): Promise<UnlistenFn> =>
    listen<RestoreWaiting>(RESTORE_WAITING_EVENT, (e) => handler(e.payload)),

  /** Each change to it; `null` once it has ended. */
  onOutsideRestore: (handler: (r: OutsideRestore | null) => void): Promise<UnlistenFn> =>
    listen<OutsideRestore | null>(RESTORE_OUTSIDE_EVENT, (e) => handler(e.payload)),
};

export type {
  AutoBackupStatus,
  RemovedOutcome,
  CommandRun,
  CommandSpecDto,
  EnvEntryDto,
  ParkedWorkspace,
  TimelineEntry,
  WorkspaceCommandsDto,
  LayoutRestoreReport,
  KeptBecause,
  LeaveReport,
  OldVersions,
  SaveMode,
  UiAction,
  RestoreRunEntry,
  WorkspaceUpdate,
  BrowserStatus,
  CaptureDiscovery,
  DiscoveredApp,
  DeskPictures,
  DeskPreview,
  DiffStatus,
  FileResult,
  ImportedWorkspace,
  RetentionResult,
  Settings,
  VerifyResult,
  AppInfo,
  CaptureReport,
  CleanupConfig,
  CleanupPhase,
  CleanupPlan,
  CleanupReport,
  CleanupRuleEntry,
  CleanupTarget,
  CloseMode,
  CommandEntry,
  CommandError,
  CompareResult,
  PlanItem,
  RunningApp,
  DeleteOutcome,
  IconUpdate,
  WorkspaceIcon,
  RestoreProgress,
  OutsideRestore,
  RestoreWaiting,
  RestoreReport,
  OpenedEntry,
  TrustReview,
  SnapshotDetail,
  SnapshotEntry,
  WorkspaceSummary,
};
