//! Launch planning, budget/cancellation tracking, layout scaling, and status helpers.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_core::{ApplicationState, MonitorInfo, RestoreStatus, SnapshotPayload};
use cf_windows::DiscoveredWindow;

use crate::{application_id, resolve, Desktop, RestoreOptions, StepReport};

/// Whether `app` is a terminal or editor eligible to receive per-workspace
/// environment variables when ContextFlow cold-starts it.
pub(crate) fn is_env_target(app: &ApplicationState) -> bool {
    let id = app.application_id.as_str();
    if id == "explorer" {
        return false;
    }
    if matches!(
        app.adapter_id.as_deref(),
        Some(
            cf_detect::VSCODE
                | cf_detect::VSCODE_INSIDERS
                | cf_detect::CURSOR
                | cf_detect::WINDSURF
                | cf_detect::VISUAL_STUDIO
                | cf_detect::JETBRAINS
                | cf_detect::SUBLIME
                | cf_detect::NOTEPADPP
                | cf_detect::TERMINAL
        )
    ) {
        return true;
    }
    matches!(
        id,
        "code"
            | "code - insiders"
            | "cursor"
            | "windsurf"
            | "devenv"
            | "idea64"
            | "pycharm64"
            | "rider64"
            | "webstorm64"
            | "clion64"
            | "goland64"
            | "datagrip64"
            | "phpstorm64"
            | "rubymine64"
            | "notepad++"
            | "sublime_text"
            | "zed"
            | "windowsterminal"
            | "wt"
            | "powershell"
            | "pwsh"
            | "cmd"
            | "wezterm"
            | "wezterm-gui"
            | "alacritty"
            | "warp"
            | "conhost"
            | "mintty"
            | "hyper"
            | "tabby"
    )
}

/// The time and cancellation limits of one restore.
pub(crate) struct Budget {
    end: Instant,
    cancel: Option<Arc<AtomicBool>>,
}

impl Budget {
    pub(crate) fn new(opts: &RestoreOptions) -> Self {
        Self {
            end: Instant::now() + opts.overall_timeout,
            cancel: opts.cancel.clone(),
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// Out of time, or cancelled.
    pub(crate) fn expired(&self) -> bool {
        self.cancelled() || Instant::now() >= self.end
    }

    /// Time left; zero once expired or cancelled.
    pub(crate) fn remaining(&self) -> Duration {
        if self.cancelled() {
            Duration::ZERO
        } else {
            self.end.saturating_duration_since(Instant::now())
        }
    }
}

/// How an application that is not running gets started.
#[derive(Clone)]
pub(crate) enum LaunchPlan {
    /// Run this executable (the saved path, or the same program in a newer
    /// version folder if the app updated).
    Exe(String),
    /// Microsoft Store app: start it by its package id (`Family!AppId`).
    Packaged(String),
}

pub(crate) type Unlaunchable = (RestoreStatus, &'static str, String);

/// Decide how to start `app`, or explain why it can't be started.
pub(crate) fn plan_launch(
    desktop: &dyn Desktop,
    app: &ApplicationState,
) -> Result<LaunchPlan, Unlaunchable> {
    if app.application_id == "applicationframehost" {
        return Err((
            RestoreStatus::Skipped,
            "UNSUPPORTED_APP",
            "not started: this is a Microsoft Store app window host; open the app yourself".into(),
        ));
    }
    if cf_windows::is_packaged_path(&app.executable_path) {
        // Prefer the id saved at capture time: it survives app updates, which
        // change the install folder.
        let saved = app
            .adapter_state
            .get("aumid")
            .and_then(|v| v.as_str())
            .map(String::from);
        return match saved.or_else(|| desktop.packaged_app_id(&app.executable_path)) {
            Some(id) => Ok(LaunchPlan::Packaged(id)),
            None => Err((
                RestoreStatus::Skipped,
                "UNSUPPORTED_APP",
                "not started: could not work out this Store app's package id; open it yourself"
                    .into(),
            )),
        };
    }
    // Only ever start a full path to a real program file. A relative path would
    // be resolved against whatever folder ContextFlow runs in, and scripts or
    // shortcuts are not programs the user chose to save.
    let path = Path::new(&app.executable_path);
    let is_exe = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !path.is_absolute() || !is_exe {
        return Err((
            RestoreStatus::Failed,
            "UNSAFE_PATH",
            "not started: only full paths to .exe files can be launched".into(),
        ));
    }
    // A helper process (Steam's `steamwebhelper.exe`) does nothing when started
    // on its own; start the app it belongs to. Newer captures already save the
    // launcher; this covers snapshots saved before that.
    if let Some(launcher) =
        resolve::helper_launcher(&app.executable_path, &|p| desktop.exe_exists(p))
    {
        return Ok(LaunchPlan::Exe(launcher));
    }
    if desktop.exe_exists(&app.executable_path) {
        return Ok(LaunchPlan::Exe(app.executable_path.clone()));
    }
    // Apps that install into `app-<version>` folders move on every update.
    if let Some(updated) = resolve::newest_versioned_sibling(
        &app.executable_path,
        &|dir| desktop.list_dirs(dir),
        &|path| desktop.exe_exists(path),
    ) {
        return Ok(LaunchPlan::Exe(updated));
    }
    Err((
        RestoreStatus::Failed,
        "EXE_NOT_FOUND",
        format!(
            "{} was not found. Install it again, or open it from its new place and save this workspace again",
            app.executable_path
        ),
    ))
}

pub(crate) fn settle_for(opts: &RestoreOptions, app_id: &str) -> Duration {
    opts.app_settle.get(app_id).copied().unwrap_or(opts.settle)
}

pub(crate) fn cancelled_step(app: &ApplicationState) -> StepReport {
    StepReport {
        application_id: app.application_id.clone(),
        status: RestoreStatus::Skipped,
        code: Some("CANCELLED"),
        message: "restore was cancelled".into(),
        duration_ms: 0,
    }
}

/// The order applications come back in: the one whose window was on top when
/// the snapshot was saved first (capture lists windows top to bottom), then
/// the next, and applications with no saved window last.
pub(crate) fn importance_order(payload: &SnapshotPayload) -> Vec<&ApplicationState> {
    let mut apps: Vec<&ApplicationState> = payload.applications.iter().collect();
    apps.sort_by_key(|a| {
        payload
            .windows
            .iter()
            .position(|w| w.application_id == a.application_id)
            .unwrap_or(usize::MAX)
    });
    apps
}

/// The snapshot with every window rescaled to the displays that are connected
/// now, or `None` when nothing needs to change (same layout, or no layout was
/// saved).
pub(crate) fn fit_to_layout(
    payload: &SnapshotPayload,
    current: &[MonitorInfo],
) -> Option<SnapshotPayload> {
    if payload.monitors.is_empty() || current.is_empty() {
        return None;
    }
    let mut out = payload.clone();
    let mut changed = false;
    for w in &mut out.windows {
        let scaled = cf_core::geometry::scale_to_layout(
            &w.rect,
            w.monitor_id.as_deref(),
            &payload.monitors,
            current,
        );
        if scaled != w.rect {
            w.rect = scaled;
            changed = true;
        }
    }
    changed.then_some(out)
}

pub(crate) fn window_app_id(w: &DiscoveredWindow) -> Option<String> {
    w.executable_path.as_deref().map(application_id)
}

pub(crate) fn overall_status(steps: &[StepReport]) -> RestoreStatus {
    let any = |s: RestoreStatus| steps.iter().any(|x| x.status == s);
    let any_cancelled = steps.iter().any(|x| x.code == Some("CANCELLED"));
    let any_succeeded = steps.iter().any(|x| {
        matches!(
            x.status,
            RestoreStatus::Success | RestoreStatus::PartialSuccess
        )
    });
    let all_failed = !steps.is_empty() && steps.iter().all(|s| s.status == RestoreStatus::Failed);
    if all_failed || (any_cancelled && !any_succeeded) {
        RestoreStatus::Failed
    } else if any_cancelled
        || any(RestoreStatus::Failed)
        || any(RestoreStatus::PartialSuccess)
        || any(RestoreStatus::RequiresUserIntervention)
    {
        RestoreStatus::PartialSuccess
    } else {
        RestoreStatus::Success
    }
}
