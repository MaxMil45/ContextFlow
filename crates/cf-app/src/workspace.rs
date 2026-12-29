//! Shared workspace workflows used by both the desktop app and the CLI so
//! neither front end can drift on validation, locking, trust checks, or side effects.

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::Utc;

use cf_config::Config;
use cf_core::{ApplicationState, CleanupConfig, Context, ContextId, Snapshot, SnapshotPayload};
use cf_storage::{Database, StorageError};

use crate::capture::{self, CaptureOptions};
use crate::put_away::{self, OtherWindows};
use crate::session;

/// Returned when a capture found nothing to save and `allow_empty` was false.
#[derive(Debug, Clone)]
pub struct EmptyCapture {
    pub message: String,
    pub cli_reason: &'static str,
    pub missing_only: Vec<NotSaved>,
}

/// A program asked for by name of which nothing was saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotSaved {
    pub app: String,
    pub why: WhyNotSaved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNotSaved {
    NotOpen,
    /// Open, but the user's own rules leave its windows out.
    Excluded,
    /// Open, but its windows belong to another workspace.
    OtherWorkspace,
}

/// The programs of `only` that are not in `saved`, and why.
fn not_saved(
    only: &[String],
    saved: &[ApplicationState],
    excluded: &[String],
    others: &[put_away::Other],
) -> Vec<NotSaved> {
    (only.iter())
        .filter(|o| !saved.iter().any(|a| &a.application_id == *o))
        .map(|o| NotSaved {
            app: o.clone(),
            why: if others.iter().any(|w| &w.window.2 == o) {
                WhyNotSaved::OtherWorkspace
            } else if excluded.contains(o) {
                WhyNotSaved::Excluded
            } else {
                WhyNotSaved::NotOpen
            },
        })
        .collect()
}

/// What to say when none of the programs asked for could be saved, in the app
/// and on the command line.
fn none_of_these(missing: &[NotSaved]) -> (&'static str, &'static str) {
    let all = |why| missing.iter().all(|m| m.why == why);
    if all(WhyNotSaved::NotOpen) {
        (
            "None of the programs you picked are open any more, so nothing was saved.",
            "none of the programs given with --only is open",
        )
    } else if all(WhyNotSaved::OtherWorkspace) {
        (
            "The windows of the programs you picked belong to other workspaces, so nothing was saved.",
            "the windows of the programs given with --only belong to other workspaces (--include-other-workspaces saves them too)",
        )
    } else if all(WhyNotSaved::Excluded) {
        (
            "Your settings leave out the programs you picked, so nothing was saved.",
            "your settings leave out the programs given with --only",
        )
    } else {
        (
            "None of the programs you picked could be saved, so nothing was saved.",
            "none of the programs given with --only could be saved",
        )
    }
}

impl std::fmt::Display for EmptyCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for EmptyCapture {}

/// Normalize a program/process name into its canonical lowercase stem without `.exe`.
///
/// ` Code.EXE ` -> `code`, `discord` -> `discord`.
pub fn normalize_process_stem(name: &str) -> String {
    let trimmed = name.trim().to_lowercase();
    trimmed
        .strip_suffix(".exe")
        .unwrap_or(&trimmed)
        .trim()
        .to_string()
}

/// Normalize a list of application names (`Code.exe`, ` CODE `) into application ids.
pub fn normalize_app_names(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .map(|n| normalize_process_stem(&n))
        .filter(|n| !n.is_empty())
        .collect()
}

/// What [`capture_and_save`] is asked to capture.
#[derive(Debug, Clone)]
pub struct CaptureSaveRequest {
    pub workspace: String,
    /// `None` = capture all open programs; `Some(empty)` = capture no programs
    /// (repositories only); `Some(names)` = capture only those programs.
    pub only: Option<Vec<String>>,
    /// `None` = reuse the previous snapshot's repositories (when trusted);
    /// `Some(repos)` = inspect these repositories instead.
    pub repos: Option<Vec<PathBuf>>,
    pub note: Option<String>,
    pub unminimize: bool,
    pub dry_run: bool,
    pub allow_empty: bool,
    /// Windows that belong to another workspace (see [`crate::put_away`]).
    pub other_windows: OtherWindows,
    /// Windows unticked one by one ([`put_away::key`]): not saved.
    pub without_windows: Vec<String>,
}

/// The result of [`capture_and_save`].
pub struct CaptureSaveOutcome {
    pub context: Context,
    /// Saved snapshot (`None` on `dry_run`).
    pub snapshot: Option<Snapshot>,
    /// Captured payload when `dry_run` is true (`None` when saved, since `snapshot` holds it).
    dry_run_payload: Option<SnapshotPayload>,
    pub identical_to_previous: bool,
    pub warnings: Vec<String>,
    pub excluded_windows: usize,
    pub minimized_windows: usize,
    /// Windows not saved because they belong to another workspace.
    pub left_out_windows: usize,
    pub browser_tabs: Vec<(String, usize, usize)>,
    /// Set when a pinned version differs from the newly saved version.
    pub pinned_version: Option<u32>,
    pub auto_pruned: Vec<u32>,
    /// Programs asked for by name of which nothing was saved.
    pub not_saved: Vec<NotSaved>,
    /// Set when this save is what put you in the workspace.
    pub entered: Option<EnteredBySave>,
}

/// A save put you in its workspace (see [`enter_saved`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnteredBySave {
    pub workspace: String,
    /// The workspace you were in, and its newest version if it has one.
    pub left: Option<(String, Option<u32>)>,
}

impl std::fmt::Display for EnteredBySave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "You are now in “{}”.", self.workspace)?;
        match &self.left {
            Some((left, Some(v))) => write!(f, " “{left}” keeps its last save (v{v})."),
            Some((left, None)) => write!(f, " “{left}” has nothing saved yet."),
            None => Ok(()),
        }
    }
}

impl CaptureSaveOutcome {
    /// The captured snapshot payload (whether saved or dry-run).
    pub fn payload(&self) -> &SnapshotPayload {
        if let Some(snap) = &self.snapshot {
            &snap.payload
        } else {
            self.dry_run_payload
                .as_ref()
                .expect("either snapshot or dry_run_payload is populated")
        }
    }
}

fn latest_snapshot(db: &Database, id: ContextId) -> Result<Option<Snapshot>> {
    match db.get_snapshot(id, None) {
        Ok(s) => Ok(Some(s)),
        Err(StorageError::NotFound(_)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Capture the live desktop into `req.workspace`, acquiring [`session::CAPTURE_LOCK`]
/// so manual and CLI captures never overlap with a restore or another capture.
pub fn capture_and_save(
    db: &mut Database,
    cfg: &Config,
    req: CaptureSaveRequest,
) -> Result<CaptureSaveOutcome> {
    let _guard = session::acquire_capture_lock()?;
    capture_and_save_locked(db, cfg, req, &_guard)
}

/// Same as [`capture_and_save`] when the caller already holds the capture lock
/// from [`session::background_capture`].
pub fn capture_and_save_locked(
    db: &mut Database,
    cfg: &Config,
    req: CaptureSaveRequest,
    _lock: &cf_windows::InstanceLock,
) -> Result<CaptureSaveOutcome> {
    let ctx = db.find_context(&req.workspace)?;
    let trusted = db.is_trusted(ctx.id)?;
    let previous = latest_snapshot(db, ctx.id)?;

    // Repositories: explicit choice, else reuse previous snapshot's repos (only when trusted).
    let repos: Vec<PathBuf> = match req.repos {
        Some(chosen) => chosen,
        None if trusted => previous
            .iter()
            .flat_map(|p| p.payload.git.iter())
            .map(|g| PathBuf::from(&g.repository_path))
            .collect(),
        None => Vec::new(),
    };

    let only_explicit = req.only.is_some();
    let only = req.only.map(normalize_app_names).unwrap_or_default();
    // The programs of windows picked from another workspace are captured too;
    // `leave_out_others` takes their other windows out again.
    let picked = req.other_windows.picked_apps();
    let no_programs_chosen = only_explicit && only.is_empty() && picked.is_empty();
    let capture_only: Vec<String> = if only_explicit {
        only.iter().cloned().chain(picked).collect()
    } else {
        Vec::new()
    };

    let notes: Vec<String> = req
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .into_iter()
        .collect();

    let defaults = CaptureOptions::from_config(cfg, &repos, notes);
    let include_windows = defaults.include_windows;
    let mut result = capture::capture(CaptureOptions {
        only: &capture_only,
        unminimize: req.unminimize,
        include_windows: include_windows && !no_programs_chosen,
        ..defaults
    });

    // Without the list of open windows, an "empty" desk can't be told from one
    // that couldn't be seen: saving it would hide the last good layout.
    if result.windows_failed && !req.allow_empty {
        return Err(StorageError::Conflict(
            "The open windows could not be listed, so nothing was saved. Try again in a moment."
                .into(),
        )
        .into());
    }

    let open = put_away::open_now();
    let sorted = put_away::leave_out_others(
        db,
        ctx.id,
        &mut result,
        &open,
        &req.other_windows,
        only_explicit.then_some(only.as_slice()),
        &req.without_windows,
    );

    // Still record monitors on repo-only / no-windows captures when window capture
    // is enabled in config, so display-matching does not pass over this snapshot.
    if no_programs_chosen && include_windows {
        result.payload.monitors = cf_windows::enumerate_monitors().unwrap_or_default();
    }

    // Only what this capture found counts towards "something to save"; stale
    // uninspected repositories carried over below must not mask an empty capture.
    let found_nothing = result.payload.applications.is_empty() && result.payload.git.is_empty();
    capture::keep_uninspected_repos(&mut result, previous.as_ref().map(|p| &p.payload));

    let missing_only = not_saved(
        &only,
        &result.payload.applications,
        &result.excluded_apps,
        &sorted.others,
    );
    if found_nothing && !req.allow_empty {
        let (message, cli_reason) = if !missing_only.is_empty() {
            none_of_these(&missing_only)
        } else if !sorted.others.is_empty() {
            (
                "The only windows open belong to other workspaces, so nothing was saved.",
                "the only windows open belong to other workspaces (--include-other-workspaces saves them too)",
            )
        } else if no_programs_chosen && repos.is_empty() {
            (
                "choose at least one program or repository to save",
                "without windows no programs are saved, and no --repo was given",
            )
        } else if no_programs_chosen || !include_windows {
            (
                "Nothing is open to save, so nothing was saved.",
                "without windows no programs are saved, and no --repo was given",
            )
        } else if result.excluded_windows > 0 {
            (
                "Your settings leave out every window that is open, so nothing was saved.",
                "your settings leave out every window that is open",
            )
        } else {
            (
                "Nothing is open to save, so nothing was saved.",
                "no programs are open",
            )
        };
        return Err(EmptyCapture {
            message: message.into(),
            cli_reason,
            missing_only,
        }
        .into());
    }

    if req.dry_run {
        return Ok(CaptureSaveOutcome {
            context: ctx,
            snapshot: None,
            dry_run_payload: Some(result.payload),
            identical_to_previous: false,
            warnings: result.warnings,
            excluded_windows: result.excluded_windows,
            minimized_windows: result.minimized_windows,
            left_out_windows: sorted.others.len(),
            browser_tabs: result.browser_tabs,
            pinned_version: None,
            auto_pruned: Vec::new(),
            not_saved: missing_only,
            entered: None,
        });
    }

    let snap = db.create_snapshot(ctx.id, result.payload, result.status)?;
    crate::same_windows::remember(db, snap.id, &result.window_ids);
    crate::pictures::take(db, cfg, &snap, &result.window_ids, &result.no_picture);
    crate::missing::forget(db, ctx.id);
    let identical = previous.as_ref().is_some_and(|p| p.hash == snap.hash);

    let entered = enter_saved(db, &ctx, &snap, &sorted, &open)?;

    let auto_pruned = if cfg.retention.auto_prune {
        let policy = crate::maintenance::retention_policy(cfg).unwrap_or_default();
        db.prune(ctx.id, &policy, Utc::now())?
    } else {
        Vec::new()
    };
    crate::pictures::tidy(db);

    let pinned_version = db.pinned_version(ctx.id)?.filter(|v| *v != snap.version);

    Ok(CaptureSaveOutcome {
        context: ctx,
        snapshot: Some(snap),
        dry_run_payload: None,
        identical_to_previous: identical,
        warnings: result.warnings,
        excluded_windows: result.excluded_windows,
        minimized_windows: result.minimized_windows,
        left_out_windows: sorted.others.len(),
        browser_tabs: result.browser_tabs,
        pinned_version,
        auto_pruned,
        not_saved: missing_only,
        entered,
    })
}

/// After a save you asked for: the desk is now `ctx`'s, so you are in `ctx`,
/// whether it is new or had versions before. If you stayed in the workspace you
/// were in, its next automatic save would put this desk over its own.
///
/// That workspace is not saved here (what is open is no longer its desk) and
/// keeps its newest version. This is not a switch: no Focus rules, no start or
/// stop commands, and no window is touched.
///
/// A save without any program (repositories only, or empty) says nothing about
/// the desk, so it only counts when you are in no workspace.
fn enter_saved(
    db: &Database,
    ctx: &Context,
    saved: &Snapshot,
    sorted: &put_away::Sorted,
    open: &[put_away::Open],
) -> Result<Option<EnteredBySave>> {
    let (kept, unticked) = (&sorted.kept, &sorted.unticked);
    let was_in = db.active_context()?;
    if was_in == Some(ctx.id) {
        put_away::adopt(db, ctx.id, kept, unticked, open, false, None);
        return Ok(None);
    }
    if was_in.is_some() && saved.payload.applications.is_empty() {
        return Ok(None);
    }
    let left = match was_in {
        Some(prev) => latest_snapshot(db, prev).unwrap_or_default(),
        None => None,
    };
    db.set_active_context(Some(ctx.id))?;
    // Read before `adopt` replaces the record of the windows open on entry.
    let left_desk = left.as_ref().map(|s| put_away::Left {
        workspace: s.context_id,
        saved: s.payload.clone(),
        not_its_own: crate::autosave::open_on_entry(db, s.context_id),
    });
    put_away::adopt(db, ctx.id, kept, unticked, open, true, left_desk.as_ref());
    // The history of where you were. A failure costs only that.
    let _ = crate::park::resumed(db, ctx.id);
    if was_in.is_some() {
        let _ = db.record_event(
            cf_storage::EventKind::Switch,
            Some(ctx.id),
            was_in,
            Some(saved.version),
            None,
        );
    }
    Ok(Some(EnteredBySave {
        workspace: ctx.name.clone(),
        left: was_in
            .and_then(|p| db.find_context(&p.to_string()).ok())
            .map(|p| {
                // Not from `left`: a damaged version is still a version.
                let newest = db.newest_version(p.id).unwrap_or_default();
                (p.name, newest)
            }),
    }))
}

/// Result of [`rename_workspace`].
pub struct RenameOutcome {
    pub previous_name: String,
    pub workspace: Context,
    /// Set if renaming the workspace succeeded in the DB, but updating its desktop `.lnk` failed.
    pub icon_error: Option<String>,
}

/// Rename a workspace (and optionally update its description), keeping desktop
/// shortcuts in sync across both the desktop app and the CLI.
pub fn rename_workspace(
    db: &Database,
    workspace: &str,
    new_name: &str,
    description: Option<Option<&str>>,
) -> Result<RenameOutcome> {
    let ctx = db.find_context(workspace)?;
    let previous_name = ctx.name.clone();
    let trimmed = new_name.trim();
    let mut icon_error = None;
    let mut updated = ctx.clone();

    if trimmed != ctx.name {
        updated = db.rename_context(ctx.id, trimmed)?;
        if let Err(e) =
            crate::shortcut::rename_for_workspace(&ctx.id.to_string(), &ctx.name, &updated.name)
        {
            tracing::warn!("desktop icon not renamed: {e:#}");
            icon_error = Some(format!("{e:#}"));
        }
    }
    if let Some(desc) = description {
        updated = db.set_description(ctx.id, desc)?;
    }

    Ok(RenameOutcome {
        previous_name,
        workspace: updated,
        icon_error,
    })
}

/// Result of [`delete_workspace`].
pub struct DeleteWorkspaceOutcome {
    pub workspace_name: String,
    pub snapshot_count: usize,
    pub shortcuts_removed: Vec<PathBuf>,
    pub shortcut_error: Option<String>,
}

/// Permanently delete a workspace, clear its custom icon, and optionally move
/// its desktop shortcuts to the Recycle Bin.
pub fn delete_workspace(
    db: &Database,
    db_path: &Path,
    workspace: &str,
    delete_shortcuts: bool,
) -> Result<DeleteWorkspaceOutcome> {
    let ctx = db.find_context(workspace)?;
    let snapshot_count = db.list_snapshots(ctx.id)?.len();
    let id = ctx.id.to_string();

    db.delete_context(ctx.id)?;
    crate::icons::clear_custom_icon(&crate::icons::icon_dir(db_path), &id);
    crate::pictures::tidy(db);

    let (shortcuts_removed, shortcut_error) = if delete_shortcuts {
        match crate::shortcut::recycle_for_workspace(&id, None) {
            Ok(removed) => (removed, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        }
    } else {
        (Vec::new(), None)
    };

    Ok(DeleteWorkspaceOutcome {
        workspace_name: ctx.name,
        snapshot_count,
        shortcuts_removed,
        shortcut_error,
    })
}

/// Validate and save a workspace's cleanup rules. Refuses unapproved imported
/// workspaces and critical protected system programs.
pub fn save_cleanup_config(
    db: &Database,
    workspace: &str,
    config: CleanupConfig,
) -> Result<CleanupConfig> {
    let ctx = db.find_context(workspace)?;
    if !db.is_trusted(ctx.id)? {
        return Err(StorageError::Conflict(
            "approve this imported workspace before setting its focus rules".into(),
        )
        .into());
    }
    for t in config.on_enter.iter().chain(&config.on_exit) {
        let name = cf_core::cleanup::normalize_process_name(&t.process)
            .map_err(|e| StorageError::Conflict(e.to_string()))?;
        if let Some(reason) = cf_cleanup::protected_reason(&format!("{name}.exe"), None) {
            return Err(StorageError::Conflict(format!(
                "'{name}' can't be closed by a workspace: {reason}"
            ))
            .into());
        }
    }
    Ok(db.set_cleanup_config(ctx.id, config)?)
}

/// Target for [`compare_snapshots`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareTarget {
    /// Compare against a saved snapshot version (`None` = latest).
    Snapshot(Option<u32>),
    /// Compare against the live desktop right now.
    Live,
}

/// Result of [`compare_snapshots`].
pub struct CompareOutcome {
    pub workspace: Context,
    pub from_version: u32,
    pub to_version: Option<u32>,
    pub report: cf_diff::DiffReport,
}

/// Compare snapshot `from` of `workspace` against either another snapshot or
/// the live desktop, shared by both the desktop app and the CLI so trust checks
/// for Git repositories and live capture options stay identical.
pub fn compare_snapshots(
    db: &Database,
    cfg: &Config,
    workspace: &str,
    from: u32,
    target: CompareTarget,
) -> Result<CompareOutcome> {
    let ctx = db.find_context(workspace)?;
    let base = db.get_snapshot(ctx.id, Some(from))?;
    let (to_version, after) = match target {
        CompareTarget::Snapshot(v) => {
            let other = db.get_snapshot(ctx.id, v)?;
            if other.version == from {
                return Err(StorageError::Conflict(format!(
                    "choose two different versions to compare (both are v{from})"
                ))
                .into());
            }
            (Some(other.version), other.payload)
        }
        CompareTarget::Live => {
            let repos: Vec<PathBuf> = if db.is_trusted(ctx.id)? {
                base.payload
                    .git
                    .iter()
                    .map(|g| PathBuf::from(&g.repository_path))
                    .collect()
            } else {
                Vec::new()
            };
            let notes = latest_snapshot(db, ctx.id)?
                .map(|s| s.payload.notes)
                .unwrap_or_default();
            let live = capture::capture(CaptureOptions::from_config(cfg, &repos, notes));
            (None, live.payload)
        }
    };
    let report = cf_diff::diff(&base.payload, &after);
    Ok(CompareOutcome {
        workspace: ctx,
        from_version: from,
        to_version,
        report,
    })
}

/// Parameters for [`create_workspace_shortcut`].
pub struct CreateShortcutRequest<'a> {
    pub workspace: &'a str,
    pub display_name: Option<&'a str>,
    pub folder: Option<&'a Path>,
    pub db_path: &'a Path,
    pub db_arg: Option<&'a Path>,
    pub config_arg: Option<&'a Path>,
    pub overwrite: bool,
}

/// Result of [`create_workspace_shortcut`].
pub struct CreateShortcutOutcome {
    pub workspace: Context,
    pub path: PathBuf,
}

/// Create a desktop shortcut for a workspace that already has at least one
/// snapshot, using its saved custom icon if one exists.
pub fn create_workspace_shortcut(
    db: &Database,
    req: &CreateShortcutRequest<'_>,
) -> Result<CreateShortcutOutcome> {
    let ctx = db.find_context(req.workspace)?;
    if latest_snapshot(db, ctx.id)?.is_none() {
        return Err(StorageError::Conflict(format!(
            "'{}' has no snapshot yet; capture it first",
            ctx.name
        ))
        .into());
    }
    let id = ctx.id.to_string();
    let icon = crate::icons::custom_icon(&crate::icons::icon_dir(req.db_path), &id);
    let display_name = req.display_name.unwrap_or(&ctx.name);
    let path = crate::shortcut::create(&crate::shortcut::ShortcutSpec {
        workspace_id: &id,
        display_name,
        folder: req.folder,
        db: req.db_arg,
        config: req.config_arg,
        overwrite: req.overwrite,
        icon: icon.as_deref(),
    })?;
    Ok(CreateShortcutOutcome {
        workspace: ctx,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_was_not_saved_says_why() {
        use WhyNotSaved::*;
        let other = |app: &str| put_away::Other {
            window: (1, 2, app.into()),
            title: "Notes".into(),
            workspace: "Other".into(),
        };
        let only: Vec<String> = ["gone", "hidden", "elsewhere"].map(String::from).into();
        let found = not_saved(&only, &[], &["hidden".into()], &[other("elsewhere")]);
        let whys: Vec<_> = found.iter().map(|n| (n.app.as_str(), n.why)).collect();
        assert_eq!(
            whys,
            [
                ("gone", NotOpen),
                ("hidden", Excluded),
                ("elsewhere", OtherWorkspace)
            ]
        );
        assert!(not_saved(&[], &[], &["hidden".into()], &[]).is_empty());

        // Only says "open" of programs that really aren't.
        assert!(none_of_these(&found[..1]).1.contains("is open"));
        assert!(none_of_these(&found[1..2]).0.contains("Your settings"));
        assert!(none_of_these(&found[2..]).0.contains("other workspaces"));
        assert!(none_of_these(&found).0.contains("could be saved"));
    }

    use crate::session::RestoreBusy;
    use cf_core::{CleanupTarget, CloseMode};

    #[test]
    fn process_stem_and_app_names_are_normalized() {
        assert_eq!(normalize_process_stem(" Code.EXE "), "code");
        assert_eq!(normalize_process_stem("discord"), "discord");
        assert_eq!(
            normalize_app_names(vec![
                " Code.EXE ".into(),
                "  ".into(),
                "chrome.exe".into(),
                "wt".into(),
            ]),
            vec!["code", "chrome", "wt"]
        );
    }

    #[test]
    fn save_cleanup_config_refuses_untrusted_and_protected_programs() {
        let db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        db.set_trusted(ctx.id, false).unwrap();

        let valid = CleanupConfig {
            on_enter: vec![CleanupTarget {
                process: "discord".into(),
                mode: CloseMode::Graceful,
            }],
            on_exit: Vec::new(),
        };
        let err = save_cleanup_config(&db, "Imported", valid.clone()).unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<StorageError>(),
                Some(StorageError::Conflict(_))
            ),
            "untrusted workspace must be rejected: {err:#}"
        );

        db.set_trusted(ctx.id, true).unwrap();
        let protected = CleanupConfig {
            on_enter: vec![CleanupTarget {
                process: "csrss".into(),
                mode: CloseMode::Force,
            }],
            on_exit: Vec::new(),
        };
        let err = save_cleanup_config(&db, "Imported", protected).unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<StorageError>(),
                Some(StorageError::Conflict(_))
            ),
            "protected program must be rejected: {err:#}"
        );

        let saved = save_cleanup_config(&db, "Imported", valid).unwrap();
        assert_eq!(saved.on_enter.len(), 1);
        assert_eq!(saved.on_enter[0].process, "discord");
    }

    #[test]
    fn rename_workspace_trims_and_updates_description() {
        let db = Database::open_in_memory().unwrap();
        db.create_context("Old", None).unwrap();
        let out = rename_workspace(&db, "Old", "  New Name  ", Some(Some("notes"))).unwrap();
        assert_eq!(out.previous_name, "Old");
        assert_eq!(out.workspace.name, "New Name");
        assert_eq!(out.workspace.description.as_deref(), Some("notes"));
    }

    #[cfg(windows)]
    #[test]
    fn capture_and_save_refuses_when_restore_lock_is_held() {
        let Some(_held) = cf_windows::try_lock_instance(session::RESTORE_LOCK).unwrap() else {
            return;
        };
        let mut db = Database::open_in_memory().unwrap();
        db.create_context("W", None).unwrap();
        let err = match capture_and_save(
            &mut db,
            &Config::default(),
            CaptureSaveRequest {
                workspace: "W".into(),
                only: Some(Vec::new()),
                repos: None,
                note: None,
                unminimize: false,
                dry_run: false,
                allow_empty: true,
                other_windows: OtherWindows::LeaveOut,
                without_windows: Vec::new(),
            },
        ) {
            Ok(_) => panic!("capture_and_save must fail while RESTORE_LOCK is held"),
            Err(e) => e,
        };
        assert!(
            err.downcast_ref::<RestoreBusy>().is_some(),
            "expected RestoreBusy, got: {err:#}"
        );
    }

    #[test]
    fn capture_and_save_activates_first_workspace_and_records_monitors_on_repo_only() {
        let git = |dir: &std::path::Path, args: &[&str]| {
            std::process::Command::new("git")
                .args(["-c", "core.fsmonitor=false"])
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
            return;
        }
        std::fs::write(repo.join("a.txt"), "1").unwrap();
        assert!(git(&repo, &["add", "a.txt"]));
        assert!(git(&repo, &["commit", "-q", "-m", "init"]));

        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("RepoOnly", None).unwrap();
        assert_eq!(db.active_context().unwrap(), None);

        let out = match capture_and_save(
            &mut db,
            &Config::default(),
            CaptureSaveRequest {
                workspace: "RepoOnly".into(),
                only: Some(Vec::new()),
                repos: Some(vec![repo]),
                note: Some("  initial  ".into()),
                unminimize: false,
                dry_run: false,
                allow_empty: false,
                other_windows: OtherWindows::LeaveOut,
                without_windows: Vec::new(),
            },
        ) {
            Ok(out) => out,
            Err(e) if e.downcast_ref::<RestoreBusy>().is_some() => return,
            Err(e) => panic!("unexpected error: {e:#}"),
        };
        let snap = out.snapshot.expect("saved snapshot");
        assert!(snap.payload.applications.is_empty());
        assert_eq!(snap.payload.git.len(), 1);
        assert_eq!(snap.payload.notes, vec!["initial"]);
        assert_eq!(
            db.active_context().unwrap(),
            Some(ctx.id),
            "first-run capture activates the workspace"
        );
    }

    /// A desk with one window per (handle, program), as a snapshot, a capture
    /// and the list of open windows.
    fn desk(windows: &[(isize, &str)]) -> (capture::CaptureResult, Vec<put_away::Open>) {
        let mut payload = SnapshotPayload::default();
        let mut open = Vec::new();
        for (hwnd, app) in windows {
            payload.applications.push(cf_core::ApplicationState {
                application_id: (*app).into(),
                executable_path: format!("C:\\{app}.exe"),
                launch_arguments: Vec::new(),
                working_directory: None,
                adapter_id: None,
                adapter_state: serde_json::Value::Null,
            });
            payload.windows.push(cf_core::WindowState {
                application_id: (*app).into(),
                title: (*app).into(),
                window_class: None,
                monitor_id: None,
                rect: cf_core::Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                display_state: cf_core::DisplayState::Normal,
                process_group: None,
            });
            open.push(put_away::Open {
                id: (*hwnd, *hwnd as u32, (*app).into()),
                title: (*app).into(),
                state: cf_core::DisplayState::Normal,
            });
        }
        let captured = capture::CaptureResult {
            payload,
            status: cf_core::CaptureStatus::Complete,
            warnings: Vec::new(),
            browser_tabs: Vec::new(),
            excluded_windows: 0,
            excluded_apps: Vec::new(),
            minimized_windows: 0,
            window_ids: windows.iter().map(|(h, _)| (*h, *h as u32)).collect(),
            windows_failed: false,
            failed_repos: Vec::new(),
            unread_browsers: Vec::new(),
            unread_profiles: Vec::new(),
            no_picture: Vec::new(),
        };
        (captured, open)
    }

    /// The part of a manual save after the capture, with everything ticked
    /// except the windows in `unticked`.
    fn save_desk(
        db: &mut Database,
        ctx: &Context,
        windows: &[(isize, &str)],
        unticked: &[(isize, &str)],
    ) -> Option<EnteredBySave> {
        let all: Vec<_> = windows.iter().chain(unticked).copied().collect();
        let (ticked, _) = desk(windows);
        let (_, open) = desk(&all);
        let kept: Vec<crate::autosave::OpenWindow> =
            open[..windows.len()].iter().map(|w| w.id.clone()).collect();
        let snap = db
            .create_snapshot(ctx.id, ticked.payload, ticked.status)
            .unwrap();
        let sorted = put_away::Sorted {
            others: Vec::new(),
            kept,
            unticked: Vec::new(),
        };
        enter_saved(db, ctx, &snap, &sorted, &open).unwrap()
    }

    fn programs(db: &Database, ctx: &Context) -> (u32, Vec<String>) {
        let s = db.get_snapshot(ctx.id, None).unwrap();
        let apps = s.payload.applications.into_iter();
        (s.version, apps.map(|a| a.application_id).collect())
    }

    /// Rearrange the desk while in A, save it as B, switch away: the desk must
    /// go to B, and A must keep what it had. The same for a B with versions.
    #[test]
    fn saving_the_desk_as_another_workspace_never_lands_in_the_one_you_were_in() {
        for b_has_versions in [false, true] {
            let mut db = Database::open_in_memory().unwrap();
            let a = db.create_context("A", None).unwrap();
            let b = db.create_context("B", None).unwrap();
            // Would run if a save counted as a switch.
            db.set_trusted(a.id, true).unwrap();
            db.set_trusted(b.id, true).unwrap();
            if b_has_versions {
                let (old, _) = desk(&[(8, "excel")]);
                db.create_snapshot(b.id, old.payload, old.status).unwrap();
            }
            let first = save_desk(&mut db, &a, &[(1, "chrome"), (2, "code")], &[]).unwrap();
            assert_eq!(first.to_string(), "You are now in “A”.");

            // Chrome stays for B, code is A's and unticked, word is new.
            let now = [(1, "chrome"), (3, "word")];
            let entered = save_desk(&mut db, &b, &now, &[(2, "code")]).unwrap();
            assert_eq!(
                entered.to_string(),
                "You are now in “B”. “A” keeps its last save (v1)."
            );
            assert_eq!(db.active_context().unwrap(), Some(b.id));
            let of_a = put_away::windows_of(&db, a.id);
            assert_eq!(of_a.iter().map(|w| w.0).collect::<Vec<_>>(), [2]);

            // The next switch, to A, saves what is open now first.
            let (captured, _) = desk(&[(1, "chrome"), (2, "code"), (3, "word"), (4, "notes")]);
            let saved = crate::autosave::save_active_with(
                &mut db,
                &Config::default(),
                Some(a.id),
                None,
                Utc::now(),
                Some(captured),
                &mut |_| {},
            );
            assert_eq!(saved.from.as_deref(), Some("B"));
            assert!(saved.saved_version.is_some());
            assert_eq!(programs(&db, &b).1, ["chrome", "word", "notes"]);
            assert_eq!(programs(&db, &a), (1, vec!["chrome".into(), "code".into()]));
        }
    }

    #[test]
    fn a_save_without_programs_or_into_the_same_workspace_enters_nothing() {
        let mut db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap();
        let b = db.create_context("B", None).unwrap();
        save_desk(&mut db, &a, &[(1, "code")], &[]).unwrap();
        assert_eq!(
            save_desk(&mut db, &a, &[(1, "code"), (2, "word")], &[]),
            None
        );
        assert_eq!(save_desk(&mut db, &b, &[], &[(1, "code")]), None);
        assert_eq!(db.active_context().unwrap(), Some(a.id));
    }

    #[test]
    fn compare_snapshots_diffs_two_versions_and_rejects_same_version() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("DiffWs", None).unwrap();
        let mut p1 = SnapshotPayload::default();
        p1.notes.push("before".into());
        let mut p2 = SnapshotPayload::default();
        p2.notes.push("after".into());
        db.create_snapshot(ctx.id, p1, cf_core::CaptureStatus::Complete)
            .unwrap();
        db.create_snapshot(ctx.id, p2, cf_core::CaptureStatus::Complete)
            .unwrap();

        let cfg = Config::default();
        let out =
            compare_snapshots(&db, &cfg, "DiffWs", 1, CompareTarget::Snapshot(Some(2))).unwrap();
        assert_eq!(out.from_version, 1);
        assert_eq!(out.to_version, Some(2));
        assert!(!out.report.is_empty());
        assert!(out.report.notes.is_some());

        let err = compare_snapshots(&db, &cfg, "DiffWs", 2, CompareTarget::Snapshot(Some(2)))
            .err()
            .expect("comparing a snapshot with itself must fail");
        assert!(
            matches!(
                err.downcast_ref::<StorageError>(),
                Some(StorageError::Conflict(_))
            ),
            "{err:#}"
        );
    }

    #[test]
    fn create_workspace_shortcut_requires_at_least_one_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("cf.db");
        let db = Database::open(&db_path).unwrap();
        db.create_context("EmptyWs", None).unwrap();

        let err = create_workspace_shortcut(
            &db,
            &CreateShortcutRequest {
                workspace: "EmptyWs",
                display_name: None,
                folder: Some(dir.path()),
                db_path: &db_path,
                db_arg: None,
                config_arg: None,
                overwrite: false,
            },
        )
        .err()
        .expect("creating a shortcut without a snapshot must fail");
        assert!(
            matches!(
                err.downcast_ref::<StorageError>(),
                Some(StorageError::Conflict(_))
            ),
            "{err:#}"
        );
    }
}
