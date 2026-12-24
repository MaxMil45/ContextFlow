//! Tauri commands for workspace cleanup ("focus rules"): which programs are
//! running, a workspace's rules, previews and running one side now.

use tauri::State;

use crate::commands::{blocking, open};
use crate::dto::*;
use crate::error::CmdResult;
use crate::state::AppState;

/// Programs running now with their memory and CPU use, for the program picker.
/// Takes about a second: CPU use is measured over a short window.
#[tauri::command]
pub async fn list_running_apps() -> CmdResult<Vec<RunningApp>> {
    blocking(|| {
        Ok(cf_app::session::running_apps_cached()
            .into_iter()
            .map(Into::into)
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn get_cleanup_config(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<CleanupConfig> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        Ok(db.cleanup_config(ctx.id)?.into())
    })
    .await
}

/// Save a workspace's cleanup rules. Unapproved imports and critical system
/// programs are refused.
#[tauri::command]
pub async fn set_cleanup_config(
    state: State<'_, AppState>,
    workspace: String,
    config: CleanupConfig,
) -> CmdResult<CleanupConfig> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let saved = cf_app::workspace::save_cleanup_config(&db, &workspace, config.into())?;
        Ok(saved.into())
    })
    .await
}

/// What one side of a workspace's cleanup would do right now. With
/// `switching`, what a switch into it (restoring `version`) would close, both
/// sides together: the same rules the switch itself runs.
#[tauri::command]
pub async fn preview_cleanup(
    state: State<'_, AppState>,
    workspace: String,
    phase: CleanupPhase,
    fresh: Option<bool>,
    switching: Option<bool>,
    version: Option<u32>,
) -> CmdResult<CleanupPlan> {
    let path = state.paths.db.clone();
    let always_on = state.config().capture.normalized_always_on();
    blocking(move || {
        let db = open(&path)?;
        let fresh = fresh.unwrap_or(false);
        if switching.unwrap_or(false) {
            return Ok(cf_app::session::preview_switch_cleanup(
                &db, &workspace, version, &always_on, fresh,
            )?
            .into());
        }
        Ok(cf_app::session::preview_cleanup_sampled(
            &db,
            &workspace,
            phase.into(),
            &always_on,
            fresh,
        )?
        .into())
    })
    .await
}

/// Run one side of a workspace's cleanup now. The UI shows the preview and asks first.
#[tauri::command]
pub async fn run_cleanup_now(
    state: State<'_, AppState>,
    workspace: String,
    phase: CleanupPhase,
    expected: Option<Vec<CleanupTarget>>,
    only: Option<Vec<String>>,
) -> CmdResult<CleanupReport> {
    let path = state.paths.db.clone();
    let always_on = state.config().capture.normalized_always_on();
    blocking(move || {
        let db = open(&path)?;
        let expected: Option<Vec<cf_core::CleanupTarget>> =
            expected.map(|v| v.into_iter().map(Into::into).collect());
        let report = cf_app::session::run_cleanup_now(
            &db,
            &workspace,
            phase.into(),
            &always_on,
            expected.as_deref(),
            only.as_deref(),
            &mut |_| {},
        )?;
        Ok(report.into())
    })
    .await
}

/// Leave the active workspace: save it, run its "when leaving" cleanup and clear
/// it. With `park`, it is then put aside for Resume.
#[tauri::command]
pub async fn leave_workspace(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    note: Option<String>,
    expected: Option<String>,
    confirmed: Option<Vec<CleanupTarget>>,
    park: Option<bool>,
) -> CmdResult<LeaveReport> {
    let path = state.paths.db.clone();
    let cfg = state.config();
    blocking(move || {
        let mut db = open(&path)?;
        let expected = expected
            .as_deref()
            .map(crate::error::parse_workspace_id)
            .transpose()?;
        let confirmed: Option<Vec<cf_core::CleanupTarget>> =
            confirmed.map(|v| v.into_iter().map(Into::into).collect());
        let active = db.active_context()?;
        crate::display_watch::cancel_pending();
        let out = cf_app::session::leave_active_workspace(
            &mut db,
            Some(&cfg),
            note.as_deref(),
            expected.or(active),
            confirmed.as_deref(),
            &mut |_| {},
        )?;
        // Only now that it has been left: when it couldn't be saved you are
        // still in it.
        let left = out.workspace.is_some() && !out.saved.problem;
        let parked = match expected.or(active) {
            Some(id) if left && park == Some(true) => cf_app::park::park(&db, id, note.as_deref())
                .inspect_err(|e| tracing::warn!("could not park the workspace: {e:#}"))
                .is_ok(),
            _ => false,
        };
        if parked {
            crate::shell::refresh_tray(&app);
        }
        if let (true, Some(v), Some(from)) =
            (out.saved.notify, out.saved.saved_version, &out.saved.from)
        {
            crate::shell::toast(
                &app,
                &format!("Saved “{from}”"),
                &format!("Version {v}, saved as you left it."),
            );
        }
        Ok(LeaveReport {
            workspace: out.workspace,
            cleanup: out.cleanup.map(Into::into),
            saved_version: out.saved.saved_version,
            save_note: out.saved.note,
            save_problem: out.saved.problem,
            parked,
            commands: out.commands.into_iter().map(Into::into).collect(),
        })
    })
    .await
}
