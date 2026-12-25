//! Microsoft Office (Word, Excel, PowerPoint): opt-in, read-only document
//! detection from window titles matched against Office's `File MRU` registry
//! lists (`HKCU\Software\Microsoft\Office\<ver>\<App>\File MRU` and
//! `User MRU\<account>\File MRU`).
//!
//! Matching is deliberately cautious and never edits the registry, touches
//! documents, or invokes Office automation/macros:
//! - Disabled by default ([`OfficeSource::Off`]); when off, nothing in the
//!   registry is read and capture/restore behave unchanged.
//! - Ambiguous matches (two existing local files with the same name in
//!   different folders, or a local file colliding with a cloud/network MRU
//!   entry of the same name) are never guessed.
//! - Unsaved default documents (`Document1`, `Book1`, `Presentation1`, and
//!   supported localized equivalents), Protected View windows, missing files,
//!   network paths, and cloud-only addresses are never matched.

use std::collections::HashSet;
use std::path::Path;

use crate::{
    is_file, is_network_path, OpenWindow, Sources, State, Window, MAX_PATH_LEN, STATE_SCHEMA,
};

/// Where Office recent-document lists come from.
#[derive(Debug, Clone, Default)]
pub enum OfficeSource {
    /// Disabled (default): never read Office registry keys or attach document paths.
    #[default]
    Off,
    /// Read Office's `File MRU` keys from `HKEY_CURRENT_USER` (read-only).
    Registry,
    /// Pre-populated raw MRU value strings for tests (never touches the registry).
    Mock {
        word: Vec<String>,
        excel: Vec<String>,
        powerpoint: Vec<String>,
    },
}

/// One of the supported desktop Microsoft Office applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeKind {
    Word,
    Excel,
    PowerPoint,
}

impl OfficeKind {
    fn registry_app(self) -> &'static str {
        match self {
            Self::Word => "Word",
            Self::Excel => "Excel",
            Self::PowerPoint => "PowerPoint",
        }
    }

    fn modern_suffixes(self) -> &'static [&'static str] {
        match self {
            Self::Word => &["Microsoft Word", "Word"],
            Self::Excel => &["Microsoft Excel", "Excel"],
            Self::PowerPoint => &["Microsoft PowerPoint", "PowerPoint"],
        }
    }

    fn legacy_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Word => &[],
            Self::Excel => &["Microsoft Excel"],
            Self::PowerPoint => &["Microsoft PowerPoint"],
        }
    }

    /// Bare app titles shown when no document is open (Start Screen / empty frame).
    fn bare_titles(self) -> &'static [&'static str] {
        match self {
            Self::Word => &["word", "microsoft word"],
            Self::Excel => &["excel", "microsoft excel"],
            Self::PowerPoint => &["powerpoint", "microsoft powerpoint"],
        }
    }

    /// Lowercased default unsaved document name prefixes (matched as
    /// `<prefix><optional space><digits>` with no extension).
    fn unsaved_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Word => &[
                "document",
                "dokument",
                "documento",
                "документ",
                "文書",
                "文档",
                "文件",
                "문서",
                "belge",
            ],
            Self::Excel => &[
                "book",
                "mappe",
                "classeur",
                "libro",
                "cartel",
                "pasta",
                "map",
                "zeszyt",
                "книга",
                "ブック",
                "工作簿",
                "活頁簿",
                "통합 문서",
                "kitap",
                "sešit",
            ],
            Self::PowerPoint => &[
                "presentation",
                "präsentation",
                "présentation",
                "presentación",
                "presentazione",
                "apresentação",
                "presentatie",
                "prezentacja",
                "презентация",
                "プレゼンテーション",
                "演示文稿",
                "簡報",
                "프레젠테이션",
                "sunu",
                "prezentace",
            ],
        }
    }
}

/// Separators Office uses between the document name, status segments, and app name.
const DASH_SEPARATORS: &[&str] = &[" - ", " – ", " — "];

/// Parenthesized suffixes Office may append after the app name.
const APP_TRAILING_TAGS: &[&str] = &[
    "(unlicensed product)",
    "(product activation failed)",
    "(non-commercial use)",
    "(not responding)",
    "(administrator)",
];

/// Protected View labels across common Office languages (lowercased).
const PROTECTED_VIEW_LABELS: &[&str] = &[
    "protected view",
    "geschützte ansicht",
    "mode protégé",
    "vista protegida",
    "visualizzazione protetta",
    "modo de exibição protegido",
    "beveiligde weergave",
    "widok chroniony",
    "защищенный просмотр",
    "защищённый просмотр",
    "保護ビュー",
    "受保护的视图",
    "受保護的檢視",
    "제한된 보기",
    "skyddad vy",
    "beskyttet visning",
    "suojattu näkymä",
    "chráněné zobrazení",
    "korumalı görünüm",
    "védett nézet",
    "προστατευμένη προβολή",
];

/// Status labels that may appear either in `[...]` or as ` - <label>` without
/// preventing matching of the underlying local document (lowercased).
const SAFE_STATUS_LABELS: &[&str] = &[
    // Read-Only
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
    // Compatibility Mode
    "compatibility mode",
    "kompatibilitätsmodus",
    "mode de compatibilité",
    "modo de compatibilidad",
    "modalità compatibilità",
    "modo de compatibilidade",
    "compatibiliteitsmodus",
    "tryb zgodności",
    "режим ограниченной функциональности",
    "互換モード",
    "兼容模式",
    "相容模式",
    "호환 모드",
    // Excel multi-sheet / shared indicators
    "group",
    "gruppe",
    "groupe",
    "grupo",
    "gruppo",
    "groep",
    "группа",
    "作業グループ",
    "工作组",
    "群組",
    "그룹",
    "shared",
    "freigegeben",
    "partagé",
    "compartido",
    "condiviso",
    "gedeeld",
    "общий",
    "共有",
    "共享",
    "共用",
    "공유",
];

/// Dash-only save-state indicators shown in Office 365 title bars (lowercased).
/// Note: "Saved to OneDrive" / "Saved to SharePoint" are deliberately omitted so
/// cloud titles never strip down to match an unrelated local file.
const SAFE_DASH_STATUS_LABELS: &[&str] = &[
    "saved",
    "saved to this pc",
    "saving...",
    "gespeichert",
    "enregistré",
    "guardado",
    "salvato",
    "opgeslagen",
    "сохранено",
    "保存済み",
    "已保存",
    "已儲存",
    "저장됨",
];

/// PowerPoint Slide Show title prefixes (playback windows, not edit windows).
const SLIDE_SHOW_PREFIXES: &[&str] = &[
    "powerpoint slide show",
    "powerpoint-bildschirmpräsentation",
    "diaporama powerpoint",
    "presentación con diapositivas de powerpoint",
    "presentazione di powerpoint",
    "apresentação de slides do powerpoint",
    "powerpoint-diavoorstelling",
    "pokaz slajdów programu powerpoint",
    "демонстрация powerpoint",
    "powerpoint スライド ショー",
    "powerpoint 幻灯片放映",
    "powerpoint 投影片放映",
    "powerpoint 슬라이드 쇼",
];

/// Classification of an Office window title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleKind {
    /// Not an open document (Start Screen, empty app frame, or another app).
    Empty,
    /// A document window that must never be matched to a local path
    /// (Protected View, unsaved default document, or PowerPoint Slide Show).
    /// Capture still reports it as unmatched so the user is told plainly.
    Unmatchable(String),
    /// A normal document name extracted from the title (with or without extension).
    Document(String),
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

fn strip_dash_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let trimmed = s.trim_start();
    if trimmed.len() <= prefix.len() || !trimmed.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, after) = trimmed.split_at(prefix.len());
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    for sep in DASH_SEPARATORS {
        if let Some(rest) = after.strip_prefix(sep) {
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

fn is_protected_view_label(label: &str) -> bool {
    let lower = label.trim().to_lowercase();
    PROTECTED_VIEW_LABELS.contains(&lower.as_str())
}

fn is_safe_bracket_label(label: &str) -> bool {
    let lower = label.trim().to_lowercase();
    SAFE_STATUS_LABELS.contains(&lower.as_str())
}

fn is_safe_dash_label(label: &str) -> bool {
    let lower = label.trim().to_lowercase();
    SAFE_STATUS_LABELS.contains(&lower.as_str())
        || SAFE_DASH_STATUS_LABELS.contains(&lower.as_str())
}

/// Strip Office's multi-view suffix (`Budget.xlsx:1` -> `Budget.xlsx`).
/// `:` is illegal in Windows filenames, so `:<digits>` is unambiguous.
fn strip_view_number(name: &str) -> &str {
    if let Some((base, num)) = name.rsplit_once(':') {
        if !base.is_empty() && !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
            return base.trim_end();
        }
    }
    name
}

/// Whether `name` looks like an unsaved default Office document (`Document1`,
/// `Book2`, `Präsentation1`, etc.) without a file extension.
pub fn is_unsaved_name(kind: OfficeKind, name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    for prefix in kind.unsaved_prefixes() {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let digits = rest.trim_start();
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// Classify a Word, Excel, or PowerPoint window title.
pub fn classify_title(kind: OfficeKind, title: &str) -> TitleKind {
    let trimmed = strip_app_trailing_tags(title.trim());
    if trimmed.is_empty() {
        return TitleKind::Empty;
    }
    let lower_trimmed = trimmed.to_lowercase();
    if kind.bare_titles().contains(&lower_trimmed.as_str()) {
        return TitleKind::Empty;
    }

    // PowerPoint Slide Show playback windows (not editable documents).
    if kind == OfficeKind::PowerPoint {
        for prefix in SLIDE_SHOW_PREFIXES {
            if let Some(rest) = strip_dash_prefix(trimmed, prefix) {
                let inner = rest
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(rest)
                    .trim();
                let label = if inner.is_empty() {
                    "Slide Show"
                } else {
                    inner
                };
                return TitleKind::Unmatchable(label.to_string());
            }
        }
    }

    // Extract the document portion before `- Word` / `- Excel` / `- PowerPoint`,
    // or after `Microsoft Excel - ` / `Microsoft PowerPoint - `.
    let mut doc = None;
    for suffix in kind.modern_suffixes() {
        if let Some(rest) = strip_dash_suffix(trimmed, suffix) {
            doc = Some(rest);
            break;
        }
    }
    if doc.is_none() {
        for prefix in kind.legacy_prefixes() {
            if let Some(rest) = strip_dash_prefix(trimmed, prefix) {
                let unwrapped = if kind == OfficeKind::PowerPoint {
                    rest.strip_prefix('[')
                        .and_then(|s| s.strip_suffix(']'))
                        .unwrap_or(rest)
                        .trim()
                } else {
                    rest
                };
                doc = Some(unwrapped);
                break;
            }
        }
    }
    let Some(mut doc) = doc else {
        return TitleKind::Empty;
    };

    // Strip known trailing status segments (` - Saved`, ` - Read-Only`,
    // ` [Compatibility Mode]`, ` [Read-Only]`, ` [Group]`, ` [Shared]`),
    // while immediately flagging Protected View in either form.
    let mut protected_view = false;
    loop {
        let mut changed = false;

        // Check trailing ` - <status>` segment.
        if let Some((before, seg)) = rsplit_dash(doc) {
            if is_protected_view_label(seg) {
                protected_view = true;
                doc = before.trim();
                changed = true;
            } else if is_safe_dash_label(seg) {
                doc = before.trim();
                changed = true;
            }
        }

        // Check trailing ` [<status>]` tag (Office may put 1 or 2 spaces before `[`).
        if let Some(without_close) = doc.strip_suffix(']') {
            if let Some(open) = without_close.rfind('[') {
                let before = &without_close[..open];
                let inside = &without_close[open + 1..];
                if !before.is_empty() && before.ends_with(char::is_whitespace) {
                    if is_protected_view_label(inside) {
                        protected_view = true;
                        doc = before.trim_end();
                        changed = true;
                    } else if is_safe_bracket_label(inside) {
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

    let doc = strip_view_number(doc.trim()).trim();
    if doc.is_empty() {
        return if protected_view {
            TitleKind::Unmatchable("Protected View".to_string())
        } else {
            TitleKind::Empty
        };
    }
    if protected_view || is_unsaved_name(kind, doc) {
        return TitleKind::Unmatchable(doc.to_string());
    }
    TitleKind::Document(doc.to_string())
}

/// Extract a matchable document name for `App::parse_title` (used by restore to
/// recognize documents that are already open).
fn parse_title(kind: OfficeKind, title: &str) -> (Option<String>, Option<String>) {
    match classify_title(kind, title) {
        TitleKind::Document(name) => (Some(name), None),
        TitleKind::Empty | TitleKind::Unmatchable(_) => (None, None),
    }
}

pub fn parse_word_title(title: &str) -> (Option<String>, Option<String>) {
    parse_title(OfficeKind::Word, title)
}

pub fn parse_excel_title(title: &str) -> (Option<String>, Option<String>) {
    parse_title(OfficeKind::Excel, title)
}

pub fn parse_powerpoint_title(title: &str) -> (Option<String>, Option<String>) {
    parse_title(OfficeKind::PowerPoint, title)
}

/// Only plain, absolute local file paths on a drive letter are ever saved or
/// passed to Word, Excel or PowerPoint: never network paths, cloud URLs,
/// command-line switches, double quotes, traversal segments or control chars.
pub fn is_safe_document_path(path: &str) -> bool {
    if path.is_empty()
        || path.len() > MAX_PATH_LEN
        || path != path.trim()
        || path.chars().any(char::is_control)
        || path.contains('"')
        || is_network_path(path)
    {
        return false;
    }
    let b = path.as_bytes();
    let drive = b.len() >= 4
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    if !drive || path.ends_with(['\\', '/']) {
        return false;
    }
    !path.split(['\\', '/']).any(|seg| seg == "..")
}

/// Parsed target of one Office `File MRU` registry value (`Item N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MruTarget {
    /// A validated local drive file path (`C:\...`).
    Local(String),
    /// A cloud (`https://...`) or network (`\\server\...`) document whose
    /// filename/stem is recorded only so it prevents false matches against a
    /// same-named local file.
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
    let last = base.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(last).unwrap_or_else(|| last.to_string());
    names_from_filename(&decoded)
}

fn names_from_path(path: &str) -> Vec<String> {
    let last = path.rsplit(['\\', '/']).next().unwrap_or("");
    names_from_filename(last)
}

/// Extract the local path or remote basename from an Office `File MRU` value
/// such as `[F00000000][T01DB4A1234567890][O00000000]*C:\Work\Report.docx`.
pub fn parse_mru_value(raw: &str) -> Option<MruTarget> {
    if raw.len() > MAX_PATH_LEN + 256 || raw.chars().any(char::is_control) {
        return None;
    }
    // Must begin with one or more `[...]` metadata tags followed by `*`.
    let mut rest = raw;
    let mut tags = 0usize;
    while let Some(after_open) = rest.strip_prefix('[') {
        let close = after_open.find(']')?;
        rest = &after_open[close + 1..];
        tags += 1;
    }
    if tags == 0 {
        return None;
    }
    let target = rest.strip_prefix('*')?;
    if target.is_empty() {
        return None;
    }

    let lower_scheme = target.get(..8).map(str::to_ascii_lowercase);
    if lower_scheme
        .as_deref()
        .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://"))
    {
        return Some(MruTarget::Remote {
            names: names_from_url(target),
        });
    }
    if is_network_path(target) {
        return Some(MruTarget::Remote {
            names: names_from_path(target),
        });
    }
    if is_safe_document_path(target) {
        return Some(MruTarget::Local(target.replace('/', "\\")));
    }
    None
}

/// Match open Office windows against raw `File MRU` entries.
///
/// Every candidate has equal priority: if two existing local files share the
/// same name, or if a cloud/network MRU entry shares that name, nothing is
/// guessed. Each matched file is claimed at most once across open windows.
pub fn match_windows(
    kind: OfficeKind,
    titles: &[String],
    raw_mru: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> State {
    let mut local_paths: Vec<String> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut remote_names: HashSet<String> = HashSet::new();

    for raw in raw_mru {
        match parse_mru_value(raw) {
            Some(MruTarget::Local(path)) => {
                let key = path.to_lowercase();
                if seen_paths.insert(key) {
                    local_paths.push(path);
                }
            }
            Some(MruTarget::Remote { names }) => {
                for n in names {
                    remote_names.insert(n.to_lowercase());
                }
            }
            None => {}
        }
    }

    // Build matchable names for each local file, stripping any name that
    // collides with a cloud/network MRU entry so we never guess a local copy
    // when a cloud or network copy of the same name is in the MRU.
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
        .map(|title| match classify_title(kind, title) {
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

/// Candidate names (`filename`, `stem`) a saved Office document path may show
/// in a window title (used at restore time to recognize already-open documents
/// whether Windows shows or hides file extensions).
pub fn match_names_for_path(path: &str) -> Vec<String> {
    names_from_path(path)
        .into_iter()
        .map(|n| n.to_lowercase())
        .collect()
}

fn detect(kind: OfficeKind, windows: &[OpenWindow<'_>], sources: &Sources) -> Option<State> {
    let raw_mru: Vec<String> = match &sources.office {
        OfficeSource::Off => return None,
        OfficeSource::Registry => read_registry_mru(kind.registry_app()),
        OfficeSource::Mock {
            word,
            excel,
            powerpoint,
        } => match kind {
            OfficeKind::Word => word.clone(),
            OfficeKind::Excel => excel.clone(),
            OfficeKind::PowerPoint => powerpoint.clone(),
        },
    };
    let titles: Vec<String> = windows.iter().map(|w| w.title.to_string()).collect();
    Some(match_windows(kind, &titles, &raw_mru, &is_file))
}

pub(crate) fn detect_word(windows: &[OpenWindow<'_>], sources: &Sources) -> Option<State> {
    detect(OfficeKind::Word, windows, sources)
}

pub(crate) fn detect_excel(windows: &[OpenWindow<'_>], sources: &Sources) -> Option<State> {
    detect(OfficeKind::Excel, windows, sources)
}

pub(crate) fn detect_powerpoint(windows: &[OpenWindow<'_>], sources: &Sources) -> Option<State> {
    detect(OfficeKind::PowerPoint, windows, sources)
}

/// Parse an Office version subkey like `"16.0"` into `(16, 0)`.
/// Only Office 2007+ (`major >= 12`) is considered.
fn parse_office_version(name: &str) -> Option<(u32, u32)> {
    let (maj, min) = name.split_once('.')?;
    if maj.is_empty() || min.is_empty() {
        return None;
    }
    let maj: u32 = maj.parse().ok()?;
    let min: u32 = min.parse().ok()?;
    (maj >= 12).then_some((maj, min))
}

/// Read-only Win32 registry lookup of Office's `File MRU` values under
/// `HKCU\Software\Microsoft\Office\<ver>\<app_key>\File MRU` and
/// `HKCU\Software\Microsoft\Office\<ver>\<app_key>\User MRU\<account>\File MRU`.
fn read_registry_mru(app_key: &str) -> Vec<String> {
    read_registry_mru_under(r"Software\Microsoft\Office", app_key)
}

fn read_mru_items_from_key(subkey: &str) -> Vec<String> {
    cf_windows::read_hkcu_string_values(subkey)
        .into_iter()
        .filter(|(name, _)| {
            name.get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("item "))
        })
        .map(|(_, value)| value)
        .collect()
}

fn read_registry_mru_under(office_root: &str, app_key: &str) -> Vec<String> {
    let mut versions: Vec<((u32, u32), String)> = cf_windows::enum_hkcu_subkeys(office_root)
        .into_iter()
        .filter_map(|name| Some((parse_office_version(&name)?, name)))
        .collect();
    // Newest Office versions first.
    versions.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut out = Vec::new();
    for (_, ver) in versions {
        let base = format!(r"{office_root}\{ver}\{app_key}");
        out.extend(read_mru_items_from_key(&format!(r"{base}\File MRU")));
        let user_mru = format!(r"{base}\User MRU");
        for account in cf_windows::enum_hkcu_subkeys(&user_mru) {
            out.extend(read_mru_items_from_key(&format!(
                r"{user_mru}\{account}\File MRU"
            )));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mru(path: &str) -> String {
        format!("[F00000000][T01DB4A1234567890][O00000000]*{path}")
    }

    #[test]
    fn classifies_standard_and_status_titles() {
        let doc = |s: &str| TitleKind::Document(s.into());
        let unm = |s: &str| TitleKind::Unmatchable(s.into());

        // Word: modern, classic, hidden extensions, status tags, dashes in name.
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx - Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report - Word"),
            doc("Report")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Q4 - Final Report.docx - Word"),
            doc("Q4 - Final Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx - Saved - Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx - Saved to this PC - Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx  [Compatibility Mode] - Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx [Read-Only] - Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx - Word (Unlicensed Product)"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx - Microsoft Word"),
            doc("Report.docx")
        );
        // En-dash / em-dash separators.
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx – Word"),
            doc("Report.docx")
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Report.docx — Word"),
            doc("Report.docx")
        );

        // Excel: modern, classic prefix, multi-view `:1`, [Group], [Shared].
        assert_eq!(
            classify_title(OfficeKind::Excel, "Budget.xlsx - Excel"),
            doc("Budget.xlsx")
        );
        assert_eq!(
            classify_title(OfficeKind::Excel, "Microsoft Excel - Budget.xlsx"),
            doc("Budget.xlsx")
        );
        assert_eq!(
            classify_title(OfficeKind::Excel, "Budget.xlsx:1 - Excel"),
            doc("Budget.xlsx")
        );
        assert_eq!(
            classify_title(OfficeKind::Excel, "Budget.xlsx [Group] [Read-Only] - Excel"),
            doc("Budget.xlsx")
        );
        assert_eq!(
            classify_title(OfficeKind::Excel, "Budget.xlsx [Shared] - Excel"),
            doc("Budget.xlsx")
        );

        // PowerPoint: modern, classic prefix with brackets, Slide Show unmatchable.
        assert_eq!(
            classify_title(OfficeKind::PowerPoint, "Deck.pptx - PowerPoint"),
            doc("Deck.pptx")
        );
        assert_eq!(
            classify_title(OfficeKind::PowerPoint, "Microsoft PowerPoint - [Deck.pptx]"),
            doc("Deck.pptx")
        );
        assert_eq!(
            classify_title(
                OfficeKind::PowerPoint,
                "PowerPoint Slide Show - [Deck.pptx]"
            ),
            unm("Deck.pptx")
        );

        // Empty app windows.
        assert_eq!(classify_title(OfficeKind::Word, "Word"), TitleKind::Empty);
        assert_eq!(
            classify_title(OfficeKind::Word, "Microsoft Word"),
            TitleKind::Empty
        );
        assert_eq!(classify_title(OfficeKind::Excel, "Excel"), TitleKind::Empty);
        assert_eq!(
            classify_title(OfficeKind::PowerPoint, "PowerPoint"),
            TitleKind::Empty
        );
        assert_eq!(
            classify_title(OfficeKind::Word, "Notepad"),
            TitleKind::Empty
        );
    }

    #[test]
    fn protected_view_and_unsaved_documents_are_never_matched() {
        // English and localized Protected View.
        for title in [
            "Report.docx - Protected View - Word",
            "Report.docx  [Protected View] - Word",
            "Rapport.docx - Mode protégé - Word",
            "Bericht.docx [Geschützte Ansicht] - Word",
            "Informe.docx - Vista protegida - Word",
            "報告書.docx - 保護ビュー - Word",
            "Отчёт.docx [Защищённый просмотр] - Word",
        ] {
            assert!(
                matches!(
                    classify_title(OfficeKind::Word, title),
                    TitleKind::Unmatchable(_)
                ),
                "{title}"
            );
            assert_eq!(parse_word_title(title), (None, None), "{title}");
        }

        // English and localized unsaved default document names.
        for (kind, title) in [
            (OfficeKind::Word, "Document1 - Word"),
            (OfficeKind::Word, "Dokument2 - Word"),
            (OfficeKind::Word, "Documento3 - Word"),
            (OfficeKind::Word, "Документ1 - Word"),
            (OfficeKind::Word, "文書1 - Word"),
            (OfficeKind::Word, "文档1 - Word"),
            (OfficeKind::Excel, "Book1 - Excel"),
            (OfficeKind::Excel, "Mappe1 - Excel"),
            (OfficeKind::Excel, "Classeur2 - Excel"),
            (OfficeKind::Excel, "Книга1 - Excel"),
            (OfficeKind::Excel, "통합 문서1 - Excel"),
            (OfficeKind::PowerPoint, "Presentation1 - PowerPoint"),
            (OfficeKind::PowerPoint, "Präsentation1 - PowerPoint"),
            (OfficeKind::PowerPoint, "Présentation2 - PowerPoint"),
            (OfficeKind::PowerPoint, "プレゼンテーション1 - PowerPoint"),
        ] {
            assert!(
                matches!(classify_title(kind, title), TitleKind::Unmatchable(_)),
                "{title}"
            );
        }

        // Even if a saved file literally named Document1.docx exists in MRU,
        // an unsaved title without extension must not guess it.
        let state = match_windows(
            OfficeKind::Word,
            &[
                "Document1 - Word".into(),
                "Report.docx - Protected View - Word".into(),
            ],
            &[mru(r"C:\Work\Document1.docx"), mru(r"C:\Work\Report.docx")],
            &|_| true,
        );
        assert_eq!(state.path_count(), 0);
        assert!(state
            .windows
            .iter()
            .all(|w| w.name.is_some() && w.path.is_none()));
        assert!(crate::app(crate::WORD).unmatched_warning(&state).is_some());
    }

    #[test]
    fn supports_non_english_status_and_unicode_spaces_and_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "O'Brien's Plan (2026).docx",
            "Résumé d'été — “Final”.docx",
            "Überblick 日本語.xlsx",
            "Бюджет 2026.pptx",
        ];
        let paths: Vec<String> = files
            .iter()
            .map(|f| {
                let p = dir.path().join(f);
                std::fs::write(&p, b"test").unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();

        // Word: single quotes, curly quotes, spaces, French/German status tags.
        let word_mru = vec![mru(&paths[0]), mru(&paths[1])];
        let word_state = match_windows(
            OfficeKind::Word,
            &[
                "O'Brien's Plan (2026).docx - Enregistré - Word".into(),
                "Résumé d'été — “Final” [Schreibgeschützt] - Word".into(),
            ],
            &word_mru,
            &is_file,
        );
        assert_eq!(
            word_state.windows[0].path.as_deref(),
            Some(paths[0].as_str())
        );
        assert_eq!(
            word_state.windows[1].path.as_deref(),
            Some(paths[1].as_str())
        );

        // Excel: German umlaut + Japanese characters + Japanese status tag.
        let excel_state = match_windows(
            OfficeKind::Excel,
            &["Überblick 日本語.xlsx [読み取り専用] - Excel".into()],
            &[mru(&paths[2])],
            &is_file,
        );
        assert_eq!(
            excel_state.windows[0].path.as_deref(),
            Some(paths[2].as_str())
        );

        // PowerPoint: Cyrillic filename + Russian status tag.
        let ppt_state = match_windows(
            OfficeKind::PowerPoint,
            &["Бюджет 2026 [Только для чтения] - PowerPoint".into()],
            &[mru(&paths[3])],
            &is_file,
        );
        assert_eq!(
            ppt_state.windows[0].path.as_deref(),
            Some(paths[3].as_str())
        );

        // Unrecognized/cloud status tags do NOT strip and therefore fail safe.
        let cloud_title_state = match_windows(
            OfficeKind::Word,
            &[
                "O'Brien's Plan (2026).docx - Saved to OneDrive - Word".into(),
                "O'Brien's Plan (2026).docx [Autosaved] - Word".into(),
            ],
            &word_mru,
            &is_file,
        );
        assert_eq!(cloud_title_state.path_count(), 0);
    }

    #[test]
    fn same_name_in_two_folders_refuses_to_guess_unless_only_one_exists() {
        let dir = tempfile::tempdir().unwrap();
        let a_dir = dir.path().join("folder_a");
        let b_dir = dir.path().join("folder_b");
        std::fs::create_dir_all(&a_dir).unwrap();
        std::fs::create_dir_all(&b_dir).unwrap();
        let a = a_dir.join("Report.docx");
        let b = b_dir.join("Report.docx");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let raw = vec![mru(&a.to_string_lossy()), mru(&b.to_string_lossy())];

        // Both exist: ambiguous -> must NOT guess!
        let state = match_windows(
            OfficeKind::Word,
            &["Report.docx - Word".into()],
            &raw,
            &is_file,
        );
        assert_eq!(state.path_count(), 0);
        assert_eq!(
            crate::app(crate::WORD).unmatched_warning(&state).as_deref(),
            Some("Word: the document for 1 window(s) could not be worked out; they will reopen without one")
        );

        // Once folder_b's copy is gone, folder_a's copy is unique and matches cleanly.
        std::fs::remove_file(&b).unwrap();
        let state = match_windows(
            OfficeKind::Word,
            &["Report.docx - Word".into()],
            &raw,
            &is_file,
        );
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(a.to_string_lossy().as_ref())
        );

        // Once both are gone, missing file -> no match.
        std::fs::remove_file(&a).unwrap();
        let state = match_windows(
            OfficeKind::Word,
            &["Report.docx - Word".into()],
            &raw,
            &is_file,
        );
        assert_eq!(state.path_count(), 0);
    }

    #[test]
    fn duplicate_mru_entries_for_the_same_file_still_match() {
        // Same path appearing in both File MRU and User MRU\LiveId_...\File MRU.
        let raw = vec![
            "[F00000000][T01DB4A0000000001][O00000000]*C:\\Work\\Plan.docx".into(),
            "[F00000001][T01DB4A0000000002]*c:/work/plan.docx".into(),
        ];
        let state = match_windows(
            OfficeKind::Word,
            &["Plan.docx - Word".into()],
            &raw,
            &|_| true,
        );
        assert_eq!(state.windows[0].path.as_deref(), Some(r"C:\Work\Plan.docx"));
    }

    #[test]
    fn cloud_and_network_mru_entries_are_never_opened_and_block_guessing() {
        let raw = vec![
            mru("https://d.docs.live.net/abc123/Documents/CloudOnly.docx"),
            mru("https://contoso.sharepoint.com/sites/Team/Shared%20Documents/Shared%20Plan.docx"),
            mru(r"C:\Local\Shared Plan.docx"),
            mru(r"\\fileserver\share\RemoteOnly.docx"),
            mru(r"C:\Local\Unique.docx"),
        ];
        let state = match_windows(
            OfficeKind::Word,
            &[
                "CloudOnly.docx - Word".into(),
                "Shared Plan.docx - Word".into(),
                "RemoteOnly.docx - Word".into(),
                "Unique.docx - Word".into(),
            ],
            &raw,
            &|_| true,
        );
        assert_eq!(state.windows[0].path, None, "cloud-only");
        assert_eq!(state.windows[1].path, None, "collides with SharePoint URL");
        assert_eq!(state.windows[2].path, None, "UNC network path");
        assert_eq!(
            state.windows[3].path.as_deref(),
            Some(r"C:\Local\Unique.docx")
        );
    }

    #[test]
    fn untrusted_mru_values_and_unsafe_paths_are_rejected() {
        for bad in [
            "",
            "no brackets at all",
            "[F00000000]*",
            "[F00000000]*/mAutoExec",
            "[F00000000]*--help",
            r#"[F00000000]*C:\Work\evil" /mMacro.docx"#,
            r"[F00000000]*C:\Work\..\secret.docx",
            "[F00000000]*C:\\Work\\bad\0.docx",
            "[F00000000]*C:\\Work\\bad\n.docx",
            r"[F00000000]*relative\doc.docx",
            r"[F00000000]*C:\",
            r"[F00000000]*C:\Work\",
        ] {
            assert_eq!(parse_mru_value(bad), None, "{bad}");
        }
        assert!(is_safe_document_path(r"C:\Work\O'Brien's Plan.docx"));
        assert!(!is_safe_document_path(r"\\server\share\doc.docx"));
        assert!(!is_safe_document_path(r#"C:\Work\bad"quote.docx"#));
    }

    #[test]
    fn setting_off_reads_nothing_and_returns_none() {
        let sources = Sources::default();
        assert!(matches!(sources.office, OfficeSource::Off));
        let win = OpenWindow {
            title: "Report.docx - Word",
            handle: 1,
        };
        assert_eq!(crate::app(crate::WORD).detect(&[win], &sources), None);
        assert_eq!(crate::app(crate::EXCEL).detect(&[win], &sources), None);
        assert_eq!(crate::app(crate::POWERPOINT).detect(&[win], &sources), None);
    }

    #[test]
    fn two_windows_of_one_app_each_get_their_own_document() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("Alpha.xlsx");
        let b = dir.path().join("Beta.xlsx");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let sources = Sources {
            office: OfficeSource::Mock {
                word: vec![],
                excel: vec![mru(&a.to_string_lossy()), mru(&b.to_string_lossy())],
                powerpoint: vec![],
            },
            ..Default::default()
        };
        let wins = [
            OpenWindow {
                title: "Alpha.xlsx - Excel",
                handle: 1,
            },
            OpenWindow {
                title: "Beta.xlsx - Excel",
                handle: 2,
            },
        ];
        let state = crate::app(crate::EXCEL).detect(&wins, &sources).unwrap();
        assert_eq!(
            state.windows[0].path.as_deref(),
            Some(a.to_string_lossy().as_ref())
        );
        assert_eq!(
            state.windows[1].path.as_deref(),
            Some(b.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn hidden_extension_disambiguates_when_unique_and_refuses_when_two_extensions_exist() {
        let raw = vec![mru(r"C:\Work\Budget.xlsx"), mru(r"C:\Work\Budget.csv")];
        // Extension shown: unambiguous.
        let shown = match_windows(
            OfficeKind::Excel,
            &["Budget.xlsx - Excel".into()],
            &raw,
            &|_| true,
        );
        assert_eq!(
            shown.windows[0].path.as_deref(),
            Some(r"C:\Work\Budget.xlsx")
        );
        // Extension hidden: Budget could be .xlsx or .csv -> refuse to guess!
        let hidden = match_windows(OfficeKind::Excel, &["Budget - Excel".into()], &raw, &|_| {
            true
        });
        assert_eq!(hidden.windows[0].path, None);
    }

    #[test]
    fn parses_office_version_subkeys() {
        assert_eq!(parse_office_version("16.0"), Some((16, 0)));
        assert_eq!(parse_office_version("15.0"), Some((15, 0)));
        assert_eq!(parse_office_version("14.0"), Some((14, 0)));
        assert_eq!(parse_office_version("8.0"), None);
        assert_eq!(parse_office_version("Common"), None);
    }

    #[cfg(windows)]
    #[test]
    fn nonexistent_registry_root_returns_empty_safely() {
        // Strictly read-only query of a guaranteed-nonexistent key; never touches
        // the user's real Office MRU keys or writes to the registry.
        let got =
            read_registry_mru_under(r"Software\ContextFlow-Nonexistent-Test-Key-9f2a", "Word");
        assert!(got.is_empty());
    }
}
