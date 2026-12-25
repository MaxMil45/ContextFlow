//! LibreOffice (Writer, Calc, Impress): opt-in, read-only document detection
//! from window titles matched against LibreOffice's `PickList` (recent
//! documents) inside `%APPDATA%\LibreOffice\4\user\registrymodifications.xcu`.
//!
//! Matching uses the same cautious rules as [`crate::office`] and never edits
//! user profile files, touches documents, saves/closes windows, or runs macros:
//! - Disabled by default ([`LibreOfficeSource::Off`]); when off,
//!   `registrymodifications.xcu` is never read and capture/restore behave
//!   unchanged.
//! - Ambiguous matches (two existing local files sharing a name or stem, or a
//!   local file colliding with a remote/network `PickList` entry of the same
//!   name) are never guessed.
//! - Unsaved default documents (`Untitled 1` and supported localized
//!   equivalents), missing files, network paths, remote URLs, and `macro://`
//!   URIs are never matched.
//! - Other LibreOffice windows (Start Center, Draw, Math, Base) are treated as
//!   empty so they neither match nor trigger false warnings.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::office::{is_safe_document_path, TitleKind};
use crate::{is_file, is_network_path, OpenWindow, Sources, State, Window, STATE_SCHEMA};

/// Largest `registrymodifications.xcu` we are willing to read (16 MiB).
const MAX_REGISTRY_MOD_BYTES: u64 = 16 * 1024 * 1024;

/// Longest URI accepted from a `PickList` entry before decoding.
const MAX_URI_LEN: usize = 2048;

/// History path for LibreOffice's recent-documents list inside
/// `registrymodifications.xcu`.
const PICKLIST_OOR_PATH: &str =
    "/org.openoffice.Office.Histories/Histories/org.openoffice.Office.Histories:HistoryInfo['PickList']/ItemList";

/// Where LibreOffice recent-document data comes from.
#[derive(Debug, Clone, Default)]
pub enum LibreOfficeSource {
    /// Disabled (default): never read `registrymodifications.xcu` or attach paths.
    #[default]
    Off,
    /// Read `%APPDATA%\LibreOffice\4\user\registrymodifications.xcu` (read-only).
    Profile,
    /// Pre-populated `registrymodifications.xcu` XML content for tests.
    Mock(String),
}

/// Supported LibreOffice document window suffixes.
const MODULE_SUFFIXES: &[&str] = &[
    "LibreOffice Writer",
    "LibreOffice Calc",
    "LibreOffice Impress",
];

/// Bare titles shown when no document is open (Start Center / empty frame).
const BARE_TITLES: &[&str] = &[
    "libreoffice",
    "libreoffice writer",
    "libreoffice calc",
    "libreoffice impress",
];

/// Separators used between document name and module name.
const DASH_SEPARATORS: &[&str] = &[" - ", " \u{2013} ", " \u{2014} "];

/// Trailing tags Windows or LibreOffice may append after the app name.
const APP_TRAILING_TAGS: &[&str] = &["(not responding)", "(administrator)"];

/// Read-only labels LibreOffice may show in `[...]` or `(...)` or after ` - `.
const READ_ONLY_LABELS: &[&str] = &[
    "read-only",
    "read only",
    "schreibgeschützt",
    "lecture seule",
    "solo lectura",
    "sola lettura",
    "somente leitura",
    "só de leitura",
    "alleen-lezen",
    "tylko do odczytu",
    "только для чтения",
    "読み取り専用",
    "只读",
    "唯讀",
    "읽기 전용",
];

/// Lowercased default unsaved document prefixes (`Untitled 1`, `Unbenannt 2`, etc.).
const UNSAVED_PREFIXES: &[&str] = &[
    "untitled",
    "unbenannt",
    "sans nom",
    "sin título",
    "senza nome",
    "sem título",
    "naamloos",
    "bez tytułu",
    "безымянный",
    "無題",
    "无标题",
    "未命名",
    "제목 없음",
    "bez názvu",
    "névtelen",
    "adsız",
    "namnlös",
    "unavngivet",
    "nimetön",
];

fn strip_app_trailing_tags(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim_end();
        let lower = trimmed.to_lowercase();
        let mut stripped = false;
        for tag in APP_TRAILING_TAGS {
            if lower.ends_with(tag) {
                let cut = trimmed.len() - tag.len();
                if trimmed.is_char_boundary(cut) {
                    let before = &trimmed[..cut];
                    if before.ends_with(char::is_whitespace) {
                        s = before.trim_end();
                        stripped = true;
                        break;
                    }
                }
            }
        }
        if !stripped {
            return trimmed;
        }
    }
}

fn strip_dash_suffix<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let trimmed = s.trim_end();
    if trimmed.len() <= suffix.len() {
        return None;
    }
    let split = trimmed.len() - suffix.len();
    if !trimmed.is_char_boundary(split) {
        return None;
    }
    let (before, tail) = trimmed.split_at(split);
    if !tail.eq_ignore_ascii_case(suffix) {
        return None;
    }
    for sep in DASH_SEPARATORS {
        if let Some(rest) = before.strip_suffix(sep) {
            return Some(rest.trim());
        }
    }
    None
}

fn rsplit_dash(s: &str) -> Option<(&str, &str)> {
    DASH_SEPARATORS
        .iter()
        .filter_map(|sep| s.rsplit_once(sep))
        .max_by_key(|(before, _)| before.len())
}

fn is_read_only_label(label: &str) -> bool {
    let lower = label.trim().to_lowercase();
    READ_ONLY_LABELS.contains(&lower.as_str())
}

/// Whether `name` looks like an unsaved LibreOffice document (`Untitled 1`,
/// `Unbenannt 2`, etc.) without a file extension.
pub fn is_unsaved_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    for prefix in UNSAVED_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let digits = rest.trim_start();
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// Classify a LibreOffice window title.
///
/// Only Writer, Calc, and Impress windows are classified as documents; Start
/// Center, Draw, Math, Base, and unrelated windows return [`TitleKind::Empty`].
pub fn classify_title(title: &str) -> TitleKind {
    let trimmed = strip_app_trailing_tags(title.trim());
    if trimmed.is_empty() {
        return TitleKind::Empty;
    }
    let lower_trimmed = trimmed.to_lowercase();
    if BARE_TITLES.contains(&lower_trimmed.as_str()) {
        return TitleKind::Empty;
    }

    let Some(mut doc) = MODULE_SUFFIXES
        .iter()
        .find_map(|suffix| strip_dash_suffix(trimmed, suffix))
    else {
        return TitleKind::Empty;
    };

    // Strip known trailing read-only markers (`[Read-Only]`, `(read-only)`, or
    // ` - Read-Only`). Unknown markers are left alone so matching fails safe.
    loop {
        let mut changed = false;

        if let Some((before, seg)) = rsplit_dash(doc) {
            if is_read_only_label(seg) {
                doc = before.trim();
                changed = true;
            }
        }

        for (open_ch, close_ch) in [('[', ']'), ('(', ')')] {
            if let Some(without_close) = doc.strip_suffix(close_ch) {
                if let Some(open) = without_close.rfind(open_ch) {
                    let before = &without_close[..open];
                    let inside = &without_close[open + 1..];
                    if !before.is_empty()
                        && before.ends_with(char::is_whitespace)
                        && is_read_only_label(inside)
                    {
                        doc = before.trim_end();
                        changed = true;
                    }
                }
            }
        }

        if !changed {
            break;
        }
    }

    let doc = doc.trim();
    if doc.is_empty() {
        return TitleKind::Empty;
    }
    if is_unsaved_name(doc) {
        return TitleKind::Unmatchable(doc.to_string());
    }
    TitleKind::Document(doc.to_string())
}

/// Extract a matchable document name for `App::parse_title` (used by restore to
/// skip documents that are already open).
pub fn parse_title(title: &str) -> (Option<String>, Option<String>) {
    match classify_title(title) {
        TitleKind::Document(name) => (Some(name), None),
        TitleKind::Empty | TitleKind::Unmatchable(_) => (None, None),
    }
}

/// Parsed target of one LibreOffice `PickList` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickListTarget {
    /// A validated local drive file path (`C:\...`).
    Local(String),
    /// A remote/network document whose filename/stem is kept only to block
    /// false matches against a same-named local file.
    Remote { names: Vec<String> },
}

fn names_from_filename(filename: &str) -> Vec<String> {
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = vec![trimmed.to_string()];
    if let Some(stem) = Path::new(trimmed).file_stem().and_then(|s| s.to_str()) {
        if !stem.is_empty() && stem != trimmed {
            out.push(stem.to_string());
        }
    }
    out
}

fn names_from_path(path: &str) -> Vec<String> {
    let last = path.rsplit(['\\', '/']).next().unwrap_or("");
    names_from_filename(last)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_val(*bytes.get(i + 1)?)?;
            let lo = hex_val(*bytes.get(i + 2)?)?;
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn names_from_url(url: &str) -> Vec<String> {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    let last = base.rsplit(['/', '\\']).next().unwrap_or("");
    let decoded = percent_decode(last).unwrap_or_else(|| last.to_string());
    names_from_filename(&decoded)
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
                } else {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                } else {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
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

/// Extract an XML attribute's raw value (supporting single or double quotes)
/// from the inside of a start tag (after `<tagname `).
fn xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut offset = 0;
    while let Some(rel) = tag[offset..].find(name) {
        let pos = offset + rel;
        let preceded_ok = pos == 0
            || tag[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let after = &tag[pos + name.len()..];
        if preceded_ok {
            let after = after.trim_start();
            if let Some(after_eq) = after.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                let quote = after_eq.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let val_start = &after_eq[quote.len_utf8()..];
                    let end = val_start.find(quote)?;
                    return Some(&val_start[..end]);
                }
            }
        }
        offset = pos + name.len();
    }
    None
}

/// Parse one `PickList` entry URI into either a validated local drive path or
/// a remote collision blocker.
pub fn parse_picklist_uri(raw_uri: &str) -> Option<PickListTarget> {
    let uri = raw_uri.trim();
    if uri.is_empty() || uri.len() > MAX_URI_LEN || uri.chars().any(char::is_control) {
        return None;
    }

    let lower = uri.to_ascii_lowercase();
    for scheme in [
        "https://",
        "http://",
        "ftp://",
        "ftps://",
        "sftp://",
        "smb://",
        "dav://",
        "davs://",
        "webdav://",
        "vnd.sun.star.",
    ] {
        if lower.starts_with(scheme) {
            return Some(PickListTarget::Remote {
                names: names_from_url(uri),
            });
        }
    }
    if lower.starts_with("macro:") || lower.starts_with("private:") {
        return None;
    }

    if is_network_path(uri) {
        return Some(PickListTarget::Remote {
            names: names_from_path(uri),
        });
    }

    if lower.starts_with("file:") {
        let rest = &uri[5..];
        let path_part = match rest.strip_prefix("//") {
            Some(after) => {
                let end = after.find(['/', '\\']).unwrap_or(after.len());
                let host = &after[..end];
                if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                    return Some(PickListTarget::Remote {
                        names: names_from_url(uri),
                    });
                }
                &after[end..]
            }
            None => rest,
        };
        let path_part = path_part.split(['?', '#']).next().unwrap_or(path_part);
        let decoded = percent_decode(path_part)?;
        if decoded.chars().any(char::is_control) {
            return None;
        }
        // Strip the single leading slash before a drive letter (`file:///C:/...`).
        let local = decoded.strip_prefix('/').unwrap_or(&decoded);
        if is_network_path(local) || local.starts_with(['/', '\\']) {
            return Some(PickListTarget::Remote {
                names: names_from_path(local),
            });
        }
        let normalized = local.replace('/', "\\");
        return is_safe_document_path(&normalized).then_some(PickListTarget::Local(normalized));
    }

    is_safe_document_path(uri).then(|| PickListTarget::Local(uri.replace('/', "\\")))
}

/// Extract all `PickList` entries from LibreOffice's `registrymodifications.xcu`.
pub fn parse_picklist_xml(xml: &str) -> Vec<PickListTarget> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(item_start) = rest.find("<item ") {
        let after_item = &rest[item_start + 6..];
        let Some(tag_end) = after_item.find('>') else {
            break;
        };
        let tag = &after_item[..tag_end];
        let is_self_closing = tag.trim_end().ends_with('/');
        rest = &after_item[tag_end + 1..];
        if is_self_closing {
            continue;
        }
        let Some(item_end) = rest.find("</item>") else {
            break;
        };
        let body = &rest[..item_end];
        rest = &rest[item_end + "</item>".len()..];

        let Some(raw_path) = xml_attr(tag, "oor:path") else {
            continue;
        };
        if unescape_xml(raw_path) != PICKLIST_OOR_PATH {
            continue;
        }

        let mut inner = body;
        while let Some(node_start) = inner.find("<node ") {
            let after_node = &inner[node_start + 6..];
            let Some(node_end) = after_node.find('>') else {
                break;
            };
            let node_tag = &after_node[..node_end];
            inner = &after_node[node_end + 1..];

            let Some(raw_name) = xml_attr(node_tag, "oor:name") else {
                continue;
            };
            let decoded_name = unescape_xml(raw_name);
            if let Some(target) = parse_picklist_uri(&decoded_name) {
                out.push(target);
            }
        }
    }
    out
}

/// Match open LibreOffice windows against `registrymodifications.xcu` XML.
///
/// Every candidate has equal priority: if two existing local files share the
/// same name/stem, or if a remote/network `PickList` entry shares that name,
/// nothing is guessed. Each matched file is claimed at most once per capture.
pub fn match_windows(titles: &[String], xml: &str, exists: &dyn Fn(&str) -> bool) -> State {
    let mut local_paths: Vec<String> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut remote_names: HashSet<String> = HashSet::new();

    for target in parse_picklist_xml(xml) {
        match target {
            PickListTarget::Local(path) => {
                let key = path.to_lowercase();
                if seen_paths.insert(key) {
                    local_paths.push(path);
                }
            }
            PickListTarget::Remote { names } => {
                for n in names {
                    remote_names.insert(n.to_lowercase());
                }
            }
        }
    }

    let candidates: Vec<(String, Vec<String>)> = local_paths
        .into_iter()
        .map(|path| {
            let names: Vec<String> = names_from_path(&path)
                .into_iter()
                .map(|n| n.to_lowercase())
                .filter(|n| !remote_names.contains(n))
                .collect();
            (path, names)
        })
        .collect();

    let mut taken = vec![false; candidates.len()];
    let windows = titles
        .iter()
        .map(|title| match classify_title(title) {
            TitleKind::Empty => Window {
                window_title: title.clone(),
                name: None,
                path: None,
                tabs: Vec::new(),
            },
            TitleKind::Unmatchable(label) => Window {
                window_title: title.clone(),
                name: Some(label),
                path: None,
                tabs: Vec::new(),
            },
            TitleKind::Document(doc_name) => {
                let needle = doc_name.to_lowercase();
                let matches: Vec<usize> = (0..candidates.len())
                    .filter(|&i| {
                        !taken[i]
                            && candidates[i].1.iter().any(|n| n == &needle)
                            && is_safe_document_path(&candidates[i].0)
                            && exists(&candidates[i].0)
                    })
                    .collect();
                let path = if matches.len() == 1 {
                    let idx = matches[0];
                    taken[idx] = true;
                    Some(candidates[idx].0.clone())
                } else {
                    None
                };
                Window {
                    window_title: title.clone(),
                    name: Some(doc_name),
                    path,
                    tabs: Vec::new(),
                }
            }
        })
        .collect();

    State {
        schema_version: STATE_SCHEMA,
        windows,
    }
}

/// `%APPDATA%\LibreOffice\4\user\registrymodifications.xcu`.
pub fn default_registrymodifications_xcu() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("LibreOffice")
            .join("4")
            .join("user")
            .join("registrymodifications.xcu")
    })
}

fn read_profile_xml(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_REGISTRY_MOD_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

pub(crate) fn detect(windows: &[OpenWindow<'_>], sources: &Sources) -> Option<State> {
    let xml = match &sources.libreoffice {
        LibreOfficeSource::Off => return None,
        LibreOfficeSource::Profile => {
            let path = default_registrymodifications_xcu()?;
            read_profile_xml(&path)?
        }
        LibreOfficeSource::Mock(xml) => xml.clone(),
    };
    let titles: Vec<String> = windows.iter().map(|w| w.title.to_string()).collect();
    Some(match_windows(&titles, &xml, &is_file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picklist_xml(uris: &[&str]) -> String {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry">"#,
        );
        for uri in uris {
            s.push_str(
                r#"
<item oor:path="/org.openoffice.Office.Histories/Histories/org.openoffice.Office.Histories:HistoryInfo['PickList']/ItemList"><node oor:name=""#,
            );
            s.push_str(uri);
            s.push_str(
                r#"" oor:op="replace"><prop oor:name="Filter" oor:op="fuse"><value>writer8</value></prop></node></item>"#,
            );
        }
        s.push_str("\n</oor:items>");
        s
    }

    fn path_to_file_uri(path: &Path) -> String {
        let s = path.to_string_lossy().replace('\\', "/");
        let mut out = String::from("file:///");
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b':' => {
                    out.push(b as char);
                }
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }

    #[test]
    fn classifies_writer_calc_impress_and_ignores_other_windows() {
        let doc = |s: &str| TitleKind::Document(s.into());
        let unm = |s: &str| TitleKind::Unmatchable(s.into());

        assert_eq!(
            classify_title("Report.odt - LibreOffice Writer"),
            doc("Report.odt")
        );
        assert_eq!(classify_title("Report - LibreOffice Writer"), doc("Report"));
        assert_eq!(
            classify_title("Q4 - Final Report.odt \u{2014} LibreOffice Writer"),
            doc("Q4 - Final Report.odt")
        );
        assert_eq!(
            classify_title("Budget.ods - LibreOffice Calc"),
            doc("Budget.ods")
        );
        assert_eq!(
            classify_title("Deck.odp \u{2013} LibreOffice Impress"),
            doc("Deck.odp")
        );
        assert_eq!(
            classify_title("Report.odt (read-only) - LibreOffice Writer"),
            doc("Report.odt")
        );
        assert_eq!(
            classify_title("Report.odt [Read-Only] - LibreOffice Writer"),
            doc("Report.odt")
        );
        assert_eq!(
            classify_title("Bericht.odt [Schreibgeschützt] - LibreOffice Writer"),
            doc("Bericht.odt")
        );
        assert_eq!(
            classify_title("Report.odt - LibreOffice Writer (Not Responding)"),
            doc("Report.odt")
        );

        // Unsaved default names (English + localized).
        for title in [
            "Untitled 1 - LibreOffice Writer",
            "Untitled 2 - LibreOffice Calc",
            "Unbenannt 1 - LibreOffice Writer",
            "Sans nom 1 - LibreOffice Impress",
            "Sin título 1 - LibreOffice Calc",
            "無題 1 - LibreOffice Writer",
        ] {
            assert!(
                matches!(classify_title(title), TitleKind::Unmatchable(_)),
                "{title}"
            );
            assert_eq!(parse_title(title), (None, None), "{title}");
        }

        // Start Center, Draw, Math, Base, and other apps are empty.
        for title in [
            "LibreOffice",
            "LibreOffice Writer",
            "LibreOffice Calc",
            "LibreOffice Impress",
            "Drawing.odg - LibreOffice Draw",
            "Formula.odf - LibreOffice Math",
            "Db.odb - LibreOffice Base",
            "Notepad",
        ] {
            assert_eq!(classify_title(title), TitleKind::Empty, "{title}");
        }

        // Unrecognized status tags are NOT stripped (fail safe).
        assert_eq!(
            classify_title("Report.odt [Recovered] - LibreOffice Writer"),
            doc("Report.odt [Recovered]")
        );
        assert_eq!(
            classify_title("Untitled 1 - LibreOffice Writer"),
            unm("Untitled 1")
        );
    }

    #[test]
    fn unsaved_title_never_matches_saved_file_named_untitled() {
        let xml = picklist_xml(&["file:///C:/Work/Untitled%201.odt"]);
        let state = match_windows(&["Untitled 1 - LibreOffice Writer".into()], &xml, &|_| true);
        assert_eq!(state.path_count(), 0);
        assert_eq!(state.windows[0].name.as_deref(), Some("Untitled 1"));
        assert!(crate::app(crate::LIBREOFFICE)
            .unmatched_warning(&state)
            .is_some());
    }

    #[test]
    fn supports_xml_entities_percent_encoding_unicode_spaces_and_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "O'Brien's Plan (2026).odt",
            "R&D Summary — “Final”.ods",
            "Überblick 日本語.odp",
        ];
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|f| {
                let p = dir.path().join(f);
                std::fs::write(&p, b"test").unwrap();
                p
            })
            .collect();

        let uri0 = path_to_file_uri(&paths[0]).replace("%27", "&apos;");
        let uri1 = path_to_file_uri(&paths[1]).replace("%26", "&amp;");
        let uri2 = path_to_file_uri(&paths[2]);
        let xml = picklist_xml(&[&uri0, &uri1, &uri2]);

        let state = match_windows(
            &[
                "O'Brien's Plan (2026).odt (read-only) - LibreOffice Writer".into(),
                "R&D Summary — “Final” - LibreOffice Calc".into(),
                "Überblick 日本語.odp [読み取り専用] - LibreOffice Impress".into(),
            ],
            &xml,
            &is_file,
        );
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(paths[0].to_string_lossy().as_ref())
        );
        assert_eq!(
            state.windows[1].path.as_deref(),
            Some(paths[1].to_string_lossy().as_ref())
        );
        assert_eq!(
            state.windows[2].path.as_deref(),
            Some(paths[2].to_string_lossy().as_ref())
        );
    }

    #[test]
    fn same_name_in_two_folders_refuses_to_guess_unless_only_one_exists() {
        let dir = tempfile::tempdir().unwrap();
        let a_dir = dir.path().join("a");
        let b_dir = dir.path().join("b");
        std::fs::create_dir_all(&a_dir).unwrap();
        std::fs::create_dir_all(&b_dir).unwrap();
        let a = a_dir.join("Report.odt");
        let b = b_dir.join("Report.odt");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let xml = picklist_xml(&[&path_to_file_uri(&a), &path_to_file_uri(&b)]);

        let both = match_windows(&["Report.odt - LibreOffice Writer".into()], &xml, &is_file);
        assert_eq!(both.path_count(), 0);
        assert_eq!(
            crate::app(crate::LIBREOFFICE).unmatched_warning(&both).as_deref(),
            Some("LibreOffice: the document for 1 window(s) could not be worked out; they will reopen without one")
        );

        std::fs::remove_file(&b).unwrap();
        let one = match_windows(&["Report.odt - LibreOffice Writer".into()], &xml, &is_file);
        assert_eq!(
            one.windows[0].path.as_deref(),
            Some(a.to_string_lossy().as_ref())
        );

        std::fs::remove_file(&a).unwrap();
        let none = match_windows(&["Report.odt - LibreOffice Writer".into()], &xml, &is_file);
        assert_eq!(none.path_count(), 0);
    }

    #[test]
    fn remote_network_and_macro_uris_are_rejected_and_block_collisions() {
        let xml = picklist_xml(&[
            "https://cloud.example.com/Docs/CloudOnly.odt",
            "https://cloud.example.com/Docs/Shared%20Plan.odt",
            "file:///C:/Local/Shared%20Plan.odt",
            "file://fileserver/share/NetOnly.odt",
            "file://///fileserver/share/SlashNet.odt",
            "file:///%5C%5Cfileserver%5Cshare/EncodedNet.odt",
            "macro:///Standard.Module1.Run()",
            "file:///C:/Work/../Secret.odt",
            "file:///C:/Work/Bad%00.odt",
            "file:///C:/Work/Bad%0A.odt",
            "file:///C:/Local/Unique.odt",
        ]);
        let state = match_windows(
            &[
                "CloudOnly.odt - LibreOffice Writer".into(),
                "Shared Plan.odt - LibreOffice Writer".into(),
                "NetOnly.odt - LibreOffice Writer".into(),
                "SlashNet.odt - LibreOffice Writer".into(),
                "EncodedNet.odt - LibreOffice Writer".into(),
                "Secret.odt - LibreOffice Writer".into(),
                "Unique.odt - LibreOffice Writer".into(),
            ],
            &xml,
            &|_| true,
        );
        assert_eq!(state.windows[0].path, None, "cloud-only");
        assert_eq!(state.windows[1].path, None, "collides with cloud entry");
        assert_eq!(state.windows[2].path, None, "named-host file URI");
        assert_eq!(state.windows[3].path, None, "multi-slash file URI");
        assert_eq!(state.windows[4].path, None, "percent-encoded UNC");
        assert_eq!(state.windows[5].path, None, "traversal path");
        assert_eq!(
            state.windows[6].path.as_deref(),
            Some(r"C:\Local\Unique.odt")
        );

        assert_eq!(parse_picklist_uri("macro:///Standard.M.F()"), None);
        assert_eq!(parse_picklist_uri("private:factory/swriter"), None);
        assert_eq!(parse_picklist_uri("file:///C:/Work/bad%22quote.odt"), None);
        assert_eq!(parse_picklist_uri("file:///C:/Work/"), None);
        assert_eq!(parse_picklist_uri("file:///C:/"), None);
    }

    #[test]
    fn hidden_extension_disambiguates_when_unique_and_refuses_when_ambiguous() {
        let xml = picklist_xml(&[
            "file:///C:/Work/Budget.ods",
            "file:///C:/Work/Budget.csv",
            "file:///C:/Work/Notes.odt",
        ]);
        let shown = match_windows(&["Budget.ods - LibreOffice Calc".into()], &xml, &|_| true);
        assert_eq!(
            shown.windows[0].path.as_deref(),
            Some(r"C:\Work\Budget.ods")
        );

        let ambiguous = match_windows(&["Budget - LibreOffice Calc".into()], &xml, &|_| true);
        assert_eq!(ambiguous.windows[0].path, None);

        let unique = match_windows(&["Notes - LibreOffice Writer".into()], &xml, &|_| true);
        assert_eq!(
            unique.windows[0].path.as_deref(),
            Some(r"C:\Work\Notes.odt")
        );
    }

    #[test]
    fn duplicate_entries_encoded_drive_and_non_picklist_items_behave_safely() {
        let xml = r#"<oor:items>
<item oor:path="/org.openoffice.Office.Histories/Histories/org.openoffice.Office.Histories:HistoryInfo[&apos;PickList&apos;]/ItemList">
  <node oor:name="file:///c%3A/Work/Plan.odt" oor:op="replace"/>
</item>
<item oor:path="/org.openoffice.Office.Histories/Histories/org.openoffice.Office.Histories:HistoryInfo['PickList']/ItemList">
  <node oor:name="file:///C:/Work/Plan.odt" oor:op="replace"/>
</item>
<item oor:path="/org.openoffice.Office.Common/History">
  <node oor:name="file:///C:/Work/Ignored.odt" oor:op="replace"/>
</item>
</oor:items>"#;
        let state = match_windows(
            &[
                "Plan.odt - LibreOffice Writer".into(),
                "Ignored.odt - LibreOffice Writer".into(),
            ],
            xml,
            &|_| true,
        );
        assert_eq!(state.windows[0].path.as_deref(), Some(r"c:\Work\Plan.odt"));
        assert_eq!(state.windows[1].path, None);
    }

    #[test]
    fn setting_off_reads_nothing_and_returns_none() {
        let sources = Sources::default();
        assert!(matches!(sources.libreoffice, LibreOfficeSource::Off));
        let win = OpenWindow {
            title: "Report.odt - LibreOffice Writer",
            handle: 1,
        };
        assert_eq!(
            crate::app(crate::LIBREOFFICE).detect(&[win], &sources),
            None
        );
    }

    #[test]
    fn malformed_xml_fails_safe() {
        let state = match_windows(
            &["Report.odt - LibreOffice Writer".into()],
            "<item oor:path=\"broken",
            &|_| true,
        );
        assert_eq!(state.path_count(), 0);
    }
}
