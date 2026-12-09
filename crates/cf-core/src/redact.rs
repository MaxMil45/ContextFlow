//! Redaction helpers for anything written to log files.
//!
//! Log files may be attached to bug reports, so they must not contain secrets
//! that commonly hide in URLs (tokens in query strings, credentials in the
//! authority) or the user's account name in paths.

/// Remove credentials, query string and fragment from a URL.
///
/// `https://user:pw@example.com/a/b?token=x#frag` -> `https://example.com/a/b?[redacted]`
pub fn url(s: &str) -> String {
    // `get`, not `[..5]`: byte 5 may fall inside a multi-byte character.
    if s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return "data:[redacted]".into();
    }
    let cut_at = s.find(['?', '#']);
    let base = cut_at.map_or(s, |i| &s[..i]);
    let suffix = if cut_at.is_some() { "?[redacted]" } else { "" };

    let Some(scheme_end) = base.find("://") else {
        return format!("{base}{suffix}");
    };
    let (scheme, rest) = base.split_at(scheme_end + 3);
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    format!("{scheme}{host}{path}{suffix}")
}

/// Replace the user's home directory prefix with `~`.
pub fn home(path: &str) -> String {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok();
    home_with(path, home.as_deref())
}

/// [`home`] with an explicit home directory (case-insensitive on Windows paths).
pub fn home_with(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return path.to_string();
    };
    let candidate = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix("//?/"))
        .unwrap_or(path);
    let trimmed_home = home
        .strip_prefix(r"\\?\")
        .or_else(|| home.strip_prefix("//?/"))
        .unwrap_or(home)
        .trim_end_matches(['\\', '/']);
    if trimmed_home.is_empty() {
        return path.to_string();
    }
    let home_segs: Vec<String> = trimmed_home
        .split(['\\', '/'])
        .map(str::to_lowercase)
        .collect();
    if let Some(end) = prefix_end_by_segments(candidate, &home_segs) {
        format!("~{}", &candidate[end..])
    } else {
        path.to_string()
    }
}

/// If `path` starts with `want_segs` (case-insensitively, treating `\` and `/`
/// alike), return the byte offset in `path` immediately after the matched
/// prefix (guaranteed to be a UTF-8 char boundary and followed by end-of-string
/// or a path separator).
fn prefix_end_by_segments(path: &str, want_segs: &[String]) -> Option<usize> {
    let mut pos = 0;
    for (i, want) in want_segs.iter().enumerate() {
        if i > 0 {
            let sep = path.get(pos..)?.chars().next()?;
            if sep != '\\' && sep != '/' {
                return None;
            }
            pos += sep.len_utf8();
        }
        let rest = path.get(pos..)?;
        let seg_len = rest.find(['\\', '/']).unwrap_or(rest.len());
        if rest[..seg_len].to_lowercase() != *want {
            return None;
        }
        pos += seg_len;
    }
    match path.get(pos..).and_then(|s| s.chars().next()) {
        None | Some('\\') | Some('/') => Some(pos),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_query_fragment_and_credentials() {
        assert_eq!(
            url("https://user:secret@example.com/a/b?token=abc&x=1#frag"),
            "https://example.com/a/b?[redacted]"
        );
        assert_eq!(url("https://example.com/docs"), "https://example.com/docs");
        assert_eq!(
            url("https://example.com#top"),
            "https://example.com?[redacted]"
        );
        assert_eq!(url("not a url?q=1"), "not a url?[redacted]");
        assert!(!url("https://x.io/cb?code=SECRET123").contains("SECRET123"));
        assert_eq!(url("data:text/html;base64,U0VDUkVU"), "data:[redacted]");
        assert_eq!(url("DATA:text/plain,secret"), "data:[redacted]");
        // Byte 5 is inside a character: must not panic.
        assert_eq!(url("日本.example/a?q=1"), "日本.example/a?[redacted]");
        assert_eq!(url("a€b"), "a€b");
    }

    #[test]
    fn replaces_home_prefix_only() {
        let home = Some(r"C:\Users\alex");
        assert_eq!(home_with(r"C:\Users\alex\src\cf", home), r"~\src\cf");
        assert_eq!(home_with(r"c:\users\ALEX", home), "~");
        assert_eq!(
            home_with(r"C:\Users\alexander\x", home),
            r"C:\Users\alexander\x"
        );
        assert_eq!(home_with(r"D:\work", home), r"D:\work");
        assert_eq!(home_with(r"D:\work", None), r"D:\work");
    }

    #[test]
    fn handles_non_ascii_case_folding_and_extended_length_paths() {
        // Turkish capital 'İ' (2 bytes) lowercases to "i\u{307}" (3 bytes);
        // slicing by the lowercased byte length used to panic.
        let home = Some(r"C:\Users\İsmail");
        assert_eq!(home_with(r"C:\Users\İsmail\docs", home), r"~\docs");
        assert_eq!(home_with(r"C:\Users\İsmail", home), "~");
        assert_eq!(home_with(r"\\?\C:\Users\İsmail\docs", home), r"~\docs");
        assert_eq!(home_with(r"\\?\D:\other", home), r"\\?\D:\other");
    }
}
