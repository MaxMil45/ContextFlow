//! Is a saved File Explorer folder still there?
//!
//! Asked before Explorer is started: given a folder that does not exist,
//! Windows opens another one (Documents) without a word, and that window would
//! pass for the saved one.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cf_core::WindowState;
use cf_windows::DiscoveredWindow;

use crate::editors::EditorWork;
use crate::Desktop;

/// Whether a saved folder can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    /// It is there, or nothing says it isn't.
    There,
    /// It was renamed, moved or deleted.
    Gone,
    /// Its drive isn't plugged in, or the network place doesn't answer.
    Unreachable,
}

/// Longest wait for all of a workspace's folders together. A network place
/// that is off can take Windows half a minute to give up on.
const FOLDER_WAIT: Duration = Duration::from_secs(2);

/// Look at every folder at once, each on a thread of its own, so one that
/// doesn't answer holds up neither the others nor the restore.
pub(crate) fn look(paths: &[String]) -> Vec<FolderState> {
    look_with(paths, FOLDER_WAIT, on_disk)
}

fn look_with(
    paths: &[String],
    longest: Duration,
    state: fn(&Path) -> FolderState,
) -> Vec<FolderState> {
    let (tx, rx) = mpsc::channel();
    let mut found = vec![FolderState::Unreachable; paths.len()];
    let mut asked = 0;
    for (i, path) in paths.iter().enumerate() {
        let (tx, path) = (tx.clone(), PathBuf::from(path));
        let spawned = std::thread::Builder::new()
            .name("folder-check".into())
            .spawn(move || {
                let _ = tx.send((i, state(&path)));
            });
        match spawned {
            Ok(_) => asked += 1,
            Err(_) => found[i] = FolderState::There,
        }
    }
    let until = Instant::now() + longest;
    for _ in 0..asked {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok((i, state)) => found[i] = state,
            Err(_) => break,
        }
    }
    found
}

fn on_disk(path: &Path) -> FolderState {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => FolderState::There,
        Ok(_) => FolderState::Gone,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // The drive (`E:\`) or share (`\\server\share\`) it is on.
            let root: PathBuf = path
                .components()
                .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
                .collect();
            if root.as_os_str().is_empty() || root.is_dir() {
                FolderState::Gone
            } else {
                FolderState::Unreachable
            }
        }
        // It is there; Explorer says itself that it may not be opened.
        Err(e) if e.kind() == ErrorKind::PermissionDenied => FolderState::There,
        Err(_) => FolderState::Unreachable,
    }
}

/// Take the folders that can't be opened out of `work`, and their places out
/// of `saved` (so no other window is moved there) and `kept`. Returns what to
/// tell the user about each. A folder that already has a window stays.
pub(crate) fn take_out_missing(
    desktop: &dyn Desktop,
    work: &mut EditorWork,
    saved: &mut Vec<&WindowState>,
    kept: &mut Vec<(usize, isize)>,
    open: &[&DiscoveredWindow],
) -> Vec<String> {
    let paths: Vec<String> = work.items.iter().filter_map(|i| i.folder.clone()).collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let states = desktop.folders(&paths);
    let mut open_names: Vec<String> = open
        .iter()
        .filter_map(|w| (work.title_name)(&w.title).0)
        .map(|n| n.to_lowercase())
        .collect();
    let mut states = states.into_iter();
    let mut why = Vec::new();
    let mut gone = Vec::new();
    let one_to_one = saved.len() == work.saved_windows;
    let mut places: Vec<usize> = Vec::new();
    work.items.retain(|item| {
        let Some(path) = &item.folder else {
            return true;
        };
        let state = states.next().unwrap_or(FolderState::There);
        let window = (open_names.iter()).position(|n| item.match_names.contains(n));
        if let Some(at) = window {
            open_names.swap_remove(at);
        }
        let reason = match state {
            FolderState::There => return true,
            _ if window.is_some() => return true,
            FolderState::Gone => "the folder isn't there any more (renamed, moved or deleted)",
            FolderState::Unreachable => "its drive or network place isn't connected",
        };
        why.push(format!(
            "{} was not opened: {reason}",
            shown_name(item, path)
        ));
        gone.push(item.saved_index);
        let place = if one_to_one {
            Some(item.saved_index)
        } else {
            (0..saved.len()).find(|i| !places.contains(i) && saved[*i].title == item.window_title)
        };
        places.extend(place);
        false
    });
    if gone.is_empty() {
        return why;
    }
    for item in &mut work.items {
        item.saved_index -= gone.iter().filter(|g| **g < item.saved_index).count();
    }
    work.saved_windows -= gone.len();
    if work.saved_windows == 0 {
        places = (0..saved.len()).collect();
    }
    kept.retain(|(s, _)| !places.contains(s));
    for (s, _) in kept.iter_mut() {
        *s -= places.iter().filter(|p| **p < *s).count();
    }
    let mut at = 0;
    saved.retain(|_| {
        at += 1;
        !places.contains(&(at - 1))
    });
    why
}

/// The folder's own name, unless its window's title was left out of the save.
fn shown_name(item: &crate::editors::OpenItem, path: &str) -> String {
    if item.window_title == cf_core::HIDDEN_TITLE {
        return "a saved folder".into();
    }
    let name = Path::new(path)
        .file_name()
        .map_or(path.into(), |n| n.to_string_lossy());
    format!("“{name}”")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_told_apart_from_a_missing_one_and_a_missing_drive() {
        let here = std::env::temp_dir();
        assert_eq!(on_disk(&here), FolderState::There);
        assert_eq!(
            on_disk(&here.join("contextflow-no-such-folder")),
            FolderState::Gone
        );
        let exe = std::env::current_exe().unwrap();
        assert_eq!(on_disk(&exe), FolderState::Gone);
        #[cfg(windows)]
        if let Some(free) = (b'D'..=b'Z')
            .map(|d| format!("{}:\\", d as char))
            .find(|d| !Path::new(d).exists())
        {
            let there = format!("{free}Projects");
            assert_eq!(on_disk(Path::new(&there)), FolderState::Unreachable);
        }
    }

    #[test]
    fn a_folder_that_does_not_answer_does_not_hold_up_the_rest() {
        let slow = |p: &Path| {
            if p.ends_with("slow") {
                std::thread::sleep(Duration::from_secs(30));
            }
            FolderState::There
        };
        let began = Instant::now();
        let paths = ["slow", "quick", "slow"].map(String::from);
        let found = look_with(&paths, Duration::from_millis(300), slow);
        assert!(began.elapsed() < Duration::from_secs(5));
        use FolderState::*;
        assert_eq!(found, [Unreachable, There, Unreachable]);
    }
}
