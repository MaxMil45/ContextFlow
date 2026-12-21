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

/// [`home`] for running text: every mention of the home directory becomes `~`.
pub fn home_in_text(text: &str) -> String {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    path_in_text(text, &home, "~")
}

/// Replace every mention of `path` in `text` with `with`: in any letter case,
/// with `\` or `/`, and with the doubled backslashes of debug-formatted paths.
/// A longer name that only starts the same (`alexander` for `alex`) stays.
pub fn path_in_text(text: &str, path: &str, with: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix("//?/"))
        .unwrap_or(path);
    let rooted = path.starts_with(['\\', '/']);
    let segs: Vec<Vec<char>> = path
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().flat_map(char::to_lowercase).collect())
        .collect();
    if segs.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if let Some(len) = match_len(rest, rooted, &segs) {
            out.push_str(with);
            rest = &rest[len..];
        } else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

/// The length in bytes of the path made of `segs` at the start of `text`.
fn match_len(text: &str, rooted: bool, segs: &[Vec<char>]) -> Option<usize> {
    let mut chars = text.chars().peekable();
    let mut len = 0;
    for (i, seg) in segs.iter().enumerate() {
        if i > 0 || rooted {
            let mut separators = 0;
            while chars.next_if(|c| matches!(c, '\\' | '/')).is_some() {
                separators += 1;
            }
            if separators == 0 {
                return None;
            }
            len += separators;
        }
        let mut want = seg.iter();
        while !want.as_slice().is_empty() {
            let c = chars.next()?;
            if !c.to_lowercase().all(|l| want.next() == Some(&l)) {
                return None;
            }
            len += c.len_utf8();
        }
    }
    match chars.next() {
        Some(c) if c.is_alphanumeric() || c == '_' => None,
        _ => Some(len),
    }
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
    fn replaces_every_mention_of_a_path_in_running_text() {
        let home = r"C:\Users\alex";
        let text = concat!(
            r"open C:\Users\alex\a.db failed; c:/users/ALEX/b; ",
            r#"path="C:\\Users\\Alex\\c" (C:\Users\alex) \\?\C:\Users\alex\d"#,
        );
        assert_eq!(
            path_in_text(text, home, "~"),
            concat!(r"open ~\a.db failed; ~/b; ", r#"path="~\\c" (~) \\?\~\d"#)
        );
        let other = r"C:\Users\alexander\x and C:\Users\al";
        assert_eq!(path_in_text(other, home, "~"), other);
        assert_eq!(
            path_in_text(r"é C:\Users\İSMAIL\x é", r"C:\Users\İsmail", "~"),
            r"é ~\x é"
        );
        assert_eq!(
            path_in_text(
                r#"\\nas\me\cf.db-wal "\\\\NAS\\me\\cf.db""#,
                r"\\nas\me\cf.db",
                "?"
            ),
            r#"?-wal "?""#
        );
        assert_eq!(path_in_text("as it was", "", "~"), "as it was");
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
