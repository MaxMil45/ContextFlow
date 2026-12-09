//! The native messaging host: the program Chrome/Edge start and talk to over
//! stdin. Messages are a 4-byte little-endian length followed by that many
//! bytes of JSON.
//!
//! The host *receives* tab lists, writes validated state files, and deletes
//! them when the browser disconnects. The only thing it sends to the browser
//! is a pin request that restore left for it ([`serve_requests`]).

use std::collections::HashSet;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::time::Duration;

use chrono::Utc;

use crate::protocol::{sanitize, IncomingMessage, MAX_MESSAGE_BYTES};
use crate::state::{remove_state_if_host, write_state};

/// Process messages from `input` until it closes. Malformed or invalid
/// messages are logged and skipped; only an oversized or truncated frame (the
/// stream can no longer be trusted) ends the loop early.
pub fn run(input: &mut dyn Read, dir: &Path, log: &mut dyn FnMut(&str)) {
    let host_id = uuid::Uuid::new_v4().to_string();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    loop {
        let mut len_buf = [0u8; 4];
        match input.read_exact(&mut len_buf) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break, // browser closed the pipe
            Err(e) => {
                log(&format!("read error: {e}"));
                break;
            }
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 || len > MAX_MESSAGE_BYTES {
            log(&format!("refusing frame of {len} bytes; closing"));
            break;
        }
        let mut body = vec![0u8; len];
        if let Err(e) = input.read_exact(&mut body) {
            log(&format!("truncated message: {e}"));
            break;
        }

        let msg: IncomingMessage = match serde_json::from_slice(&body) {
            Ok(m) => m,
            Err(e) => {
                log(&format!("ignoring malformed message: {e}"));
                continue;
            }
        };
        match sanitize(msg, Utc::now()) {
            Ok(mut state) => {
                state.host_id = Some(host_id.clone());
                match write_state(dir, &state) {
                    Ok(()) => {
                        seen.insert((state.browser.clone(), state.profile_id.clone()));
                    }
                    Err(e) => log(&format!("could not save state: {e}")),
                }
            }
            Err(e) => log(&format!("ignoring invalid message: {e}")),
        }
    }

    for (browser, profile) in seen {
        remove_state_if_host(dir, &browser, &profile, &host_id);
    }
}

/// Pass every new pin request in `requests` to the extension on `out`, checking
/// every `poll`, until `out` can no longer be written (the browser went away)
/// or `keep_going` says to stop.
pub fn serve_requests(
    requests: &Path,
    out: &mut dyn Write,
    poll: Duration,
    keep_going: &dyn Fn() -> bool,
    log: &mut dyn FnMut(&str),
) {
    let mut sent = HashSet::new();
    while keep_going() {
        for request in crate::request::pending_requests(requests, Utc::now(), &mut sent) {
            let Some(frame) = crate::request::try_frame(&request.to_message()) else {
                log("skipping pin request: exceeds browser native messaging 1 MiB limit");
                continue;
            };
            if out.write_all(&frame).and_then(|()| out.flush()).is_err() {
                return; // the browser closed the pipe
            }
            log(&format!(
                "asked the extension to pin {} tab(s)",
                request.urls.len()
            ));
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::read_live_states;
    use std::io::Cursor;

    fn frame(json: &str) -> Vec<u8> {
        let mut v = (json.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(json.as_bytes());
        v
    }

    fn state_msg(profile: &str, url: &str) -> String {
        format!(
            r#"{{"type":"state","browser":"chrome","profile_id":"{profile}","sent_at":1,
                "windows":[{{"focused":true,"state":"normal","tabs":[
                {{"index":0,"url":"{url}","title":"T","pinned":false,"active":true}}]}}]}}"#
        )
    }

    fn run_bytes(bytes: Vec<u8>, dir: &Path) -> Vec<String> {
        let mut logs = Vec::new();
        run(&mut Cursor::new(bytes), dir, &mut |m| {
            logs.push(m.to_string())
        });
        logs
    }

    #[test]
    fn state_is_visible_while_connected_and_removed_on_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        // A reader that reports what it could see mid-stream.
        struct Probe<'a> {
            data: Cursor<Vec<u8>>,
            dir: &'a Path,
            seen: &'a std::cell::RefCell<usize>,
        }
        impl Read for Probe<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.data.read(buf)?;
                if n == 0 {
                    *self.seen.borrow_mut() = read_live_states(self.dir, "chrome").len();
                }
                Ok(n)
            }
        }
        let seen = std::cell::RefCell::new(0);
        let mut input = Probe {
            data: Cursor::new(frame(&state_msg("p1", "https://drive.google.com"))),
            dir: dir.path(),
            seen: &seen,
        };
        run(&mut input, dir.path(), &mut |_| {});
        assert_eq!(*seen.borrow(), 1, "state existed before the pipe closed");
        assert!(
            read_live_states(dir.path(), "chrome").is_empty(),
            "removed after"
        );
    }

    #[test]
    fn latest_message_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = frame(&state_msg("p1", "https://one.com"));
        bytes.extend(frame(&state_msg("p1", "https://two.com")));
        // Stop reading before EOF cleanup by inspecting via a custom run: use
        // the lower-level pieces instead.
        let mut cur = Cursor::new(bytes);
        let mut seen = HashSet::new();
        for _ in 0..2 {
            let mut l = [0u8; 4];
            cur.read_exact(&mut l).unwrap();
            let mut b = vec![0u8; u32::from_le_bytes(l) as usize];
            cur.read_exact(&mut b).unwrap();
            let m: IncomingMessage = serde_json::from_slice(&b).unwrap();
            let s = sanitize(m, Utc::now()).unwrap();
            write_state(dir.path(), &s).unwrap();
            seen.insert(s.profile_id);
        }
        let states = read_live_states(dir.path(), "chrome");
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].windows[0].tabs[0].url, "https://two.com");
    }

    #[test]
    fn bad_input_is_skipped_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = frame("{not json");
        bytes.extend(frame(&state_msg("../evil", "https://a.com")));
        bytes.extend(frame(
            r#"{"type":"state","browser":"firefox","profile_id":"x","windows":[]}"#,
        ));
        let logs = run_bytes(bytes, dir.path());
        assert_eq!(logs.len(), 3, "{logs:?}");
        assert!(
            std::fs::read_dir(dir.path())
                .map(|d| d.count())
                .unwrap_or(0)
                == 0
        );
    }

    #[test]
    fn oversized_and_truncated_frames_stop_the_host() {
        let dir = tempfile::tempdir().unwrap();
        let huge = ((MAX_MESSAGE_BYTES + 1) as u32).to_le_bytes().to_vec();
        assert!(run_bytes(huge, dir.path())[0].contains("refusing"));
        let zero = 0u32.to_le_bytes().to_vec();
        assert!(run_bytes(zero, dir.path())[0].contains("refusing"));
        let mut cut = 100u32.to_le_bytes().to_vec();
        cut.extend_from_slice(b"short");
        assert!(run_bytes(cut, dir.path())[0].contains("truncated"));
    }

    /// A writer that stops accepting after `ok` frames, like a browser that
    /// closed the pipe.
    struct Pipe {
        frames: Vec<Vec<u8>>,
        ok: usize,
    }

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.frames.len() >= self.ok {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.frames.push(buf.to_vec());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn pin_requests_are_sent_once_as_frames_and_a_closed_pipe_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let urls = vec!["https://mail.example.com/".to_string()];
        crate::request::write_pin_request(dir.path(), "chrome", &urls, Utc::now()).unwrap();
        crate::request::write_pin_request(dir.path(), "msedge", &urls, Utc::now()).unwrap();

        // Three polls: both requests go in the first, nothing is sent twice.
        let polls = std::cell::Cell::new(0);
        let mut pipe = Pipe {
            frames: Vec::new(),
            ok: 10,
        };
        serve_requests(
            dir.path(),
            &mut pipe,
            Duration::ZERO,
            &|| {
                polls.set(polls.get() + 1);
                polls.get() <= 3
            },
            &mut |_| {},
        );
        assert_eq!(pipe.frames.len(), 2);
        let body: serde_json::Value = serde_json::from_slice(&pipe.frames[0][4..]).unwrap();
        assert_eq!(body["type"], "pin");
        assert_eq!(body["urls"][0], "https://mail.example.com/");

        // A browser that has gone: the loop ends by itself.
        crate::request::write_pin_request(dir.path(), "chrome", &urls, Utc::now()).unwrap();
        let mut closed = Pipe {
            frames: Vec::new(),
            ok: 0,
        };
        serve_requests(
            dir.path(),
            &mut closed,
            Duration::ZERO,
            &|| true,
            &mut |_| {},
        );
    }
}
