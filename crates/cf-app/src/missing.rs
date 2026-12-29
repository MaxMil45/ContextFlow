//! What the last restore could not bring back.
//!
//! An automatic save writes down what is open. Something that never came back
//! (a folder on a drive that isn't plugged in, a program that was too slow or
//! failed to start) isn't open, but nobody closed it either. So a restore
//! records what is missing, and the workspace's automatic saves keep it, until
//! it is open after all. From then on it is like everything else: closed on
//! purpose, it is left out of the next save.
//!
//! The record is one row of `app_state`, for the workspace entered last. It
//! holds all it needs, so it survives a restart of the app and doesn't depend
//! on any saved version. Without it (an older version, a damaged row) saves
//! hold what is open, as they did before.

use std::collections::{HashMap, HashSet};

use cf_browser::saved::page_key;
use cf_config::CaptureConfig;
use cf_core::{ApplicationState, ContextId, MonitorInfo, SnapshotPayload, WindowState};
use cf_engine::RestoreRun;
use cf_storage::Database;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::autosave::OpenWindow;
use crate::capture::CaptureResult;
use crate::edit::Removal;

const KEY: &str = "autosave.missing";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    workspace: String,
    /// The displays the windows below were saved with.
    monitors: Vec<MonitorInfo>,
    /// Windows (handle, process id) that are not a missing one come back
    /// late: they were open before the restore, or it put them in place.
    known: Vec<(isize, u32)>,
    items: Vec<Item>,
}

/// One saved window (or a program saved without any) that is missing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    /// Its program, without what its windows had open.
    app: ApplicationState,
    window: Option<WindowState>,
    /// What the window had open: its folder, or its tabs. Entries of
    /// `adapter_state.windows`.
    open: Vec<Value>,
    /// How many windows with the same folder did come back.
    twins: usize,
}

fn read(db: &Database, workspace: ContextId) -> Option<Record> {
    let json = db.state_value(KEY).ok().flatten()?;
    let record: Record = serde_json::from_str(&json)
        .inspect_err(|e| tracing::warn!("the record of missing windows could not be read: {e}"))
        .ok()?;
    (record.workspace == workspace.to_string()).then_some(record)
}

fn write(db: &Database, record: &Record) {
    let json = (!record.items.is_empty())
        .then(|| serde_json::to_string(record))
        .transpose()
        .unwrap_or_default();
    if let Err(e) = db.set_state_value(KEY, json.as_deref()) {
        tracing::warn!("could not record what a restore left missing: {e}");
    }
}

fn entries(app: &ApplicationState) -> &[Value] {
    app.adapter_state["windows"]
        .as_array()
        .map_or(&[], Vec::as_slice)
}

fn title(entry: &Value) -> &str {
    entry["window_title"].as_str().unwrap_or("")
}

fn path(entry: &Value) -> Option<String> {
    entry["path"].as_str().map(str::to_lowercase)
}

/// The addresses of a browser window's tabs.
fn pages(entry: &Value) -> Vec<String> {
    let tabs = entry["tabs"].as_array().map_or(&[][..], Vec::as_slice);
    tabs.iter()
        .filter_map(|t| t["url"].as_str())
        .map(page_key)
        .collect()
}

/// For each of the app's windows, the number of its entry in
/// `adapter_state.windows`: adapters write them in the order of the windows,
/// under the window's title.
fn entry_of(windows: &[(usize, &WindowState)], entries: &[Value]) -> Vec<Option<usize>> {
    let mut used = vec![false; entries.len()];
    let mut found: Vec<Option<usize>> = (windows.iter())
        .map(|(_, w)| {
            let at = (0..entries.len()).find(|&i| !used[i] && title(&entries[i]) == w.title)?;
            used[at] = true;
            Some(at)
        })
        .collect();
    if windows.len() == entries.len() {
        for (i, f) in found.iter_mut().enumerate() {
            if f.is_none() && !used[i] {
                used[i] = true;
                *f = Some(i);
            }
        }
    }
    found
}

/// The items for what `run` did not bring back of `payload`.
fn items(payload: &SnapshotPayload, run: &RestoreRun, only: &[String]) -> Vec<Item> {
    let gone: HashSet<usize> = run.missing_windows.iter().copied().collect();
    let mut out = Vec::new();
    for app in &payload.applications {
        let id = &app.application_id;
        if !only.is_empty() && !only.iter().any(|o| o.eq_ignore_ascii_case(id)) {
            continue;
        }
        let entries = entries(app);
        let mut bare = app.clone();
        if let Some(w) = bare.adapter_state.get_mut("windows") {
            *w = Value::Array(Vec::new());
        }
        let windows: Vec<(usize, &WindowState)> = (payload.windows.iter().enumerate())
            .filter(|(_, w)| w.application_id == *id)
            .collect();
        if windows.is_empty() {
            let failed = (run.steps.iter())
                .any(|s| s.application_id == *id && s.status == cf_core::RestoreStatus::Failed);
            if failed {
                out.push(Item {
                    app: bare,
                    window: None,
                    open: entries.to_vec(),
                    twins: 0,
                });
            }
            continue;
        }
        let of = entry_of(&windows, entries);
        let first = out.len();
        for ((index, window), entry) in windows.iter().zip(&of) {
            if !gone.contains(index) {
                continue;
            }
            let open: Vec<Value> = entry.map(|e| entries[e].clone()).into_iter().collect();
            let folder = open.first().and_then(path);
            let twins = (windows.iter().zip(&of))
                .filter(|((i, _), _)| !gone.contains(i))
                .filter(|(_, e)| folder.is_some() && e.and_then(|e| path(&entries[e])) == folder)
                .count();
            out.push(Item {
                app: bare.clone(),
                window: Some((*window).clone()),
                open,
                twins,
            });
        }
        // Nothing of it came back: also keep what was saved without a window.
        if out.len() - first == windows.len() {
            let rest = (entries.iter().enumerate()).filter(|(i, _)| !of.contains(&Some(*i)));
            out[first].open.extend(rest.map(|(_, e)| e.clone()));
        }
    }
    out
}

/// Record what `run`, a restore of `payload`, did not bring back to
/// `workspace`. `before` are the windows open when it began, `now` those open
/// now. With `only`, just those programs were restored: the others stay
/// recorded as they were.
pub(crate) fn remember(
    db: &Database,
    workspace: ContextId,
    payload: &SnapshotPayload,
    run: &RestoreRun,
    only: &[String],
    before: &[OpenWindow],
    now: &[OpenWindow],
) {
    let mut record = Record {
        workspace: workspace.to_string(),
        monitors: payload.monitors.clone(),
        known: (before.iter())
            .chain(now.iter().filter(|w| run.placed_windows.contains(&w.0)))
            .map(|w| (w.0, w.1))
            .collect(),
        items: items(payload, run, only),
    };
    if !only.is_empty() {
        if let Some(mut old) = read(db, workspace) {
            old.items
                .retain(|i| !(only.iter()).any(|o| o.eq_ignore_ascii_case(&i.app.application_id)));
            // Their places are of the version restored before.
            if old.monitors != record.monitors {
                fit(&mut old.items, &old.monitors, &record.monitors);
            }
            record.known.append(&mut old.known);
            record.items.append(&mut old.items);
        }
    }
    record.known.sort_unstable();
    record.known.dedup();
    write(db, &record);
}

/// The user has just saved `workspace` as reviewed: that is all there is in it.
pub(crate) fn forget(db: &Database, workspace: ContextId) {
    if read(db, workspace).is_some() {
        write(db, &Record::default());
    }
}

/// The user took `what` out of the saved version `from` of `workspace`: don't
/// put it back.
pub(crate) fn removed(
    db: &Database,
    workspace: ContextId,
    from: &SnapshotPayload,
    what: &[Removal],
) {
    let Some(mut record) = read(db, workspace) else {
        return;
    };
    let entry = |app: &str, window: usize| {
        let app = from.applications.iter().find(|a| a.application_id == app)?;
        entries(app).get(window)
    };
    for removal in what {
        match removal {
            Removal::App(app) => record.items.retain(|i| i.app.application_id != *app),
            Removal::Folder { app, window } => {
                let Some(folder) = entry(app, *window).and_then(path) else {
                    continue;
                };
                let items = record.items.iter_mut();
                for item in items.filter(|i| i.app.application_id == *app) {
                    for open in &mut item.open {
                        if path(open).as_ref() == Some(&folder) {
                            open["path"] = Value::Null;
                            open["tabs"] = Value::Array(Vec::new());
                        }
                    }
                }
            }
            Removal::Tab { app, window, tab } => {
                let Some(url) = entry(app, *window).map(|e| e["tabs"][*tab]["url"].clone()) else {
                    continue;
                };
                let items = record.items.iter_mut();
                for item in items.filter(|i| i.app.application_id == *app) {
                    for open in &mut item.open {
                        // Its number would name another tab afterwards.
                        if let Some(o) = open.as_object_mut() {
                            o.remove("active_tab");
                        }
                        if let Some(tabs) = open["tabs"].as_array_mut() {
                            tabs.retain(|t| t["url"] != url);
                        }
                    }
                }
            }
            Removal::Repo(_) => {}
        }
    }
    write(db, &record);
}

/// What is still missing from `workspace`, going by what is open now
/// (`captured`, with the handles and process ids of its windows). What is
/// open, because it was only slow or the user opened it by hand, is no longer
/// missing from now on. To be asked before anything is added to `captured`
/// that isn't open.
pub(crate) fn still_missing(
    db: &Database,
    workspace: ContextId,
    captured: &SnapshotPayload,
    ids: &[(isize, u32)],
) -> Missing {
    let Some(mut record) = read(db, workspace) else {
        return Missing::default();
    };
    let before = record.items.len();
    let known: HashSet<(isize, u32)> = record.known.iter().copied().collect();
    let mut used: HashSet<usize> = HashSet::new();
    let mut folders: HashMap<(String, String), usize> = HashMap::new();
    record.items.retain(|item| {
        let id = &item.app.application_id;
        let Some(app) = (captured.applications.iter()).find(|a| a.application_id == *id) else {
            return true;
        };
        let Some(window) = &item.window else {
            return false;
        };
        let open = entries(app);
        let windows: Vec<(usize, &WindowState)> = (captured.windows.iter().enumerate())
            .filter(|(_, w)| w.application_id == *id)
            .collect();
        let of = entry_of(&windows, open);
        // Its windows that opened since, each to be counted once.
        let new: Vec<(usize, &WindowState, Option<&Value>)> = (windows.iter().zip(&of))
            .filter(|((i, _), _)| !used.contains(i))
            .filter(|((i, _), _)| ids.get(*i).is_none_or(|w| !known.contains(w)))
            .map(|((i, w), e)| (*i, *w, e.map(|e| &open[e])))
            .collect();
        let own = item.open.first();
        if let Some(folder) = own.and_then(path) {
            // Known by its folder, wherever that is open.
            let taken = folders.entry((id.clone(), folder.clone())).or_default();
            let here = open.iter().filter(|e| path(e).as_ref() == Some(&folder));
            if here.count() > item.twins + *taken {
                *taken += 1;
                return false;
            }
        }
        let wanted = own.map(pages).unwrap_or_default();
        if !wanted.is_empty() {
            let everywhere: HashSet<String> = open.iter().flat_map(pages).collect();
            if wanted.iter().all(|p| everywhere.contains(p)) {
                return false;
            }
        }
        let back = new.iter().find(|(_, w, entry)| {
            let now = entry.map(pages).unwrap_or_default();
            if own.and_then(path).is_some() {
                // The same title, and nothing says it is another folder.
                w.title == window.title && entry.and_then(path).is_none()
            } else if !wanted.is_empty() {
                let there = wanted.iter().filter(|p| now.contains(p)).count();
                w.title == window.title || there * 2 >= wanted.len()
            } else if own.is_some() {
                w.title == window.title
            } else {
                // Nothing but the program is known of it.
                true
            }
        });
        if let Some((at, _, _)) = back {
            used.insert(*at);
        }
        back.is_none()
    });
    if record.items.len() != before {
        write(db, &record);
    }
    Missing {
        monitors: record.monitors,
        items: record.items,
    }
}

/// What a save has to add to what is open.
#[derive(Debug, Default)]
pub(crate) struct Missing {
    monitors: Vec<MonitorInfo>,
    items: Vec<Item>,
}

impl Missing {
    /// Add it to an automatic save. `rules` may have come to exclude some of
    /// it since. The added windows get the id (0, 0): no window has it, and
    /// `result.window_ids` stays as long as the list of windows.
    pub(crate) fn add_to(mut self, result: &mut CaptureResult, rules: &CaptureConfig) {
        let excluded = rules.normalized_excluded_processes();
        self.items.retain(|i| {
            !excluded.contains(&i.app.application_id)
                && !(i.window.as_ref()).is_some_and(|w| rules.title_is_excluded(&w.title))
        });
        let payload = &mut result.payload;
        fit(&mut self.items, &self.monitors, &payload.monitors);
        // Numbers of processes: the added ones must not name a captured one.
        let mut groups: HashMap<String, u32> = HashMap::new();
        for w in &payload.windows {
            let next = groups.entry(w.application_id.clone()).or_default();
            *next = (*next).max(w.process_group.map_or(0, |g| g.saturating_add(1)));
        }
        let aligned = result.window_ids.len() == payload.windows.len();
        for mut item in self.items {
            let id = item.app.application_id.clone();
            if let Some(w) = &mut item.window {
                if rules.title_is_hidden(&w.title) {
                    w.title = cf_core::HIDDEN_TITLE.into();
                    if let Some(own) = item.open.first_mut() {
                        own["window_title"] = cf_core::HIDDEN_TITLE.into();
                    }
                }
            }
            let at = (payload.applications.iter()).position(|a| a.application_id == id);
            let app = match at {
                Some(at) => &mut payload.applications[at],
                None => {
                    payload.applications.push(item.app.clone());
                    payload.applications.last_mut().expect("just added")
                }
            };
            if !item.open.is_empty() && !app.adapter_state["windows"].is_array() {
                // Its open windows were saved without what is in them.
                app.adapter_id = item.app.adapter_id.clone();
                app.adapter_state = item.app.adapter_state.clone();
                if app.adapter_id.as_deref() != Some(cf_browser::ADAPTER_ID) {
                    let bare = (payload.windows.iter())
                        .filter(|w| w.application_id == id)
                        .map(|w| cf_detect::Window {
                            window_title: w.title.clone(),
                            name: None,
                            path: None,
                            tabs: Vec::new(),
                        })
                        .filter_map(|w| serde_json::to_value(w).ok());
                    app.adapter_state["windows"] = bare.collect();
                }
            }
            if let Some(open) = (app.adapter_state.get_mut("windows")).and_then(Value::as_array_mut)
            {
                // A browser whose tabs couldn't be read has all of its last
                // save again, these among them.
                let there: HashSet<String> = open.iter().flat_map(pages).collect();
                open.extend(item.open.into_iter().filter(|e| {
                    let pages = pages(e);
                    pages.is_empty() || !pages.iter().all(|p| there.contains(p))
                }));
            }
            if let Some(mut w) = item.window {
                w.process_group = w
                    .process_group
                    .map(|g| g.saturating_add(groups.get(&id).copied().unwrap_or(0)));
                payload.windows.push(w);
                if aligned {
                    result.window_ids.push((0, 0));
                }
            }
        }
    }
}

/// Move the windows to the same share of the displays there are `now`.
fn fit(items: &mut [Item], saved: &[MonitorInfo], now: &[MonitorInfo]) {
    if saved.is_empty() || now.is_empty() {
        return;
    }
    for w in items.iter_mut().filter_map(|i| i.window.as_mut()) {
        let on = w.monitor_id.as_deref();
        w.rect = cf_core::geometry::scale_to_layout(&w.rect, on, saved, now);
    }
}

#[cfg(test)]
mod tests;
