//! Quick capture: a global key combination (default `Ctrl+Alt+X`) saves the
//! active workspace from anywhere, with no window in the way, like a screen-
//! clipping shortcut. A notification says what was saved.
//!
//! The switcher's shortcut and the ones that open a single workspace are set up
//! here too, so that every clash is found in one place.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use cf_core::{Context, ContextId};
use cf_storage::Database;

use crate::commands::capture_report_from;
use crate::error::{CmdResult, CommandError, ErrorCode};
use crate::state::AppState;

/// Sent to the window after a quick capture, so it can refresh.
pub const EVENT_CAPTURE_SAVED: &str = "capture://saved";

/// Holding the keys down repeats the shortcut; ignore anything this soon after a capture.
const REPEAT_GUARD: Duration = Duration::from_millis(1500);

static BUSY: AtomicBool = AtomicBool::new(false);
static LAST_DONE: Mutex<Option<Instant>> = Mutex::new(None);

/// A hotkey as the user typed it, checked. A shortcut with no modifier would
/// fire while typing, so at least one of Ctrl, Alt, Shift or Win is required.
pub fn parse(hotkey: &str) -> Result<Shortcut, String> {
    let shortcut: Shortcut = hotkey.trim().parse().map_err(|e| {
        format!("“{hotkey}” isn't a key combination ContextFlow understands ({e}). Try something like Ctrl+Alt+X.")
    })?;
    if shortcut.mods.is_empty() {
        return Err(
            "A shortcut needs Ctrl, Alt or Shift as well as a key, or it would trigger while you type."
                .into(),
        );
    }
    Ok(shortcut)
}

/// A workspace's own shortcut, as saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceKey {
    pub id: String,
    pub name: String,
    pub hotkey: String,
    /// Whether pressing it should do anything: not for an archived workspace or
    /// one that still has to be approved.
    pub live: bool,
}

/// Every workspace that has a shortcut, archived ones too, by name.
pub fn workspace_keys(db: &Database) -> CmdResult<Vec<WorkspaceKey>> {
    let mut keys: Vec<WorkspaceKey> = (db.list_overview(true)?.into_iter())
        .filter_map(|o| {
            Some(WorkspaceKey {
                id: o.context.id.to_string(),
                hotkey: o.hotkey?,
                live: !o.context.is_archived && o.is_trusted,
                name: o.context.name,
            })
        })
        .collect();
    // The list is by last use; which of two equal ones works must not depend on that.
    keys.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(keys)
}

/// What in ContextFlow already uses `hotkey`, as a message; `None` when it is free.
fn clash(
    hotkey: &str,
    capture: &str,
    switcher: &str,
    workspaces: &[WorkspaceKey],
) -> Option<String> {
    let wanted = parse(hotkey).ok()?;
    // Compared as keys, not as text: “alt+ctrl+1” is “Ctrl+Alt+1”.
    let same = |other: &str| parse(other).is_ok_and(|o| o == wanted);
    let user = if same(capture) {
        "ContextFlow's quick capture shortcut".to_string()
    } else if same(switcher) {
        "ContextFlow's switcher shortcut".to_string()
    } else {
        let w = workspaces.iter().find(|w| same(&w.hotkey))?;
        format!("the shortcut of the workspace “{}”", w.name)
    };
    Some(format!(
        "{hotkey} is already {user}. Choose a different combination."
    ))
}

/// Refuse a shortcut for workspace `id` that can't work: not a key combination,
/// or one ContextFlow already uses.
fn check_for_workspace(
    db: &Database,
    id: &str,
    hotkey: &str,
    capture: &str,
    switcher: &str,
) -> CmdResult<()> {
    if hotkey.trim().is_empty() {
        return Ok(());
    }
    let mut others = workspace_keys(db)?;
    others.retain(|w| w.id != id);
    let problem = match parse(hotkey) {
        Ok(_) => clash(hotkey, capture, switcher, &others),
        Err(e) => Some(e),
    };
    match problem {
        Some(p) => Err(CommandError::new(ErrorCode::Conflict, p)),
        None => Ok(()),
    }
}

/// Refuse one of the app's own shortcuts when a workspace already uses it.
pub fn check_for_app(db: &Database, hotkey: &str) -> CmdResult<()> {
    match clash(hotkey, "", "", &workspace_keys(db)?) {
        Some(p) => Err(CommandError::new(ErrorCode::Conflict, p)),
        None => Ok(()),
    }
}

/// Whether each global shortcut is working; `Some(message)` when it isn't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyStatus {
    pub capture: Option<String>,
    pub switcher: Option<String>,
    /// The workspaces whose shortcut isn't working: id and why.
    pub workspaces: Vec<(String, String)>,
}

impl HotkeyStatus {
    /// One line for a notification, or `None` when all work.
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<&str> = [self.capture.as_deref(), self.switcher.as_deref()]
            .into_iter()
            .flatten()
            .chain(self.workspaces.iter().map(|(_, why)| why.as_str()))
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

/// While the window asks for a new shortcut, one ContextFlow already owns goes to
/// it instead of acting: Windows never passes those keys on to the window.
static RECORDING: AtomicBool = AtomicBool::new(false);
/// The shortcut pressed while recording, sent to the window.
const EVENT_RECORDED: &str = "hotkey://recorded";

/// The window started or stopped asking for a new shortcut.
#[tauri::command]
pub async fn record_hotkey(on: bool) -> CmdResult<()> {
    RECORDING.store(on, Ordering::SeqCst);
    Ok(())
}

/// Hand a pressed shortcut to the window if it is asking for one.
fn recorded(app: &AppHandle, hotkey: &str) -> bool {
    RECORDING.load(Ordering::SeqCst)
        && app
            .get_webview_window(crate::ui::MAIN)
            .is_some_and(|w| w.is_focused().unwrap_or(false))
        && app.emit_to(crate::ui::MAIN, EVENT_RECORDED, hotkey).is_ok()
}

fn register_one(
    app: &AppHandle,
    hotkey: &str,
    what: &str,
    change_in: &str,
    action: impl Fn(&AppHandle) + Send + Sync + 'static,
) -> Option<String> {
    if hotkey.trim().is_empty() {
        return None;
    }
    let shortcut = match parse(hotkey) {
        Ok(s) => s,
        Err(e) => return Some(e),
    };
    let keys = hotkey.to_string();
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed && !recorded(app, &keys) {
                action(app);
            }
        })
        .err()
        .map(|e| {
            tracing::warn!("a shortcut is not available: {e}");
            format!(
                "{hotkey} ({what}) is already used by another program. Choose a different combination in {change_in}."
            )
        })
}

/// Make `capture` the quick-capture shortcut and `switcher` the workspace-switcher
/// shortcut (an empty one is off), and set up the shortcuts of the workspaces.
/// Everything ContextFlow registered before is replaced. Each one is set up on its
/// own, so one being taken never stops the others.
pub fn register(app: &AppHandle, capture: &str, switcher: &str) -> HotkeyStatus {
    // One at a time: two at once could each release what the other just set up.
    static REGISTERING: Mutex<()> = Mutex::new(());
    let _one = REGISTERING.lock().unwrap_or_else(|p| p.into_inner());

    let state = app.state::<AppState>();
    let workspaces = crate::state::open_db(&state.paths.db)
        .map_err(CommandError::from)
        .and_then(|db| workspace_keys(&db))
        .unwrap_or_else(|e| {
            tracing::warn!("could not read the workspaces' shortcuts: {}", e.message);
            Vec::new()
        });
    if let Err(e) = app.global_shortcut().unregister_all() {
        tracing::warn!("could not release the old shortcuts: {e}");
    }
    const SETTINGS: &str = "Settings → General";
    let mut status = HotkeyStatus {
        capture: register_one(app, capture, "quick capture", SETTINGS, |app| {
            quick_capture(app.clone())
        }),
        switcher: register_one(app, switcher, "switcher", SETTINGS, crate::switcher::toggle),
        workspaces: Vec::new(),
    };
    let live: Vec<WorkspaceKey> = workspaces.into_iter().filter(|w| w.live).collect();
    for (i, w) in live.iter().enumerate() {
        let problem = clash(&w.hotkey, capture, switcher, &live[..i]).or_else(|| {
            let (id, hotkey) = (w.id.clone(), w.hotkey.clone());
            register_one(
                app,
                &w.hotkey,
                &format!("“{}”", w.name),
                "Edit workspace",
                move |app| open_workspace(app.clone(), id.clone(), hotkey.clone()),
            )
        });
        if let Some(problem) = problem {
            status.workspaces.push((w.id.clone(), problem));
        }
    }
    if let Ok(mut slot) = state.hotkeys.lock() {
        *slot = status.clone();
    }
    status
}

/// Set the shortcuts up again after the workspaces changed.
pub fn refresh(app: &AppHandle) -> HotkeyStatus {
    let keys = app.state::<AppState>().config().app;
    register(app, &keys.capture_hotkey, &keys.switcher_hotkey)
}

/// Give workspace `id` the shortcut `hotkey` (blank: none) and start using it.
/// When it can't be used, the old one stays and the error says why.
pub fn set_for_workspace(
    app: &AppHandle,
    db: &Database,
    id: ContextId,
    hotkey: &str,
) -> CmdResult<()> {
    let old = db.hotkey(id)?;
    if old.as_deref().unwrap_or_default() == hotkey.trim() {
        return Ok(());
    }
    let keys = app.state::<AppState>().config().app;
    let text = id.to_string();
    check_for_workspace(
        db,
        &text,
        hotkey,
        &keys.capture_hotkey,
        &keys.switcher_hotkey,
    )?;
    db.set_hotkey(id, Some(hotkey))?;
    let status = refresh(app);
    if let Some((_, problem)) = status.workspaces.into_iter().find(|(w, _)| *w == text) {
        db.set_hotkey(id, old.as_deref())?;
        refresh(app);
        return Err(CommandError::new(ErrorCode::Conflict, problem));
    }
    Ok(())
}

/// Whether `hotkey` still opens workspace `id`: the command line may have
/// deleted or archived it, or put a backup back, since the shortcut was set up.
fn still_opens(db: &Database, id: &str, hotkey: &str) -> bool {
    // Not knowing is no reason to refuse: the switch itself reports what is wrong.
    workspace_keys(db).map_or(true, |keys| {
        keys.iter()
            .any(|w| w.id == id && w.hotkey == hotkey && w.live)
    })
}

/// A workspace's shortcut was pressed: switch to it, as from the switcher.
fn open_workspace(app: AppHandle, id: String, hotkey: String) {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let known = crate::state::open_db(&state.paths.db).map(|db| still_opens(&db, &id, &hotkey));
        if let Ok(false) = known {
            refresh(&app);
            crate::overlay::show(
                &app,
                "error",
                "Nothing was opened",
                &format!("The workspace {hotkey} opened was changed, archived or deleted."),
            );
            return;
        }
        // While another switch runs this does nothing: its card is on screen.
        crate::switcher::start_switch(&app, id, None);
    });
}

/// The workspace a quick capture saves into: the one you are in; if none (or
/// it is archived), the most recently used one.
pub fn target_workspace(db: &Database) -> CmdResult<Context> {
    if let Some(active) = db.active_context()? {
        if let Ok(ctx) = db.find_context(&active.to_string()) {
            if !ctx.is_archived && db.is_trusted(ctx.id).unwrap_or(false) {
                return Ok(ctx);
            }
        }
    }
    db.list_contexts(false)?
        .into_iter()
        .find(|c| db.is_trusted(c.id).unwrap_or(false))
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                "There is no approved workspace to save into yet. Create or approve one in ContextFlow first.",
            )
        })
}

/// What a notification should say about a saved snapshot.
fn saved_message(report: &crate::dto::CaptureReport, workspace: &str) -> (String, String) {
    let s = &report.snapshot;
    let windows: u32 = s.applications.iter().map(|a| a.window_count).sum();
    let mut body = format!("{} programs, {} windows", s.applications.len(), windows);
    if report.identical_to_previous {
        body.push_str(" (same as the last version)");
    }
    match report.left_out_windows {
        0 => {}
        1 => body.push_str(". 1 window of another workspace left out"),
        n => body.push_str(&format!(". {n} windows of other workspaces left out")),
    }
    if let Some(entered) = &report.entered {
        body.push_str(&format!(". {}", entered.trim_end_matches('.')));
    }
    if !report.warnings.is_empty() {
        body.push_str(&format!(
            ". {} warning(s): open ContextFlow to see them",
            report.warnings.len()
        ));
    }
    (format!("Saved “{workspace}” v{}", s.entry.version), body)
}

struct ClearOnDrop(&'static AtomicBool);
impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Save the active workspace now. Runs in the background and reports with a
/// notification; never opens a window.
pub fn quick_capture(app: AppHandle) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return; // one is already running
    }
    let guard = ClearOnDrop(&BUSY);
    if LAST_DONE
        .lock()
        .ok()
        .and_then(|t| *t)
        .is_some_and(|t| t.elapsed() < REPEAT_GUARD)
    {
        return;
    }
    // Answer the key press at once; the capture itself takes a moment.
    crate::overlay::show(&app, "saving", "Saving your workspace…", "");
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let outcome = run(&app);
        if let Ok(mut last) = LAST_DONE.lock() {
            *last = Some(Instant::now());
        }
        drop(_guard);
        match outcome {
            Ok((workspace, report)) => {
                let (title, body) = saved_message(&report, &workspace);
                if !crate::overlay::show(&app, "saved", &title, &body) {
                    crate::shell::toast(&app, &title, &body);
                }
                let _ = app.emit(EVENT_CAPTURE_SAVED, workspace);
            }
            Err(e) => {
                tracing::warn!("quick capture failed: {}", e.message);
                if !crate::overlay::show(&app, "error", "Couldn't save your workspace", &e.message)
                {
                    crate::shell::toast(&app, "Couldn't save your workspace", &e.message);
                }
            }
        }
    });
}

fn run(app: &AppHandle) -> CmdResult<(String, crate::dto::CaptureReport)> {
    // Like the checkpoint: never read a desktop half way through a switch, and
    // make a switch that starts now wait until this save is done.
    let capturing = cf_app::session::background_capture().ok_or_else(|| {
        crate::error::CommandError::new(
            crate::error::ErrorCode::RestoreBusy,
            "a switch or another save is running; try again in a moment",
        )
    })?;
    let state = app.state::<AppState>();
    let mut db = crate::state::open_db(&state.paths.db)?;
    let ctx = target_workspace(&db)?;
    let out = cf_app::workspace::capture_and_save_locked(
        &mut db,
        &state.config(),
        cf_app::workspace::CaptureSaveRequest {
            workspace: ctx.id.to_string(),
            only: None,
            repos: None,
            note: None,
            unminimize: false,
            dry_run: false,
            allow_empty: false,
            other_windows: cf_app::put_away::OtherWindows::LeaveOut,
            without_windows: Vec::new(),
        },
        &capturing,
    )?;
    let report = capture_report_from(out)?;
    Ok((ctx.name, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_need_a_modifier_and_a_real_key() {
        assert!(parse("Ctrl+Alt+X").is_ok());
        assert!(parse("ctrl+shift+f5").is_ok());
        assert!(parse(" Alt+Shift+1 ").is_ok());
        for bad in ["X", "F5", "Ctrl+Alt", "Ctrl+Alt+Nonsense", "", "+++"] {
            assert!(parse(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn the_target_is_the_active_workspace_else_the_latest_unarchived() {
        let db = Database::open_in_memory().unwrap();
        assert!(target_workspace(&db).is_err(), "no workspaces yet");

        let a = db.create_context("A", None).unwrap();
        let b = db.create_context("B", None).unwrap();
        // Without an active workspace: the first of the app's recent-first list.
        let first = db.list_contexts(false).unwrap()[0].id;
        assert_eq!(target_workspace(&db).unwrap().id, first);

        db.set_active_context(Some(b.id)).unwrap();
        assert_eq!(
            target_workspace(&db).unwrap().id,
            b.id,
            "the active one wins"
        );
        db.set_active_context(Some(a.id)).unwrap();
        assert_eq!(target_workspace(&db).unwrap().id, a.id);

        // An archived active workspace can't be captured into: fall back to the
        // list, which no longer includes it.
        db.set_archived(a.id, true).unwrap();
        assert_eq!(target_workspace(&db).unwrap().id, b.id);
    }

    /// Two workspaces with a shortcut: `Uni` on Ctrl+Alt+1, `Work` on Ctrl+Alt+2.
    fn desk() -> (Database, ContextId, ContextId) {
        let db = Database::open_in_memory().unwrap();
        let uni = db.create_context("Uni", None).unwrap().id;
        let work = db.create_context("Work", None).unwrap().id;
        db.set_hotkey(uni, Some("Ctrl+Alt+1")).unwrap();
        db.set_hotkey(work, Some("Ctrl+Alt+2")).unwrap();
        (db, uni, work)
    }

    #[test]
    fn a_workspace_shortcut_must_be_free_and_the_message_says_who_has_it() {
        let (db, uni, work) = desk();
        let check = |id: ContextId, keys: &str| {
            check_for_workspace(&db, &id.to_string(), keys, "Ctrl+Alt+X", "Ctrl+Alt+W")
                .map_err(|e| e.message)
        };
        check(uni, "Ctrl+Alt+3").unwrap();
        check(uni, "Ctrl+Alt+1").unwrap(); // its own
        check(uni, "").unwrap(); // clearing it

        // However it is written, the same keys are the same shortcut.
        let taken = check(uni, "alt+control+2").unwrap_err();
        assert!(taken.contains("“Work”"), "{taken}");
        let own = check(uni, "ctrl+alt+x").unwrap_err();
        assert!(own.contains("quick capture"), "{own}");
        let own = check(uni, "Ctrl+Alt+W").unwrap_err();
        assert!(own.contains("switcher"), "{own}");
        for m in [&taken, &own] {
            assert!(!m.contains("another program"), "{m}");
        }
        assert!(check(uni, "1").is_err(), "it would trigger while typing");

        // An archived workspace keeps its shortcut for when it comes back.
        db.set_archived(work, true).unwrap();
        assert!(check(uni, "Ctrl+Alt+2").unwrap_err().contains("“Work”"));
        db.rename_context(work, "Job").unwrap();
        assert!(check(uni, "Ctrl+Alt+2").unwrap_err().contains("“Job”"));
        db.delete_context(work).unwrap();
        check(uni, "Ctrl+Alt+2").unwrap();
    }

    #[test]
    fn the_apps_own_shortcuts_cannot_take_a_workspaces() {
        let (db, ..) = desk();
        let taken = check_for_app(&db, "Ctrl+Alt+1").unwrap_err().message;
        assert!(taken.contains("“Uni”"), "{taken}");
        check_for_app(&db, "Ctrl+Alt+9").unwrap();
        check_for_app(&db, "").unwrap();
    }

    #[test]
    fn only_workspaces_that_can_be_opened_get_their_shortcut() {
        let (db, uni, work) = desk();
        let live = |db: &Database| -> Vec<String> {
            (workspace_keys(db).unwrap().into_iter())
                .filter(|w| w.live)
                .map(|w| w.name)
                .collect()
        };
        assert_eq!(live(&db), ["Uni", "Work"]);
        db.set_archived(work, true).unwrap();
        db.set_trusted(uni, false).unwrap();
        assert!(live(&db).is_empty());
    }

    #[test]
    fn a_press_opens_nothing_once_the_shortcut_is_no_longer_that_workspaces() {
        let (db, uni, work) = desk();
        assert!(still_opens(&db, &uni.to_string(), "Ctrl+Alt+1"));
        db.rename_context(uni, "University").unwrap();
        assert!(still_opens(&db, &uni.to_string(), "Ctrl+Alt+1"), "renamed");
        db.set_hotkey(uni, Some("Ctrl+Alt+5")).unwrap();
        assert!(!still_opens(&db, &uni.to_string(), "Ctrl+Alt+1"), "changed");
        db.set_archived(work, true).unwrap();
        assert!(!still_opens(&db, &work.to_string(), "Ctrl+Alt+2"));
        db.delete_context(work).unwrap();
        assert!(!still_opens(&db, &work.to_string(), "Ctrl+Alt+2"));
    }

    #[test]
    fn every_shortcut_that_does_not_work_is_in_the_summary() {
        assert_eq!(HotkeyStatus::default().summary(), None);
        let status = HotkeyStatus {
            capture: Some("One.".into()),
            switcher: None,
            workspaces: vec![("id".into(), "Two.".into())],
        };
        assert_eq!(status.summary().as_deref(), Some("One. Two."));
    }
}
