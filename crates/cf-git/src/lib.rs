//! Read-only Git inspection.
//!
//! ContextFlow must never checkout, reset, stash or otherwise mutate a
//! repository. Every command here is read-only and runs with
//! `--no-optional-locks` so it cannot contend with the user's own Git usage.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cf_core::GitState;
use thiserror::Error;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Error)]
pub enum GitError {
    #[error("could not run git (is it installed and on PATH?): {0}")]
    Spawn(#[source] std::io::Error),
    #[error("git {args} failed: {stderr}")]
    Command { args: String, stderr: String },
    #[error("git {args} did not finish within {timeout:?} and was stopped")]
    Timeout { args: String, timeout: Duration },
}

/// Maximum bytes retained from a single git command's stdout or stderr so a
/// huge repository with millions of untracked files cannot exhaust memory.
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

fn run_git(dir: &Path, args: &[&str], timeout: Duration) -> Result<String, GitError> {
    let mut cmd = Command::new("git");
    cmd.env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("--no-optional-locks")
        .arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(GitError::Spawn)?;

    // Drain both pipes simultaneously so a chatty git never blocks on a full
    // pipe, while capping retained bytes so huge repos cannot OOM the process.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut truncated = false;
            if let Some(mut p) = pipe {
                let mut chunk = [0u8; 8192];
                loop {
                    match p.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let room = MAX_OUTPUT_BYTES.saturating_sub(buf.len());
                            if room > 0 {
                                buf.extend_from_slice(&chunk[..n.min(room)]);
                            }
                            if n > room {
                                truncated = true;
                            }
                        }
                    }
                }
            }
            (buf, truncated)
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as _));

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(GitError::Spawn)? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError::Timeout {
                args: args.join(" "),
                timeout,
            });
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (mut stdout, stdout_truncated) = out.join().unwrap_or_default();
    let (stderr, _) = err.join().unwrap_or_default();
    if !status.success() {
        return Err(GitError::Command {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }
    if stdout_truncated {
        if let Some(last_nl) = stdout.iter().rposition(|&b| b == b'\n') {
            stdout.truncate(last_nl + 1);
        }
        tracing::warn!(
            args = %args.join(" "),
            limit = MAX_OUTPUT_BYTES,
            "git output exceeded cap and was truncated at the last complete line"
        );
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// Inspect the repository containing `path` (default timeout per git command).
pub fn inspect(path: &Path) -> Result<GitState, GitError> {
    inspect_with_timeout(path, DEFAULT_TIMEOUT)
}

/// Fast pure-Rust lookup for a normal repository's top-level directory by
/// walking parent directories for a `.git` folder. Returns `None` for
/// worktrees/submodules (where `.git` is a file) or non-repositories so the
/// caller falls back to `git rev-parse --show-toplevel`.
fn find_toplevel_fast(path: &Path) -> Option<String> {
    let abs = std::fs::canonicalize(path).ok()?;
    let start = if abs.is_file() { abs.parent()? } else { &abs };
    let mut cur = Some(start);
    while let Some(dir) = cur {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            let s = dir.to_string_lossy();
            let clean = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{rest}")
            } else if let Some(rest) = s.strip_prefix(r"\\?\") {
                rest.to_string()
            } else {
                s.into_owned()
            };
            return Some(native_path(&clean));
        }
        if dot_git.is_file() {
            // Worktree or submodule: let git resolve the exact toplevel.
            return None;
        }
        cur = dir.parent();
    }
    None
}

/// Inspect the repository containing `path`; the inspection is stopped if it
/// runs longer than `timeout`.
pub fn inspect_with_timeout(path: &Path, timeout: Duration) -> Result<GitState, GitError> {
    let deadline = Instant::now() + timeout;
    let toplevel = match find_toplevel_fast(path) {
        Some(root) => root,
        None => native_path(
            run_git(path, &["rev-parse", "--show-toplevel"], timeout)?
                .trim_end_matches(['\r', '\n']),
        ),
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(GitError::Timeout {
            args: "status --porcelain=v2 --branch".into(),
            timeout,
        });
    }
    let status = run_git(path, &["status", "--porcelain=v2", "--branch"], remaining)?;
    let mut state = parse_status_v2(&status);
    state.repository_path = toplevel;
    tracing::debug!(
        repo = %cf_core::redact::home(&state.repository_path),
        branch = ?state.branch,
        "inspected repository"
    );
    Ok(state)
}

/// git prints forward slashes on Windows; store native separators.
fn native_path(p: &str) -> String {
    if cfg!(windows) {
        p.replace('/', "\\")
    } else {
        p.to_string()
    }
}

/// Parse `git status --porcelain=v2 --branch` output.
/// `repository_path` is left empty for the caller to fill in.
pub fn parse_status_v2(output: &str) -> GitState {
    let mut s = GitState::default();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            s.head_commit = (rest != "(initial)").then(|| rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            s.branch = (rest != "(detached)").then(|| rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            let mut parts = rest.split_whitespace();
            s.ahead = parts
                .next()
                .and_then(|a| a.trim_start_matches('+').parse().ok());
            s.behind = parts
                .next()
                .and_then(|b| b.trim_start_matches('-').parse().ok());
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            let xy = line.as_bytes().get(2..4).unwrap_or(b"..");
            if xy[0] != b'.' {
                s.staged += 1;
            }
            if xy[1] != b'.' {
                s.modified += 1;
            }
        } else if line.starts_with("u ") {
            s.conflicted += 1;
        } else if line.starts_with("? ") {
            s.untracked += 1;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_headers_and_entries() {
        let out = "\
# branch.oid 1234567890abcdef1234567890abcdef12345678
# branch.head feature/database
# branch.upstream origin/feature/database
# branch.ab +3 -1
1 M. N... 100644 100644 100644 aaa bbb src/staged.rs
1 .M N... 100644 100644 100644 aaa bbb src/modified.rs
1 MM N... 100644 100644 100644 aaa bbb src/both.rs
2 R. N... 100644 100644 100644 aaa bbb R100 new.rs\told.rs
u UU N... 100644 100644 100644 100644 a b c conflict.rs
? notes.txt
? scratch/
! target/
";
        let s = parse_status_v2(out);
        assert_eq!(s.branch.as_deref(), Some("feature/database"));
        assert_eq!(
            s.head_commit.as_deref(),
            Some("1234567890abcdef1234567890abcdef12345678")
        );
        assert_eq!((s.ahead, s.behind), (Some(3), Some(1)));
        assert_eq!(s.staged, 3);
        assert_eq!(s.modified, 2);
        assert_eq!(s.conflicted, 1);
        assert_eq!(s.untracked, 2);
    }

    #[test]
    fn parses_initial_and_detached() {
        let s = parse_status_v2("# branch.oid (initial)\n# branch.head (detached)\n");
        assert_eq!(s.head_commit, None);
        assert_eq!(s.branch, None);
        assert_eq!((s.ahead, s.behind), (None, None));
    }

    fn git_available() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args([
                "-c",
                "user.name=ContextFlow Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn inspects_a_real_repository() {
        if !git_available() {
            eprintln!("skipping: git not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "1").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("a.txt"), "2").unwrap();
        std::fs::write(repo.join("b.txt"), "new").unwrap();

        let s = inspect(repo).unwrap();
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.head_commit.as_ref().map(String::len), Some(40));
        assert_eq!((s.staged, s.modified, s.untracked), (0, 1, 1));
        assert!(!s.repository_path.is_empty());
        // Subdirectory resolves to the repository root without needing a second git spawn.
        let sub = repo.join("nested").join("dir");
        std::fs::create_dir_all(&sub).unwrap();
        let sub_state = inspect(&sub).unwrap();
        assert_eq!(sub_state.repository_path, s.repository_path);

        assert!(inspect(&repo.join("does-not-exist")).is_err());

        // A git command that overruns its budget is stopped, not waited on forever.
        let err = inspect_with_timeout(repo, Duration::from_nanos(1)).unwrap_err();
        assert!(matches!(err, GitError::Timeout { .. }), "{err}");
    }
}
