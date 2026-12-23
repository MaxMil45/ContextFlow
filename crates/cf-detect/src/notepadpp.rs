//! Notepad++: a window's title usually shows the full file path
//! (`C:\work\notes.txt - Notepad++`, with a leading `*` when modified), or just
//! the filename when configured that way. Full paths match directly; filename-only
//! titles fall back to `%APPDATA%\Notepad++\session.xml`.

use std::path::{Path, PathBuf};

use crate::{is_safe_path, Candidate, Sources};

/// Largest `session.xml` we are willing to read.
const MAX_SESSION_BYTES: u64 = 4 * 1024 * 1024;

/// Notepad++ adds a file to the window it already has. This asks for a window
/// of its own, without the files of the last session in it.
pub(crate) const ANOTHER_WINDOW: &[&str] = &["-multiInst", "-nosession"];

/// Return `(file_name, full_path)` from a Notepad++ window title.
pub fn parse_title(title: &str) -> (Option<String>, Option<String>) {
    let t = title.trim();
    let t = t
        .strip_suffix(" [Administrator]")
        .or_else(|| t.strip_suffix(" [Admin]"))
        .unwrap_or(t)
        .trim();
    let Some(rest) = t.strip_suffix(" - Notepad++") else {
        return (None, None);
    };
    let rest = rest.trim().strip_prefix('*').unwrap_or(rest.trim()).trim();
    if rest.is_empty() || is_unsaved_tab(rest) {
        return (None, None);
    }
    if is_safe_path(rest) {
        return (file_base_name(rest), Some(rest.to_string()));
    }
    (Some(rest.to_string()), None)
}

fn is_unsaved_tab(name: &str) -> bool {
    name.strip_prefix("new ")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn file_base_name(path: &str) -> Option<String> {
    path.rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn unescape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Extract open file paths from Notepad++'s `session.xml`.
pub fn parse_session_xml(xml: &str) -> Vec<Candidate> {
    let mut seen: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(idx) = rest.find("<File ") {
        rest = &rest[idx + 6..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let Some(attr) = tag.find("filename=\"") else {
            continue;
        };
        let val_start = attr + "filename=\"".len();
        let Some(val_end) = tag[val_start..].find('"') else {
            continue;
        };
        let path = unescape_xml(&tag[val_start..val_start + val_end]);
        if is_safe_path(&path) && !seen.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
            seen.push(path);
        }
    }
    seen.into_iter()
        .filter_map(|path| {
            Some(Candidate {
                names: vec![file_base_name(&path)?],
                path,
                // Equal rank so ambiguous same-named tabs in different folders are never guessed.
                rank: 0,
            })
        })
        .collect()
}

/// `%APPDATA%\Notepad++\session.xml`.
pub fn default_session_xml() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(|appdata| PathBuf::from(appdata).join("Notepad++").join("session.xml"))
}

fn read_candidates(path: &Path) -> Vec<Candidate> {
    let too_big = std::fs::metadata(path).map_or(true, |m| m.len() > MAX_SESSION_BYTES);
    if too_big {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .map(|xml| parse_session_xml(&xml))
        .unwrap_or_default()
}

pub(crate) fn candidates(sources: &Sources) -> Option<Vec<Candidate>> {
    // Even if session.xml doesn't exist yet, return Some(vec![]) when enabled
    // so full-path window titles still match directly in `build_state`.
    let path = sources.notepadpp_session.as_deref()?;
    Some(read_candidates(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_path_and_filename_titles() {
        assert_eq!(
            parse_title(r"*C:\work\notes.txt - Notepad++"),
            (Some("notes.txt".into()), Some(r"C:\work\notes.txt".into()))
        );
        assert_eq!(
            parse_title(r"C:\work\todo.md - Notepad++ [Administrator]"),
            (Some("todo.md".into()), Some(r"C:\work\todo.md".into()))
        );
        assert_eq!(
            parse_title("notes.txt - Notepad++"),
            (Some("notes.txt".into()), None)
        );
        assert_eq!(parse_title("new 1 - Notepad++"), (None, None));
        assert_eq!(parse_title("Other App"), (None, None));
    }

    #[test]
    fn parses_session_xml_with_entities_and_matches_filenames() {
        let xml = r#"<NotepadPlus>
            <Session>
                <mainView>
                    <File firstVisibleLine="0" filename="C:\work\R&amp;D\plan.txt" />
                    <File filename="C:\work\notes.txt" />
                </mainView>
            </Session>
        </NotepadPlus>"#;
        let cands = parse_session_xml(xml);
        let state = crate::build_state(
            crate::app(crate::NOTEPADPP),
            &[
                "plan.txt - Notepad++".into(),
                r"*C:\work\direct.log - Notepad++".into(),
            ],
            &cands,
            &|_| true,
        );
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(r"C:\work\R&D\plan.txt")
        );
        assert_eq!(
            state.windows[1].path.as_deref(),
            Some(r"C:\work\direct.log")
        );
    }
}
