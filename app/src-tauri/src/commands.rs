//! Tauri commands: thin wrappers over `cf-storage`, `cf-app::capture` and
//! `cf-app::session`. Every command that touches the desktop or the database
//! runs on the blocking pool so the UI thread never waits on it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::Utc;
use tauri::{AppHandle, Emitter, State};

use cf_app::session::RestoreArgs;
use cf_core::{Context, Snapshot};
use cf_engine::{FinishEarly, WaitingFor};
use cf_storage::{Database, RetentionPolicy, StorageError};

use crate::dto::*;
pub(crate) use crate::dto_map::{detail, entry_from_summary, summarize, summary_from_overview};
use crate::error::{CmdResult, CommandError, ErrorCode};
use crate::state::AppState;

/// Event name for restore progress lines.
pub const RESTORE_PROGRESS: &str = "restore://progress";
pub const RESTORE_WAITING: &str = "restore://waiting";

/// Run blocking work off the async runtime and flatten the join error.
pub(crate) async fn blocking<T, F>(f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CommandError::new(ErrorCode::Internal, format!("worker failed: {e}")))?
}

/// A short-lived connection for one command. The app has already opened (and
/// migrated) the database at startup, so this skips the setup only a first
/// open needs.
pub(crate) fn open(path: &Path) -> CmdResult<Database> {
    crate::state::open_db(path).map_err(Into::into)
}

pub(crate) fn latest(db: &Database, ctx: &Context) -> CmdResult<Option<Snapshot>> {
    match db.get_snapshot(ctx.id, None) {
        Ok(s) => Ok(Some(s)),
        Err(StorageError::NotFound(_)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[tauri::command]
pub async fn app_info(state: State<'_, AppState>) -> CmdResult<AppInfo> {
    let p = &state.paths;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        database_path: p.db.display().to_string(),
        config_path: p.config.display().to_string(),
        logs_path: p.logs.display().to_string(),
    })
}

#[tauri::command]
pub async fn list_workspaces(
    state: State<'_, AppState>,
    include_archived: Option<bool>,
) -> CmdResult<Vec<WorkspaceSummary>> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        // One query, already newest-activity first (what the dashboard shows).
        let out = db
            .list_overview(include_archived.unwrap_or(false))?
            .iter()
            .map(summary_from_overview)
            .collect::<Vec<_>>();
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn create_workspace(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
) -> CmdResult<WorkspaceSummary> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let description = description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty());
        let ctx = db.create_context(name.trim(), description)?;
        summarize(&db, &ctx)
    })
    .await
}

#[tauri::command]
pub async fn list_snapshots(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<Vec<SnapshotEntry>> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        // Newest first, as storage returns them.
        let autos = db.auto_versions(ctx.id)?;
        let set_aside = db.set_aside_versions(ctx.id)?;
        Ok(db
            .list_snapshots(ctx.id)?
            .iter()
            .map(|s| SnapshotEntry {
                auto: autos.contains(&s.version),
                set_aside: set_aside.contains(&s.version),
                ..entry_from_summary(s)
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn get_snapshot(
    state: State<'_, AppState>,
    workspace: String,
    version: Option<u32>,
) -> CmdResult<SnapshotDetail> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let snapshot = db.get_snapshot(ctx.id, version)?;
        Ok(SnapshotDetail {
            own_note: cf_app::return_note::to_show(&db, &snapshot, version),
            ..detail(&snapshot)
        })
    })
    .await
}

/// Same flow as `contextflow capture`: reuse the previous snapshot's repos,
/// save, then apply auto-prune if configured.
#[tauri::command]
pub async fn capture_workspace(
    state: State<'_, AppState>,
    request: CaptureRequest,
) -> CmdResult<CaptureReport> {
    let path = state.paths.db.clone();
    let cfg = state.config();
    blocking(move || do_capture(&path, &cfg, request)).await
}

/// Convert a `cf_app::workspace::CaptureSaveOutcome` into the Tauri DTO.
pub(crate) fn capture_report_from(
    out: cf_app::workspace::CaptureSaveOutcome,
) -> CmdResult<CaptureReport> {
    let snap = out.snapshot.ok_or_else(|| {
        CommandError::new(
            ErrorCode::Internal,
            "capture did not produce a saved snapshot",
        )
    })?;
    tracing::info!(workspace = %out.context.name, version = snap.version, "snapshot saved from the app");
    Ok(CaptureReport {
        snapshot: detail(&snap),
        identical_to_previous: out.identical_to_previous,
        warnings: out.warnings,
        excluded_windows: out.excluded_windows as u32,
        minimized_windows: out.minimized_windows as u32,
        left_out_windows: out.left_out_windows as u32,
        entered: out.entered.map(|e| e.to_string()),
        pinned_version: out.pinned_version,
        auto_pruned: out.auto_pruned,
    })
}

/// Save a new snapshot of `request.workspace`: reuse the previous snapshot's
/// repositories (unless some are chosen), capture under `CAPTURE_LOCK`, save,
/// then apply auto-prune if configured.
pub(crate) fn do_capture(
    path: &Path,
    cfg: &cf_config::Config,
    request: CaptureRequest,
) -> CmdResult<CaptureReport> {
    let mut db = open(path)?;
    let out = cf_app::workspace::capture_and_save(
        &mut db,
        cfg,
        cf_app::workspace::CaptureSaveRequest {
            workspace: request.workspace,
            only: request.only,
            repos: request
                .repos
                .map(|r| r.into_iter().map(PathBuf::from).collect()),
            note: request.note,
            unminimize: request.unminimize.unwrap_or(false),
            dry_run: false,
            allow_empty: false,
            other_windows: cf_app::put_away::OtherWindows::Include(
                request.include_windows.unwrap_or_default(),
            ),
            without_windows: request.without_windows.unwrap_or_default(),
        },
    )?;
    capture_report_from(out)
}

/// Clears the in-app cancel slot when the restore ends, however it ends.
pub(crate) struct CancelSlotGuard<'a>(&'a AppState);

impl Drop for CancelSlotGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.restore_cancel.lock() {
            slot.take();
        }
        if let Ok(mut slot) = self.0.restore_finish.lock() {
            slot.take();
        }
    }
}

/// Make `cancel` the flag that stops the running restore. `None` if another
/// one is running; the slot is free again when the guard is dropped.
pub(crate) fn claim_restore(
    state: &AppState,
    cancel: Arc<AtomicBool>,
) -> CmdResult<Option<CancelSlotGuard<'_>>> {
    let mut slot = state
        .restore_cancel
        .lock()
        .map_err(|_| CommandError::new(ErrorCode::Internal, "restore state poisoned"))?;
    if slot.is_some() {
        return Ok(None);
    }
    *slot = Some(cancel);
    Ok(Some(CancelSlotGuard(state)))
}

/// Restore a workspace. Progress lines are emitted as `restore://progress`;
/// [`cancel_restore`] stops it before the next application starts.
#[tauri::command]
pub async fn restore_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    request: RestoreRequest,
) -> CmdResult<RestoreReport> {
    run_restore(app, &state, request, Feedback::Window).await
}

/// Reposition open windows of the active workspace back to their saved layout
/// through the same `cf_app::service::handle` path as `contextflow restore --layout-only`.
#[tauri::command]
pub async fn put_windows_back(state: State<'_, AppState>) -> CmdResult<LayoutRestoreReport> {
    let db_path = state.paths.db.clone();
    let config_path = state.paths.config.clone();
    blocking(move || do_put_windows_back(&db_path, &config_path)).await
}

pub(crate) fn do_put_windows_back(
    db_path: &Path,
    config_path: &Path,
) -> CmdResult<LayoutRestoreReport> {
    let mut db = open(db_path)?;
    let Some(active_id) = db.active_context()? else {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "There is no active workspace right now.",
        ));
    };
    let ctx = db.find_context(&active_id.to_string())?;
    if ctx.is_archived {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "The active workspace is archived.",
        ));
    }
    let request = cf_ipc::RequestBody::Restore(cf_ipc::RestoreRequest {
        layout_only: true,
        no_focus: true,
        ..cf_ipc::RestoreRequest::switch_to(ctx.id.to_string())
    });
    let reply = cf_app::service::handle(&mut db, config_path, request, &mut |m| {
        tracing::info!(source = "put-windows-back", "{m}");
    });
    match reply {
        cf_ipc::ResponseBody::Restored(summary) => Ok(LayoutRestoreReport {
            workspace: summary.workspace,
            version: summary.version,
            moved_windows: summary.moved_windows,
            layout_note: summary.layout_note,
            problems: summary
                .problems
                .into_iter()
                .map(|p| format!("{}: {}", p.subject, p.message))
                .collect(),
        }),
        cf_ipc::ResponseBody::Busy => Err(CommandError::new(
            ErrorCode::RestoreBusy,
            "another ContextFlow restore is already running",
        )),
        cf_ipc::ResponseBody::Error(e) => Err(CommandError::new(ErrorCode::Conflict, e.message)),
        _ => Err(CommandError::new(
            ErrorCode::Internal,
            "unexpected service response",
        )),
    }
}

/// Switch to a workspace: save the one you are in (unless turned off), leave it,
/// then restore the target. Every real restore does this now (the desktop icon
/// and the CLI too); the separate command keeps the UI's intent explicit.
#[tauri::command]
pub async fn switch_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    request: RestoreRequest,
) -> CmdResult<RestoreReport> {
    run_restore(app, &state, request, Feedback::Window).await
}

/// How a restore reports while it runs and when it ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feedback {
    /// From the window: progress lines there, a notification if it isn't in front.
    Window,
    /// From the switcher: progress and the result on the on-screen card.
    Card,
}

pub(crate) async fn run_restore(
    app: AppHandle,
    state: &AppState,
    request: RestoreRequest,
    feedback: Feedback,
) -> CmdResult<RestoreReport> {
    let path = state.paths.db.clone();
    let cfg = state.config();
    let notify_app = app.clone();
    let dry_run = request.dry_run.unwrap_or(false);
    let retrying = request.only.as_ref().is_some_and(|only| !only.is_empty());
    let started = std::time::Instant::now();

    // Register a cancel flag for real restores. The cross-process lock inside
    // `cf_app::session::restore_workspace` still guards against the CLI and
    // the desktop icon; this only gives the UI something to cancel.
    let cancel = Arc::new(AtomicBool::new(false));
    let _guard = if dry_run {
        None
    } else {
        crate::display_watch::cancel_pending();
        match claim_restore(state, cancel.clone())? {
            Some(guard) => Some(guard),
            None => {
                return Err(CommandError::new(
                    ErrorCode::RestoreBusy,
                    "a restore is already running",
                ))
            }
        }
    };
    // Dropped before the slot above is free, so it never ends a later one.
    let _outside = (feedback == Feedback::Card)
        .then(|| crate::outside::begin(&app, &request.workspace))
        .flatten();
    let finish_early = (!dry_run).then(|| {
        if feedback == Feedback::Card {
            return finish_from_card(&app, state);
        }
        let app = app.clone();
        let workspace = request.workspace.clone();
        Arc::new(FinishEarly::new(move |waiting: &[WaitingFor]| {
            let _ = app.emit(
                RESTORE_WAITING,
                RestoreWaiting {
                    workspace: workspace.clone(),
                    windows: waiting.iter().map(Into::into).collect(),
                },
            );
        }))
    });
    if let Some(finish) = &finish_early {
        offer_finish(state, finish);
    }

    let result = blocking(move || {
        let mut db = open(&path)?;
        let workspace = request.workspace.clone();
        let mut log = |m: &str| {
            if feedback == Feedback::Card {
                crate::outside::line(&app, m);
                return;
            }
            let _ = app.emit(
                RESTORE_PROGRESS,
                RestoreProgress {
                    workspace: workspace.clone(),
                    message: m.to_string(),
                },
            );
        };
        let park = request
            .park
            .as_deref()
            .map(crate::error::parse_workspace_id)
            .transpose()?;
        let args = RestoreArgs {
            version: request.version,
            only: request.only.clone().unwrap_or_default(),
            dry_run,
            cancel: Some(cancel.clone()),
            finish_early,
            leave_note: request.leave_note.clone(),
            park,
            ..RestoreArgs::new(&cfg, None)
        };
        let outcome =
            cf_app::session::restore_workspace(&mut db, &request.workspace, &args, &mut log)?;
        let left = outcome.left;
        // "Save and tell me": say so even if the window isn't open.
        if let (true, Some(v), Some(from)) = (left.notify, left.saved_version, &left.from) {
            crate::shell::toast(
                &app,
                &format!("Saved “{from}”"),
                &format!("Version {v}, saved as you switched away."),
            );
        }
        // Keystroke to ready: waiting for a slow cleanup after the windows
        // were already in place doesn't count.
        let ready_ms =
            (started.elapsed().as_millis() as u64).saturating_sub(outcome.cleanup_wait_ms);
        let (ctx, snap, run) = (outcome.context, outcome.snapshot, outcome.run);
        Ok(RestoreReport {
            workspace_id: ctx.id.to_string(),
            workspace: ctx.name,
            version: snap.version,
            dry_run,
            cancelled: cancel.load(Ordering::Relaxed),
            note: outcome.note,
            overall: run.overall.into(),
            steps: run
                .steps
                .into_iter()
                .map(|s| RestoreStep {
                    application_id: s.application_id,
                    status: s.status.into(),
                    code: s.code.map(String::from),
                    message: s.message,
                    duration_ms: s.duration_ms,
                })
                .collect(),
            cleanups: outcome.cleanups.into_iter().map(Into::into).collect(),
            duration_ms: ready_ms,
            saved_at: snap.created_at.to_rfc3339(),
            repositories: snap.payload.git.iter().map(RepositoryEntry::from).collect(),
            switched_from: left.from,
            auto_saved_version: left.saved_version,
            auto_save_note: left.note,
            auto_save_problem: left.problem,
            layout_note: outcome.layout_note,
            parked: outcome.parked,
            commands: outcome.commands.into_iter().map(Into::into).collect(),
        })
    })
    .await;
    if let (Feedback::Window, Ok(report)) = (feedback, &result) {
        // Coming back to a note (Resume, or a switch from the window) shows it on
        // the card, in place of the notification.
        let note = crate::pipe::card_note(report.note.as_deref(), report.cancelled);
        if note.is_some() && !dry_run && !retrying {
            crate::switcher::show_result(&notify_app, report);
        } else {
            crate::shell::notify_restore(&notify_app, report);
        }
    }
    result
}

/// Let [`finish_waiting`] end the claimed restore's wait.
pub(crate) fn offer_finish(state: &AppState, finish: &Arc<FinishEarly>) {
    if let Ok(mut slot) = state.restore_finish.lock() {
        *slot = Some(finish.clone());
    }
}

/// For a restore that reports on the on-screen card. The card has no buttons,
/// so it says that the switcher's shortcut finishes.
pub(crate) fn finish_from_card(app: &AppHandle, state: &AppState) -> Arc<FinishEarly> {
    let app = app.clone();
    let shortcut = state.config().app.switcher_hotkey.trim().to_string();
    Arc::new(FinishEarly::new(move |waiting: &[WaitingFor]| {
        if !waiting.is_empty() && !shortcut.is_empty() {
            let windows: Vec<&str> = waiting.iter().map(|w| w.windows.as_str()).collect();
            crate::overlay::show(
                &app,
                "saving",
                "Still waiting",
                // The shortcut first: long names are cut off at the end.
                &format!("Press {shortcut} to finish without {}", windows.join(", ")),
            );
        }
        crate::outside::waiting(&app, waiting);
    }))
}

/// Finish the running restore without the windows it is still waiting for.
/// Returns `false` if it isn't waiting for any. Everything in place stays.
#[tauri::command]
pub async fn finish_restore(state: State<'_, AppState>) -> CmdResult<bool> {
    finish_waiting(&state)
}

/// See [`finish_restore`].
pub(crate) fn finish_waiting(state: &AppState) -> CmdResult<bool> {
    let slot = state
        .restore_finish
        .lock()
        .map_err(|_| CommandError::new(ErrorCode::Internal, "restore state poisoned"))?;
    Ok(match slot.as_ref().filter(|f| f.is_waiting()) {
        Some(finish) => {
            finish.ask();
            true
        }
        None => false,
    })
}

/// Ask the running restore to stop. Returns `false` if none is running.
/// Applications already started are left open; nothing is ever force-closed.
#[tauri::command]
pub async fn cancel_restore(state: State<'_, AppState>) -> CmdResult<bool> {
    let slot = state
        .restore_cancel
        .lock()
        .map_err(|_| CommandError::new(ErrorCode::Internal, "restore state poisoned"))?;
    Ok(match slot.as_ref() {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            true
        }
        None => false,
    })
}

#[tauri::command]
pub async fn update_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace: String,
    name: String,
    description: Option<String>,
    // Leave out to keep the shortcut as it is; empty for none.
    hotkey: Option<String>,
) -> CmdResult<WorkspaceUpdate> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let id = db.find_context(&workspace)?.id;
        let old_hotkey = db.hotkey(id)?;
        // The shortcut first: if it can't be used, nothing is changed.
        if let Some(hotkey) = &hotkey {
            crate::hotkey::set_for_workspace(&app, &db, id, hotkey)?;
        }
        let out = cf_app::workspace::rename_workspace(
            &db,
            &workspace,
            &name,
            Some(description.as_deref()),
        )
        .inspect_err(|_| {
            if hotkey.is_some() {
                let old = old_hotkey.as_deref().unwrap_or_default();
                if let Err(e) = crate::hotkey::set_for_workspace(&app, &db, id, old) {
                    tracing::warn!("could not put the old shortcut back: {}", e.message);
                }
            }
        })?;
        tracing::info!("workspace edited from the app");
        Ok(WorkspaceUpdate {
            workspace: summarize(&db, &out.workspace)?,
            icon_error: out.icon_error,
        })
    })
    .await
}

/// Choose what happens to a workspace when you switch away from it or leave it.
#[tauri::command]
pub async fn set_save_mode(
    state: State<'_, AppState>,
    workspace: String,
    mode: SaveMode,
) -> CmdResult<WorkspaceSummary> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        db.set_save_mode(ctx.id, mode.into())?;
        summarize(&db, &ctx)
    })
    .await
}

/// The most recent restores of a workspace, newest first, with what went wrong.
#[tauri::command]
pub async fn list_restore_runs(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<Vec<RestoreRunEntry>> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let status = |s: &str| -> RestoreStatus {
            // Stored with `RestoreStatus::as_str`, which is its serde name.
            serde_json::from_value::<cf_core::RestoreStatus>(serde_json::Value::from(s))
                .map(Into::into)
                .unwrap_or(RestoreStatus::Failed)
        };
        Ok(db
            .recent_restore_runs(ctx.id, 10)?
            .into_iter()
            .map(|r| RestoreRunEntry {
                started_at: r.started_at.to_rfc3339(),
                version: r.version,
                overall: status(&r.overall_status),
                steps: r.steps as u32,
                problems: r
                    .problems
                    .into_iter()
                    .map(|(app, st, message)| RestoreProblem {
                        application_id: app,
                        status: status(&st),
                        message,
                    })
                    .collect(),
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn set_workspace_archived(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace: String,
    archived: bool,
) -> CmdResult<WorkspaceSummary> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        db.set_archived(ctx.id, archived)?;
        crate::hotkey::refresh(&app);
        summarize(&db, &db.find_context(&ctx.id.to_string())?)
    })
    .await
}

/// Permanently delete a workspace and all its snapshots, and (if asked) move
/// its desktop icons to the Recycle Bin. The UI asks first.
#[tauri::command]
pub async fn delete_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace: String,
    delete_shortcuts: Option<bool>,
) -> CmdResult<DeleteOutcome> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let out = cf_app::workspace::delete_workspace(
            &db,
            &path,
            &workspace,
            delete_shortcuts.unwrap_or(false),
        )?;
        tracing::info!(workspace = %out.workspace_name, "workspace deleted from the app");
        crate::hotkey::refresh(&app);
        Ok(DeleteOutcome {
            shortcuts_removed: out
                .shortcuts_removed
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            shortcut_error: out.shortcut_error,
        })
    })
    .await
}

/// Make restore (and the desktop icon) always use `version`; `None` goes back
/// to the latest snapshot.
#[tauri::command]
pub async fn set_pinned_version(
    state: State<'_, AppState>,
    workspace: String,
    version: Option<u32>,
) -> CmdResult<WorkspaceSummary> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        if let Some(v) = version {
            // Fail with "not found" now rather than at the next restore.
            db.get_snapshot(ctx.id, Some(v))?;
        }
        db.set_pinned_version(ctx.id, version)?;
        summarize(&db, &ctx)
    })
    .await
}

/// Permanently delete one snapshot. A pinned version is refused by storage.
#[tauri::command]
pub async fn delete_snapshot(
    state: State<'_, AppState>,
    workspace: String,
    version: u32,
) -> CmdResult<()> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        db.delete_snapshot(ctx.id, version)?;
        cf_app::pictures::tidy(&db);
        Ok(())
    })
    .await
}

/// The rule behind "Delete older versions": of the versions saved by hand only
/// the newest stays. Pinned ones, the newest automatic saves and the newest for
/// each set of screens stay whatever the rule says.
const DELETE_OLDER: RetentionPolicy = RetentionPolicy {
    keep_last: Some(1),
    max_age: None,
};

/// Which versions "Delete older versions" would delete, and which it keeps and
/// why. Changes nothing.
#[tauri::command]
pub async fn preview_delete_old_snapshots(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<OldVersions> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        Ok(db
            .retention_review(ctx.id, &DELETE_OLDER, Utc::now())?
            .into())
    })
    .await
}

/// Delete the older versions of a workspace the user was shown (`versions`, from
/// [`preview_delete_old_snapshots`]) and return the ones that were deleted. One
/// that has to be kept by now, such as one pinned since, stays.
#[tauri::command]
pub async fn delete_old_snapshots(
    state: State<'_, AppState>,
    workspace: String,
    versions: Vec<u32>,
) -> CmdResult<Vec<u32>> {
    let path = state.paths.db.clone();
    blocking(move || {
        let mut db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let deleted = db.prune_within(ctx.id, &DELETE_OLDER, Utc::now(), Some(&versions))?;
        cf_app::pictures::tidy(&db);
        Ok(deleted)
    })
    .await
}

/// Save a new version of a workspace without some apps, tabs, folders or
/// repositories. The version it starts from (default: the newest) is kept.
#[tauri::command]
pub async fn remove_from_workspace(
    state: State<'_, AppState>,
    workspace: String,
    version: Option<u32>,
    removals: Vec<RemovalDto>,
) -> CmdResult<RemovedOutcome> {
    let path = state.paths.db.clone();
    blocking(move || {
        let mut db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let what: Vec<cf_app::edit::Removal> = removals.into_iter().map(Into::into).collect();
        let done = cf_app::edit::remove_from_workspace(&mut db, ctx.id, version, &what)?;
        Ok(RemovedOutcome {
            version: done.version,
            from_version: done.from_version,
            note: done.note,
            pinned: done.pinned,
        })
    })
    .await
}

/// Everything the workspace could start or open, for the approval dialog.
#[tauri::command]
pub async fn get_trust_review(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<TrustReview> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        Ok(cf_app::trust::review(&db, &workspace)?.into())
    })
    .await
}

/// Approve an imported workspace for restoring. Only called from the approval
/// dialog, after the user has seen the list from [`get_trust_review`].
#[tauri::command]
pub async fn approve_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace: String,
    allow_network: Option<bool>,
) -> CmdResult<WorkspaceSummary> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        // A workspace that uses network paths needs the explicit second yes.
        cf_app::trust::approve(&db, &workspace, allow_network.unwrap_or(false))
            .map_err(|e| CommandError::new(ErrorCode::Conflict, format!("{e:#}")))?;
        tracing::info!(workspace = %ctx.name, "workspace approved from the app");
        crate::hotkey::refresh(&app);
        summarize(&db, &ctx)
    })
    .await
}

#[cfg(test)]
mod tests {
    /// Unticking every program but keeping a repository must save the
    /// repository alone, never "every program" (an empty `only` filter).
    #[test]
    fn a_repository_only_capture_saves_no_programs() {
        let git = |dir: &std::path::Path, args: &[&str]| {
            std::process::Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        if !git(&repo, &["init", "-q"]) {
            eprintln!("skipping: git not installed");
            return;
        }
        std::fs::write(repo.join("a.txt"), "1").unwrap();
        assert!(git(&repo, &["add", "a.txt"]));
        assert!(git(&repo, &["commit", "-q", "-m", "init"]));

        let db_path = dir.path().join("cf.db");
        cf_storage::Database::open(&db_path)
            .unwrap()
            .create_context("W", None)
            .unwrap();
        super::do_capture(
            &db_path,
            &cf_config::Config::default(),
            crate::dto::CaptureRequest {
                workspace: "W".into(),
                note: None,
                unminimize: None,
                only: Some(Vec::new()),
                repos: Some(vec![repo.to_string_lossy().into_owned()]),
                include_windows: None,
                without_windows: None,
            },
        )
        .unwrap();
        let db = cf_storage::Database::open(&db_path).unwrap();
        let ctx = db.find_context("W").unwrap();
        let snap = db.get_snapshot(ctx.id, None).unwrap();
        assert!(
            snap.payload.applications.is_empty(),
            "no program was chosen"
        );
        assert_eq!(snap.payload.git.len(), 1);
    }

    #[test]
    fn put_windows_back_uses_service_path_for_active_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("cf.db");
        let cfg_path = dir.path().join("config.toml");
        let mut db = cf_storage::Database::open(&db_path).unwrap();

        // No active workspace -> conflict.
        let err = super::do_put_windows_back(&db_path, &cfg_path).unwrap_err();
        assert_eq!(err.code, crate::error::ErrorCode::Conflict);

        let ws = db.create_context("Desk", None).unwrap();
        db.create_snapshot(
            ws.id,
            cf_core::SnapshotPayload::default(),
            cf_core::CaptureStatus::Complete,
        )
        .unwrap();
        db.set_active_context(Some(ws.id)).unwrap();

        // Untrusted active workspace -> refused by service path.
        db.set_trusted(ws.id, false).unwrap();
        assert!(super::do_put_windows_back(&db_path, &cfg_path).is_err());

        // Approved active workspace -> succeeds with 0 moved windows and leaves
        // active workspace and snapshot history untouched.
        db.set_trusted(ws.id, true).unwrap();
        let report = super::do_put_windows_back(&db_path, &cfg_path).unwrap();
        assert_eq!(report.workspace, "Desk");
        assert_eq!(report.version, 1);
        assert_eq!(report.moved_windows, 0);
        assert!(report.problems.is_empty());
        assert_eq!(db.active_context().unwrap(), Some(ws.id));
        assert_eq!(db.list_snapshots(ws.id).unwrap().len(), 1);
    }
}
