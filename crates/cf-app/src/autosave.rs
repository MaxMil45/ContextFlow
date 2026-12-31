//! Saving the workspace you are leaving, so coming back finds it as you left it.
//!
//! Every way of switching (the app, the switcher, the tray, a desktop icon, the
//! CLI) runs this before the leave rules close anything. It is careful about
//! what it saves:
//!
//! * nothing, if none of the workspace's saved programs are open (an emptied
//!   desktop must never overwrite the newest snapshot with an empty one);
//! * nothing, if the layout is the same as the newest snapshot (so switching
//!   back and forth doesn't fill the history with copies);
//! * otherwise a snapshot marked as an auto-save, which keeps the last note
//!   and repositories, and which retention counts separately from the
//!   snapshots you saved on purpose.
//!
//! What the last restore could not bring back is kept in it ([`crate::missing`]):
//! it is not open, but nobody closed it.
//!
//! A checkpoint (the save every few minutes while you work) can also catch the
//! desk halfway to something else. One that looks like it ([`half_gone`]) is
//! kept in the history, but set aside: restoring still gives the version before.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use cf_config::Config;
use cf_core::{ContextId, Snapshot, SnapshotPayload};
use cf_storage::{Database, SaveMode, SnapshotOrigin, StorageError};
use serde_json::Value;

use crate::capture;

/// Where [`remember_entry`] keeps the windows that were open when a workspace
/// was entered but are not its own:
/// `{"workspace": "<id>", "windows": [[<handle>, <process id>, "<app id>"], ...]}`.
const ENTERED_WITH: &str = "autosave.entered_with";

/// Deadline (Unix milliseconds) until which automatic saves are paused while
/// screens are settling after a display change and awaiting layout recovery.
const DISPLAY_SETTLING_UNTIL: &str = "autosave.display_settling_until";

/// Pause automatic saves until `until` while screens settle after a display
/// change so a scrambled layout is never recorded over the good one.
pub fn pause_for_display_change(db: &Database, until: chrono::DateTime<chrono::Utc>) {
    let ms = until.timestamp_millis().to_string();
    if let Err(e) = db.set_state_value(DISPLAY_SETTLING_UNTIL, Some(&ms)) {
        tracing::warn!("could not pause automatic saves for display change: {e}");
    }
}

/// Resume automatic saves immediately once display-change recovery finishes or
/// is skipped.
pub fn clear_display_change_pause(db: &Database) {
    if let Err(e) = db.set_state_value(DISPLAY_SETTLING_UNTIL, None) {
        tracing::warn!("could not clear display-change autosave pause: {e}");
    }
}

/// Whether automatic saves are currently paused because screens just changed.
pub fn is_display_change_paused(db: &Database, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Some(raw) = db.state_value(DISPLAY_SETTLING_UNTIL).ok().flatten() else {
        return false;
    };
    raw.parse::<i64>()
        .is_ok_and(|until_ms| now.timestamp_millis() < until_ms)
}

/// A window: its handle, its process id and the application it belongs to.
/// All three must match, so a handle Windows hands out again (after the window
/// closed, or after a restart) is never taken for the old window.
pub type OpenWindow = (isize, u32, String);

/// The windows open before a switch entered a workspace that are not that
/// workspace's own: what was left open by whatever came before (often the
/// workspace just left, whose programs a switch doesn't close). Its automatic
/// saves leave them out ([`leave_out_foreign`]); otherwise each workspace
/// would slowly take in the programs and tabs of all the others.
///
/// * `before`: the windows open just before the restore began;
/// * `placed`: the windows the restore put in place
///   ([`cf_engine::RestoreRun::placed_windows`]). One it found already open
///   and took over is the workspace's own;
/// * `open_now`: the windows open now, to know which programs `placed` are of
///   and which of `before` are still there.
///
/// A window of a program the workspace has (`restored`) is only left out when
/// the restore did put a window of that program in place: if it couldn't (the
/// program runs as administrator, say), the windows already open may be the
/// very ones the workspace wants, so they are kept.
pub fn foreign_windows(
    restored: &SnapshotPayload,
    before: &[OpenWindow],
    placed: &[isize],
    open_now: &[OpenWindow],
) -> Vec<OpenWindow> {
    let placed: HashSet<isize> = placed.iter().copied().collect();
    let own: HashSet<&str> = restored
        .applications
        .iter()
        .map(|a| a.application_id.as_str())
        .collect();
    let in_place: HashSet<&str> = open_now
        .iter()
        .filter(|w| placed.contains(&w.0))
        .map(|w| w.2.as_str())
        .collect();
    let still_open: HashSet<&OpenWindow> = open_now.iter().collect();
    let mut foreign: Vec<OpenWindow> = before
        .iter()
        .filter(|w| still_open.contains(w) && !placed.contains(&w.0))
        .filter(|w| !own.contains(w.2.as_str()) || in_place.contains(w.2.as_str()))
        .cloned()
        .collect();
    foreign.sort();
    foreign.dedup();
    foreign
}

/// Record the [`foreign_windows`] of the workspace a switch has just entered.
/// Windows opened after entering are saved as usual, even of a program that
/// was already open, and so is everything in a save you ask for yourself
/// ("Save what's open now", quick capture).
pub fn remember_entry(db: &Database, workspace: ContextId, foreign: &[OpenWindow]) {
    let value = serde_json::json!({ "workspace": workspace.to_string(), "windows": foreign });
    if let Err(e) = db.set_state_value(ENTERED_WITH, Some(&value.to_string())) {
        tracing::warn!("could not record the windows open on entering a workspace: {e}");
    }
}

/// The windows [`remember_entry`] recorded for `workspace` (`None` if the last
/// workspace entered was another one, or the record can't be read).
pub(crate) fn open_on_entry(db: &Database, workspace: ContextId) -> Option<HashSet<OpenWindow>> {
    let value = db
        .state_value(ENTERED_WITH)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())?;
    if value["workspace"].as_str() != Some(workspace.to_string().as_str()) {
        return None;
    }
    serde_json::from_value(value["windows"].clone()).ok()
}

/// Take the `foreign` windows (see [`foreign_windows`]) out of an automatic
/// save: the windows themselves, a program left with none of its windows, and
/// in a program that stays, what those windows had open (a browser window's
/// tabs, an editor window's folder). `ids` are the captured windows' handles
/// and process ids, in the order of `captured.windows`
/// ([`capture::CaptureResult::window_ids`]), and stay so. (With window capture switched
/// off, capture finds no programs at all, so there is nothing to take out.)
pub fn leave_out_foreign(
    captured: &mut SnapshotPayload,
    ids: &mut Vec<(isize, u32)>,
    foreign: HashSet<OpenWindow>,
) {
    // Without the ids of every window, they can't be told apart: keep all.
    if foreign.is_empty() || ids.len() != captured.windows.len() {
        return;
    }
    // For each (application, title), whether each of its windows is taken
    // out, in capture order: adapters save one entry per window they matched,
    // in that same order, under the window's title.
    let mut by_title: HashMap<(String, String), Vec<bool>> = HashMap::new();
    let mut dropped_apps: HashSet<String> = HashSet::new();
    let mut was = std::mem::take(ids).into_iter();
    captured.windows.retain(|w| {
        let (hwnd, pid) = was.next().expect("as many ids as windows");
        let out = foreign.contains(&(hwnd, pid, w.application_id.clone()));
        by_title
            .entry((w.application_id.clone(), w.title.clone()))
            .or_default()
            .push(out);
        if out {
            dropped_apps.insert(w.application_id.clone());
        } else {
            ids.push((hwnd, pid));
        }
        !out
    });
    if dropped_apps.is_empty() {
        return;
    }
    let left_apps: HashSet<&str> = captured
        .windows
        .iter()
        .map(|w| w.application_id.as_str())
        .collect();
    captured.applications.retain(|a| {
        let id = a.application_id.as_str();
        !dropped_apps.contains(id) || left_apps.contains(id)
    });
    // What the dropped windows had open, matched by title as capture matched
    // it. When a title is shared and the adapter saved an entry for each of
    // those windows, the order tells them apart. When it saved fewer, which
    // entry is whose can't be told: they stay unless every window with that
    // title goes.
    for app in &mut captured.applications {
        let Some(saved) = app
            .adapter_state
            .get_mut("windows")
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        let mut seen: HashMap<String, usize> = HashMap::new();
        let counts = {
            let mut c: HashMap<String, usize> = HashMap::new();
            for w in saved.iter() {
                *c.entry(w["window_title"].as_str().unwrap_or("").to_string())
                    .or_default() += 1;
            }
            c
        };
        saved.retain(|w| {
            let title = w["window_title"].as_str().unwrap_or("").to_string();
            let Some(flags) = by_title.get(&(app.application_id.clone(), title.clone())) else {
                return true;
            };
            let k = seen.entry(title.clone()).or_default();
            let nth = *k;
            *k += 1;
            if counts.get(&title) == Some(&flags.len()) {
                !flags[nth]
            } else {
                !flags.iter().all(|out| *out)
            }
        });
    }
}

/// What happened to the workspace being left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoSave {
    /// The workspace that was left, if there was one.
    pub from: Option<String>,
    /// The version saved for it, if one was.
    pub saved_version: Option<u32>,
    /// Why nothing was saved, in words for the user.
    pub note: Option<String>,
    /// Something that should have been saved wasn't (the save failed). Every
    /// other reason for not saving is expected (the workspace is set not to
    /// save, nothing changed, none of its programs are open), and the person
    /// should not be bothered with it: only this one is worth a warning.
    pub problem: bool,
    /// The workspace asks to be told when it is saved automatically.
    pub notify: bool,
}

/// Whether a capture should become an auto-save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Save,
    /// None of the programs the workspace saved before are open.
    NothingOpen,
    /// The layout is the same as the newest snapshot.
    Unchanged,
    /// The newest snapshot has no programs in it, so there is nothing to keep
    /// up to date: the workspace is effectively switched off. (Saving what
    /// happens to be open into it would turn an empty workspace into a copy of
    /// the whole desktop.)
    NothingTracked,
}

/// Remove volatile window/tab titles from `adapter_state` so title changes
/// (like an unread-count badge or edited-file dot) never trigger auto-saves.
fn strip_adapter_titles(state: &Value) -> Value {
    let mut out = state.clone();
    if let Some(windows) = out.get_mut("windows").and_then(Value::as_array_mut) {
        for w in windows {
            if let Some(obj) = w.as_object_mut() {
                obj.remove("window_title");
                if let Some(tabs) = obj.get_mut("tabs").and_then(Value::as_array_mut) {
                    for t in tabs {
                        if let Some(tobj) = t.as_object_mut() {
                            tobj.remove("title");
                        }
                    }
                }
            }
        }
    }
    out
}

/// The parts of a payload that matter for restoring it. Window titles change
/// constantly (a new tab, an unsaved-file marker), and capture metadata always
/// differs, so neither counts as a change.
fn layout(p: &SnapshotPayload) -> Value {
    let mut apps: Vec<Value> = p
        .applications
        .iter()
        .map(|a| {
            serde_json::json!([
                a.application_id,
                a.executable_path,
                a.launch_arguments,
                strip_adapter_titles(&a.adapter_state)
            ])
        })
        .collect();
    apps.sort_by_key(|v| v.to_string());
    let mut windows: Vec<Value> = p
        .windows
        .iter()
        .map(|w| {
            serde_json::json!([
                w.application_id,
                w.monitor_id,
                w.rect.x,
                w.rect.y,
                w.rect.width,
                w.rect.height,
                w.display_state.as_str()
            ])
        })
        .collect();
    windows.sort_by_key(|v| v.to_string());
    let mut git: Vec<Value> = p
        .git
        .iter()
        .map(|g| {
            serde_json::json!([
                g.repository_path,
                g.branch,
                g.head_commit,
                g.staged,
                g.modified,
                g.untracked
            ])
        })
        .collect();
    git.sort_by_key(|v| v.to_string());
    serde_json::json!([apps, windows, git])
}

/// Decide what to do with `captured`, given the newest snapshot (if any).
pub fn decide(previous: Option<&SnapshotPayload>, captured: &SnapshotPayload) -> Decision {
    let Some(previous) = previous else {
        return if captured.applications.is_empty() {
            Decision::NothingOpen
        } else {
            Decision::Save
        };
    };
    if previous.applications.is_empty() {
        return Decision::NothingTracked;
    }
    let expected: HashSet<&str> = previous
        .applications
        .iter()
        .map(|a| a.application_id.as_str())
        .collect();
    let any_open = captured
        .applications
        .iter()
        .any(|a| expected.contains(a.application_id.as_str()));
    if !expected.is_empty() && !any_open {
        return Decision::NothingOpen;
    }
    if layout(previous) == layout(captured) {
        return Decision::Unchanged;
    }
    Decision::Save
}

/// Whether at least half of the programs saved in `previous` are gone from
/// `captured`: the desk is then more likely on its way to something else than a
/// new version of the same one. Programs that were added don't count, nor do
/// moved windows or changed tabs.
fn half_gone(previous: &SnapshotPayload, captured: &SnapshotPayload) -> bool {
    let ids = |p: &SnapshotPayload| -> HashSet<String> {
        let ids = p.applications.iter().map(|a| a.application_id.clone());
        ids.collect()
    };
    let (before, now) = (ids(previous), ids(captured));
    let gone = before.difference(&now).count();
    gone > 0 && gone * 2 >= before.len()
}

/// Whether the last version saved is this same desk, already set aside.
fn already_set_aside(db: &Database, workspace: ContextId, captured: &SnapshotPayload) -> bool {
    let last = db.list_snapshots(workspace).ok();
    last.and_then(|all| db.get_snapshot(workspace, Some(all.first()?.version)).ok())
        .is_some_and(|s| s.payload.is_set_aside() && layout(&s.payload) == layout(captured))
}

/// The newest snapshot to compare with, or `None` when there is none to go by:
/// nothing was saved yet, or it is damaged (a new save is then worth more than
/// refusing). Any other error means the database can't be read right now, and
/// passing that off as "nothing saved" would skip the checks in [`decide`].
fn last_save(read: Result<Snapshot, StorageError>) -> Result<Option<Snapshot>, StorageError> {
    match read {
        Ok(s) => Ok(Some(s)),
        Err(StorageError::NotFound(_)) => Ok(None),
        Err(e @ StorageError::Integrity(_)) => {
            tracing::warn!("auto-save before leaving: the last save is damaged: {e}");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Save the active workspace before leaving it for `target` (or just leaving
/// it, with `None`). Never fails: problems are reported in [`AutoSave::note`].
/// `leave_note` is a line the user wrote as they left ("finish the migration
/// test"): it replaces the carried-over note, and a new note is a reason to save
/// even when the layout hasn't changed.
pub fn save_active(
    db: &mut Database,
    cfg: &Config,
    target: Option<ContextId>,
    leave_note: Option<&str>,
    log: &mut dyn FnMut(&str),
) -> AutoSave {
    save_active_with(db, cfg, target, leave_note, chrono::Utc::now(), None, log)
}

/// Background checkpoint save for the active workspace: skips while screens are
/// settling after a display change so a scrambled desk is never recorded over
/// the good layout.
pub fn save_checkpoint(db: &mut Database, cfg: &Config, log: &mut dyn FnMut(&str)) -> AutoSave {
    save_checkpoint_with(db, cfg, chrono::Utc::now(), None, log)
}

/// [`save_active`] with an injected timestamp and optional pre-captured result,
/// for deterministic tests. Deliberate switches and leaves always save (keeping
/// tabs, folders and any leave note) and end any pending display-change pause
/// for the workspace being left.
pub fn save_active_with(
    db: &mut Database,
    cfg: &Config,
    target: Option<ContextId>,
    leave_note: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
    captured_override: Option<capture::CaptureResult>,
    log: &mut dyn FnMut(&str),
) -> AutoSave {
    save_inner(
        db,
        cfg,
        target,
        leave_note,
        now,
        captured_override,
        false,
        log,
    )
}

/// [`save_checkpoint`] with an injected timestamp and optional pre-captured
/// result, for deterministic tests.
pub fn save_checkpoint_with(
    db: &mut Database,
    cfg: &Config,
    now: chrono::DateTime<chrono::Utc>,
    captured_override: Option<capture::CaptureResult>,
    log: &mut dyn FnMut(&str),
) -> AutoSave {
    save_inner(db, cfg, None, None, now, captured_override, true, log)
}

/// Save the desk, and keep the note for coming back even when no version is
/// saved (see [`crate::return_note`]).
#[allow(clippy::too_many_arguments)]
fn save_inner(
    db: &mut Database,
    cfg: &Config,
    target: Option<ContextId>,
    leave_note: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
    captured_override: Option<capture::CaptureResult>,
    is_checkpoint: bool,
    log: &mut dyn FnMut(&str),
) -> AutoSave {
    let active = db.active_context().ok().flatten();
    let note = crate::return_note::tidy(leave_note)
        .or_else(|| active.and_then(|id| crate::return_note::kept(db, id)));
    let out = save_desk(
        db,
        cfg,
        target,
        leave_note,
        now,
        captured_override,
        is_checkpoint,
        log,
    );
    // `from` is set only when this workspace is the one being left.
    if let (Some(id), Some(note), Some(_)) = (active, note, &out.from) {
        crate::return_note::keep(db, id, note);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn save_desk(
    db: &mut Database,
    cfg: &Config,
    target: Option<ContextId>,
    leave_note: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
    captured_override: Option<capture::CaptureResult>,
    is_checkpoint: bool,
    log: &mut dyn FnMut(&str),
) -> AutoSave {
    let mut out = AutoSave::default();
    // Not being able to read what is active is not the same as nothing being
    // active: the workspace may be about to lose its layout.
    let unreadable = |out: AutoSave, e: StorageError| {
        tracing::warn!("auto-save before leaving: the workspace could not be read: {e}");
        AutoSave {
            note: Some(format!("It could not be read, so it was not saved: {e}.")),
            problem: true,
            ..out
        }
    };
    let active = match db.active_context() {
        Ok(Some(active)) => active,
        Ok(None) => return out,
        Err(e) => return unreadable(out, e),
    };
    if target == Some(active) {
        return out;
    }
    if !is_checkpoint && is_display_change_paused(db, now) {
        // Deliberate switch or leave: end any pending display-change recovery
        // for the workspace being left and proceed with the normal save.
        clear_display_change_pause(db);
    }
    let prev = match db.find_context(&active.to_string()) {
        Ok(prev) => prev,
        Err(StorageError::NotFound(_)) => return out,
        Err(e) => return unreadable(out, e),
    };
    out.from = Some(prev.name.clone());
    if !cfg.app.auto_save_on_switch {
        out.note = Some("Saving before switching is turned off.".into());
        return out;
    }
    if prev.is_archived {
        out.note = Some("It is archived, so it was not saved.".into());
        return out;
    }
    if is_checkpoint && is_display_change_paused(db, now) {
        out.note =
            Some("Screens are still settling after a display change, so it was not saved.".into());
        return out;
    }
    match db.save_mode(prev.id).unwrap_or_default() {
        SaveMode::Fixed => {
            out.note =
                Some("It is set to always restore as you captured it, so it was not saved.".into());
            return out;
        }
        SaveMode::Notify => out.notify = true,
        SaveMode::Auto => {}
    }
    let previous = match last_save(db.get_snapshot(prev.id, None)) {
        Ok(previous) => previous,
        Err(e) => return unreadable(out, e),
    };
    // Only re-inspect repositories for a workspace the user has approved: git
    // can run repository-configured programs (clean filters), so an imported,
    // not-yet-trusted workspace's saved repository paths are left alone and its
    // earlier git details kept as they are.
    let trusted = db.is_trusted(prev.id).unwrap_or(false);
    let repos: Vec<PathBuf> = if trusted {
        previous
            .iter()
            .flat_map(|s| s.payload.git.iter())
            .map(|g| PathBuf::from(&g.repository_path))
            .collect()
    } else {
        Vec::new()
    };
    // A note written as you leave wins; otherwise keep the last one, so "where
    // you left off" still says what you were doing.
    let previous_note = crate::return_note::kept(db, prev.id).or_else(|| {
        previous
            .as_ref()
            .and_then(|s| s.payload.own_note().map(str::to_owned))
    });
    let new_note = crate::return_note::tidy(leave_note);
    let note_changed = new_note.is_some() && new_note != previous_note;
    let notes: Vec<String> = new_note.or(previous_note).into_iter().collect();

    let injected_now = captured_override.is_some();
    log(&format!("Saving “{}”", prev.name));
    let mut result = captured_override.unwrap_or_else(|| {
        capture::capture(capture::CaptureOptions::from_config(cfg, &repos, notes))
    });
    capture::keep_uninspected_repos(&mut result, previous.as_ref().map(|s| &s.payload));
    if !trusted {
        if let Some(prev_payload) = previous.as_ref().map(|s| &s.payload) {
            result.payload.git.extend(prev_payload.git.iter().cloned());
        }
    }
    if result.windows_failed {
        // Without the list of open windows the capture can't tell an empty
        // desktop from one it couldn't see; treating it as "nothing open"
        // would let cleanup close programs whose layout was never saved.
        tracing::warn!("auto-save before leaving: the open windows could not be listed");
        out.note = Some("Its open windows could not be listed, so it was not saved.".into());
        out.problem = true;
        return out;
    }
    leave_out_foreign(
        &mut result.payload,
        &mut result.window_ids,
        open_on_entry(db, prev.id).unwrap_or_default(),
    );
    // What the last restore couldn't bring back, unless it is open by now.
    let missing = crate::missing::still_missing(db, prev.id, &result.payload, &result.window_ids);
    // After that, because these are the workspace's own tabs.
    capture::keep_unread_tabs(
        &mut result,
        previous.as_ref().map(|s| &s.payload),
        &cfg.browser,
        &cfg.capture,
    );

    // Whether anything is open is asked of the desk as it is, without what is
    // only kept.
    let nothing_open =
        decide(previous.as_ref().map(|s| &s.payload), &result.payload) == Decision::NothingOpen;
    missing.add_to(&mut result, &cfg.capture);

    let decision = match decide(previous.as_ref().map(|s| &s.payload), &result.payload) {
        _ if nothing_open => Decision::NothingOpen,
        Decision::Unchanged if note_changed => Decision::Save,
        d => d,
    };
    // Only for a checkpoint: leaving is deliberate, and what is open then is how
    // the workspace was left.
    let set_aside = is_checkpoint
        && decision == Decision::Save
        && previous
            .as_ref()
            .is_some_and(|s| half_gone(&s.payload, &result.payload));
    if set_aside {
        if already_set_aside(db, prev.id, &result.payload) {
            out.note = Some("Nothing had changed since its last save.".into());
            return out;
        }
        result.payload.set_aside();
    }
    match decision {
        Decision::NothingOpen => {
            out.note = Some("None of its programs were open, so the last save was kept.".into());
        }
        Decision::Unchanged => {
            if let Some(s) = &previous {
                let windows = &result.payload.windows;
                crate::same_windows::remember_again(db, s, windows, &result.window_ids);
                crate::pictures::take_if_none(db, cfg, s, &result);
            }
            out.note = Some("Nothing had changed since its last save.".into());
        }
        Decision::NothingTracked => {
            out.note =
                Some("Nothing is saved in it, so there is nothing to keep up to date.".into());
        }
        Decision::Save => {
            // Re-check right before writing: a display change that arrived while
            // a background checkpoint was reading the desktop must not record a
            // scrambled layout.
            if is_checkpoint {
                let check_now = if injected_now {
                    now
                } else {
                    chrono::Utc::now()
                };
                if is_display_change_paused(db, check_now) {
                    out.note = Some(
                        "Screens changed while saving, so the layout was not overwritten.".into(),
                    );
                    return out;
                }
            }
            match db.create_snapshot_as(
                prev.id,
                result.payload,
                result.status,
                SnapshotOrigin::Auto,
            ) {
                Ok(snap) => {
                    out.saved_version = Some(snap.version);
                    crate::same_windows::remember(db, snap.id, &result.window_ids);
                    crate::pictures::take(db, cfg, &snap, &result.window_ids, &result.no_picture);
                    if set_aside {
                        out.note = Some(
                            "Much of it was closed, so this save is only kept in its history."
                                .into(),
                        );
                    }
                    tracing::info!(workspace = %prev.name, version = snap.version, "auto-saved before leaving");
                    // Auto-saves have their own small allowance; the user's own rules
                    // apply to the rest only when automatic pruning is turned on.
                    let policy = cfg
                        .retention
                        .auto_prune
                        .then(|| crate::maintenance::retention_policy(cfg))
                        .flatten()
                        .unwrap_or_default();
                    if let Err(e) = db.prune(prev.id, &policy, chrono::Utc::now()) {
                        tracing::warn!("pruning after an auto-save failed: {e}");
                    }
                    crate::pictures::tidy(db);
                }
                Err(e) => {
                    tracing::warn!("auto-save before leaving failed: {e}");
                    out.note = Some(format!("It could not be saved: {e}."));
                    out.problem = true;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{ApplicationState, DisplayState, Rect, WindowState};

    fn app(id: &str) -> ApplicationState {
        ApplicationState {
            application_id: id.into(),
            executable_path: format!("C:\\{id}.exe"),
            launch_arguments: Vec::new(),
            working_directory: None,
            adapter_id: None,
            adapter_state: Value::Null,
        }
    }

    fn window(id: &str, x: i32, title: &str) -> WindowState {
        WindowState {
            application_id: id.into(),
            title: title.into(),
            window_class: None,
            monitor_id: Some("M1".into()),
            rect: Rect {
                x,
                y: 0,
                width: 800,
                height: 600,
            },
            display_state: DisplayState::Normal,
            process_group: None,
        }
    }

    fn payload(apps: &[&str], windows: Vec<WindowState>) -> SnapshotPayload {
        SnapshotPayload {
            applications: apps.iter().map(|a| app(a)).collect(),
            windows,
            ..Default::default()
        }
    }

    #[test]
    fn an_emptied_desktop_never_replaces_the_last_save() {
        let before = payload(&["code", "chrome"], vec![window("code", 0, "a")]);
        let now = payload(&["spotify"], vec![window("spotify", 0, "music")]);
        assert_eq!(decide(Some(&before), &now), Decision::NothingOpen);
        assert_eq!(
            decide(Some(&before), &payload(&[], vec![])),
            Decision::NothingOpen
        );
    }

    #[test]
    fn title_and_metadata_changes_are_not_a_new_layout() {
        let mut before = payload(&["code"], vec![window("code", 0, "main.rs - ContextFlow")]);
        before.applications[0].adapter_state = serde_json::json!({
            "windows": [{
                "window_title": "Inbox (1) - Chrome",
                "tabs": [{"url": "https://mail.example.com", "title": "Inbox (1)"}]
            }]
        });
        let mut now = payload(
            &["code"],
            vec![window("code", 0, "● main.rs - ContextFlow")],
        );
        now.applications[0].adapter_state = serde_json::json!({
            "windows": [{
                "window_title": "Inbox (2) - Chrome",
                "tabs": [{"url": "https://mail.example.com", "title": "Inbox (2)"}]
            }]
        });
        now.metadata.insert("capture_ms".into(), Value::from(123));
        assert_eq!(decide(Some(&before), &now), Decision::Unchanged);

        // Changing a tab URL still triggers an auto-save.
        let mut changed_url = now.clone();
        changed_url.applications[0].adapter_state["windows"][0]["tabs"][0]["url"] =
            Value::from("https://docs.example.com");
        assert_eq!(decide(Some(&before), &changed_url), Decision::Save);
    }

    #[test]
    fn a_moved_window_or_new_program_is_saved() {
        let before = payload(&["code"], vec![window("code", 0, "a")]);
        let moved = payload(&["code"], vec![window("code", 400, "a")]);
        assert_eq!(decide(Some(&before), &moved), Decision::Save);
        let added = payload(&["code", "chrome"], vec![window("code", 0, "a")]);
        assert_eq!(decide(Some(&before), &added), Decision::Save);
    }

    #[test]
    fn a_workspace_with_nothing_saved_in_it_is_left_alone() {
        // Everything was removed from it (or it was captured empty): leaving it
        // must not fill it with whatever else is open.
        let empty = payload(&[], vec![]);
        let desktop = payload(&["code", "chrome"], vec![window("code", 0, "a")]);
        assert_eq!(decide(Some(&empty), &desktop), Decision::NothingTracked);
        assert_eq!(decide(Some(&empty), &empty), Decision::NothingTracked);
        // A first save of a workspace that has no snapshot yet is unchanged.
        assert_eq!(decide(None, &desktop), Decision::Save);
    }

    #[test]
    fn only_a_failed_save_is_a_problem() {
        // Not saving for an ordinary reason says why, but is not a problem.
        let quiet = AutoSave {
            note: Some("Nothing had changed since its last save.".into()),
            ..Default::default()
        };
        assert!(!quiet.problem);
    }

    #[test]
    fn an_unreadable_last_save_is_not_taken_for_no_save() {
        let none = last_save(Err(StorageError::NotFound("no snapshot".into())));
        assert!(matches!(none, Ok(None)));
        let damaged = last_save(Err(StorageError::Integrity("hash".into())));
        assert!(matches!(damaged, Ok(None)));
        let locked = last_save(Err(StorageError::Conflict("busy".into())));
        assert!(locked.is_err());
    }

    /// Both reads fail before anything on the desktop is looked at.
    #[test]
    fn a_database_that_cannot_be_read_is_reported_as_a_problem() {
        // What is active, then the last save of what is active.
        for table in ["app_state", "context_snapshots"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("cf.db");
            let mut db = Database::open(&path).unwrap();
            let a = db.create_context("A", None).unwrap();
            db.set_active_context(Some(a.id)).unwrap();
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute_batch(&format!("ALTER TABLE {table} RENAME TO gone"))
                .unwrap();
            let out = save_active(&mut db, &Config::default(), None, None, &mut |_| {});
            assert!(out.problem, "{table}: {out:?}");
            assert_eq!(out.saved_version, None);
            assert!(out.note.unwrap().contains("could not be read"), "{table}");
        }
    }

    #[test]
    fn a_first_save_needs_something_open() {
        assert_eq!(decide(None, &payload(&[], vec![])), Decision::NothingOpen);
        assert_eq!(decide(None, &payload(&["code"], vec![])), Decision::Save);
    }

    #[test]
    fn a_workspace_kept_as_captured_is_never_auto_saved() {
        let mut db = Database::open_in_memory().unwrap();
        let chess = db.create_context("Chess", None).unwrap();
        let focus = db.create_context("Focus", None).unwrap();
        db.set_active_context(Some(chess.id)).unwrap();
        db.set_save_mode(chess.id, SaveMode::Fixed).unwrap();
        let out = save_active(
            &mut db,
            &Config::default(),
            Some(focus.id),
            Some("note"),
            &mut |_| {},
        );
        assert_eq!(out.from.as_deref(), Some("Chess"));
        assert_eq!(out.saved_version, None);
        assert!(out.note.unwrap().contains("always restore"));
        assert!(db.list_snapshots(chess.id).unwrap().is_empty());
    }

    #[test]
    fn switching_to_the_same_workspace_saves_nothing() {
        let mut db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap();
        db.set_active_context(Some(a.id)).unwrap();
        assert_eq!(
            save_active(&mut db, &Config::default(), Some(a.id), None, &mut |_| {}),
            AutoSave::default()
        );
    }

    fn w(hwnd: isize, app: &str) -> OpenWindow {
        (hwnd, 100 + hwnd as u32, app.to_string())
    }

    fn ids(handles: &[isize]) -> Vec<(isize, u32)> {
        handles.iter().map(|h| (*h, 100 + *h as u32)).collect()
    }

    fn set(windows: &[OpenWindow]) -> HashSet<OpenWindow> {
        windows.iter().cloned().collect()
    }

    fn browser(windows: &[&str]) -> ApplicationState {
        let mut chrome = app("chrome");
        chrome.adapter_state = serde_json::json!({
            "schema_version": 1,
            "browser": "chrome",
            "windows": windows
                .iter()
                .map(|t| serde_json::json!({ "window_title": t, "tabs": [] }))
                .collect::<Vec<_>>(),
        });
        chrome
    }

    fn saved_titles(a: &ApplicationState) -> Vec<&str> {
        a.adapter_state["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["window_title"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn what_the_last_workspace_left_open_is_foreign() {
        // Entering B (code). A's chrome and notes were open before.
        let b = payload(&["code"], vec![window("code", 0, "B")]);
        let before = [w(1, "chrome"), w(2, "notes")];
        let now = [w(1, "chrome"), w(2, "notes"), w(3, "code")];
        assert_eq!(
            foreign_windows(&b, &before, &[3], &now),
            vec![w(1, "chrome"), w(2, "notes")]
        );
    }

    #[test]
    fn a_window_the_restore_took_over_is_its_own() {
        // B has chrome too. Window 1 was open and the restore placed it; window
        // 2 (A's other chrome window) it left alone.
        let b = payload(&["chrome"], vec![window("chrome", 0, "B's tabs")]);
        let before = [w(1, "chrome"), w(2, "chrome")];
        assert_eq!(
            foreign_windows(&b, &before, &[1], &before),
            vec![w(2, "chrome")]
        );
    }

    #[test]
    fn windows_of_a_program_the_restore_could_not_place_are_kept() {
        // B has an admin tool the restore couldn't move: its open windows may
        // be the very ones B wants.
        let b = payload(&["admin"], vec![window("admin", 0, "B")]);
        let before = [w(1, "admin")];
        assert!(foreign_windows(&b, &before, &[], &before).is_empty());
    }

    #[test]
    fn windows_closed_during_the_switch_are_not_recorded() {
        let b = payload(&["code"], vec![]);
        let before = [w(1, "chrome"), w(2, "notes")];
        let now = [w(2, "notes")];
        assert_eq!(foreign_windows(&b, &before, &[], &now), vec![w(2, "notes")]);
    }

    #[test]
    fn programs_left_open_by_the_last_workspace_are_not_taken_in() {
        let mut captured = payload(
            &["code", "chrome"],
            vec![window("code", 0, "B"), window("chrome", 10, "A's tabs")],
        );
        leave_out_foreign(&mut captured, &mut ids(&[1, 2]), set(&[w(2, "chrome")]));
        assert_eq!(captured.applications, vec![app("code")]);
        assert_eq!(captured.windows, vec![window("code", 0, "B")]);
    }

    #[test]
    fn a_window_opened_after_entering_is_kept_with_its_tabs_and_the_old_ones_go() {
        let mut captured = SnapshotPayload {
            applications: vec![app("code"), browser(&["A's tabs", "B's tabs"])],
            windows: vec![
                window("code", 0, "B"),
                window("chrome", 10, "A's tabs"),
                window("chrome", 20, "B's tabs"),
            ],
            ..Default::default()
        };
        leave_out_foreign(&mut captured, &mut ids(&[1, 2, 3]), set(&[w(2, "chrome")]));
        assert_eq!(
            captured.windows,
            vec![window("code", 0, "B"), window("chrome", 20, "B's tabs")]
        );
        assert_eq!(saved_titles(&captured.applications[1]), vec!["B's tabs"]);
    }

    #[test]
    fn windows_sharing_a_title_are_told_apart_by_order() {
        let hidden = crate::capture::HIDDEN_TITLE;
        let mut captured = SnapshotPayload {
            applications: vec![browser(&[hidden, hidden])],
            windows: vec![window("chrome", 0, hidden), window("chrome", 10, hidden)],
            ..Default::default()
        };
        leave_out_foreign(&mut captured, &mut ids(&[1, 2]), set(&[w(1, "chrome")]));
        assert_eq!(captured.windows, vec![window("chrome", 10, hidden)]);
        assert_eq!(saved_titles(&captured.applications[0]).len(), 1);

        // Fewer saved entries than windows with the title: which is whose
        // can't be told, so the entry stays.
        let mut captured = SnapshotPayload {
            applications: vec![browser(&[hidden])],
            windows: vec![window("chrome", 0, hidden), window("chrome", 10, hidden)],
            ..Default::default()
        };
        leave_out_foreign(&mut captured, &mut ids(&[1, 2]), set(&[w(1, "chrome")]));
        assert_eq!(saved_titles(&captured.applications[0]).len(), 1);
    }

    #[test]
    fn a_reused_handle_is_not_taken_for_the_old_window() {
        let mut captured = payload(&["chrome"], vec![window("chrome", 0, "tabs")]);
        let before = captured.clone();
        // Same handle and program, another process: a new window.
        leave_out_foreign(&mut captured, &mut vec![(1, 999)], set(&[w(1, "chrome")]));
        assert_eq!(captured, before);
        // Same handle and process, another program.
        leave_out_foreign(&mut captured, &mut ids(&[1]), set(&[w(1, "code")]));
        assert_eq!(captured, before);
    }

    #[test]
    fn without_an_id_for_every_window_nothing_is_left_out() {
        let mut captured = payload(&["chrome"], vec![window("chrome", 0, "tabs")]);
        let before = captured.clone();
        leave_out_foreign(&mut captured, &mut Vec::new(), set(&[w(1, "chrome")]));
        assert_eq!(captured, before);
    }

    #[test]
    fn the_windows_open_on_entry_are_remembered_for_that_workspace_only() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap();
        let b = db.create_context("B", None).unwrap();
        remember_entry(&db, b.id, &[w(2, "chrome")]);
        assert_eq!(open_on_entry(&db, b.id), Some(set(&[w(2, "chrome")])));
        assert!(open_on_entry(&db, a.id).is_none());
        // Entering another workspace replaces the record.
        remember_entry(&db, a.id, &[w(3, "code")]);
        assert!(open_on_entry(&db, b.id).is_none());
        assert_eq!(open_on_entry(&db, a.id), Some(set(&[w(3, "code")])));
        // A record in an older shape is ignored, not misread.
        db.set_state_value(
            ENTERED_WITH,
            Some(
                &serde_json::json!({ "workspace": a.id.to_string(), "windows": [[3, "code"]] })
                    .to_string(),
            ),
        )
        .unwrap();
        assert!(open_on_entry(&db, a.id).is_none());
    }

    #[test]
    fn autosave_never_records_a_scrambled_layout_while_display_change_is_settling() {
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Work", None).unwrap();
        db.set_active_context(Some(ws.id)).unwrap();
        // Good saved layout on docked monitor setup.
        let good = payload(
            &["code", "chrome"],
            vec![window("code", 1920, "editor"), window("chrome", 0, "docs")],
        );
        let good_snap = db
            .create_snapshot(ws.id, good.clone(), cf_core::CaptureStatus::Complete)
            .unwrap();

        // Scrambled desktop right after docking/waking (everything piled onto x=0).
        let scrambled = payload(
            &["code", "chrome"],
            vec![window("code", 0, "editor"), window("chrome", 0, "docs")],
        );
        let fake_capture = || capture::CaptureResult {
            payload: scrambled.clone(),
            status: cf_core::CaptureStatus::Complete,
            warnings: Vec::new(),
            browser_tabs: Vec::new(),
            excluded_windows: 0,
            excluded_apps: Vec::new(),
            minimized_windows: 0,
            windows_failed: false,
            window_ids: vec![(1, 100), (2, 200)],
            failed_repos: Vec::new(),
            unread_browsers: Vec::new(),
            unread_profiles: Vec::new(),
            no_picture: Vec::new(),
        };

        let t0 = chrono::Utc::now();
        pause_for_display_change(&db, t0 + chrono::Duration::seconds(30));

        // Background checkpoint during the settle window must skip without error and keep v1.
        let skipped = save_checkpoint_with(
            &mut db,
            &Config::default(),
            t0 + chrono::Duration::seconds(2),
            Some(fake_capture()),
            &mut |_| {},
        );
        assert_eq!(skipped.saved_version, None);
        assert!(!skipped.problem);
        assert_eq!(db.list_snapshots(ws.id).unwrap().len(), 1);
        assert_eq!(
            db.get_snapshot(ws.id, None).unwrap().version,
            good_snap.version
        );
        assert_eq!(db.get_snapshot(ws.id, None).unwrap().payload, good);

        // Once the pause expires (or is cleared), checkpoints work again.
        clear_display_change_pause(&db);
        let saved = save_checkpoint_with(
            &mut db,
            &Config::default(),
            t0 + chrono::Duration::seconds(5),
            Some(fake_capture()),
            &mut |_| {},
        );
        assert_eq!(saved.saved_version, Some(2));
        assert_eq!(db.list_snapshots(ws.id).unwrap().len(), 2);
    }

    #[test]
    fn the_note_is_kept_when_leaving_saves_nothing() {
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Chess", None).unwrap();
        let desk = payload(&["chrome"], vec![window("chrome", 0, "board")]);
        db.create_snapshot(ws.id, desk, cf_core::CaptureStatus::Complete)
            .unwrap();
        db.set_active_context(Some(ws.id)).unwrap();
        // "Always restore as I captured it".
        db.set_save_mode(ws.id, SaveMode::Fixed).unwrap();
        let shown = |db: &Database| {
            let snap = db.get_snapshot(ws.id, None).unwrap();
            crate::return_note::to_show(db, &snap, None)
        };
        let cfg = Config::default();

        let out = save_active(&mut db, &cfg, None, Some(" Test 1 "), &mut |_| {});
        assert_eq!(out.saved_version, None);
        assert_eq!(shown(&db).as_deref(), Some("Test 1"));

        // Left again without a note: the last one stays.
        save_active(&mut db, &cfg, None, None, &mut |_| {});
        assert_eq!(shown(&db).as_deref(), Some("Test 1"));

        // Going to the workspace you are in leaves nothing.
        save_active(&mut db, &cfg, Some(ws.id), Some("no"), &mut |_| {});
        assert_eq!(shown(&db).as_deref(), Some("Test 1"));
    }

    #[test]
    fn switch_and_leave_during_display_settling_still_save_note_and_content() {
        for is_switch in [true, false] {
            let mut db = Database::open_in_memory().unwrap();
            let ws = db.create_context("Work", None).unwrap();
            let other = db.create_context("Other", None).unwrap();
            db.set_active_context(Some(ws.id)).unwrap();
            let good = payload(&["code"], vec![window("code", 1920, "editor")]);
            db.create_snapshot(ws.id, good, cf_core::CaptureStatus::Complete)
                .unwrap();

            let mut current = payload(&["code"], vec![window("code", 0, "editor")]);
            current.notes = vec!["wrap up PR".into()];
            let fake_capture = capture::CaptureResult {
                payload: current,
                status: cf_core::CaptureStatus::Complete,
                warnings: Vec::new(),
                browser_tabs: Vec::new(),
                excluded_windows: 0,
                excluded_apps: Vec::new(),
                minimized_windows: 0,
                windows_failed: false,
                window_ids: vec![(1, 100)],
                failed_repos: Vec::new(),
                unread_browsers: Vec::new(),
                unread_profiles: Vec::new(),
                no_picture: Vec::new(),
            };

            let t0 = chrono::Utc::now();
            pause_for_display_change(&db, t0 + chrono::Duration::seconds(30));

            let target = is_switch.then_some(other.id);
            let out = save_active_with(
                &mut db,
                &Config::default(),
                target,
                Some("wrap up PR"),
                t0 + chrono::Duration::seconds(1),
                Some(fake_capture),
                &mut |_| {},
            );
            assert_eq!(
                out.saved_version,
                Some(2),
                "is_switch={is_switch}: deliberate switch/leave must save instead of letting cleanup close unsaved apps"
            );
            assert!(!out.problem);
            let snap = db.get_snapshot(ws.id, Some(2)).unwrap();
            assert_eq!(snap.payload.own_note(), Some("wrap up PR"));
            assert!(
                !is_display_change_paused(&db, t0 + chrono::Duration::seconds(2)),
                "is_switch={is_switch}: leaving/switching clears the pending display-change pause"
            );
        }
    }

    /// Workspace A, saved with `apps`, active; then a checkpoint of each desk.
    fn checkpoints(apps: &[&str], desks: &[&[&str]]) -> (Database, ContextId, Vec<AutoSave>) {
        let mut db = Database::open_in_memory().unwrap();
        let a = db.create_context("A", None).unwrap().id;
        db.set_active_context(Some(a)).unwrap();
        db.create_snapshot(a, desk(apps).payload, cf_core::CaptureStatus::Complete)
            .unwrap();
        let saves = desks
            .iter()
            .map(|d| {
                let now = chrono::Utc::now();
                let cfg = Config::default();
                save_checkpoint_with(&mut db, &cfg, now, Some(desk(d)), &mut |_| {})
            })
            .collect();
        (db, a, saves)
    }

    fn desk(apps: &[&str]) -> capture::CaptureResult {
        let windows = apps.iter().map(|a| window(a, 0, a)).collect();
        capture::CaptureResult {
            payload: payload(apps, windows),
            status: cf_core::CaptureStatus::Complete,
            warnings: Vec::new(),
            browser_tabs: Vec::new(),
            excluded_windows: 0,
            excluded_apps: Vec::new(),
            minimized_windows: 0,
            windows_failed: false,
            window_ids: (1..).zip(100..).take(apps.len()).collect(),
            failed_repos: Vec::new(),
            unread_browsers: Vec::new(),
            unread_profiles: Vec::new(),
            no_picture: Vec::new(),
        }
    }

    #[test]
    fn a_checkpoint_of_a_half_changed_desk_is_not_what_a_restore_gives() {
        // On the way from A to B: two of A's three programs are gone.
        let (db, a, saves) = checkpoints(
            &["code", "chrome", "terminal"],
            &[&["chrome", "word", "excel"]],
        );
        assert_eq!(db.get_snapshot(a, None).unwrap().version, 1);
        // Nothing is lost: what was open is in the history.
        assert_eq!(saves[0].saved_version, Some(2));
        let kept = db.get_snapshot(a, Some(2)).unwrap().payload;
        assert_eq!(kept.applications.len(), 3);
        assert_eq!(kept.applications[1].application_id, "word");
    }

    #[test]
    fn half_changed_desks_never_push_out_the_good_version_or_repeat() {
        let (b, c) = (&["chrome", "word"][..], &["chrome", "excel"][..]);
        let mut desks = vec![b, b];
        for _ in 0..5 {
            desks.extend([c, b]);
        }
        desks.push(&["code", "chrome", "terminal"]);
        // Its own version is an automatic one, older than every one set aside.
        let (mut db, a, saves) =
            checkpoints(&["code", "chrome"], &[&["code", "chrome", "terminal"]]);
        assert_eq!(saves[0].saved_version, Some(2));
        let mut check = |apps: &[&str]| {
            let now = chrono::Utc::now();
            save_checkpoint_with(
                &mut db,
                &Config::default(),
                now,
                Some(desk(apps)),
                &mut |_| {},
            )
            .saved_version
        };
        let saved: Vec<_> = desks.iter().map(|d| check(d)).collect();
        assert_eq!(
            saved[..3],
            [Some(3), None, Some(4)],
            "no copy of the same desk"
        );
        assert_eq!(saved.last(), Some(&None), "back to the desk as it was");
        assert_eq!(db.get_snapshot(a, None).unwrap().version, 2);
        assert_eq!(
            db.list_overview(false).unwrap()[0]
                .latest
                .as_ref()
                .unwrap()
                .version,
            2
        );
    }

    #[test]
    fn leaving_saves_a_much_changed_desk_as_the_newest() {
        let (mut db, a, _) = checkpoints(&["code", "chrome"], &[&["chrome", "word"]]);
        assert_eq!(db.get_snapshot(a, None).unwrap().version, 1);
        let cfg = Config::default();
        let now = chrono::Utc::now();
        let left = Some(desk(&["chrome", "word"]));
        let out = save_active_with(&mut db, &cfg, None, None, now, left, &mut |_| {});
        assert_eq!(out.saved_version, Some(3));
        assert_eq!(db.get_snapshot(a, None).unwrap().version, 3);
    }

    #[test]
    fn a_checkpoint_of_an_ordinary_change_is_what_a_restore_gives() {
        for now in [
            // One closed, one opened, one swapped, several opened.
            &["code", "chrome"][..],
            &["code", "chrome", "terminal", "word"],
            &["code", "chrome", "word"],
            &["code", "chrome", "terminal", "word", "excel", "notes"],
        ] {
            let (db, a, saves) = checkpoints(&["code", "chrome", "terminal"], &[now]);
            assert_eq!(saves[0].saved_version, Some(2), "{now:?}");
            assert_eq!(db.get_snapshot(a, None).unwrap().version, 2, "{now:?}");
        }
    }
}
