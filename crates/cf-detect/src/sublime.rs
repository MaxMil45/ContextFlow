//! Sublime Text: a window's title shows `<file> (<project or folder>) - Sublime Text`.
//! Open windows and recent folders are stored as JSON in `Session.sublime_session`;
//! the folder name in the title is matched there so restore can reopen it with
//! `sublime_text.exe -n <folder>`.

use std::path::{Path, PathBuf};

use crate::{is_safe_path, Candidate, Sources};

/// Largest `Session.sublime_session` we are willing to read.
const MAX_SESSION_BYTES: u64 = 8 * 1024 * 1024;

/// Convert Sublime Text's Windows session path format (`/C/work/app`) to a
/// standard Windows path (`C:\work\app`). Already-standard paths are returned
/// with normalized backslashes.
pub(crate) fn normalize_session_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b'/' {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        let rest = trimmed[3..].replace('/', "\\");
        return format!("{drive}:\\{rest}");
    }
    trimmed.replace('/', "\\")
}

/// The project or folder name from a Sublime Text window title.
///
/// `"main.rs (ContextFlow) - Sublime Text"` and
/// `"C:\\work\\app\\main.rs (ContextFlow) - Sublime Text (UNREGISTERED)"`
/// both give `Some("ContextFlow")`.
pub fn name_from_title(title: &str) -> Option<String> {
    let t = title.trim();
    let t = t
        .strip_suffix(" (UNREGISTERED)")
        .or_else(|| t.strip_suffix(" (unregistered)"))
        .unwrap_or(t)
        .trim();
    let rest = t
        .strip_suffix(" - Sublime Text")
        .or_else(|| t.strip_suffix(" - Sublime Text 4"))
        .or_else(|| t.strip_suffix(" - Sublime Text 3"))?
        .trim();
    if rest.is_empty() || rest.eq_ignore_ascii_case("untitled") {
        return None;
    }
    if let Some(inner) = rest.strip_suffix(')') {
        if let Some((_, group)) = inner.rsplit_once(" (") {
            let name = group.trim();
            return (!name.is_empty()).then(|| name.to_string());
        }
    }
    // Single-folder window without an open file name in the title.
    (!rest.contains(['\\', '/'])).then(|| rest.to_string())
}

fn folder_base_name(path: &str) -> Option<String> {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn push_unique(list: &mut Vec<String>, raw: &str) {
    let path = normalize_session_path(raw);
    if is_safe_path(&path) && !list.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
        list.push(path);
    }
}

/// Parse open window folders (first) and recent folder history from
/// `Session.sublime_session` JSON.
pub fn parse_session_candidates(json: &str) -> Vec<Candidate> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut open = Vec::new();
    let mut history = Vec::new();

    for win in root["windows"].as_array().into_iter().flatten() {
        for folder in win["folders"].as_array().into_iter().flatten() {
            if let Some(p) = folder.as_str() {
                push_unique(&mut open, p);
            }
        }
    }
    for folder in root["folder_history"].as_array().into_iter().flatten() {
        if let Some(p) = folder.as_str() {
            let norm = normalize_session_path(p);
            if !open.iter().any(|o| o.eq_ignore_ascii_case(&norm)) {
                push_unique(&mut history, p);
            }
        }
    }

    open.into_iter()
        .enumerate()
        .map(|(i, path)| (path, crate::rank_by_position(i)))
        .chain(history.into_iter().map(|path| (path, 0)))
        .filter_map(|(path, rank)| {
            Some(Candidate {
                names: vec![folder_base_name(&path)?],
                path,
                rank,
            })
        })
        .collect()
}

/// Default `Session.sublime_session` paths (Sublime Text 4, then 3).
pub fn default_session_files() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let base = PathBuf::from(appdata);
    ["Sublime Text", "Sublime Text 3"]
        .into_iter()
        .map(|dir| base.join(dir).join("Local").join("Session.sublime_session"))
        .filter(|p| p.is_file())
        .collect()
}

fn read_candidates(path: &Path) -> Vec<Candidate> {
    let too_big = std::fs::metadata(path).map_or(true, |m| m.len() > MAX_SESSION_BYTES);
    if too_big {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .map(|text| parse_session_candidates(&text))
        .unwrap_or_default()
}

pub(crate) fn candidates(sources: &Sources) -> Option<Vec<Candidate>> {
    if sources.sublime_sessions.is_empty() {
        return None;
    }
    Some(merge(
        sources.sublime_sessions.iter().map(|p| read_candidates(p)),
    ))
}

/// The folders of every session, each once. One that is in two (Sublime Text 3
/// and 4 are both installed) keeps its better rank: listed twice it would tie
/// with itself, and a tie is never guessed.
fn merge(sessions: impl IntoIterator<Item = Vec<Candidate>>) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for c in sessions.into_iter().flatten() {
        match out
            .iter_mut()
            .find(|o| o.path.eq_ignore_ascii_case(&c.path))
        {
            Some(known) => known.rank = known.rank.max(c.rank),
            None => out.push(c),
        }
    }
    out
}

pub(crate) fn open_args(path: &str, _more: &[String]) -> Vec<String> {
    vec!["-n".into(), path.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_project_name_from_titles() {
        for (title, want) in [
            ("main.rs (ContextFlow) - Sublime Text", Some("ContextFlow")),
            (
                r"C:\work\app\lib.rs (app) - Sublime Text (UNREGISTERED)",
                Some("app"),
            ),
            ("foo.py (api) - Sublime Text 3", Some("api")),
            ("ContextFlow - Sublime Text", Some("ContextFlow")),
            ("untitled - Sublime Text", None),
            ("C:\\work\\loose.txt - Sublime Text", None),
            ("Not Sublime", None),
        ] {
            assert_eq!(name_from_title(title).as_deref(), want, "{title}");
        }
    }

    #[test]
    fn a_folder_known_to_two_versions_is_still_found() {
        let old = r#"{ "windows": [], "folder_history": ["/C/Work/app"] }"#;
        let new = r#"{ "windows": [{ "folders": ["/C/work/app"] }] }"#;
        for order in [[old, new], [new, old], [new, new], [old, old]] {
            let cands = merge(order.map(parse_session_candidates));
            let state = crate::build_state(
                crate::app(crate::SUBLIME),
                &["lib.rs (app) - Sublime Text".into()],
                &cands,
                &|_| true,
            );
            assert!(state.windows[0].path.is_some(), "{order:?}");
        }
    }

    #[test]
    fn normalizes_sublime_drive_paths_and_ranks_open_windows_first() {
        let json = r#"{
            "windows": [
                { "folders": ["/C/work/ContextFlow", "D:/other/proj"] }
            ],
            "folder_history": [
                "/C/archive/ContextFlow",
                "/C/work/older"
            ]
        }"#;
        let cands = parse_session_candidates(json);
        let state = crate::build_state(
            crate::app(crate::SUBLIME),
            &[
                "lib.rs (ContextFlow) - Sublime Text".into(),
                "index.ts (older) - Sublime Text (UNREGISTERED)".into(),
            ],
            &cands,
            &|_| true,
        );
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(r"C:\work\ContextFlow")
        );
        assert_eq!(state.windows[1].path.as_deref(), Some(r"C:\work\older"));
    }
}
