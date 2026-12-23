//! Live tab state files written by the native host and read by capture/restore.
//!
//! One file per browser profile, `<browser>-<profile_id>.json`, present only
//! while that browser is running with the extension connected. Files not
//! refreshed recently are treated as stale (the browser crashed or was killed).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::protocol::{is_valid_profile_id, LiveState};
use crate::saved::page_key;

/// The extension re-sends its state every ~20 s; anything older is stale.
pub const FRESH_FOR: Duration = Duration::from_secs(120);
/// Maximum tolerance for slightly future timestamps (e.g. minor NTP clock skew).
const CLOCK_SKEW: Duration = Duration::from_secs(5);
/// A live state file larger than this is not read: the host only ever writes a
/// state it received in a message of at most `MAX_MESSAGE_BYTES`, so a bigger
/// file was not written by it.
const MAX_STATE_FILE_BYTES: u64 = 4 * crate::protocol::MAX_MESSAGE_BYTES as u64;
/// A file this long without a refresh is the remains of a browser that crashed
/// or was killed, not a browser that is slow to report: it is deleted when the
/// folder is read, so old tab addresses do not stay on disk.
const REMOVE_AFTER: Duration = Duration::from_secs(60 * 60);

/// The file's bytes, unless it is larger than [`MAX_STATE_FILE_BYTES`].
fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    (len <= MAX_STATE_FILE_BYTES)
        .then(|| std::fs::read(path).ok())
        .flatten()
}

/// Fixed per-user location, independent of `--db`, because the browser starts
/// the host and it cannot see the CLI's flags.
pub fn default_state_dir() -> Option<PathBuf> {
    cf_config::project_dirs().map(|d| d.data_dir().join("browser").join("live"))
}

pub fn state_file(dir: &Path, browser: &str, profile_id: &str) -> PathBuf {
    dir.join(format!("{browser}-{profile_id}.json"))
}

/// Write atomically (temp file + rename) so readers never see a partial file.
pub fn write_state(dir: &Path, state: &LiveState) -> std::io::Result<()> {
    if !crate::is_browser(&state.browser) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "unknown browser",
        ));
    }
    if !is_valid_profile_id(&state.profile_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid profile id",
        ));
    }
    std::fs::create_dir_all(dir)?;
    let path = state_file(dir, &state.browser, &state.profile_id);
    // Live tab state is ephemeral (rewritten on every heartbeat and removed on
    // browser exit). Atomic temp-file + rename prevents torn reads without
    // forcing a FlushFileBuffers barrier on the SSD every 20 seconds.
    write_atomic_impl(&path, &serde_json::to_vec(state)?, false)
}

/// Write `bytes` to `path` so a reader sees the old file or the new one, never
/// half of one: written to a unique sibling temp file, flushed to disk, then
/// renamed over `path`.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_impl(path, bytes, true)
}

fn write_atomic_impl(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "state".into());
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        if sync {
            f.sync_all()?;
        }
        drop(f);
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

pub fn remove_state(dir: &Path, browser: &str, profile_id: &str) {
    if crate::is_browser(browser) && is_valid_profile_id(profile_id) {
        let _ = std::fs::remove_file(state_file(dir, browser, profile_id));
    }
}

/// Remove the state file only if it was last written by `host_id`, so an
/// exiting native host never deletes a fresher state written by a reconnected
/// successor host.
pub(crate) fn remove_state_if_host(dir: &Path, browser: &str, profile_id: &str, host_id: &str) {
    if !crate::is_browser(browser) || !is_valid_profile_id(profile_id) {
        return;
    }
    let path = state_file(dir, browser, profile_id);
    let Some(bytes) = read_capped(&path) else {
        return;
    };
    let Ok(state) = serde_json::from_slice::<LiveState>(&bytes) else {
        return;
    };
    if state.host_id.as_deref() == Some(host_id) {
        let _ = std::fs::remove_file(&path);
    }
}

/// All fresh states for `browser` (every profile), oldest first.
pub fn read_live_states(dir: &Path, browser: &str) -> Vec<LiveState> {
    read_live_states_at(dir, browser, Utc::now())
}

pub fn read_live_states_at(dir: &Path, browser: &str, now: DateTime<Utc>) -> Vec<LiveState> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let prefix = format!("{browser}-");
    let mut out: Vec<LiveState> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.starts_with(&prefix) && name.ends_with(".json")
        })
        .filter_map(|e| {
            let path = e.path();
            let state = serde_json::from_slice::<LiveState>(&read_capped(&path)?).ok()?;
            // Long dead: tidy it away (best effort; the live host rewrites its
            // file on every report, so a running browser never loses its file).
            if now
                .signed_duration_since(state.updated_at)
                .to_std()
                .is_ok_and(|age| age > REMOVE_AFTER)
            {
                let _ = std::fs::remove_file(&path);
                return None;
            }
            Some(state)
        })
        .filter(|s| s.browser == browser)
        .filter(|s| {
            let delta = now.signed_duration_since(s.updated_at);
            if let Ok(age) = delta.to_std() {
                age <= FRESH_FOR
            } else {
                // Allow minor future clock skew, but never accept far-future
                // timestamps as permanently fresh.
                (-delta).to_std().is_ok_and(|ahead| ahead <= CLOCK_SKEW)
            }
        })
        .collect();
    out.sort_by_key(|s| s.updated_at);
    out
}

/// Page keys ([`page_key`]: the normalised address, plus the fragment when the
/// tab has one) of every tab currently open in `browser`, each with
/// the profile folder (`Default`, `Profile 2`) it is open in, as `profile_of` works it out from the extension's profile id
/// (`None` when it can't). So a tab open in one profile doesn't stop it being
/// reopened in another. `None` if no extension is connected (so the caller
/// cannot know).
pub fn live_urls_by_profile(
    dir: &Path,
    browser: &str,
    profile_of: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<(Option<String>, String)>> {
    let states = read_live_states(dir, browser);
    if states.is_empty() {
        return None;
    }
    let mut set: HashSet<(Option<String>, String)> = HashSet::new();
    for s in &states {
        let profile = profile_of(&s.profile_id);
        for t in s.windows.iter().flat_map(|w| &w.tabs) {
            set.insert((profile.clone(), page_key(&t.url)));
        }
    }
    Some(set.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{LiveTab, LiveWindow};
    use chrono::TimeDelta;

    fn state(browser: &str, profile: &str, at: DateTime<Utc>, urls: &[&str]) -> LiveState {
        LiveState {
            browser: browser.into(),
            profile_id: profile.into(),
            updated_at: at,
            host_id: None,
            windows: vec![LiveWindow {
                focused: true,
                bounds: None,
                active_title: None,
                title_hidden: false,
                state: "normal".into(),
                tabs: urls
                    .iter()
                    .map(|u| LiveTab {
                        url: (*u).into(),
                        title: String::new(),
                        pinned: false,
                        group: None,
                        active: false,
                    })
                    .collect(),
            }],
        }
    }

    #[test]
    fn write_read_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let s = state("chrome", "p1", Utc::now(), &["https://a.com"]);
        write_state(dir.path(), &s).unwrap();
        assert_eq!(read_live_states(dir.path(), "chrome"), vec![s]);
        assert!(read_live_states(dir.path(), "msedge").is_empty());
        remove_state(dir.path(), "chrome", "p1");
        assert!(read_live_states(dir.path(), "chrome").is_empty());
    }

    #[test]
    fn oversized_files_are_not_read_and_long_dead_ones_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let now = Utc::now();
        write_state(dir.path(), &state("chrome", "ok", now, &["https://a.com"])).unwrap();
        // Far bigger than the host could ever have written.
        let huge = dir.path().join("chrome-huge.json");
        std::fs::write(&huge, vec![b' '; (MAX_STATE_FILE_BYTES + 1) as usize]).unwrap();
        // Dead for a day: reported as stale, then removed.
        let dead = now - chrono::TimeDelta::hours(24);
        write_state(
            dir.path(),
            &state("chrome", "dead", dead, &["https://secret.example/?t=1"]),
        )
        .unwrap();
        // Dead for ten minutes: ignored, but left alone.
        let recent = now - chrono::TimeDelta::minutes(10);
        write_state(
            dir.path(),
            &state("chrome", "recent", recent, &["https://b.com"]),
        )
        .unwrap();

        let states = read_live_states_at(dir.path(), "chrome", now);
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].profile_id, "ok");
        assert!(huge.exists(), "a file that is not ours is not touched");
        assert!(!state_file(dir.path(), "chrome", "dead").exists());
        assert!(state_file(dir.path(), "chrome", "recent").exists());
    }

    #[test]
    fn stale_and_corrupt_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let old = Utc::now() - TimeDelta::seconds(600);
        write_state(dir.path(), &state("chrome", "old", old, &["https://a.com"])).unwrap();
        std::fs::write(dir.path().join("chrome-bad.json"), b"{not json").unwrap();
        assert!(read_live_states(dir.path(), "chrome").is_empty());
        assert_eq!(
            live_urls_by_profile(dir.path(), "chrome", &|_| None),
            None,
            "unknown, not empty"
        );
    }

    #[test]
    fn live_urls_keep_their_profile_and_are_normalized() {
        let dir = tempfile::tempdir().unwrap();
        let now = Utc::now();
        write_state(
            dir.path(),
            &state(
                "chrome",
                "a",
                now,
                &["https://A.com/x/#top", "https://A.com/x/#/settings"],
            ),
        )
        .unwrap();
        write_state(dir.path(), &state("chrome", "b", now, &["https://b.com"])).unwrap();
        let folder = |id: &str| (id == "a").then(|| "Profile 2".to_string());
        let mut urls = live_urls_by_profile(dir.path(), "chrome", &folder).unwrap();
        urls.sort();
        assert_eq!(
            urls,
            [
                (None, "https://b.com".to_string()),
                // The fragment is part of the page: `#top` and `#/settings` of
                // one web app are different tabs.
                (
                    Some("Profile 2".to_string()),
                    "https://a.com/x#/settings".to_string()
                ),
                (
                    Some("Profile 2".to_string()),
                    "https://a.com/x#top".to_string()
                ),
            ]
        );
        assert!(live_urls_by_profile(dir.path(), "msedge", &folder).is_none());
    }

    #[test]
    fn unsafe_profile_ids_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let s = state("chrome", "../x", Utc::now(), &[]);
        assert!(write_state(dir.path(), &s).is_err());
    }
}
