//! Resolve paths and run a restore: the flow shared by `contextflow restore`,
//! the desktop launcher, and the desktop app.

mod cleanup;
mod locks;
mod restore;
mod sampling;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};

use cf_cleanup::TargetResult;
use cf_config::{CaptureConfig, Config};
use cf_core::{Context, ContextId, Snapshot};
use cf_engine::RestoreRun;

pub use cleanup::{
    leave_active_workspace, preview_cleanup, preview_cleanup_sampled, preview_switch_cleanup,
    run_cleanup_now, snapshot_app_ids,
};
pub(crate) use locks::wait_for_background_capture;
pub use locks::{
    acquire_capture_lock, background_capture, capture_running, restore_running, RestoreBusy,
    CAPTURE_LOCK, RESTORE_LOCK,
};
pub use restore::{describe_phases, is_timing, restore_workspace};
pub use sampling::{running_apps_cached, running_apps_sampled};

pub struct Paths {
    pub config: PathBuf,
    pub db: PathBuf,
    pub logs: PathBuf,
    pub backups: PathBuf,
}

pub fn default_config_path() -> Result<PathBuf> {
    Ok(cf_config::project_dirs()
        .context("could not determine the per-user config directory")?
        .config_dir()
        .join("config.toml"))
}

/// Work out where everything lives. `db_override` beats the config file, which
/// beats the per-user default. Logs and backups sit next to the database.
pub fn resolve_paths(
    db_override: Option<PathBuf>,
    config_path: PathBuf,
    cfg: &Config,
) -> Result<Paths> {
    let db = match db_override.or_else(|| cfg.storage.database_path.clone()) {
        Some(p) => p,
        None => cf_config::project_dirs()
            .context("could not determine the per-user data directory")?
            .data_dir()
            .join("contextflow.db"),
    };
    let base = db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(Paths {
        config: config_path,
        logs: base.join("logs"),
        backups: cfg
            .storage
            .backup_dir
            .clone()
            .unwrap_or_else(|| base.join("backups")),
        db,
    })
}

pub struct RestoreArgs {
    pub version: Option<u32>,
    pub only: Vec<String>,
    pub dry_run: bool,
    pub timeout: Duration,
    /// Most saved tabs reopened per browser window.
    pub max_tabs_per_window: usize,
    /// Longest the whole restore may take.
    pub overall_timeout: Duration,
    /// Set from another thread to stop the restore early (the desktop app's
    /// Cancel button). Applications already started are left running.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Ends the wait for windows that haven't appeared (see
    /// [`cf_engine::FinishEarly`]). Only a front end with a button for it.
    pub finish_early: Option<Arc<cf_engine::FinishEarly>>,
    /// Don't close any programs (the workspaces' cleanup rules are ignored).
    pub skip_cleanup: bool,
    /// Programs that belong to every workspace: cleanup never closes them.
    pub always_on: Vec<String>,
    /// A note for the workspace being left, saved with it.
    pub leave_note: Option<String>,
    /// With no version chosen, prefer the newest snapshot saved with the screens
    /// connected now (see [`crate::display`]).
    pub match_display: bool,
    /// Save the workspace being left first, with these settings (`None` = don't).
    /// Every way of switching passes the loaded config, so they all behave the
    /// same; `auto_save_on_switch` in it can still turn saving off.
    pub save_before_leaving: Option<Config>,
    /// Park and switch: the workspace to put aside for Resume. It is parked only
    /// once it has really been left. If another one is active by the time the
    /// switch starts, it stops before saving or closing anything.
    pub park: Option<ContextId>,
    /// Reposition windows of already-running applications only: not a switch, so
    /// nothing is saved, closed, launched, or added, and the active workspace
    /// stays as it is.
    pub layout_only: bool,
    /// After a switch, minimize the windows of the workspace being left that the
    /// new one didn't take over, except those these settings leave out of
    /// captures (`None` = leave them where they are). See [`crate::put_away`].
    pub put_away: Option<CaptureConfig>,
    /// Never steal focus or restack windows above what the user is working in.
    pub no_focus: bool,
    /// Opt-in: reopen saved Microsoft Office (Word, Excel, PowerPoint)
    /// documents instead of launching the bare app. Off by default.
    pub office_documents: bool,
}

impl RestoreArgs {
    /// The settings of an ordinary switch to a workspace's usual snapshot,
    /// with everything the config decides filled in. Every front end starts
    /// from this and changes only what was asked for, so they cannot drift
    /// apart. `app_timeout_secs` is the longest wait for one application's
    /// windows (30 seconds unless given).
    pub fn new(cfg: &Config, app_timeout_secs: Option<u64>) -> Self {
        Self {
            version: None,
            only: Vec::new(),
            dry_run: false,
            timeout: Duration::from_secs(app_timeout_secs.unwrap_or(30).clamp(1, 600)),
            max_tabs_per_window: cfg.browser.max_tabs_per_window,
            overall_timeout: cfg.timeouts.restore_overall(),
            cancel: None,
            finish_early: None,
            skip_cleanup: false,
            always_on: cfg.capture.normalized_always_on(),
            leave_note: None,
            match_display: cfg.app.match_display_setup,
            // A switch saves where you are first, however it was started.
            save_before_leaving: Some(cfg.clone()),
            park: None,
            layout_only: false,
            put_away: cfg.app.minimize_on_switch.then(|| cfg.capture.clone()),
            no_focus: false,
            office_documents: cfg.capture.office_documents,
        }
    }
}

/// Which side of a workspace a cleanup belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupPhase {
    /// Closing programs when leaving a workspace.
    Leaving,
    /// Closing programs when entering a workspace.
    Entering,
}

/// One cleanup that ran during a restore.
#[derive(Debug, Clone)]
pub struct CleanupReport {
    pub phase: CleanupPhase,
    /// The workspace whose rules were applied.
    pub workspace: String,
    pub results: Vec<TargetResult>,
}

impl CleanupReport {
    /// Results worth telling the user about: a program still running, or one
    /// that could not be closed.
    pub fn problems(&self) -> impl Iterator<Item = &TargetResult> {
        self.results.iter().filter(|r| {
            matches!(
                r.outcome,
                cf_cleanup::Outcome::StillRunning | cf_cleanup::Outcome::Failed
            )
        })
    }
}

/// Everything a restore did.
pub struct RestoreOutcome {
    pub context: Context,
    pub snapshot: Snapshot,
    /// The note left for coming back to it (see [`crate::return_note`]).
    pub note: Option<String>,
    pub run: RestoreRun,
    /// Cleanups that ran first: leaving the previous workspace, entering this one.
    pub cleanups: Vec<CleanupReport>,
    /// What happened to the workspace that was left.
    pub left: crate::autosave::AutoSave,
    /// Set when a layout saved for the current screens was chosen over the newest.
    pub layout_note: Option<String>,
    /// Start and stop commands that ran (stop for the one left, start for this one).
    pub commands: Vec<crate::commands::CommandResult>,
    /// How long the restore waited for the cleanup after the desk was ready
    /// (zero when the cleanup finished first). "Ready" times leave it out.
    pub cleanup_wait_ms: u64,
    /// The workspace put aside for Resume (see [`RestoreArgs::park`]).
    pub parked: Option<String>,
}

/// The result of leaving a workspace without entering another.
pub struct LeaveOutcome {
    /// The workspace that was left; `None` when none was active.
    pub workspace: Option<String>,
    pub cleanup: Option<CleanupReport>,
    pub saved: crate::autosave::AutoSave,
    /// Its stop commands that ran.
    pub commands: Vec<crate::commands::CommandResult>,
}
