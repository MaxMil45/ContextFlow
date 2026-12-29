//! Whose window is it? Putting the desk you leave away, and bringing it back.
//!
//! A switch closes only what Focus rules name, so the windows of the workspace
//! you leave stay open. This minimizes the ones the new workspace did not take
//! over, and remembers whose they are. Nothing is ever closed here, and a
//! window that can't clearly be tied to the workspace being left is not touched.

use std::collections::HashSet;

use cf_config::CaptureConfig;
use cf_core::{ContextId, DisplayState, SnapshotPayload};
use cf_storage::Database;

use crate::autosave::OpenWindow;
use crate::capture::CaptureResult;

/// Where the windows of workspaces you are not in are kept, as a list of
/// `["<workspace id>", [<handle>, <process id>, "<app id>"], <state before it was
/// put away, or null>]`.
const TIES: &str = "switch.windows_of";

/// A window left open that belongs to a workspace you are not in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tie {
    workspace: String,
    window: OpenWindow,
    /// ContextFlow minimized it, and this is how it was shown before.
    put_away: Option<DisplayState>,
}

/// A window on the desktop now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub id: OpenWindow,
    pub title: String,
    pub state: DisplayState,
}

impl Open {
    fn minimized(&self) -> bool {
        self.state == DisplayState::Minimized
    }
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
                state: w.display_state,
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
        !w.minimized()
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
        .and_then(|s| {
            serde_json::from_str::<Vec<(String, OpenWindow, Option<DisplayState>)>>(&s).ok()
        })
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
        if t.workspace == id
            && t.put_away.is_some()
            && open.iter().any(|w| w.id == t.window && w.minimized())
        {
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
            let away = rules.is_some_and(|r| r.allow(w)) && minimize(w.id.0);
            count += usize::from(away);
            all.push(Tie {
                workspace: left.workspace.to_string(),
                window: w.id.clone(),
                put_away: away.then_some(w.state),
            });
        }
    }
    store(db, &all);
    count
}

/// What a save you ask for does with windows that belong to another workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OtherWindows {
    /// Leave them out, and say how many.
    #[default]
    LeaveOut,
    /// Take in the ones with these keys ([`key`]), leave the rest out.
    Include(Vec<String>),
    /// Take them all in.
    IncludeAll,
}

impl OtherWindows {
    fn includes(&self, w: &OpenWindow) -> bool {
        match self {
            Self::LeaveOut => false,
            Self::Include(keys) => keys.contains(&key(w)),
            Self::IncludeAll => true,
        }
    }

    /// The programs of the windows picked one by one.
    pub fn picked_apps(&self) -> Vec<String> {
        let keys = match self {
            Self::Include(keys) => keys.as_slice(),
            _ => &[],
        };
        keys.iter()
            .filter_map(|k| k.splitn(3, ':').nth(2).map(str::to_owned))
            .collect()
    }
}

/// Names a window in the capture review, for as long as it is open.
pub fn key(w: &OpenWindow) -> String {
    format!("{}:{}:{}", w.0, w.1, w.2)
}

/// A captured window that belongs to another workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Other {
    pub window: OpenWindow,
    pub title: String,
    /// The name of the workspace it belongs to.
    pub workspace: String,
}

/// A capture without the windows of other workspaces.
pub struct Sorted {
    /// What was left out.
    pub others: Vec<Other>,
    /// The windows still in the capture.
    pub kept: Vec<OpenWindow>,
    /// The ones unticked in the review.
    pub unticked: Vec<OpenWindow>,
}

/// Take the windows that belong to another workspace out of a capture for
/// `workspace`, except the `chosen` ones. `only` are the programs asked for by
/// name, if any: a program that is only there for a chosen window doesn't bring
/// its other windows along.
///
/// A window belongs to another workspace only if a switch recorded it
/// ([`settle`]) and that workspace still exists. One that ContextFlow minimized
/// and you opened again since is in use here, so it is kept.
///
/// `without` are the keys of windows unticked one by one in the review: left
/// out whoever they belong to.
pub fn leave_out_others(
    db: &Database,
    workspace: ContextId,
    result: &mut CaptureResult,
    open: &[Open],
    chosen: &OtherWindows,
    only: Option<&[String]>,
    without: &[String],
) -> Sorted {
    let id = workspace.to_string();
    let ties = ties(db);
    let captured: Vec<OpenWindow> = (result.window_ids.iter().zip(&result.payload.windows))
        .map(|(&(hwnd, pid), w)| (hwnd, pid, w.application_id.clone()))
        .collect();
    let mut others = Vec::new();
    let mut unticked = Vec::new();
    let mut out: HashSet<OpenWindow> = HashSet::new();
    for (i, w) in captured.iter().enumerate() {
        if without.contains(&key(w)) {
            out.insert(w.clone());
            unticked.push(w.clone());
            continue;
        }
        let picked = chosen.includes(w);
        let asked_for = only.is_none_or(|o| o.contains(&w.2));
        if !asked_for && !picked {
            out.insert(w.clone());
            continue;
        }
        let Some(tie) = ties.iter().find(|t| &t.window == w) else {
            continue;
        };
        let minimized = open.iter().any(|o| &o.id == w && o.minimized());
        if tie.workspace != id && !picked && (tie.put_away.is_none() || minimized) {
            if let Ok(owner) = db.find_context(&tie.workspace) {
                others.push(Other {
                    window: w.clone(),
                    title: result.payload.windows[i].title.clone(),
                    workspace: owner.name,
                });
                out.insert(w.clone());
                continue;
            }
        }
        // Saved as it was before the switch minimized it.
        if let (Some(state), true) = (tie.put_away, minimized) {
            result.payload.windows[i].display_state = state;
        }
    }
    if !out.is_empty() {
        crate::autosave::leave_out_foreign(
            &mut result.payload,
            &mut result.window_ids,
            out.clone(),
        );
        let left = &result.payload.applications;
        result.browser_tabs.retain_mut(|(name, windows, tabs)| {
            let state = left
                .iter()
                .find(|a| &a.application_id == name)
                .and_then(|a| cf_browser::BrowserAppState::from_value(&a.adapter_state));
            state.is_some_and(|s| {
                (*windows, *tabs) = (s.windows.len(), s.tab_count());
                true
            })
        });
    }
    result.minimized_windows = (result.payload.windows.iter())
        .filter(|w| w.display_state == DisplayState::Minimized)
        .count();
    let kept: Vec<_> = captured.into_iter().filter(|w| !out.contains(w)).collect();
    result.window_ids = kept.iter().map(|w| (w.0, w.1)).collect();
    Sorted {
        others,
        kept,
        unticked,
    }
}

/// After a save you asked for into the workspace you are in: the windows it
/// took in are the workspace's own from now on, so its automatic saves keep
/// them. `first` is set when this save is what made it the active workspace;
/// every other window open then is not its own. The ones that are clearly those
/// of the workspace this save `left` are recorded as such, as a switch does
/// ([`settle`]), but nothing is minimized: a save moves no windows. The
/// `unticked` windows are not its own either, or its next automatic save would
/// take back what you just left out.
pub fn adopt(
    db: &Database,
    workspace: ContextId,
    kept: &[OpenWindow],
    unticked: &[OpenWindow],
    open: &[Open],
    first: bool,
    left: Option<&Left>,
) {
    let mut all = ties(db);
    all.retain(|t| !kept.contains(&t.window));
    if let Some(left) = left {
        for w in open {
            if left.owns(w) && !kept.contains(&w.id) && !all.iter().any(|t| t.window == w.id) {
                all.push(Tie {
                    workspace: left.workspace.to_string(),
                    window: w.id.clone(),
                    put_away: None,
                });
            }
        }
    }
    store(db, &all);
    let not_its_own = if first {
        Some(open.iter().map(|w| w.id.clone()).collect())
    } else {
        let known = crate::autosave::open_on_entry(db, workspace);
        known.or_else(|| (!unticked.is_empty()).then(HashSet::new))
    };
    if let Some(mut others) = not_its_own {
        others.extend(unticked.iter().cloned());
        others.retain(|w| !kept.contains(w));
        let mut others: Vec<_> = others.into_iter().collect();
        others.sort();
        crate::autosave::remember_entry(db, workspace, &others);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autosave::{foreign_windows, open_on_entry, remember_entry};
    use cf_core::{ApplicationState, Rect, WindowState};

    fn id(hwnd: isize, app: &str) -> OpenWindow {
        (hwnd, 100 + hwnd as u32, app.into())
    }

    fn open(hwnd: isize, app: &str, title: &str) -> Open {
        Open {
            id: id(hwnd, app),
            title: title.into(),
            state: DisplayState::Normal,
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
                process_group: None,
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
            w.state = if minimized {
                DisplayState::Minimized
            } else {
                DisplayState::Normal
            };
        }
        fn minimized(&self) -> Vec<isize> {
            (self.0.iter().filter(|w| w.minimized()))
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
        windows[9].state = DisplayState::Minimized;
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
        assert_eq!(ties(&db)[0].put_away, None);
    }

    fn captured(windows: &[Open]) -> CaptureResult {
        let list: Vec<_> = (windows.iter())
            .map(|w| (w.id.2.as_str(), w.title.as_str()))
            .collect();
        let mut payload = saved(&list);
        for (p, w) in payload.windows.iter_mut().zip(windows) {
            p.display_state = w.state;
        }
        CaptureResult {
            payload,
            status: cf_core::CaptureStatus::Complete,
            warnings: Vec::new(),
            browser_tabs: Vec::new(),
            excluded_windows: 0,
            excluded_apps: Vec::new(),
            minimized_windows: 0,
            window_ids: windows.iter().map(|w| (w.id.0, w.id.1)).collect(),
            windows_failed: false,
            failed_repos: Vec::new(),
            unread_browsers: Vec::new(),
            unread_profiles: Vec::new(),
            no_picture: Vec::new(),
        }
    }

    /// In B after a switch from A. Windows 1 and 2 are A's (1 was maximized),
    /// 3 and 4 are B's, 9 is nobody's.
    fn in_b(on: bool) -> (Database, ContextId, ContextId, Desk) {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let b = db.create_context("B", None).unwrap().id;
        let in_a = saved(&[("chrome", "A tabs"), ("code", "A code")]);
        let in_b = saved(&[("chrome", "B tabs"), ("word", "B doc")]);
        let mut desk = Desk(vec![
            open(1, "chrome", "A tabs"),
            open(2, "code", "A code"),
            open(9, "steam", "Steam"),
        ]);
        desk.switch(&db, None, (a, &in_a), &[1, 2], on);
        desk.0[0].state = DisplayState::Maximized;
        desk.0.push(open(3, "chrome", "B tabs"));
        desk.0.push(open(4, "word", "B doc"));
        desk.switch(&db, Some((a, &in_a)), (b, &in_b), &[3, 4], on);
        db.set_active_context(Some(b)).unwrap();
        (db, a, b, desk)
    }

    fn hwnds(windows: &[OpenWindow]) -> Vec<isize> {
        windows.iter().map(|w| w.0).collect()
    }

    #[test]
    fn a_save_leaves_out_what_is_known_to_be_another_workspaces() {
        for on in [true, false] {
            let (db, _, b, desk) = in_b(on);
            let mut r = captured(&desk.0);
            let s = leave_out_others(&db, b, &mut r, &desk.0, &OtherWindows::LeaveOut, None, &[]);
            // Steam can't be tied to a workspace, so it is saved as before.
            assert_eq!(hwnds(&s.kept), [9, 3, 4], "setting {on}");
            assert_eq!(s.others.len(), 2);
            assert!(s.others.iter().all(|o| o.workspace == "A"));
            let titles: Vec<_> = r.payload.windows.iter().map(|w| &w.title).collect();
            assert_eq!(titles, ["Steam", "B tabs", "B doc"]);
            assert_eq!(r.window_ids.len(), 3);
        }
    }

    #[test]
    fn a_window_of_a_deleted_workspace_or_one_you_opened_again_is_kept() {
        let (db, a, b, mut desk) = in_b(true);
        desk.set(2, false);
        let mut r = captured(&desk.0);
        let s = leave_out_others(&db, b, &mut r, &desk.0, &OtherWindows::LeaveOut, None, &[]);
        assert_eq!(hwnds(&s.kept), [2, 9, 3, 4]);

        db.delete_context(a).unwrap();
        let mut r = captured(&desk.0);
        let s = leave_out_others(&db, b, &mut r, &desk.0, &OtherWindows::LeaveOut, None, &[]);
        assert_eq!(hwnds(&s.kept), [1, 2, 9, 3, 4]);
    }

    #[test]
    fn a_ticked_window_is_saved_as_it_was_and_stays_in_the_next_automatic_save() {
        let (db, _, b, desk) = in_b(true);
        let code = OtherWindows::Include(vec![key(&id(2, "code"))]);
        assert_eq!(code.picked_apps(), ["code"]);
        // "code" was not ticked as a program: only that one window comes in.
        let mut windows = desk.0.clone();
        windows.push(open(5, "code", "another"));
        let only = ["chrome".to_string(), "word".to_string()];
        let mut r = captured(&windows);
        let s = leave_out_others(&db, b, &mut r, &windows, &code, Some(&only), &[]);
        assert_eq!(hwnds(&s.kept), [2, 3, 4]);
        assert_eq!(hwnds(&[s.others[0].window.clone()]), [1]);
        let code = &r.payload.windows[0];
        assert_eq!(code.display_state, DisplayState::Normal, "not minimized");

        adopt(&db, b, &s.kept, &[], &windows, false, None);
        let foreign = open_on_entry(&db, b).unwrap();
        assert!(!foreign.contains(&id(2, "code")));
        assert!(foreign.contains(&id(1, "chrome")));
    }

    /// One of two windows of a program is left out of the save, and the next
    /// automatic save doesn't take it back.
    #[test]
    fn a_window_unticked_on_its_own_stays_out() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        let desk = [
            open(1, "explorer", "Work"),
            open(2, "explorer", "Private"),
            open(3, "code", "main.rs"),
        ];
        let folders = |r: &CaptureResult| -> Vec<String> {
            let explorer = &r.payload.applications[0].adapter_state["windows"];
            (explorer.as_array().unwrap().iter())
                .map(|w| w["path"].as_str().unwrap().to_string())
                .collect()
        };
        let capture = || {
            let mut r = captured(&desk);
            r.payload.applications[0].adapter_state = serde_json::json!({"windows": [
                {"window_title": "Work", "path": "C:\\Work"},
                {"window_title": "Private", "path": "C:\\Private"},
            ]});
            r
        };
        let mut r = capture();
        let without = [key(&desk[1].id)];
        let only = ["explorer".to_string(), "code".to_string()];
        let chosen = OtherWindows::default();
        let s = leave_out_others(&db, a, &mut r, &desk, &chosen, Some(&only), &without);
        assert_eq!(hwnds(&s.kept), [1, 3]);
        assert_eq!(hwnds(&s.unticked), [2]);
        assert!(s.others.is_empty());
        assert_eq!(folders(&r), ["C:\\Work"]);

        for first in [false, true] {
            adopt(&db, a, &s.kept, &s.unticked, &desk, first, None);
            let foreign = open_on_entry(&db, a).unwrap();
            assert_eq!(foreign, HashSet::from([desk[1].id.clone()]));
            let mut r = capture();
            crate::autosave::leave_out_foreign(&mut r.payload, &mut r.window_ids, foreign);
            assert_eq!(folders(&r), ["C:\\Work"]);
        }
        // Ticked again in a later save, it is the workspace's own again.
        let all: Vec<_> = desk.iter().map(|w| w.id.clone()).collect();
        adopt(&db, a, &all, &[], &desk, false, None);
        assert!(open_on_entry(&db, a).unwrap().is_empty());
    }

    /// Saving A while in B must not make every window of A reopen minimized.
    #[test]
    fn saving_the_workspace_that_is_away_keeps_how_its_windows_were_shown() {
        let (db, a, _, desk) = in_b(true);
        let mut r = captured(&desk.0);
        let only = ["chrome".to_string(), "code".to_string()];
        leave_out_others(
            &db,
            a,
            &mut r,
            &desk.0,
            &OtherWindows::LeaveOut,
            Some(&only),
            &[],
        );
        let states: Vec<_> = r.payload.windows.iter().map(|w| w.display_state).collect();
        assert_eq!(states[..2], [DisplayState::Maximized, DisplayState::Normal]);
        assert_eq!(r.minimized_windows, 0);
    }

    #[test]
    fn the_first_save_of_a_workspace_makes_the_rest_not_its_own() {
        let (db, a, _, desk) = in_b(true);
        let c = db.create_context("C", None).unwrap().id;
        adopt(&db, c, &[id(4, "word")], &[], &desk.0, true, None);
        let foreign = open_on_entry(&db, c).unwrap();
        assert_eq!(foreign.len(), 4);
        assert!(!foreign.contains(&id(4, "word")));
        assert_eq!(windows_of(&db, a).len(), 2, "A's are still A's");
    }
}
