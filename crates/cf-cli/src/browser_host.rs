//! `contextflow-browser-host`: started by Chrome/Edge (never by hand) when the
//! ContextFlow extension connects. It receives tab lists on stdin, validates
//! them, and keeps the latest copy on disk for `contextflow capture`. It sends
//! the extension the pin requests restore leaves for it.

use std::io::stdin;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The troubleshooting log is emptied once it grows past this size.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Empty `path` if it is larger than `max_bytes`. A missing file is fine.
fn truncate_if_large(path: &Path, max_bytes: u64) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max_bytes) {
        let _ = std::fs::write(path, b"");
    }
}

fn main() {
    let Some(dir) = cf_browser::default_state_dir() else {
        eprintln!("contextflow-browser-host: no per-user data directory");
        std::process::exit(1);
    };
    // stderr is discarded by the browser; keep a short log for troubleshooting.
    let log_path = dir.with_file_name("host.log");
    truncate_if_large(&log_path, MAX_LOG_BYTES);
    let mut log = |m: &str| append_log(&log_path, m);
    // The profile folder this host serves, learned from the extension's first
    // message: requests for another profile's window are not passed on.
    let own_profile: Arc<Mutex<Option<String>>> = Arc::default();
    // Pin requests left by restore go to the extension on stdout, from a thread
    // of its own; it ends with the process when the browser disconnects.
    if let Some(requests) = cf_browser::request::default_request_dir() {
        let log_path = log_path.clone();
        let own_profile = own_profile.clone();
        std::thread::spawn(move || {
            let mut out = std::io::stdout();
            cf_browser::host::serve_requests_for(
                &requests,
                &mut out,
                // Wakes immediately on filesystem change notifications on Windows;
                // this interval is only the idle fallback for expired-file cleanup.
                std::time::Duration::from_secs(30),
                &|| true,
                &|| own_profile.lock().ok().and_then(|p| p.clone()),
                &mut |m| append_log(&log_path, m),
            );
        });
    }
    let mut input = stdin().lock();
    // Worked out from the first message, and again if the extension reports
    // another profile id. A lookup that fails (the browser hasn't written its
    // profile files yet) is retried, at most every few seconds: it reads them.
    let mut last: Option<(String, std::time::Instant)> = None;
    cf_browser::host::run_reporting(
        &mut input,
        &dir,
        &mut log,
        &mut |browser, profile_id| {
            let known = own_profile.lock().map(|p| p.is_some()).unwrap_or(false);
            let same_id = last.as_ref().is_some_and(|(id, _)| id == profile_id);
            let recently = last
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < std::time::Duration::from_secs(5));
            if same_id && (known || recently) {
                return;
            }
            last = Some((profile_id.to_string(), std::time::Instant::now()));
            let folder = cf_browser::profiles::user_data_dir(browser).and_then(|data| {
                cf_browser::profiles::profile_folder(
                    &data,
                    cf_browser::install::EXTENSION_ID,
                    profile_id,
                )
            });
            if let Ok(mut own) = own_profile.lock() {
                *own = folder;
            }
        },
        &mut |state| {
            let config = cf_app::session::default_config_path()
                .ok()
                .and_then(|path| cf_config::Config::load(&path).ok());
            if let Some(cfg) = config {
                cf_app::capture::filter_live_tabs(state, &cfg.browser, &cfg.capture);
            } else {
                // Never fall back to saving all tabs when privacy settings cannot be read.
                state.windows.clear();
            }
        },
    );
}

fn append_log(path: &Path, message: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{} {message}", chrono::Utc::now().to_rfc3339());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_logs_are_emptied_and_small_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("host.log");

        // Missing file: nothing happens, nothing is created.
        truncate_if_large(&log, 100);
        assert!(!log.exists());

        // At the limit: kept. One byte over: emptied.
        std::fs::write(&log, vec![b'x'; 100]).unwrap();
        truncate_if_large(&log, 100);
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 100);
        std::fs::write(&log, vec![b'x'; 101]).unwrap();
        truncate_if_large(&log, 100);
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
    }
}
