//! Whose window is it? Putting the desk you leave away, and bringing it back.
//!
//! A switch closes only what Focus rules name, so the windows of the workspace
//! you leave stay open. This minimizes the ones the new workspace did not take
//! over, and remembers whose they are. Nothing is ever closed here, and a
//! window that can't clearly be tied to the workspace being left is not touched.

use std::collections::HashSet;

use cf_config::CaptureConfig;
use cf_core::{ContextId, SnapshotPayload};
use cf_storage::Database;

use crate::autosave::OpenWindow;

/// Where the windows of workspaces you are not in are kept, as a list of
/// `["<workspace id>", [<handle>, <process id>, "<app id>"], <put away>]`.
const TIES: &str = "switch.windows_of";

/// A window left open that belongs to a workspace you are not in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tie {
    workspace: String,
    window: OpenWindow,
    /// ContextFlow minimized it (it was on screen before the switch).
    put_away: bool,
}

/// A window on the desktop now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub id: OpenWindow,
    pub title: String,
    pub minimized: bool,
}

/// The windows open now whose program is known.
pub fn open_now() -> Vec<Open> {
    cf_windows::enumerate_windows()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| {
            let app = cf_engine::application_id(w.executable_path.as_deref()?);
            Some(Open {
                id: (w.hwnd, w.process_id, app),
                title: w.title,
                minimized: w.display_state == cf_core::DisplayState::Minimized,
            })
        })
        .collect()
}

/// The workspace a switch has just left.
pub struct Left {
    pub workspace: ContextId,
    /// Its newest version.
    pub saved: SnapshotPayload,
    /// The windows that were open when it was entered but weren't its own.
    /// `None`: not recorded, so only a window with a saved title counts as its.
    pub not_its_own: Option<HashSet<OpenWindow>>,
}

impl Left {
    /// Whether `w`, which the new workspace didn't take over, is clearly this
    /// workspace's own.
    fn owns(&self, w: &Open) -> bool {
        let app = &w.id.2;
        if !self
            .saved
            .applications
            .iter()
            .any(|a| &a.application_id == app)
        {
            return false;
        }
        match &self.not_its_own {
            Some(others) => !others.contains(&w.id),
            None => self
                .saved
                .windows
                .iter()
                .any(|s| &s.application_id == app && s.title == w.title),
        }
    }
}

/// Which windows may be minimized.
pub struct Rules<'a> {
    pub capture: &'a CaptureConfig,
    /// Programs a Focus rule is closing: they may be asking to save.
    pub closing: HashSet<String>,
}

impl Rules<'_> {
    fn allow(&self, w: &Open) -> bool {
        let app = w.id.2.as_str();
        !w.minimized
            && !crate::capture::BUILTIN_EXCLUDED_PROCESSES.contains(&app)
            && !self.closing.contains(app)
            && !self
                .capture
                .normalized_excluded_processes()
                .iter()
                .any(|p| p == app)
            && !self.capture.title_is_excluded(&w.title)
    }
}

fn ties(db: &Database) -> Vec<Tie> {
    db.state_value(TIES)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<(String, OpenWindow, bool)>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(workspace, window, put_away)| Tie {
            workspace,
            window,
            put_away,
        })
        .collect()
}

fn store(db: &Database, ties: &[Tie]) {
    let list: Vec<_> = ties
        .iter()
        .map(|t| (&t.workspace, &t.window, t.put_away))
        .collect();
    let value = serde_json::json!(list).to_string();
    if let Err(e) = db.set_state_value(TIES, Some(&value)) {
        tracing::warn!("could not record whose windows were left open: {e}");
    }
}

/// The open windows known to belong to `workspace`.
pub fn windows_of(db: &Database, workspace: ContextId) -> HashSet<OpenWindow> {
    let id = workspace.to_string();
    ties(db)
        .into_iter()
        .filter(|t| t.workspace == id)
        .map(|t| t.window)
        .collect()
}

/// Before `workspace` is restored: un-minimize the windows ContextFlow put away
/// for it, so that one its saved version doesn't list isn't left behind in the
/// taskbar. The restore then arranges the ones it does list.
pub fn bring_back(
    db: &Database,
    workspace: ContextId,
    open: &[Open],
    show: &mut dyn FnMut(isize) -> bool,
) {
    let id = workspace.to_string();
    for t in ties(db) {
        if t.workspace == id && t.put_away && open.iter().any(|w| w.id == t.window && w.minimized) {
            show(t.window.0);
        }
    }
}

/// After a switch entered `entered`: record which of the open windows belong to
/// the workspace that was `left`, and with `rules` (the setting is on) minimize
/// them. `foreign` are the windows the restore didn't take over
/// ([`crate::autosave::foreign_windows`]) and `placed` the ones it did. Returns
/// how many windows were minimized.
#[allow(clippy::too_many_arguments)]
pub fn settle(
    db: &Database,
    entered: ContextId,
    left: Option<&Left>,
    placed: &[isize],
    foreign: &[OpenWindow],
    open: &[Open],
    rules: Option<&Rules<'_>>,
    minimize: &mut dyn FnMut(isize) -> bool,
) -> usize {
    let entered = entered.to_string();
    let mut all = ties(db);
    // Closed since, taken over, or back in their own workspace.
    all.retain(|t| {
        t.workspace != entered
            && !placed.contains(&t.window.0)
            && open.iter().any(|w| w.id == t.window)
    });
    let mut count = 0;
    if let Some(left) = left {
        for w in open {
            if !foreign.contains(&w.id) || !left.owns(w) || all.iter().any(|t| t.window == w.id) {
                continue;
            }
            let put_away = rules.is_some_and(|r| r.allow(w)) && minimize(w.id.0);
            count += usize::from(put_away);
            all.push(Tie {
                workspace: left.workspace.to_string(),
                window: w.id.clone(),
                put_away,
            });
        }
    }
    store(db, &all);
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autosave::{foreign_windows, open_on_entry, remember_entry};
    use cf_core::{ApplicationState, DisplayState, Rect, WindowState};

    fn id(hwnd: isize, app: &str) -> OpenWindow {
        (hwnd, 100 + hwnd as u32, app.into())
    }

    fn open(hwnd: isize, app: &str, title: &str) -> Open {
        Open {
            id: id(hwnd, app),
            title: title.into(),
            minimized: false,
        }
    }

    fn saved(windows: &[(&str, &str)]) -> SnapshotPayload {
        let mut p = SnapshotPayload::default();
        for (app, title) in windows {
            if !p.applications.iter().any(|a| a.application_id == *app) {
                p.applications.push(ApplicationState {
                    application_id: (*app).into(),
                    executable_path: format!("C:\\{app}.exe"),
                    launch_arguments: Vec::new(),
                    working_directory: None,
                    adapter_id: None,
                    adapter_state: serde_json::Value::Null,
                });
            }
            p.windows.push(WindowState {
                application_id: (*app).into(),
                title: (*title).into(),
                window_class: None,
                monitor_id: None,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                display_state: DisplayState::Normal,
            });
        }
        p
    }

    fn rules(capture: &CaptureConfig) -> Rules<'_> {
        Rules {
            capture,
            closing: HashSet::new(),
        }
    }

    /// A fake desktop. It can only minimize and bring back: there is no way to
    /// close a window through this module.
    struct Desk(Vec<Open>);

    impl Desk {
        fn ids(&self) -> Vec<OpenWindow> {
            self.0.iter().map(|w| w.id.clone()).collect()
        }
        fn set(&mut self, hwnd: isize, minimized: bool) {
            let w = self.0.iter_mut().find(|w| w.id.0 == hwnd).unwrap();
            w.minimized = minimized;
        }
        fn minimized(&self) -> Vec<isize> {
            (self.0.iter().filter(|w| w.minimized))
                .map(|w| w.id.0)
                .collect()
        }
        /// The part of a switch that decides about windows, in its real order.
        /// `placed` are the windows the restore puts in place.
        fn switch(
            &mut self,
            db: &Database,
            from: Option<(ContextId, &SnapshotPayload)>,
            to: (ContextId, &SnapshotPayload),
            placed: &[isize],
            on: bool,
        ) {
            let now = self.0.clone();
            bring_back(db, to.0, &now, &mut |h| {
                self.set(h, false);
                true
            });
            for h in placed {
                self.set(*h, false);
            }
            let ids = self.ids();
            let mine = windows_of(db, to.0);
            let mut foreign = foreign_windows(to.1, &ids, placed, &ids);
            foreign.retain(|w| !mine.contains(w));
            let left = from.map(|(workspace, saved)| Left {
                workspace,
                saved: saved.clone(),
                not_its_own: open_on_entry(db, workspace),
            });
            remember_entry(db, to.0, &foreign);
            let config = CaptureConfig::default();
            let rules = rules(&config);
            let now = self.0.clone();
            settle(
                db,
                to.0,
                left.as_ref(),
                placed,
                &foreign,
                &now,
                on.then_some(&rules),
                &mut |h| {
                    self.set(h, true);
                    true
                },
            );
        }
    }

    #[test]
    fn there_and_back_again_with_a_browser_in_both() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let in_a = saved(&[("chrome", "A tabs"), ("code", "A code")]);
        let in_b = saved(&[("chrome", "B tabs"), ("word", "B doc")]);
        // Steam was open before A was entered: it is nobody's.
        let mut desk = Desk(vec![
            open(1, "chrome", "A tabs"),
            open(2, "code", "A code"),
            open(9, "steam", "Steam"),
        ]);
        desk.switch(&db, None, (a, &in_a), &[1, 2], true);
        assert!(desk.minimized().is_empty(), "nothing was left");

        desk.0.push(open(3, "chrome", "B tabs"));
        desk.0.push(open(4, "word", "B doc"));
        desk.switch(&db, Some((a, &in_a)), (b, &in_b), &[3, 4], true);
        assert_eq!(desk.minimized(), [1, 2], "only A's own windows");
        assert_eq!(desk.0.len(), 5, "nothing is closed");
        // B's automatic saves still leave A's windows out.
        let foreign = open_on_entry(&db, b).unwrap();
        assert!(foreign.contains(&id(1, "chrome")) && !foreign.contains(&id(3, "chrome")));

        desk.switch(&db, Some((b, &in_b)), (a, &in_a), &[1, 2], true);
        assert_eq!(desk.minimized(), [3, 4], "A is back and B is away");
        assert_eq!(desk.0.len(), 5, "nothing is closed");
        assert!(windows_of(&db, a).is_empty());
        assert_eq!(windows_of(&db, b).len(), 2);
    }

    /// A pinned (older) version doesn't list a window opened later. It comes
    /// back too, and is still saved with its workspace.
    #[test]
    fn a_window_the_restored_version_does_not_list_comes_back_and_stays_its_own() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let pinned = saved(&[("code", "one")]);
        let newest = saved(&[("code", "one"), ("code", "two")]);
        let in_b = saved(&[("word", "doc")]);
        let mut desk = Desk(vec![open(1, "code", "one")]);
        desk.switch(&db, None, (a, &pinned), &[1], true);
        desk.0.push(open(2, "code", "two"));
        desk.0.push(open(3, "word", "doc"));
        desk.switch(&db, Some((a, &newest)), (b, &in_b), &[3], true);
        assert_eq!(desk.minimized(), [1, 2]);
        desk.switch(&db, Some((b, &in_b)), (a, &pinned), &[1], true);
        assert_eq!(desk.minimized(), [3]);
        let foreign = open_on_entry(&db, a).unwrap();
        assert!(
            !foreign.contains(&id(2, "code")),
            "or A's next save loses it"
        );
    }

    #[test]
    fn with_the_setting_off_nothing_moves_but_owners_are_still_known() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let in_a = saved(&[("code", "x")]);
        let in_b = saved(&[("word", "doc")]);
        let mut desk = Desk(vec![open(1, "code", "x")]);
        desk.switch(&db, None, (a, &in_a), &[1], false);
        desk.0.push(open(2, "word", "doc"));
        desk.switch(&db, Some((a, &in_a)), (b, &in_b), &[2], false);
        assert!(desk.minimized().is_empty());
        assert_eq!(windows_of(&db, a), HashSet::from([id(1, "code")]));
    }

    #[test]
    fn unsure_or_excepted_windows_are_left_alone() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let capture = CaptureConfig {
            always_on: vec!["Spotify.exe".into()],
            excluded_processes: vec!["vault".into()],
            excluded_title_patterns: vec!["bank".into()],
            ..Default::default()
        };
        let programs = [
            "code",
            "spotify",
            "vault",
            "chrome",
            "discord",
            "contextflow-app",
            "notes",
        ];
        let mut left = Left {
            workspace: a,
            saved: saved(&programs.map(|p| (p, "saved title"))),
            not_its_own: Some(HashSet::from([id(7, "notes")])),
        };
        let mut windows = vec![
            open(1, "code", "main.rs"),
            open(2, "spotify", "Music"),
            open(3, "vault", "Secrets"),
            open(4, "chrome", "My Bank"),
            open(5, "discord", "Save changes?"),
            open(6, "contextflow-app", "ContextFlow"),
            open(7, "notes", "open before A was entered"),
            open(8, "steam", "never saved in A"),
            open(9, "code", "taken over by B"),
            open(10, "code", "already minimized"),
        ];
        windows[9].minimized = true;
        let foreign: Vec<_> = (windows.iter().filter(|w| w.id.0 != 9))
            .map(|w| w.id.clone())
            .collect();
        let rules = Rules {
            capture: &capture,
            closing: HashSet::from(["discord".to_string()]),
        };
        let run = |left: Option<&Left>, windows: &[Open]| {
            let mut done = Vec::new();
            let n = settle(
                &db,
                b,
                left,
                &[9],
                &foreign,
                windows,
                Some(&rules),
                &mut |h| {
                    done.push(h);
                    true
                },
            );
            assert_eq!(n, done.len());
            store(&db, &[]);
            done
        };
        assert_eq!(run(Some(&left), &windows), [1]);
        assert!(run(None, &windows).is_empty(), "no workspace was left");

        // No record of what was open on entry: only a saved title will do.
        left.not_its_own = None;
        assert!(run(Some(&left), &windows).is_empty());
        windows[0].title = "saved title".into();
        assert_eq!(run(Some(&left), &windows), [1]);
    }

    #[test]
    fn a_window_that_could_not_be_minimized_is_not_called_put_away() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let left = Left {
            workspace: a,
            saved: saved(&[("code", "x")]),
            not_its_own: Some(HashSet::new()),
        };
        let config = CaptureConfig::default();
        let windows = [open(1, "code", "x")];
        let foreign = [id(1, "code")];
        let n = settle(
            &db,
            b,
            Some(&left),
            &[],
            &foreign,
            &windows,
            Some(&rules(&config)),
            &mut |_| false,
        );
        assert_eq!(n, 0);
        assert!(!ties(&db)[0].put_away);
    }
}
