//! Workspaces, snapshots, capture, restore, icons and approval.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::CleanupReport;
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// RFC 3339.
    pub updated_at: String,
    pub is_archived: bool,
    /// Imported workspaces must be approved (CLI: `workspace trust`) before restore.
    pub is_trusted: bool,
    pub pinned_version: Option<u32>,
    pub latest: Option<SnapshotEntry>,
    /// The workspace last restored: the one you are "in".
    pub is_active: bool,
    /// What happens to it when you switch away from it or leave it.
    pub save_mode: SaveMode,
    /// The key combination that opens it from anywhere; `null` when it has none.
    pub hotkey: Option<String>,
}

/// What happens to a workspace when you switch away from it or leave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum SaveMode {
    /// Save its changes.
    Auto,
    /// Save its changes and show a notification.
    Notify,
    /// Never save automatically ("one and done"): it always restores as captured.
    Fixed,
}

impl From<cf_storage::SaveMode> for SaveMode {
    fn from(m: cf_storage::SaveMode) -> Self {
        match m {
            cf_storage::SaveMode::Auto => Self::Auto,
            cf_storage::SaveMode::Notify => Self::Notify,
            cf_storage::SaveMode::Fixed => Self::Fixed,
        }
    }
}

impl From<SaveMode> for cf_storage::SaveMode {
    fn from(m: SaveMode) -> Self {
        match m {
            SaveMode::Auto => Self::Auto,
            SaveMode::Notify => Self::Notify,
            SaveMode::Fixed => Self::Fixed,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct SnapshotEntry {
    /// Saved automatically when switching away or leaving.
    #[serde(default)]
    pub auto: bool,
    /// Kept in the history only: a restore uses the version before it.
    #[serde(default)]
    pub set_aside: bool,
    pub version: u32,
    /// RFC 3339.
    pub created_at: String,
    /// First 12 hex digits of the snapshot hash.
    pub short_hash: String,
    pub capture_status: CaptureStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum CaptureStatus {
    Complete,
    Partial,
    Failed,
}

impl From<cf_core::CaptureStatus> for CaptureStatus {
    fn from(s: cf_core::CaptureStatus) -> Self {
        match s {
            cf_core::CaptureStatus::Complete => Self::Complete,
            cf_core::CaptureStatus::Partial => Self::Partial,
            cf_core::CaptureStatus::Failed => Self::Failed,
        }
    }
}

/// What "Delete older versions" would do to each version, newest first.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct OldVersions {
    pub delete: Vec<u32>,
    pub keep: Vec<KeptVersion>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct KeptVersion {
    pub version: u32,
    pub because: KeptBecause,
}

/// Why a version stays. The first reason that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum KeptBecause {
    Newest,
    Pinned,
    /// One of the newest automatic saves.
    Automatic,
    /// The newest one not saved automatically.
    SavedByHand,
    /// The newest one for another set of screens.
    Screens,
}

impl From<cf_storage::KeptBecause> for KeptBecause {
    fn from(k: cf_storage::KeptBecause) -> Self {
        match k {
            cf_storage::KeptBecause::Newest => Self::Newest,
            cf_storage::KeptBecause::Pinned => Self::Pinned,
            cf_storage::KeptBecause::RecentAutoSave => Self::Automatic,
            cf_storage::KeptBecause::Rules => Self::SavedByHand,
            cf_storage::KeptBecause::DisplaySetup => Self::Screens,
        }
    }
}

impl From<Vec<(cf_core::SnapshotSummary, Option<cf_storage::KeptBecause>)>> for OldVersions {
    fn from(all: Vec<(cf_core::SnapshotSummary, Option<cf_storage::KeptBecause>)>) -> Self {
        let (mut delete, mut keep) = (Vec::new(), Vec::new());
        for (s, kept) in all {
            match kept {
                Some(k) => keep.push(KeptVersion {
                    version: s.version,
                    because: k.into(),
                }),
                None => delete.push(s.version),
            }
        }
        Self { delete, keep }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct SnapshotDetail {
    #[serde(flatten)]
    #[ts(flatten)]
    pub entry: SnapshotEntry,
    pub notes: Vec<String>,
    /// The last note the user wrote, without the "Removed …" lines that taking
    /// things out adds to `notes`.
    pub own_note: Option<String>,
    pub applications: Vec<ApplicationEntry>,
    pub monitor_count: u32,
    pub repositories: Vec<RepositoryEntry>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ApplicationEntry {
    pub application_id: String,
    pub window_count: u32,
    /// Browser tabs saved (Chrome/Edge with the extension), else 0.
    pub tab_count: u32,
    /// VS Code folders saved, else 0.
    pub folder_count: u32,
    /// Each saved browser tab, with the position needed to remove it.
    pub tabs: Vec<TabEntry>,
    /// Each window's saved folder, with the position needed to remove it.
    pub folders: Vec<FolderEntry>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct TabEntry {
    pub window: u32,
    pub tab: u32,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct FolderEntry {
    pub window: u32,
    /// What it is called where there is room for one line; never empty.
    pub name: String,
    pub path: Option<String>,
    /// The folders of its further tabs (a terminal's). They go with it.
    pub more: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RepositoryEntry {
    pub path: String,
    pub branch: Option<String>,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
}

impl From<&cf_core::GitState> for RepositoryEntry {
    fn from(g: &cf_core::GitState) -> Self {
        Self {
            path: g.repository_path.clone(),
            branch: g.branch.clone(),
            staged: g.staged,
            modified: g.modified,
            untracked: g.untracked,
        }
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CaptureRequest {
    pub workspace: String,
    #[ts(optional)]
    pub note: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub unminimize: Option<bool>,
    /// Save only these programs (from the capture review). Default: all.
    #[serde(default)]
    #[ts(optional)]
    pub only: Option<Vec<String>>,
    /// Git repositories to record (full paths). Default: those of the last snapshot.
    #[serde(default)]
    #[ts(optional)]
    pub repos: Option<Vec<String>>,
    /// Windows of other workspaces to save too (`OtherWindow.key`). Default: none.
    #[serde(default)]
    #[ts(optional)]
    pub include_windows: Option<Vec<String>>,
    /// Windows unticked one by one (`DiscoveredWindow.key`). Default: none.
    #[serde(default)]
    #[ts(optional)]
    pub without_windows: Option<Vec<String>>,
}

/// One thing to take out of a workspace's contents.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum RemovalDto {
    /// An app and all its windows.
    #[serde(rename_all = "camelCase")]
    App { application_id: String },
    /// One browser tab (positions counted from 0).
    #[serde(rename_all = "camelCase")]
    Tab {
        application_id: String,
        window: u32,
        tab: u32,
    },
    /// The folder of one editor, Explorer or terminal window.
    #[serde(rename_all = "camelCase")]
    Folder { application_id: String, window: u32 },
    /// A tracked Git repository.
    Repo { path: String },
}

impl From<RemovalDto> for cf_app::edit::Removal {
    fn from(r: RemovalDto) -> Self {
        use cf_app::edit::Removal;
        match r {
            RemovalDto::App { application_id } => Removal::App(application_id),
            RemovalDto::Tab {
                application_id,
                window,
                tab,
            } => Removal::Tab {
                app: application_id,
                window: window as usize,
                tab: tab as usize,
            },
            RemovalDto::Folder {
                application_id,
                window,
            } => Removal::Folder {
                app: application_id,
                window: window as usize,
            },
            RemovalDto::Repo { path } => Removal::Repo(path),
        }
    }
}

/// The version saved by taking something out of a workspace.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RemovedOutcome {
    pub version: u32,
    pub from_version: u32,
    /// What was removed, in words ("Removed chess").
    pub note: String,
    /// The pinned version, if there is one; the new version is not it.
    pub pinned: Option<u32>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CaptureReport {
    pub snapshot: SnapshotDetail,
    /// The new snapshot hashes the same as the previous one.
    pub identical_to_previous: bool,
    pub warnings: Vec<String>,
    pub excluded_windows: u32,
    pub minimized_windows: u32,
    /// Windows not saved because they belong to another workspace.
    pub left_out_windows: u32,
    /// Set when this save put you in the workspace: says so, and what the
    /// workspace you were in keeps.
    pub entered: Option<String>,
    /// Restore still uses this version, not the new one.
    pub pinned_version: Option<u32>,
    pub auto_pruned: Vec<u32>,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreRequest {
    pub workspace: String,
    /// Default: the pinned version, else the latest.
    #[ts(optional)]
    pub version: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub dry_run: Option<bool>,
    /// Restore only these programs (retry what failed). Cleanup is skipped.
    #[serde(default)]
    #[ts(optional)]
    pub only: Option<Vec<String>>,
    /// A note for the workspace being left, saved with it.
    #[serde(default)]
    #[ts(optional)]
    pub leave_note: Option<String>,
    /// Park and switch: the workspace to put aside for Resume. It must still be
    /// active when the switch starts, otherwise nothing happens.
    #[serde(default)]
    #[ts(optional)]
    pub park: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum RestoreStatus {
    Success,
    PartialSuccess,
    Failed,
    Skipped,
    RequiresUserIntervention,
}

impl From<cf_core::RestoreStatus> for RestoreStatus {
    fn from(s: cf_core::RestoreStatus) -> Self {
        use cf_core::RestoreStatus as S;
        match s {
            S::Success => Self::Success,
            S::PartialSuccess => Self::PartialSuccess,
            S::Failed => Self::Failed,
            S::Skipped => Self::Skipped,
            S::RequiresUserIntervention => Self::RequiresUserIntervention,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreStep {
    pub application_id: String,
    pub status: RestoreStatus,
    pub code: Option<String>,
    pub message: String,
    #[ts(type = "number")]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreReport {
    pub workspace: String,
    pub workspace_id: String,
    pub version: u32,
    pub dry_run: bool,
    pub cancelled: bool,
    /// The snapshot's last progress note, shown as the "resume card".
    pub note: Option<String>,
    pub overall: RestoreStatus,
    pub steps: Vec<RestoreStep>,
    /// Programs closed before the restore (leaving the old workspace, entering this one).
    pub cleanups: Vec<CleanupReport>,
    /// Seconds-level measure of "keystroke to ready", in ms: the whole
    /// operation, less any time spent only waiting for the cleanup after the
    /// windows were in place.
    #[ts(type = "number")]
    pub duration_ms: u64,
    /// When the restored snapshot was saved (RFC 3339), for "where you left off".
    pub saved_at: String,
    /// Git state saved in the restored snapshot.
    pub repositories: Vec<RepositoryEntry>,
    /// Set by a switch: the workspace that was left.
    pub switched_from: Option<String>,
    /// Set by a switch: the version number saved for the workspace that was left.
    pub auto_saved_version: Option<u32>,
    /// Why the workspace that was left was not saved, when it wasn't.
    pub auto_save_note: Option<String>,
    /// The workspace that was left should have been saved and wasn't (the save
    /// failed). Every other reason for not saving is expected and isn't shown.
    pub auto_save_problem: bool,
    /// Set when the layout saved for the current screens was used instead of the newest.
    pub layout_note: Option<String>,
    /// The workspace that was put aside for Resume, when that was asked for.
    pub parked: Option<String>,
    /// Start and stop commands that ran.
    pub commands: Vec<CommandRun>,
}

/// Result of a layout-only "Put windows back" run for the active workspace.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct LayoutRestoreReport {
    pub workspace: String,
    pub version: u32,
    pub moved_windows: u32,
    pub layout_note: Option<String>,
    pub problems: Vec<String>,
}

impl RestoreReport {
    /// How many things need the user's attention: programs that didn't come
    /// back, programs the cleanup couldn't close, commands that failed, and a
    /// failed save of the workspace that was left. The card says "ready" only
    /// when this is zero.
    pub fn needs_attention(&self) -> usize {
        let (failed, other) = self.who_needs_you();
        failed.len() + other.len()
    }

    /// The same things by name, short enough for the on-screen card.
    pub fn what_needs_you_briefly(&self) -> Option<String> {
        let (failed, other) = self.who_needs_you();
        let other: Vec<&str> = other.iter().map(String::as_str).collect();
        cf_app::service::needs_you_briefly(&failed, &other)
    }

    /// The programs that didn't come back, and everything else that needs the
    /// user, named as `cf_app::service::summarize` names them.
    fn who_needs_you(&self) -> (Vec<&str>, Vec<String>) {
        let steps = |failed: bool| {
            (self.steps.iter())
                .filter(|s| !matches!(s.status, RestoreStatus::Success | RestoreStatus::Skipped))
                .filter(move |s| matches!(s.status, RestoreStatus::Failed) == failed)
                .map(|s| s.application_id.as_str())
        };
        let mut other: Vec<String> = steps(false).map(str::to_owned).collect();
        other.extend(
            (self.cleanups.iter())
                .flat_map(|c| &c.results)
                .filter(|r| {
                    matches!(
                        r.outcome,
                        super::CleanupOutcome::StillRunning | super::CleanupOutcome::Failed
                    )
                })
                .map(|r| format!("{} (cleanup)", r.process)),
        );
        if self.auto_save_problem {
            let from = self.switched_from.as_deref();
            other.push(format!("{} (save)", from.unwrap_or("previous workspace")));
        }
        other.extend(
            (self.commands.iter())
                .filter(|c| !c.ok)
                .map(|c| c.command.clone()),
        );
        (steps(true).collect(), other)
    }
}

/// Whether a workspace command ran when entering (`start`) or leaving (`stop`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum CommandPhase {
    Start,
    Stop,
}

/// One start or stop command that ran.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CommandRun {
    pub phase: CommandPhase,
    pub workspace: String,
    pub command: String,
    pub ok: bool,
    pub message: String,
}

impl From<cf_app::commands::CommandResult> for CommandRun {
    fn from(r: cf_app::commands::CommandResult) -> Self {
        let phase = match r.phase {
            "stop" => CommandPhase::Stop,
            _ => CommandPhase::Start,
        };
        Self {
            phase,
            workspace: r.workspace,
            command: r.command,
            ok: r.ok,
            message: r.message,
        }
    }
}

/// A workspace's start and stop commands, as the UI edits them.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CommandSpecDto {
    pub program: String,
    pub args: Vec<String>,
    pub folder: Option<String>,
    pub wait: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WorkspaceCommandsDto {
    pub on_enter: Vec<CommandSpecDto>,
    pub on_leave: Vec<CommandSpecDto>,
}

impl From<cf_core::WorkspaceCommands> for WorkspaceCommandsDto {
    fn from(c: cf_core::WorkspaceCommands) -> Self {
        let map = |v: Vec<cf_core::CommandSpec>| {
            v.into_iter()
                .map(|s| CommandSpecDto {
                    program: s.program,
                    args: s.args,
                    folder: s.folder,
                    wait: s.wait,
                })
                .collect()
        };
        Self {
            on_enter: map(c.on_enter),
            on_leave: map(c.on_leave),
        }
    }
}

impl From<WorkspaceCommandsDto> for cf_core::WorkspaceCommands {
    fn from(c: WorkspaceCommandsDto) -> Self {
        let map = |v: Vec<CommandSpecDto>| {
            v.into_iter()
                .map(|s| cf_core::CommandSpec {
                    program: s.program,
                    args: s.args,
                    folder: s.folder,
                    wait: s.wait,
                })
                .collect()
        };
        Self {
            on_enter: map(c.on_enter),
            on_leave: map(c.on_leave),
        }
    }
}

/// What kind of event happened in the workspace timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum TimelineKind {
    Switch,
    Restore,
    Leave,
    Park,
    Resume,
}

impl From<cf_storage::EventKind> for TimelineKind {
    fn from(k: cf_storage::EventKind) -> Self {
        match k {
            cf_storage::EventKind::Switch => Self::Switch,
            cf_storage::EventKind::Restore => Self::Restore,
            cf_storage::EventKind::Leave => Self::Leave,
            cf_storage::EventKind::Park => Self::Park,
            cf_storage::EventKind::Resume => Self::Resume,
        }
    }
}

/// One timeline entry.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct TimelineEntry {
    /// RFC 3339.
    pub at: String,
    pub kind: TimelineKind,
    pub workspace_id: Option<String>,
    pub workspace: Option<String>,
    pub from_id: Option<String>,
    pub from: Option<String>,
    pub version: Option<u32>,
    pub note: Option<String>,
}

/// A workspace you parked and can come back to.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ParkedWorkspace {
    pub id: String,
    pub name: String,
}

/// Payload of the `restore://progress` event.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreProgress {
    pub workspace: String,
    pub message: String,
}

/// Payload of the `restore://waiting` event: the windows a restore is waiting
/// for once nothing else is left. Empty when there are none any more.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreWaiting {
    pub workspace: String,
    pub windows: Vec<WaitingWindow>,
}

/// Payload of the `restore://outside` event: a running restore that the main
/// window didn't start (the switcher, a desktop icon or the command line did).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct OutsideRestore {
    /// The workspace's id.
    pub workspace: String,
    /// The workspace's name.
    pub label: String,
    /// Its progress lines so far.
    pub lines: Vec<String>,
    /// The windows it is waiting for, once nothing else is left.
    pub waiting: Vec<WaitingWindow>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WaitingWindow {
    pub application_id: String,
    /// The window titles, ready to show.
    pub windows: String,
}

impl From<&cf_engine::WaitingFor> for WaitingWindow {
    fn from(w: &cf_engine::WaitingFor) -> Self {
        Self {
            application_id: w.application_id.clone(),
            windows: w.windows.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct AppInfo {
    pub version: String,
    pub database_path: String,
    pub config_path: String,
    pub logs_path: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ShortcutCreated {
    /// Full path of the `.lnk` file.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WorkspaceIcon {
    /// `false` = the standard ContextFlow icon.
    pub custom: bool,
    /// `data:image/x-icon;base64,...` of the custom icon, for previews.
    pub data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct IconUpdate {
    pub icon: WorkspaceIcon,
    /// The desktop shortcut whose icon was changed too, if there is one.
    pub shortcut_path: Option<String>,
}

/// One program a workspace could start, across all of its snapshots.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ProgramEntry {
    pub application_id: String,
    pub executable_path: String,
    pub starts_instead: Option<String>,
    pub arguments: String,
    pub working_directory: Option<String>,
    /// The Store package id, when the program is a Store app.
    pub aumid: Option<String>,
    /// Snapshot versions that contain it.
    pub versions: Vec<u32>,
}

/// A start or stop command a workspace would run.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CommandEntry {
    /// Runs on leaving the workspace, not on entering it.
    pub on_leave: bool,
    pub program: String,
    pub arguments: String,
    pub folder: Option<String>,
}

/// A Focus rule (program closed on entering or leaving) a workspace would run.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CleanupRuleEntry {
    /// Runs on leaving the workspace, not on entering it.
    pub on_leave: bool,
    pub process: String,
    /// Ask first, then end the process if it stays open (unsaved work can be lost).
    pub force: bool,
}

/// A folder, project, file or web address a program would open.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct OpenedEntry {
    pub application_id: String,
    pub target: String,
    /// On a network share (`\server\share`).
    pub network: bool,
    pub versions: Vec<u32>,
}

/// What approving an imported workspace would allow. Approval covers every
/// version (`restore` can pick any), so all of them are listed.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct TrustReview {
    pub workspace: String,
    pub programs: Vec<ProgramEntry>,
    /// Start commands, then stop commands, in the order they run.
    pub commands: Vec<CommandEntry>,
    /// Focus rules: programs closed on entering, then on leaving, in order.
    pub cleanup: Vec<CleanupRuleEntry>,
    /// Folders, projects and files editors, terminals and Explorer would open.
    pub opened: Vec<OpenedEntry>,
    /// Web addresses browsers would open.
    pub addresses: Vec<OpenedEntry>,
    /// Git repositories that would be inspected.
    pub repos: Vec<OpenedEntry>,
    /// Every network path involved, described. Empty when all stays local.
    pub network_paths: Vec<String>,
}

/// Only for showing: all of it came from a file, so anything in it that could
/// disguise a line is spelled out (see `cf_app::trust::shown`).
impl From<cf_app::trust::TrustReview> for TrustReview {
    fn from(r: cf_app::trust::TrustReview) -> Self {
        use cf_app::trust::shown;
        let shown_opt = |v: Option<String>| v.map(|s| shown(&s));
        TrustReview {
            workspace: shown(&r.workspace),
            programs: r
                .programs
                .into_iter()
                .map(|p| ProgramEntry {
                    application_id: shown(&p.application_id),
                    executable_path: shown(&p.executable_path),
                    starts_instead: shown_opt(p.starts_instead),
                    arguments: shown(&p.arguments),
                    working_directory: shown_opt(p.working_directory),
                    aumid: shown_opt(p.aumid),
                    versions: p.versions,
                })
                .collect(),
            commands: r
                .commands
                .into_iter()
                .map(|c| CommandEntry {
                    on_leave: c.on_leave,
                    program: shown(&c.program),
                    arguments: shown(&c.arguments),
                    folder: shown_opt(c.folder),
                })
                .collect(),
            cleanup: r
                .cleanup
                .into_iter()
                .map(|rule| CleanupRuleEntry {
                    on_leave: rule.on_leave,
                    process: shown(&rule.process),
                    force: rule.force,
                })
                .collect(),
            opened: r
                .opened
                .into_iter()
                .map(|o| OpenedEntry {
                    application_id: shown(&o.application_id),
                    target: shown(&o.path),
                    network: o.network,
                    versions: o.versions,
                })
                .collect(),
            addresses: r
                .addresses
                .into_iter()
                .map(|a| OpenedEntry {
                    application_id: shown(&a.application_id),
                    target: shown(&a.url),
                    network: false,
                    versions: a.versions,
                })
                .collect(),
            repos: r
                .repos
                .into_iter()
                .map(|g| OpenedEntry {
                    application_id: String::new(),
                    target: shown(&g.path),
                    network: g.network,
                    versions: g.versions,
                })
                .collect(),
            network_paths: r.network_paths.iter().map(|p| shown(p)).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DeleteOutcome {
    /// Desktop icons moved to the Recycle Bin.
    pub shortcuts_removed: Vec<String>,
    /// Set when the workspace is deleted but its icons could not be removed.
    pub shortcut_error: Option<String>,
}

/// One past restore of a workspace.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreRunEntry {
    /// RFC 3339.
    pub started_at: String,
    pub version: u32,
    pub overall: RestoreStatus,
    pub steps: u32,
    pub problems: Vec<RestoreProblem>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoreProblem {
    pub application_id: String,
    pub status: RestoreStatus,
    pub message: Option<String>,
}

/// Result of editing a workspace's name or description.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WorkspaceUpdate {
    pub workspace: WorkspaceSummary,
    /// Set when its desktop icon could not be renamed to match.
    pub icon_error: Option<String>,
}

/// One workspace environment variable summary shown in the UI. Values are
/// never sent on list load and are fetched one at a time on explicit reveal.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct EnvEntryDto {
    pub name: String,
    pub has_value: bool,
}

impl From<&cf_core::EnvVar> for EnvEntryDto {
    fn from(v: &cf_core::EnvVar) -> Self {
        Self {
            name: v.name.clone(),
            has_value: !v.value.is_empty(),
        }
    }
}

/// What kind of saved item a search hit matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum SearchHitKind {
    Tab,
    Folder,
    Note,
    Repository,
    Window,
    App,
}

impl SearchHitKind {
    pub fn from_str_kind(s: &str) -> Self {
        match s {
            "tab" => Self::Tab,
            "folder" => Self::Folder,
            "note" => Self::Note,
            "repository" => Self::Repository,
            "window" => Self::Window,
            _ => Self::App,
        }
    }
}

/// Something found in a workspace's newest snapshot.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct SearchHit {
    pub workspace_id: String,
    pub workspace: String,
    pub version: u32,
    pub kind: SearchHitKind,
    pub text: String,
    pub detail: Option<String>,
}

#[cfg(test)]
mod attention_tests {
    use super::*;

    /// Every program came back, but the save of the workspace left failed and
    /// a start command failed: the card must not say all is well.
    #[test]
    fn a_failed_save_or_command_needs_attention_even_when_every_program_came_back() {
        let mut report = RestoreReport {
            workspace: "Focus".into(),
            workspace_id: "id".into(),
            version: 1,
            dry_run: false,
            cancelled: false,
            note: None,
            overall: RestoreStatus::Success,
            steps: vec![RestoreStep {
                application_id: "code".into(),
                status: RestoreStatus::Success,
                code: None,
                message: String::new(),
                duration_ms: 0,
            }],
            cleanups: Vec::new(),
            duration_ms: 0,
            saved_at: String::new(),
            repositories: Vec::new(),
            switched_from: Some("Mail".into()),
            auto_saved_version: None,
            auto_save_note: None,
            auto_save_problem: false,
            layout_note: None,
            parked: None,
            commands: Vec::new(),
        };
        assert_eq!(report.needs_attention(), 0);
        report.auto_save_problem = true;
        report.commands.push(CommandRun {
            phase: CommandPhase::Start,
            workspace: "Focus".into(),
            command: "npm run dev".into(),
            ok: false,
            message: "exited with code 1".into(),
        });
        assert_eq!(report.needs_attention(), 2);
    }
}
