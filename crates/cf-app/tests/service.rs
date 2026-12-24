//! When a front end hands its work to the running app over the pipe, and
//! when it does the work itself.

use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use cf_app::service::{call_or_fallback, restore_args, Service, Via};
use std::time::Duration;

use cf_config::Config;
use cf_ipc::{ErrorCode, LeaveRequest, RequestBody, ResponseBody, RestoreRequest, RestoreSummary};

fn restore(ws: &str) -> RequestBody {
    RequestBody::Restore(RestoreRequest::switch_to(ws))
}

fn local_summary(ws: &str) -> ResponseBody {
    ResponseBody::Restored(RestoreSummary {
        workspace: format!("local:{ws}"),
        ..Default::default()
    })
}

#[test]
fn skipped_agent_runs_in_process() {
    let (reply, via) = call_or_fallback(None, restore("A"), |r| {
        assert_eq!(r, restore("A"));
        Ok(local_summary("A"))
    })
    .unwrap();
    assert_eq!(reply, local_summary("A"));
    assert!(matches!(via, Via::InProcess(_)));
}

#[cfg(windows)]
mod with_pipe {
    use super::*;
    use cf_ipc::{Handler, Server, StopHandle};

    fn unique_name() -> String {
        static N: AtomicU32 = AtomicU32::new(0);
        format!(
            r"\\.\pipe\ContextFlow.AgentTest.{}.{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        )
    }

    fn start(handler: impl Handler) -> (String, StopHandle, thread::JoinHandle<()>) {
        let name = unique_name();
        let server = Server::bind(&name).unwrap();
        let stop = server.stop_handle();
        let t = thread::spawn(move || server.run(handler).unwrap());
        (name, stop, t)
    }

    #[test]
    fn no_agent_running_falls_back() {
        let name = unique_name();
        let (reply, via) =
            call_or_fallback(Some(&name), restore("A"), |_| Ok(local_summary("A"))).unwrap();
        assert_eq!(reply, local_summary("A"));
        assert!(
            matches!(via, Via::InProcess(ref why) if why.contains("not running")),
            "{via:?}"
        );
    }

    #[test]
    fn running_agent_answers_and_local_never_runs() {
        let (name, stop, t) = start(|req| match req {
            RequestBody::Restore(r) => ResponseBody::Restored(RestoreSummary {
                workspace: format!("agent:{}", r.workspace),
                ..Default::default()
            }),
            _ => ResponseBody::Busy,
        });
        let (reply, via) = call_or_fallback(Some(&name), restore("A"), |_| {
            panic!("must not run in-process while the agent answers")
        })
        .unwrap();
        assert_eq!(via, Via::Agent);
        assert!(matches!(reply, ResponseBody::Restored(ref s) if s.workspace == "agent:A"));
        stop.stop();
        t.join().unwrap();
    }

    #[test]
    fn busy_agent_reply_is_passed_through() {
        let (name, stop, t) = start(|_| ResponseBody::Busy);
        let (reply, via) =
            call_or_fallback(Some(&name), restore("A"), |_| panic!("no fallback")).unwrap();
        assert_eq!((reply, via), (ResponseBody::Busy, Via::Agent));
        stop.stop();
        t.join().unwrap();
    }

    #[test]
    fn agent_refusing_before_acting_falls_back() {
        for code in [ErrorCode::UnsupportedVersion, ErrorCode::UnknownOperation] {
            let (name, stop, t) = start(move |_| ResponseBody::error(code, "old agent"));
            let (reply, via) =
                call_or_fallback(Some(&name), restore("A"), |_| Ok(local_summary("A"))).unwrap();
            assert_eq!(reply, local_summary("A"));
            assert!(matches!(via, Via::InProcess(_)), "{code:?}");
            stop.stop();
            t.join().unwrap();
        }
    }

    #[test]
    fn agent_failure_is_reported_not_retried() {
        let (name, stop, t) =
            start(|_| ResponseBody::error(ErrorCode::Failed, "no such workspace"));
        let (reply, via) =
            call_or_fallback(Some(&name), restore("A"), |_| panic!("no fallback")).unwrap();
        assert_eq!(via, Via::Agent);
        assert!(matches!(reply, ResponseBody::Error(ref e) if e.message == "no such workspace"));
        stop.stop();
        t.join().unwrap();
    }

    /// The agent dies after taking a restore: the client must not restore again.
    #[test]
    fn agent_dying_mid_request_is_an_error() {
        let (name, stop, t) = start(|_| -> ResponseBody { panic!("agent crashed") });
        let err = call_or_fallback(Some(&name), restore("A"), |_| panic!("no fallback"))
            .expect_err("a lost reply is an error");
        assert!(err.to_string().contains("did not answer"), "{err}");
        stop.stop();
        t.join().unwrap();
    }

    /// The real handler over the real pipe, against an empty database.
    #[test]
    fn service_over_the_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let db = cf_storage::Database::open(&dir.path().join("cf.db")).unwrap();
        let service = Service::new(dir.path().join("config.toml"), db);
        let (name, stop, t) = start(service);

        let hello = cf_ipc::request(
            &name,
            RequestBody::Hello {
                client: "test".into(),
            },
            cf_app::service::CONNECT_WAIT,
        )
        .unwrap();
        assert!(matches!(
            hello,
            ResponseBody::Hello {
                protocol: cf_ipc::PROTOCOL_VERSION,
                ..
            }
        ));

        // An unknown workspace fails in the agent and comes back as an error.
        let (reply, via) = call_or_fallback(Some(&name), restore("does-not-exist"), |_| {
            panic!("no fallback")
        })
        .unwrap();
        assert_eq!(via, Via::Agent);
        assert!(
            matches!(reply, ResponseBody::Error(ref e) if e.code == ErrorCode::Failed),
            "{reply:?}"
        );
        stop.stop();
        t.join().unwrap();
    }
}

/// The in-process path is the same handler.
#[test]
fn service_in_process_reports_unknown_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let db = cf_storage::Database::open(&dir.path().join("cf.db")).unwrap();
    let service = Service::new(dir.path().join("config.toml"), db);
    let reply = service.handle(restore("does-not-exist"));
    assert!(
        matches!(reply, ResponseBody::Error(ref e) if e.code == ErrorCode::Failed),
        "{reply:?}"
    );
    assert_eq!(
        service.handle(RequestBody::Shutdown),
        ResponseBody::ShuttingDown
    );
}

#[test]
fn restore_request_options_reach_the_restore() {
    let cfg = Config::default();

    let plain = restore_args(&cfg, &RestoreRequest::switch_to("A"));
    assert_eq!(plain.version, None);
    assert!(plain.only.is_empty());
    assert_eq!(plain.timeout, Duration::from_secs(30));
    assert!(!plain.skip_cleanup && !plain.dry_run && !plain.layout_only && !plain.no_focus);
    assert!(plain.save_before_leaving.is_some(), "a switch saves first");

    let custom = restore_args(
        &cfg,
        &RestoreRequest {
            version: Some(4),
            only: vec!["code".into()],
            timeout_secs: Some(5),
            no_cleanup: true,
            no_save: true,
            layout_only: true,
            no_focus: true,
            ..RestoreRequest::switch_to("A")
        },
    );
    assert_eq!(custom.version, Some(4));
    assert_eq!(custom.only, ["code"]);
    assert_eq!(custom.timeout, Duration::from_secs(5));
    assert!(custom.skip_cleanup);
    assert!(custom.layout_only);
    assert!(custom.no_focus);
    assert!(custom.save_before_leaving.is_none());
}

/// A client cannot make the app wait forever, or not at all.
#[test]
fn timeout_is_clamped() {
    let cfg = Config::default();
    let with = |secs| {
        restore_args(
            &cfg,
            &RestoreRequest {
                timeout_secs: Some(secs),
                ..RestoreRequest::switch_to("A")
            },
        )
        .timeout
    };
    assert_eq!(with(0), Duration::from_secs(1));
    assert_eq!(with(u64::MAX), Duration::from_secs(600));
}

#[test]
fn leave_with_no_active_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let db = cf_storage::Database::open(&dir.path().join("cf.db")).unwrap();
    let service = Service::new(dir.path().join("config.toml"), db);
    let reply = service.handle(RequestBody::Leave(LeaveRequest::default()));
    let ResponseBody::Left(out) = reply else {
        panic!("expected a leave summary, got {reply:?}");
    };
    assert_eq!(out.workspace, None);
    assert!(out.cleanup.is_none());
}

#[test]
fn layout_only_restore_skips_save_commands_cleanup_env_and_active_change() {
    use cf_core::{
        CaptureStatus, CleanupConfig, CleanupTarget, CloseMode, CommandSpec, SnapshotPayload,
        WorkspaceCommands,
    };

    let mut db = cf_storage::Database::open_in_memory().unwrap();
    let here = db.create_context("Here", None).unwrap();
    let there = db.create_context("There", None).unwrap();
    db.set_active_context(Some(here.id)).unwrap();
    let cmd = |program: &str| CommandSpec {
        program: program.into(),
        args: Vec::new(),
        folder: None,
        wait: false,
    };
    db.set_workspace_commands(
        here.id,
        WorkspaceCommands {
            on_enter: Vec::new(),
            on_leave: vec![cmd("cf_never_run_stop_cmd")],
        },
    )
    .unwrap();
    db.set_cleanup_config(
        here.id,
        CleanupConfig {
            on_enter: Vec::new(),
            on_exit: vec![CleanupTarget {
                process: "cf_never_close_exit_xyz".into(),
                mode: CloseMode::Force,
            }],
        },
    )
    .unwrap();
    db.set_workspace_commands(
        there.id,
        WorkspaceCommands {
            on_enter: vec![cmd("cf_never_run_start_cmd")],
            on_leave: Vec::new(),
        },
    )
    .unwrap();
    db.set_cleanup_config(
        there.id,
        CleanupConfig {
            on_enter: vec![CleanupTarget {
                process: "cf_never_close_enter_xyz".into(),
                mode: CloseMode::Force,
            }],
            on_exit: Vec::new(),
        },
    )
    .unwrap();
    // Corrupt env_json: layout-only never launches anything, so it must not fail reading secrets.
    db.raw_connection()
        .execute(
            "UPDATE contexts SET env_json = 'not-valid-env' WHERE id = ?1",
            [there.id.to_string()],
        )
        .unwrap();
    // Empty snapshot: touches no windows on the real desktop.
    db.create_snapshot(
        there.id,
        SnapshotPayload::default(),
        CaptureStatus::Complete,
    )
    .unwrap();

    let args = cf_app::session::RestoreArgs {
        layout_only: true,
        ..cf_app::session::RestoreArgs::new(&Config::default(), None)
    };
    let out = match cf_app::session::restore_workspace(&mut db, "There", &args, &mut |_| {}) {
        Ok(out) => out,
        Err(e) if e.is::<cf_app::session::RestoreBusy>() => return,
        Err(e) => panic!("layout-only restore failed: {e:#}"),
    };
    assert!(out.commands.is_empty(), "must not run start/stop commands");
    assert!(out.cleanups.is_empty(), "must not run Focus rules");
    assert!(
        out.left.from.is_none(),
        "must not auto-save leaving workspace"
    );
    assert_eq!(
        db.active_context().unwrap(),
        Some(here.id),
        "must keep the active workspace unchanged"
    );
    assert!(
        db.recent_events(10).unwrap().is_empty(),
        "must not record a Switch/Restore timeline event"
    );
}
