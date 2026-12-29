//! Reopening what an app had open: VS Code's folders, Visual Studio's
//! solutions and folders, and File Explorer's folders.
//!
//! Each saved window that had something open is started on its own command
//! line (`Code.exe --new-window --folder-uri <file:///...>`, or
//! `devenv.exe <path>`). The new desktop window is identified (the one that
//! was not there a moment ago) and moved to its saved position straight away.
//!
//! If the editor is already running, items that already have a window are left
//! alone (the normal step just repositions them), so a second double-click
//! never opens duplicates. Windows without a resolved folder or solution are
//! not touched here: they follow the ordinary behaviour for any app.

use std::collections::HashSet;
use std::time::Duration;

use cf_core::{ApplicationState, WindowState};
use cf_windows::DiscoveredWindow;

use crate::browser::{TabRestore, Wording};
use crate::window_open::{LaunchAction, WindowJob};
use crate::{window_app_id, Desktop, RestoreOptions};

/// One thing to reopen in its own window.
#[derive(Debug, Clone)]
pub(crate) struct OpenItem {
    /// Command-line arguments that open it.
    pub args: Vec<String>,
    /// Lowercased names its window title may show, to tell whether it is already open.
    pub match_names: Vec<String>,
    /// Optional deduplication key (lowercased path for Office documents) so the
    /// same document is never opened twice in one restore.
    pub dedup_key: Option<String>,
    /// The saved window's title, to find its saved position.
    pub window_title: String,
    /// Its place among the app's saved windows (the adapter keeps one entry
    /// per saved window, in the same order), to find its position when titles
    /// can't tell the windows apart.
    pub saved_index: usize,
    /// The File Explorer folder it opens. Checked before it is opened (see
    /// `folders`); nothing else is.
    pub folder: Option<String>,
}

/// What an editor needs reopened.
#[derive(Debug, Clone)]
pub(crate) struct EditorWork {
    pub items: Vec<OpenItem>,
    /// Saved items that were refused (not safe to put on a command line).
    pub notes: Vec<String>,
    /// The name an open window of this editor shows in its title.
    pub title_name: fn(&str) -> (Option<String>, Option<String>),
    pub wording: &'static Wording,
    /// The editor's name, for messages.
    pub label: &'static str,
    /// A program to start it with instead of the saved one (see
    /// `cf_detect::App::launcher`).
    pub launcher: Option<String>,
    /// Windows are told apart by number, not by name (see
    /// `cf_detect::App::counted`).
    pub counted: bool,
    /// How many windows the adapter saved (with or without a folder).
    pub saved_windows: usize,
    /// Put before the arguments when the program is already open (see
    /// `cf_detect::App::another_window`).
    pub another_window: &'static [&'static str],
}

impl EditorWork {
    pub(crate) fn count(&self) -> usize {
        self.items.len()
    }
}

/// The saved folders, solutions, projects or documents to reopen for `app`, if it carries any.
pub(crate) fn editor_work(
    app: &ApplicationState,
    desktop: &dyn Desktop,
    opts: &RestoreOptions,
) -> Option<EditorWork> {
    let (editor, state) = cf_detect::saved(app.adapter_id.as_deref(), &app.adapter_state)?;
    // Office document restoration is opt-in; when off, behave identically to a plain app.
    let is_office = cf_detect::is_office(editor.adapter_id);
    if is_office && !opts.office_documents {
        return None;
    }
    // The saved state must belong to the program it is attached to. Otherwise a
    // workspace that pairs, say, `notepad.exe` with the Windows Terminal state
    // would start the terminal launcher, or hand an editor's command-line
    // switches to some other program. Such an entry is started as a plain
    // program, with no folders or projects.
    if !(editor.is_app)(&app.application_id) {
        return None;
    }
    let wording = match editor.adapter_id {
        cf_detect::VISUAL_STUDIO => &crate::browser::SOLUTIONS,
        cf_detect::JETBRAINS => &crate::browser::PROJECTS,
        cf_detect::NOTEPADPP => &crate::browser::FILES,
        cf_detect::WORD | cf_detect::EXCEL | cf_detect::POWERPOINT => &crate::browser::DOCUMENTS,
        _ => &crate::browser::FOLDERS,
    };
    let mut items = Vec::new();
    let mut notes = Vec::new();
    for (saved_index, w) in state.windows.iter().enumerate() {
        let Some(path) = w.path.as_deref() else {
            continue;
        };
        // Never pass anything but a plain path or folder address on the command line.
        if !(editor.is_safe)(path) {
            notes.push(format!(
                "a saved {} was not safe to open and was skipped",
                wording.singular
            ));
            continue;
        }
        // Check that saved Office documents still exist on disk before passing
        // them to Word/Excel/PowerPoint (which would otherwise show a modal error).
        if is_office && !desktop.file_exists(path) {
            notes.push(format!(
                "a saved {} no longer exists and was skipped",
                wording.singular
            ));
            continue;
        }
        let mut match_names = Vec::new();
        if let Some(n) = w.name.as_deref() {
            match_names.push(n.to_lowercase());
        }
        if is_office {
            for n in cf_detect::office::match_names_for_path(path) {
                if !match_names.contains(&n) {
                    match_names.push(n);
                }
            }
        }
        items.push(OpenItem {
            args: (editor.open_args)(path, &w.tabs),
            match_names,
            dedup_key: is_office.then(|| path.to_lowercase()),
            window_title: w.window_title.clone(),
            saved_index,
            folder: (editor.adapter_id == cf_detect::EXPLORER).then(|| path.to_string()),
        });
    }
    let saved_windows = state.windows.len();
    (!items.is_empty() || !notes.is_empty()).then_some(EditorWork {
        items,
        notes,
        title_name: editor.parse_title,
        wording,
        label: editor.label,
        launcher: editor.launcher.and_then(|find| find()),
        counted: editor.counted,
        saved_windows,
        another_window: editor.another_window,
    })
}

/// For an app whose windows can't be told apart by title: which saved windows
/// already have an open window, by the same pairing the placement step uses
/// (`kept`, then title, then nearest position). The windows opened here then go exactly to
/// the places that step leaves empty. `None` when the saved windows and the
/// adapter's entries don't line up, so they can't be matched one to one.
fn counted_open(
    desktop: &dyn Desktop,
    app: &ApplicationState,
    work: &EditorWork,
    saved: &[&WindowState],
    kept: &[(usize, isize)],
) -> Option<HashSet<usize>> {
    if saved.len() != work.saved_windows {
        return None;
    }
    let windows = desktop.windows().ok()?;
    let open: Vec<&DiscoveredWindow> = (windows.iter())
        .filter(|w| window_app_id(w).as_deref() == Some(app.application_id.as_str()))
        .collect();
    Some(
        crate::copies::pair(saved, &open, kept)
            .into_iter()
            .map(|(s, _)| s)
            .collect(),
    )
}

/// Build the ordered list of editor/Explorer windows to open for `app`.
/// Launching and waiting are driven concurrently across applications by the
/// engine's main poll loop.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_windows<'a>(
    desktop: &dyn Desktop,
    app: &ApplicationState,
    exe: &str,
    work: &EditorWork,
    saved: &[&'a WindowState],
    current_titles: &[String],
    kept: &[(usize, isize)],
    env: &[(String, String)],
    opts: &RestoreOptions,
) -> (Vec<WindowJob<'a>>, TabRestore) {
    let mut out = TabRestore::default();
    let mut jobs = Vec::new();
    out.notes.extend(work.notes.iter().cloned());
    let exe = work.launcher.as_deref().unwrap_or(exe);

    let open_names: Vec<String> = current_titles
        .iter()
        .filter_map(|t| (work.title_name)(t).0)
        .map(|n| n.to_lowercase())
        .collect();
    let mut used_saved = vec![false; saved.len()];
    let mut queued_keys: HashSet<String> = HashSet::new();
    let mut opened = 0usize;
    // Windows that can't be told apart by name: the open ones are matched to
    // saved places, and the saved windows left over are the ones to reopen.
    let paired = (work.counted && !current_titles.is_empty())
        .then(|| counted_open(desktop, app, work, saved, kept))
        .flatten();

    for (index, window) in work.items.iter().enumerate() {
        // Already open: the ordinary step repositions that window.
        let already_open = if work.counted {
            match &paired {
                Some(open) => open.contains(&window.saved_index),
                // Can't match them up: count as open while there are as
                // many open as were saved.
                None => index < current_titles.len(),
            }
        } else {
            window.match_names.iter().any(|n| open_names.contains(n))
        };
        if already_open {
            continue;
        }
        if let Some(key) = &window.dedup_key {
            if !queued_keys.insert(key.clone()) {
                continue;
            }
        }

        let geometry = if work.counted && saved.len() == work.saved_windows {
            // Titles say nothing here; the saved window is known by its place.
            Some(window.saved_index).filter(|&i| !used_saved[i])
        } else {
            (0..saved.len()).find(|&i| !used_saved[i] && saved[i].title == window.window_title)
        }
        .inspect(|&i| used_saved[i] = true);

        // The first window may need the whole app to start; later ones are quick.
        let wait = if opened == 0 {
            opts.timeout
        } else {
            opts.timeout.min(Duration::from_secs(15))
        };
        let mut args = window.args.clone();
        if opened > 0 || !current_titles.is_empty() {
            args.splice(0..0, work.another_window.iter().map(|a| a.to_string()));
        }
        opened += 1;
        jobs.push(WindowJob {
            action: LaunchAction::Editor {
                exe: exe.to_string(),
                args,
                env: env.to_vec(),
            },
            saved: geometry.map(|i| (i, saved[i])),
            wait,
            what: format!("a window for a saved {}", work.wording.singular),
            label: work.label,
            item_count: 1,
            launch_log: format!(
                "opening a saved {} in {}",
                work.wording.singular, work.label
            ),
            launch_err_prefix: format!(
                "could not open a window for a saved {}",
                work.wording.singular
            ),
        });
    }
    (jobs, out)
}
