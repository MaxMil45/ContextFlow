//! Programs cleanup refuses to close.
//!
//! Closing most of these would log you out, blank the screen or switch off
//! protection, and none of them is a distraction a workspace should hide.

/// Executable names (without `.exe`, lower case) that are never closed.
const PROTECTED: &[&str] = &[
    // Windows core
    "system",
    "idle",
    "registry",
    "memcompression",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "lsaiso",
    "svchost",
    "fontdrvhost",
    "dwm",
    "logonui",
    "userinit",
    "audiodg",
    "spoolsv",
    "wudfhost",
    "wmiprvse",
    "dllhost",
    "conhost",
    // The shell and its parts
    "explorer",
    "sihost",
    "taskhostw",
    "ctfmon",
    "runtimebroker",
    "searchhost",
    "searchindexer",
    "startmenuexperiencehost",
    "shellexperiencehost",
    "textinputhost",
    "applicationframehost",
    "systemsettings",
    "lockapp",
    // Security
    "msmpeng",
    "nissrv",
    "securityhealthservice",
    "securityhealthsystray",
    "smartscreen",
];

/// Normalize a Windows executable path for prefix comparison:
/// replace `/` with `\`, strip extended/NT prefixes (`\\?\`, `\??\`), and lowercase.
fn normalize_path(path: &str) -> String {
    let replaced = path.replace('/', "\\");
    let stripped = replaced
        .strip_prefix(r"\\?\")
        .or_else(|| replaced.strip_prefix(r"\??\"))
        .unwrap_or(&replaced);
    stripped.to_lowercase()
}

fn is_under_dir(norm_path: &str, norm_dir: &str) -> bool {
    let dir = norm_dir.trim_end_matches('\\');
    if dir.is_empty() {
        return false;
    }
    norm_path
        .strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// `Some(reason)` when a program must never be closed. `path` is optional: the
/// name alone is enough to refuse, so a protected program is refused even when
/// it can't be inspected.
pub fn protected_reason(name: &str, path: Option<&str>) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    if stem.starts_with("contextflow") {
        return Some("this is ContextFlow itself");
    }
    if PROTECTED.contains(&stem) {
        return Some("a Windows system program");
    }
    // Anything that lives in %SystemRoot% or <drive>:\Windows\...
    if let Some(path) = path {
        let norm = normalize_path(path);
        if let Ok(sys_root) = std::env::var("SystemRoot") {
            if is_under_dir(&norm, &normalize_path(&sys_root)) {
                return Some("a Windows system program");
            }
        }
        let mut parts = norm.split('\\').filter(|p| !p.is_empty());
        let drive = parts.next();
        if drive.is_some_and(|d| d.len() == 2 && d.ends_with(':'))
            && parts.next() == Some("windows")
        {
            return Some("a Windows system program");
        }
    }
    None
}
