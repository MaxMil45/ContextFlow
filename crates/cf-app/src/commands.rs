//! Running a workspace's start and stop commands.
//!
//! A command is a program plus arguments, started directly (never through a
//! shell, so nothing in an argument is ever interpreted). The program is a full
//! path or a name found on PATH, including `.cmd`/`.bat` tools like `npm`.
//!
//! * Commands that don't wait open in their own console window, so a dev
//!   server can be seen and stopped like any other window.
//! * Commands that wait run hidden and report how they ended. All the commands
//!   of one phase (a workspace's stop commands, say) share one minute, and the
//!   switch's Cancel stops the waiting: a command still running then is left
//!   running and reported, and the ones after it are not started. A switch
//!   waits for its stop commands, so without this a few slow ones would hold
//!   the new desk back for minutes.
//!
//! Nothing is ever elevated: a program that needs administrator rights fails
//! to start and says so.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cf_core::{CommandSpec, WorkspaceEnv};

/// Longest all the waiting commands of one phase are waited for together.
pub const PHASE_LIMIT: Duration = Duration::from_secs(60);

/// How long the commands of one phase may still take, and whether the switch
/// they belong to was cancelled.
#[derive(Debug, Clone)]
pub struct Limit {
    deadline: Instant,
    cancel: Option<Arc<AtomicBool>>,
}

impl Limit {
    /// `total` from now, stopped early by `cancel`.
    pub fn new(total: Duration, cancel: Option<Arc<AtomicBool>>) -> Self {
        Self {
            deadline: Instant::now() + total,
            cancel,
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// `start` (entering) or `stop` (leaving).
    pub phase: &'static str,
    pub workspace: String,
    /// The command line as the user wrote it, for the report.
    pub command: String,
    pub ok: bool,
    pub message: String,
    /// It was started (whether or not it then succeeded, finished or was
    /// left running at Cancel).
    pub started: bool,
}

/// A command as the log shows it: the program's file name and how many
/// arguments it has. Arguments can hold tokens, paths or URLs, and the log
/// ends up in diagnostics reports, so they are never written there.
pub fn log_summary(spec: &CommandSpec) -> String {
    let program = std::path::Path::new(&spec.program)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| spec.program.clone());
    match spec.args.len() {
        0 => program,
        1 => format!("{program} (1 argument)"),
        n => format!("{program} ({n} arguments)"),
    }
}

/// The command line as shown to the user.
pub fn display(spec: &CommandSpec) -> String {
    std::iter::once(spec.program.as_str())
        .chain(spec.args.iter().map(String::as_str))
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A program name or path, resolved the way a command prompt would (PATH and
/// PATHEXT), but without running a shell. A path like `scripts\dev.cmd` is
/// looked up in the command's own `folder`, as it would be from a prompt there.
fn resolve_program(program: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(program);
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| e.to_lowercase())
        .collect();
    let with_exts = |base: &Path| -> Option<PathBuf> {
        if base.extension().is_some() && base.is_file() {
            return Some(base.to_path_buf());
        }
        exts.iter()
            .map(|e| PathBuf::from(format!("{}{e}", base.display())))
            .find(|c| c.is_file())
    };
    if p.is_absolute() || program.contains('\\') || program.contains('/') {
        // (Joining keeps a path that is already absolute as it is.)
        return with_exts(&folder.map_or_else(|| p.to_path_buf(), |f| f.join(p)));
    }
    search_dirs(&std::env::var_os("PATH").unwrap_or_default())
        .into_iter()
        .find_map(|dir| with_exts(&dir.join(program)))
}

/// The folders in `PATH` to look in. An empty or relative entry (a stray `;`
/// is enough) means "whatever folder this process happens to be in", where
/// anything could be lying about, so it is passed over.
fn search_dirs(path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .collect()
}

/// One command on its own, waited for up to [`PHASE_LIMIT`] (for tests: a
/// switch runs its commands together with [`run_all`]).
#[cfg(test)]
fn run(
    spec: &CommandSpec,
    env: &WorkspaceEnv,
    workspace: &str,
    phase: &'static str,
) -> CommandResult {
    run_limited(spec, env, workspace, phase, &Limit::new(PHASE_LIMIT, None))
}

/// Run one command, optionally injecting workspace environment variables on
/// the child process only. A waiting command is waited for no longer than
/// `limit` allows; once `limit` has run out (or the switch was cancelled) the
/// command isn't started, even one that wouldn't be waited for, because it
/// may need the ones before it to have finished.
pub fn run_limited(
    spec: &CommandSpec,
    env: &WorkspaceEnv,
    workspace: &str,
    phase: &'static str,
    limit: &Limit,
) -> CommandResult {
    let result = |ok: bool, message: String| CommandResult {
        phase,
        workspace: workspace.to_string(),
        command: display(spec),
        ok,
        message,
        started: false,
    };
    if limit.cancelled() {
        return result(false, "not run: the switch was cancelled".into());
    }
    if limit.expired() {
        return result(
            false,
            "not run: the commands before it used up the minute they share".into(),
        );
    }
    let folder = spec.folder.as_deref().map(Path::new);
    if let Some(folder) = folder.filter(|f| !f.is_dir()) {
        return result(
            false,
            format!("the folder {} doesn't exist", folder.display()),
        );
    }
    let Some(program) = resolve_program(&spec.program, folder) else {
        return result(
            false,
            format!("couldn't find the program “{}”", spec.program),
        );
    };
    let mut cmd = Command::new(&program);
    cmd.args(&spec.args);
    if !env.is_empty() {
        cmd.envs(env.vars.iter().map(|v| (v.name.as_str(), v.value.as_str())));
    }
    if let Some(folder) = folder {
        cmd.current_dir(folder);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(if spec.wait {
            CREATE_NO_WINDOW
        } else {
            CREATE_NEW_CONSOLE
        });
    }
    // Only redirect stdio when waiting in a hidden process; leaving all three
    // handles unconfigured for `!spec.wait` lets `CREATE_NEW_CONSOLE` attach
    // fresh console handles instead of inheriting redirected parent pipes or NUL stdin.
    if spec.wait {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.raw_os_error() == Some(740) => {
            return result(
                false,
                "it needs administrator rights, and ContextFlow never elevates".into(),
            )
        }
        Err(e) if e.raw_os_error() == Some(206) => return result(
            false,
            "environment block is too large for Windows (exceeds 32 KB with inherited variables)"
                .into(),
        ),
        Err(e) => return result(false, format!("couldn't start it: {e}")),
    };
    let ran = |ok: bool, message: String| CommandResult {
        started: true,
        ..result(ok, message)
    };
    if !spec.wait {
        tracing::info!(workspace, phase, "command started");
        return ran(true, "started in its own window".into());
    }
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return ran(
                    true,
                    format!("finished in {:.1} s", began.elapsed().as_secs_f32()),
                )
            }
            Ok(Some(status)) => {
                return ran(
                    false,
                    format!(
                        "ended with exit code {}",
                        status.code().map_or("?".into(), |c| c.to_string())
                    ),
                )
            }
            Ok(None) if limit.cancelled() => {
                return ran(
                    false,
                    "still running when the switch was cancelled; left running".into(),
                )
            }
            Ok(None) if limit.expired() => {
                return ran(
                    false,
                    format!(
                        "still running after {:.0} s; left running so the switch could go on",
                        began.elapsed().as_secs_f32()
                    ),
                )
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return ran(false, format!("couldn't wait for it: {e}")),
        }
    }
}

/// Run a list of commands in order, logging each (never logging env values).
/// They share `limit`: once it runs out (or the switch is cancelled) the rest
/// are reported as not run.
pub fn run_all(
    specs: &[CommandSpec],
    env: &WorkspaceEnv,
    workspace: &str,
    phase: &'static str,
    limit: &Limit,
    log: &mut dyn FnMut(&str),
) -> Vec<CommandResult> {
    specs
        .iter()
        .map(|s| {
            log(&format!(
                "running {phase} command for “{workspace}”: {}",
                log_summary(s)
            ));
            run_limited(s, env, workspace, phase, limit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(program: &str, args: &[&str], wait: bool) -> CommandSpec {
        CommandSpec {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            folder: None,
            wait,
        }
    }

    #[test]
    fn programs_are_found_on_path_with_their_extension() {
        let cmd = resolve_program("cmd", None).expect("cmd.exe is on PATH");
        assert!(cmd.to_string_lossy().to_lowercase().ends_with("cmd.exe"));
        assert!(resolve_program("surely-not-a-real-program-xyz", None).is_none());
    }

    #[test]
    fn a_path_entry_that_names_no_fixed_folder_is_passed_over() {
        assert_eq!(
            search_dirs(OsStr::new(r";C:\Windows;.;tools;\bin;D:\apps;")),
            [PathBuf::from(r"C:\Windows"), PathBuf::from(r"D:\apps")]
        );
    }

    #[test]
    fn a_relative_program_is_started_from_the_commands_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("scripts")).unwrap();
        std::fs::write(dir.path().join(r"scripts\dev.cmd"), "@exit /b 0\r\n").unwrap();
        let mut dev = spec(r"scripts\dev", &[], true);
        dev.folder = Some(dir.path().display().to_string());
        let r = run(&dev, &WorkspaceEnv::default(), "W", "start");
        assert!(r.ok, "{r:?}");
        // `./dev` too, from the folder it is in.
        dev.program = "./dev.cmd".into();
        dev.folder = Some(dir.path().join("scripts").display().to_string());
        let r = run(&dev, &WorkspaceEnv::default(), "W", "start");
        assert!(r.ok, "{r:?}");
    }

    #[test]
    fn a_waiting_command_reports_how_it_ended() {
        let empty = WorkspaceEnv::default();
        let ok = run(
            &spec("cmd", &["/d", "/c", "exit", "0"], true),
            &empty,
            "W",
            "stop",
        );
        assert!(ok.ok, "{ok:?}");
        let fail = run(
            &spec("cmd", &["/d", "/c", "exit", "3"], true),
            &empty,
            "W",
            "stop",
        );
        assert!(!fail.ok);
        assert!(fail.message.contains('3'), "{}", fail.message);
        let missing = run(
            &spec("surely-not-a-real-program-xyz", &[], true),
            &empty,
            "W",
            "stop",
        );
        assert!(!missing.ok && missing.message.contains("couldn't find"));
    }

    /// Slow stop commands must not hold a switch back: they share one limit,
    /// the one running when it ends is left running, and the rest don't start.
    #[test]
    fn the_commands_of_a_phase_share_one_limit() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("second-ran.txt");
        // `ping -n 6` takes about five seconds and needs no shell.
        let slow = spec("ping", &["-n", "6", "127.0.0.1"], true);
        let second = spec(
            "cmd",
            &["/d", "/c", "type", "nul", ">", marker.to_str().unwrap()],
            true,
        );
        let began = Instant::now();
        let results = run_all(
            &[slow, second],
            &WorkspaceEnv::default(),
            "W",
            "stop",
            &Limit::new(Duration::from_secs(1), None),
            &mut |_| {},
        );
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "waited {:?}",
            began.elapsed()
        );
        assert!(!results[0].ok && results[0].message.contains("left running"));
        assert!(!results[1].ok && results[1].message.starts_with("not run"));
        assert!(!marker.exists(), "the second command must not start");
    }

    #[test]
    fn a_cancelled_switch_starts_no_more_commands() {
        let cancel = Arc::new(AtomicBool::new(true));
        let r = run_all(
            &[spec("cmd", &["/d", "/c", "exit", "0"], true)],
            &WorkspaceEnv::default(),
            "W",
            "start",
            &Limit::new(PHASE_LIMIT, Some(cancel)),
            &mut |_| {},
        );
        assert!(!r[0].ok && r[0].message.contains("cancelled"), "{r:?}");
    }

    #[test]
    fn workspace_env_reaches_child_command_without_mutating_parent() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("env.ps1");
        let out = dir.path().join("out.txt");
        std::fs::write(
            &script,
            format!(
                "Set-Content -NoNewline -Path '{}' -Value $env:CF_TEST_WORKSPACE_VAR",
                out.display()
            ),
        )
        .unwrap();
        let env = WorkspaceEnv::default()
            .upsert("CF_TEST_WORKSPACE_VAR", "hello-from-workspace".into())
            .unwrap();
        let r = run(
            &spec(
                "powershell",
                &[
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &script.to_string_lossy(),
                ],
                true,
            ),
            &env,
            "W",
            "start",
        );
        assert!(r.ok, "{r:?}");
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "hello-from-workspace"
        );
        assert!(std::env::var_os("CF_TEST_WORKSPACE_VAR").is_none());
    }

    /// The way to open a vault or project in an app that is already running:
    /// a start command whose argument is an address. The program receives it
    /// exactly as typed, as one argument.
    #[test]
    fn an_address_argument_reaches_the_program_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("show.ps1");
        let out = dir.path().join("out.txt");
        std::fs::write(
            &script,
            format!(
                "Set-Content -NoNewline -Path '{}' -Value ($args.Count.ToString() + '|' + $args[0])",
                out.display()
            ),
        )
        .unwrap();
        let uri = "obsidian://open?vault=My%20Work&file=a";
        let r = run(
            &spec(
                "powershell",
                &[
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &script.to_string_lossy(),
                    uri,
                ],
                true,
            ),
            &WorkspaceEnv::default(),
            "W",
            "start",
        );
        assert!(r.ok, "{r:?}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("1|{uri}"));
    }

    #[test]
    fn the_log_never_shows_command_arguments() {
        let s = spec(r"C:\tools\deploy.exe", &["--token", "s3cret"], true);
        let line = log_summary(&s);
        assert_eq!(line, "deploy.exe (2 arguments)");
        assert!(!line.contains("s3cret"));
        assert_eq!(log_summary(&spec("npm", &[], true)), "npm");
    }

    #[test]
    fn the_command_line_is_shown_as_written() {
        assert_eq!(
            display(&spec("npm", &["run", "dev server"], false)),
            "npm run \"dev server\""
        );
    }

    #[test]
    fn started_tracks_whether_the_process_was_actually_spawned() {
        let empty = WorkspaceEnv::default();

        // Pre-spawn exits must report started == false.
        let cancelled = run_limited(
            &spec("cmd", &["/d", "/c", "exit", "0"], true),
            &empty,
            "W",
            "stop",
            &Limit::new(PHASE_LIMIT, Some(Arc::new(AtomicBool::new(true)))),
        );
        assert!(!cancelled.ok && !cancelled.started, "{cancelled:?}");

        let expired = run_limited(
            &spec("cmd", &["/d", "/c", "exit", "0"], true),
            &empty,
            "W",
            "stop",
            &Limit::new(Duration::ZERO, None),
        );
        assert!(!expired.ok && !expired.started, "{expired:?}");

        let missing = run(
            &spec("surely-not-a-real-program-xyz", &[], true),
            &empty,
            "W",
            "stop",
        );
        assert!(!missing.ok && !missing.started, "{missing:?}");

        let mut bad_dir = spec("cmd", &["/d", "/c", "exit", "0"], true);
        bad_dir.folder = Some(r"C:\definitely-nonexistent-cf-dir-xyz".into());
        let missing_dir = run(&bad_dir, &empty, "W", "stop");
        assert!(!missing_dir.ok && !missing_dir.started, "{missing_dir:?}");

        // Post-spawn outcomes must report started == true (success or non-zero).
        let ok = run(
            &spec("cmd", &["/d", "/c", "exit", "0"], true),
            &empty,
            "W",
            "stop",
        );
        assert!(ok.ok && ok.started, "{ok:?}");

        let fail = run(
            &spec("cmd", &["/d", "/c", "exit", "7"], true),
            &empty,
            "W",
            "stop",
        );
        assert!(!fail.ok && fail.started, "{fail:?}");
    }

    #[test]
    fn mid_flight_cancellation_reports_started_true() {
        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = cancel.clone();
        let setter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            trigger.store(true, Ordering::Relaxed);
        });
        let r = run_limited(
            &spec("ping", &["-n", "6", "127.0.0.1"], true),
            &WorkspaceEnv::default(),
            "W",
            "stop",
            &Limit::new(PHASE_LIMIT, Some(cancel)),
        );
        setter.join().unwrap();
        assert!(!r.ok, "{r:?}");
        assert!(
            r.started,
            "process was spawned before Cancel arrived: {r:?}"
        );
        assert!(r.message.contains("cancelled"), "{r:?}");
    }
}
