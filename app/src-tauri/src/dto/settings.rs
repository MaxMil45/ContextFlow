//! Settings, browser setup, data maintenance, capture review and comparing snapshots.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

// ----------------------------------------------------------------- settings

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CaptureSettings {
    /// Save windows and their positions.
    pub include_windows: bool,
    /// Program names never captured, e.g. `discord`.
    pub excluded_processes: Vec<String>,
    /// Windows whose title contains one of these are skipped.
    pub excluded_title_patterns: Vec<String>,
    /// Programs that belong to every workspace: never saved in one, never closed by Focus rules.
    pub always_on: Vec<String>,
    /// Windows whose title contains one of these keep "(hidden)" as their title.
    pub hidden_title_patterns: Vec<String>,
    /// Reopen open Word, Excel and PowerPoint documents via Office's recent-documents list.
    pub office_documents: bool,
    /// Keep a small picture of each saved window. Turning it off deletes them all.
    pub window_pictures: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct BrowserSettings {
    /// Save and reopen Chrome/Edge tabs (needs the browser extension).
    pub capture_tabs: bool,
    /// Tabs whose address contains one of these are never saved.
    pub excluded_url_patterns: Vec<String>,
    pub max_tabs_per_window: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RetentionSettings {
    /// Keep at least this many of the newest snapshots.
    pub keep_last: Option<u32>,
    /// Keep snapshots younger than this many days.
    pub max_age_days: Option<u32>,
    /// Apply the rules after every capture.
    pub auto_prune: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct TimeoutSettings {
    /// Longest a git command may take, in milliseconds.
    #[ts(type = "number")]
    pub git_ms: u64,
    /// Longest a whole restore may take, in seconds.
    #[ts(type = "number")]
    pub restore_overall_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct AppSettings {
    /// A Windows notification when a restore finishes.
    pub notifications: bool,
    /// Closing the window keeps ContextFlow running in the tray.
    pub close_to_tray: bool,
    /// Start ContextFlow, hidden in the tray, when you sign in to Windows.
    pub start_with_windows: bool,
    /// Saves the active workspace from anywhere, e.g. `Ctrl+Alt+X`. Empty = off.
    pub capture_hotkey: String,
    /// Opens the workspace switcher from anywhere, e.g. `Ctrl+Alt+W`. Empty = off.
    pub switcher_hotkey: String,
    /// Save the workspace you are leaving before switching to another one.
    pub auto_save_on_switch: bool,
    /// After a restart, offer to bring back the workspace you were in.
    pub offer_resume: bool,
    /// Save the workspace you're in every this many minutes (0 = off).
    pub checkpoint_minutes: u32,
    /// Restore the layout saved for the screens connected now.
    pub match_display_setup: bool,
    /// Put open windows of the active workspace back when screens change.
    pub restore_layout_on_display_change: bool,
    /// After switching, minimize the windows of the workspace being left.
    pub minimize_on_switch: bool,
    /// Keep a copy of the saved data, at most one a day and the newest seven.
    pub automatic_backups: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct Settings {
    pub capture: CaptureSettings,
    pub browser: BrowserSettings,
    pub retention: RetentionSettings,
    pub timeouts: TimeoutSettings,
    pub app: AppSettings,
    /// `trace`, `debug`, `info`, `warn` or `error`.
    pub log_level: String,
}

// ----------------------------------------------------------- browser setup

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct BrowserLink {
    pub name: String,
    /// Chrome/Edge can find the ContextFlow host.
    pub registered: bool,
    /// The extension is loaded and talking to ContextFlow right now.
    pub connected: bool,
    pub windows: u32,
    pub tabs: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct BrowserStatus {
    pub browsers: Vec<BrowserLink>,
    pub manifest_present: bool,
    pub extension_unpacked: bool,
    /// Where to "Load unpacked" from.
    pub extension_dir: Option<String>,
}

// --------------------------------------------------------- data maintenance

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RestoredBackup {
    pub workspaces: u32,
    /// Where the data from before is kept, if there was any.
    pub previous: Option<String>,
    /// The workspaces must be approved before they can be restored.
    pub needs_approval: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct FileResult {
    /// What was written or read.
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ImportOutcome {
    pub imported: Vec<ImportedWorkspace>,
    /// Set when the file is passphrase-protected: ask, then import it again with this token.
    pub needs_passphrase: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct ImportedWorkspace {
    pub name: String,
    pub snapshots: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct VerifyFailure {
    pub workspace: String,
    pub version: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct VerifyResult {
    pub ok: bool,
    pub database_problems: Vec<String>,
    pub snapshots_checked: u32,
    pub failures: Vec<VerifyFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct PruneItem {
    pub workspace_id: String,
    pub workspace: String,
    pub versions: Vec<u32>,
}

/// Snapshots the retention rules would delete (or just deleted).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct RetentionResult {
    pub items: Vec<PruneItem>,
}

// ------------------------------------------------------------ capture review

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DiscoveredApp {
    pub application_id: String,
    pub window_count: u32,
    /// Its windows, to recognise what you're saving and leave some out.
    pub windows: Vec<DiscoveredWindow>,
    pub tab_count: u32,
    pub folder_count: u32,
}

/// A window of a [`DiscoveredApp`].
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DiscoveredWindow {
    /// Names it in `CaptureRequest.withoutWindows`.
    pub key: String,
    pub title: String,
}

/// An open window that belongs to another workspace.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct OtherWindow {
    /// Names it in `CaptureRequest.includeWindows`.
    pub key: String,
    pub application_id: String,
    pub title: String,
    /// The workspace it belongs to.
    pub workspace: String,
}

/// What a capture would save right now, to choose from before saving.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CaptureDiscovery {
    pub apps: Vec<DiscoveredApp>,
    /// Left out unless picked.
    pub other_windows: Vec<OtherWindow>,
    pub repositories: Vec<super::RepositoryEntry>,
    pub monitor_count: u32,
    pub warnings: Vec<String>,
    pub excluded_windows: u32,
    pub minimized_windows: u32,
}

// ------------------------------------------------------------------ compare

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum DiffStatus {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DiffEntry {
    pub status: DiffStatus,
    pub title: String,
    /// What exactly changed, one line each.
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum DiffCategory {
    Applications,
    Windows,
    Monitors,
    Repositories,
    Notes,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DiffGroup {
    pub category: DiffCategory,
    pub label: String,
    pub entries: Vec<DiffEntry>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct CompareResult {
    pub workspace: String,
    /// "v2".
    pub from: String,
    /// "v3", or "your screen right now".
    pub to: String,
    pub is_empty: bool,
    /// Plain-language advice before restoring, shown first.
    pub recommendations: Vec<String>,
    pub groups: Vec<DiffGroup>,
}

/// How the automatic backups are doing.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct AutoBackupStatus {
    /// When the newest one was made; `null` when there is none.
    pub last_made: Option<String>,
    /// Why the newest try failed; `null` when it didn't.
    pub problem: Option<String>,
}

/// Which global shortcuts work. `null` = working (or switched off); otherwise why not.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct HotkeyStatusDto {
    pub capture: Option<String>,
    pub switcher: Option<String>,
    /// Only the workspaces whose shortcut isn't working.
    pub workspaces: Vec<WorkspaceHotkeyProblem>,
}

/// Why a workspace's own shortcut isn't working.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct WorkspaceHotkeyProblem {
    pub workspace_id: String,
    pub message: String,
}
