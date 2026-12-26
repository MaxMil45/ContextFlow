// Browser tab restore tests. Included at the end of tests.rs, so they share its
// helpers (`Fake`, `app`, `r`, `monitor`, `open_window`, ...).

use cf_browser::{BrowserAppState, SavedTab, SavedWindow};

fn tab(url: &str) -> SavedTab {
    SavedTab {
        url: url.into(),
        title: url.into(),
        pinned: false,
        group: None,
    }
}

fn browser_app(windows: Vec<SavedWindow>) -> ApplicationState {
    let mut a = app("chrome");
    a.adapter_id = Some("browser".into());
    a.adapter_state = BrowserAppState {
        schema_version: 1,
        browser: "chrome".into(),
        windows,
    }
    .to_value();
    a
}

fn saved_tabs_window(title: &str, urls: &[&str]) -> SavedWindow {
    SavedWindow {
        window_title: title.into(),
        tabs: urls.iter().map(|u| tab(u)).collect(),
        active_tab: Some(0),
        profile: None,
    }
}

/// Two saved Chrome windows with different tabs and positions.
fn chrome_payload() -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![browser_app(vec![
            saved_tabs_window(
                "Drive - Google Chrome",
                &[
                    "https://drive.google.com/drive/x",
                    "https://mail.google.com",
                ],
            ),
            saved_tabs_window("Docs - Google Chrome", &["https://docs.rs"]),
        ])],
        windows: vec![
            saved_window("chrome", "Drive - Google Chrome", r(0, 0, 900, 800), "M1"),
            saved_window("chrome", "Docs - Google Chrome", r(1000, 0, 800, 700), "M1"),
        ],
        ..Default::default()
    }
}

#[test]
fn closed_browser_is_started_with_each_window_and_tabs_and_placed() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        // The windows appear in the order they are opened.
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "New Tab"),
            open_window(12, "chrome", "New Tab"),
        ]),
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.browser_opens.borrow(),
        vec![
            vec![
                "https://drive.google.com/drive/x".to_string(),
                "https://mail.google.com".to_string()
            ],
            vec!["https://docs.rs".to_string()],
        ]
    );
    // Each new window went to *its own* saved position, whatever its title.
    let placed = d.placed.borrow();
    assert!(placed.contains(&(11, r(0, 0, 900, 800), DisplayState::Normal)));
    assert!(placed.contains(&(12, r(1000, 0, 800, 700), DisplayState::Normal)));
    assert!(result.steps[0]
        .message
        .contains("3 tab(s) opened in 2 window(s)"));
    assert!(
        d.launched.borrow().is_empty(),
        "opened via tabs, not a bare launch"
    );
}

#[test]
fn pages_of_one_web_app_are_each_reopened_but_a_repeated_tab_once() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![open_window(11, "chrome", "New Tab")]),
        ..Default::default()
    };
    let payload = SnapshotPayload {
        applications: vec![browser_app(vec![saved_tabs_window(
            "App - Google Chrome",
            &[
                "https://app.example/#a",
                "https://app.example/#b",
                "https://app.example/#a",
            ],
        )])],
        windows: vec![saved_window("chrome", "App - Google Chrome", r(0, 0, 900, 800), "M1")],
        ..Default::default()
    };
    run(&d, &payload, &fast());
    assert_eq!(
        *d.browser_opens.borrow(),
        vec![vec![
            "https://app.example/#a".to_string(),
            "https://app.example/#b".to_string()
        ]]
    );
}

#[test]
fn running_browser_only_gets_missing_tabs_and_never_duplicates() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Docs - Google Chrome")]),
        // Docs and Mail are already open.
        live_urls: Some(vec![
            "https://docs.rs".into(),
            "https://mail.google.com".into(),
        ]),
        browser_windows: RefCell::new(vec![open_window(2, "chrome", "Drive")]),
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    // Only the Drive tab was missing, so one new window with one tab.
    assert_eq!(
        *d.browser_opens.borrow(),
        vec![vec!["https://drive.google.com/drive/x".to_string()]]
    );
    assert!(
        result.steps[0]
            .message
            .contains("added 1 missing tab(s) in 1 new window(s)"),
        "{}",
        result.steps[0].message
    );
    // The new window is placed by the tab stage only: at once, then once more
    // in the same spot (not re-paired by the generic step).
    let placed = d.placed.borrow();
    let new_window: Vec<_> = placed.iter().filter(|(h, ..)| *h == 2).collect();
    assert_eq!(new_window.len(), 2, "{placed:?}");
    assert_eq!(new_window[0], new_window[1]);
    // The pre-existing window was repositioned as usual.
    assert!(placed.iter().any(|(h, ..)| *h == 1));
    drop(placed);

    // A second run, now that everything is open, opens nothing.
    let d2 = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "chrome", "Docs - Google Chrome"),
            open_window(2, "chrome", "Drive - Google Chrome"),
        ]),
        live_urls: Some(vec![
            "https://docs.rs".into(),
            "https://mail.google.com".into(),
            "https://drive.google.com/drive/x".into(),
        ]),
        ..Default::default()
    };
    run(&d2, &chrome_payload(), &fast());
    assert!(d2.browser_opens.borrow().is_empty());
}

#[test]
fn running_browser_without_the_extension_is_left_alone_and_says_why() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Docs - Google Chrome")]),
        live_urls: None,
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    assert!(d.browser_opens.borrow().is_empty());
    assert!(result.steps[0].message.contains("extension isn't connected"));
    assert!(
        d.placed.borrow().iter().any(|(h, ..)| *h == 1),
        "still repositioned"
    );
}

#[test]
fn browser_window_that_never_appears_is_reported() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        // Nothing ever shows up.
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    let s = &result.steps[0];
    assert_eq!(s.status, RestoreStatus::Failed, "{s:#?}");
    assert!(s.message.contains("did not appear"));
}

/// The whole browser starts with the first window that is opened, which isn't
/// the first one saved when that one only had pages that can't be reopened.
#[test]
fn the_first_window_opened_gets_the_time_a_browser_needs_to_start() {
    let state = BrowserAppState {
        schema_version: 1,
        browser: "chrome".into(),
        windows: vec![
            saved_tabs_window("Settings", &["chrome://settings"]),
            saved_tabs_window("Docs", &["https://docs.rs"]),
            saved_tabs_window("Mail", &["https://mail.google.com"]),
        ],
    };
    let opts = RestoreOptions {
        timeout: Duration::from_secs(45),
        ..fast()
    };
    let (jobs, _) = crate::browser::plan_tabs(
        &Fake::default(),
        &app("chrome"),
        "chrome.exe",
        &state,
        &[],
        false,
        &opts,
    );
    let waits: Vec<u64> = jobs.iter().map(|j| j.wait.as_secs()).collect();
    assert_eq!(waits, [45, 10]);
}

#[test]
fn only_plain_web_addresses_are_opened_and_limits_apply() {
    let mut urls: Vec<String> = (0..70).map(|i| format!("https://a.com/{i}")).collect();
    urls.insert(0, "chrome://settings".into());
    urls.insert(1, "--remote-debugging-port=1".into());
    urls.insert(2, "https://a.com/0".into()); // duplicate of a later one
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    let p = SnapshotPayload {
        applications: vec![browser_app(vec![saved_tabs_window(
            "W - Google Chrome",
            &refs,
        )])],
        windows: vec![saved_window(
            "chrome",
            "W - Google Chrome",
            r(0, 0, 800, 600),
            "M1",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![open_window(1, "chrome", "x")]),
        ..Default::default()
    };
    let opts = RestoreOptions {
        max_tabs_per_window: 10,
        ..fast()
    };
    let result = run(&d, &p, &opts);
    let opened = d.browser_opens.borrow()[0].clone();
    assert_eq!(opened.len(), 10, "capped");
    assert!(
        opened.iter().all(|u| u.starts_with("https://")),
        "{opened:?}"
    );
    assert_eq!(
        opened.iter().filter(|u| *u == "https://a.com/0").count(),
        1,
        "deduplicated"
    );
    assert!(result.steps[0].message.contains("only the first 10"));
}

#[test]
fn dry_run_describes_tabs_without_opening_anything() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        ..Default::default()
    };
    let opts = RestoreOptions {
        dry_run: true,
        ..fast()
    };
    let result = run(&d, &chrome_payload(), &opts);
    assert!(result.steps[0].message.contains("3 tab(s) in 2 window(s)"));
    assert!(d.browser_opens.borrow().is_empty());
}

#[test]
fn browser_without_saved_tabs_behaves_like_any_other_app() {
    let mut a = app("chrome");
    a.adapter_id = None;
    let p = SnapshotPayload {
        applications: vec![a],
        windows: vec![saved_window("chrome", "x", r(0, 0, 500, 500), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("chrome".into(), vec![open_window(1, "chrome", "x")])],
        ..Default::default()
    };
    let result = run(&d, &p, &fast());
    assert_eq!(result.overall, RestoreStatus::Success);
    assert_eq!(*d.launched.borrow(), vec!["chrome".to_string()]);
    assert!(d.browser_opens.borrow().is_empty());
}

/// The "Chess" report: Chrome is already running with one window whose title
/// has changed since capture; the other saved window (YouTube, left screen) is
/// reopened for its missing tab. Each must end up on its own screen.
#[test]
fn reopened_window_keeps_its_slot_and_running_window_gets_the_other() {
    let mut payload = SnapshotPayload {
        applications: vec![browser_app(vec![
            saved_tabs_window("YouTube - Google Chrome", &["https://www.youtube.com/"]),
            saved_tabs_window(
                "Home - Chess.com - Google Chrome",
                &["https://www.chess.com/home"],
            ),
        ])],
        windows: vec![
            saved_window("chrome", "YouTube - Google Chrome", r(100, 100, 1200, 900), "LEFT"),
            saved_window(
                "chrome",
                "Home - Chess.com - Google Chrome",
                r(2700, 100, 900, 900),
                "RIGHT",
            ),
        ],
        ..Default::default()
    };
    for w in &mut payload.windows {
        w.display_state = DisplayState::Maximized;
    }
    let d = Fake {
        monitors: vec![
            monitor("LEFT", true, r(0, 0, 2560, 1440)),
            monitor("RIGHT", false, r(2560, 0, 1920, 1080)),
        ],
        // The open window's title no longer matches what was saved.
        open: RefCell::new(vec![open_window(1, "chrome", "Live game - Chess.com - Google Chrome")]),
        live_urls: Some(vec!["https://www.chess.com/game/live/1".into(), "https://www.chess.com/home".into()]),
        browser_windows: RefCell::new(vec![open_window(2, "chrome", "YouTube - Google Chrome")]),
        ..Default::default()
    };
    let result = run(&d, &payload, &fast());
    let placed = d.placed.borrow();
    // The reopened window is placed at once and once more shortly after,
    // always in its own slot; the running one gets the other.
    assert_eq!(
        *placed,
        vec![
            (2, r(100, 100, 1200, 900), DisplayState::Maximized),
            (1, r(2700, 100, 900, 900), DisplayState::Maximized),
            (2, r(100, 100, 1200, 900), DisplayState::Maximized),
        ],
        "{result:#?}"
    );
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert!(
        !result.steps[0].message.contains("only opened"),
        "{}",
        result.steps[0].message
    );
}

/// Chrome is open with an unrelated window, and both saved windows have to be
/// added. Every saved position goes to a new window, yet the report must still
/// say Chrome was already running, not that it was started.
#[test]
fn a_running_browser_that_got_all_its_windows_added_is_not_called_started() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Spider - Google Chrome")]),
        live_urls: Some(vec!["https://example.com/spider".into()]),
        browser_windows: RefCell::new(vec![
            open_window(2, "chrome", "Drive"),
            open_window(3, "chrome", "Docs"),
        ]),
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    let message = &result.steps[0].message;
    assert!(
        message.starts_with("already running; added 3 missing tab(s) in 2 new window(s)"),
        "{message}"
    );
    assert!(d.launched.borrow().is_empty(), "Chrome was not started");
}

/// A Chrome window with two pinned tabs (mail, chat) and an ordinary one.
fn pinned_payload() -> SnapshotPayload {
    let mut window = saved_tabs_window(
        "Mail - Google Chrome",
        &[
            "https://mail.example.com/",
            "https://chat.example.com/",
            "https://docs.example.com/",
        ],
    );
    window.tabs[0].pinned = true;
    window.tabs[1].pinned = true;
    SnapshotPayload {
        applications: vec![browser_app(vec![window])],
        windows: vec![saved_window(
            "chrome",
            "Mail - Google Chrome",
            r(0, 0, 900, 800),
            "M1",
        )],
        ..Default::default()
    }
}

#[test]
fn pinned_tabs_are_asked_for_before_their_window_opens() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![open_window(11, "chrome", "x")]),
        ..Default::default()
    };
    let result = run(&d, &pinned_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.pin_requests.borrow(),
        vec![(
            "chrome".to_string(),
            vec![
                "https://mail.example.com/".to_string(),
                "https://chat.example.com/".to_string()
            ]
        )]
    );
    // Asked first, so the request is waiting when the extension connects.
    let events = d.events.borrow();
    let pin = events.iter().position(|e| e == "pin:2").unwrap();
    let open = events.iter().position(|e| e == "open:3").unwrap();
    assert!(pin < open, "{events:?}");
}

#[test]
fn only_pinned_tabs_that_are_being_reopened_are_asked_for() {
    // Mail is already open: it is not reopened, so it is not asked for (the
    // user's own tab is never pinned by ContextFlow).
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Mail - Google Chrome")]),
        live_urls: Some(vec!["https://mail.example.com".into()]),
        browser_windows: RefCell::new(vec![open_window(12, "chrome", "y")]),
        ..Default::default()
    };
    run(&d, &pinned_payload(), &fast());
    assert_eq!(
        *d.pin_requests.borrow(),
        vec![(
            "chrome".to_string(),
            vec!["https://chat.example.com/".to_string()]
        )]
    );
}

#[test]
fn a_window_without_pinned_tabs_asks_for_nothing() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "x"),
            open_window(12, "chrome", "y"),
        ]),
        ..Default::default()
    };
    run(&d, &chrome_payload(), &fast());
    assert!(d.pin_requests.borrow().is_empty());
}

#[test]
fn each_browser_window_opens_in_the_profile_it_was_saved_from() {
    let mut work = saved_tabs_window("Drive - Google Chrome", &["https://drive.example/"]);
    work.profile = Some("Profile 2".into());
    let home = saved_tabs_window("Docs - Google Chrome", &["https://docs.example/"]);
    let payload = SnapshotPayload {
        applications: vec![browser_app(vec![work, home])],
        windows: vec![
            saved_window("chrome", "Drive - Google Chrome", r(0, 0, 900, 800), "M1"),
            saved_window("chrome", "Docs - Google Chrome", r(1000, 0, 800, 700), "M1"),
        ],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "x"),
            open_window(12, "chrome", "y"),
        ]),
        ..Default::default()
    };
    let result = run(&d, &payload, &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    // The first window in its profile; the one saved before profiles (or
    // whose profile was unknown) in whichever the browser picks.
    assert_eq!(
        *d.browser_profiles.borrow(),
        vec![Some("Profile 2".to_string()), None]
    );
}

#[test]
fn groups_of_reopened_tabs_are_asked_for_in_order_and_pinned_or_open_tabs_are_not() {
    use cf_browser::protocol::TabGroup;
    let grouped = |url: &str, title: &str, color: &str| {
        let mut t = tab(url);
        t.group = Some(TabGroup {
            title: title.into(),
            color: color.into(),
        });
        t
    };
    let mut window = saved_tabs_window("Work - Google Chrome", &[]);
    window.tabs = vec![
        grouped("https://a.example/", "Work", "blue"),
        tab("https://plain.example/"),
        grouped("https://b.example/", "Home", "green"),
        grouped("https://c.example/", "Work", "blue"),
        // Already open: not reopened, so not grouped by ContextFlow.
        grouped("https://open.example/", "Work", "blue"),
    ];
    let payload = SnapshotPayload {
        applications: vec![browser_app(vec![window])],
        windows: vec![saved_window(
            "chrome",
            "Work - Google Chrome",
            r(0, 0, 900, 800),
            "M1",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Work - Google Chrome")]),
        live_urls: Some(vec!["https://open.example".into()]),
        browser_windows: RefCell::new(vec![open_window(12, "chrome", "y")]),
        ..Default::default()
    };
    run(&d, &payload, &fast());
    let asked = d.group_requests.borrow();
    assert_eq!(asked.len(), 1, "{asked:?}");
    let groups: Vec<(&str, &str, Vec<&str>)> = asked[0]
        .iter()
        .map(|g| {
            (
                g.title.as_str(),
                g.color.as_str(),
                g.urls.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        groups,
        [
            ("Work", "blue", vec!["https://a.example/", "https://c.example/"]),
            ("Home", "green", vec!["https://b.example/"]),
        ]
    );
}

// ------------------------------------------- what the second placement does

fn recheck_statuses(result: &RestoreRun) -> Vec<(&str, &str)> {
    result
        .observations
        .iter()
        .filter(|o| o.kind == "recheck")
        .map(|o| (o.application_id.as_str(), o.status))
        .collect()
}

/// A window its browser leaves alone is placed again for nothing: the run
/// says so, so the wait before that second placement can be tuned.
#[test]
fn a_second_placement_that_changes_nothing_is_recorded_as_steady() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(12, "chrome", "Docs"),
        ]),
        place_moves: true,
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        recheck_statuses(&result),
        [("chrome", "steady"), ("chrome", "steady")]
    );
    // Steady windows are not placed a second time, avoiding synchronous UI-thread IPC.
    assert_eq!(d.placed.borrow().len(), 2, "{:?}", d.placed.borrow());
}

/// A window its browser moved after the first placement is put back, and the
/// run records that the second placement was needed.
#[test]
fn a_second_placement_that_puts_a_window_back_is_recorded_as_corrected() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(12, "chrome", "Docs"),
        ]),
        place_moves: true,
        nudged_by_app: Some(11),
        ..Default::default()
    };
    let result = run(&d, &chrome_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    let mut statuses = recheck_statuses(&result);
    statuses.sort();
    assert_eq!(statuses, [("chrome", "corrected"), ("chrome", "steady")]);
    // Only the nudged window was placed a second time (2 initial + 1 correction).
    assert_eq!(d.placed.borrow().len(), 3, "{:?}", d.placed.borrow());
    // And it really was put back.
    let open = d.open.borrow();
    let w = open.iter().find(|w| w.hwnd == 11).unwrap();
    assert_eq!(w.rect, r(0, 0, 900, 800));
}

/// A window that stays untouched at its target finishes after the short quiet
/// window (~250 ms) instead of waiting out the full 750 ms recheck ceiling.
#[test]
fn steady_browser_window_finishes_after_quiet_period_not_full_recheck() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(12, "chrome", "Docs"),
        ]),
        place_moves: true,
        ..Default::default()
    };
    let opts = RestoreOptions {
        settle: Duration::from_millis(1500),
        ..fast()
    };
    let began = std::time::Instant::now();
    let result = run(&d, &chrome_payload(), &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        recheck_statuses(&result),
        [("chrome", "steady"), ("chrome", "steady")]
    );
    // Bound sits between the ~250 ms quiet exit and the 750 ms ceiling.
    assert!(
        began.elapsed() < Duration::from_millis(650),
        "took {:?}, expected early quiet exit (~250 ms) rather than 750 ms ceiling",
        began.elapsed()
    );
}

/// Distinct multi-window apps (here Chrome + VS Code) launch concurrently in
/// the main poll loop instead of waiting for one app before starting the next.
#[test]
fn distinct_deferred_apps_open_in_parallel() {
    let mut p = chrome_payload();
    // Keep one Chrome window and add one VS Code folder window.
    p.windows.truncate(1);
    let mut chrome_state = BrowserAppState::from_value(&p.applications[0].adapter_state).unwrap();
    chrome_state.windows.truncate(1);
    p.applications[0].adapter_state = chrome_state.to_value();

    let mut code = app("code");
    code.adapter_id = Some(cf_detect::VSCODE.into());
    code.adapter_state = serde_json::json!({
        "schema_version": 1,
        "windows": [{
            "window_title": "ContextFlow - Visual Studio Code",
            "name": "ContextFlow",
            "path": "file:///C:/Users/me/ContextFlow",
        }]
    });
    p.applications.push(code);
    p.windows.push(saved_window(
        "code",
        "ContextFlow - Visual Studio Code",
        r(900, 0, 900, 800),
        "M1",
    ));

    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive"),
            open_window(21, "code", "ContextFlow - Visual Studio Code"),
        ]),
        appear_after: Some(Duration::from_millis(400)),
        place_moves: true,
        ..Default::default()
    };
    let opts = RestoreOptions {
        timeout: Duration::from_secs(2),
        ..fast()
    };
    let began = std::time::Instant::now();
    let result = run(&d, &p, &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(d.placed.borrow().len(), 2);
    // Serial would take >= 800 ms (2 x 400 ms); parallel finishes in ~400-500 ms.
    assert!(
        began.elapsed() < Duration::from_millis(750),
        "took {:?}, expected parallel launch (~400 ms) instead of serial (~800 ms)",
        began.elapsed()
    );
}

/// A tab open in the personal profile doesn't stop it coming back in the work
/// profile it was saved from, and the pin request is for the work profile only.
#[test]
fn tabs_open_in_another_profile_still_come_back_in_their_own() {
    let mut payload = pinned_payload();
    let mut state = BrowserAppState::from_value(&payload.applications[0].adapter_state).unwrap();
    state.windows[0].profile = Some("Profile 2".into());
    payload.applications[0].adapter_state = state.to_value();
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Mail - Google Chrome")]),
        live_profile_urls: Some(vec![
            // Open in the personal profile only.
            (Some("Default".into()), "https://mail.example.com".into()),
            // Open in the work profile too.
            (Some("profile 2".into()), "https://docs.example.com".into()),
        ]),
        browser_windows: RefCell::new(vec![open_window(12, "chrome", "y")]),
        ..Default::default()
    };
    run(&d, &payload, &fast());
    assert_eq!(
        *d.pin_requests.borrow(),
        vec![(
            "chrome".to_string(),
            vec![
                "https://mail.example.com/".to_string(),
                "https://chat.example.com/".to_string()
            ]
        )],
        "mail is reopened in the work profile; docs, open there already, is not"
    );
    assert_eq!(*d.pin_profiles.borrow(), vec![Some("Profile 2".to_string())]);
}

// ---------------------------------- fragments in a running browser (C-03/C-16)

fn spa_payload(tabs: &[(&str, bool)]) -> SnapshotPayload {
    let mut window = saved_tabs_window("App - Google Chrome", &[]);
    window.tabs = tabs
        .iter()
        .map(|(u, pinned)| {
            let mut t = tab(u);
            t.pinned = *pinned;
            t
        })
        .collect();
    SnapshotPayload {
        applications: vec![browser_app(vec![window])],
        windows: vec![saved_window("chrome", "App - Google Chrome", r(0, 0, 900, 800), "M1")],
        ..Default::default()
    }
}

fn spa_run(
    payload: &SnapshotPayload,
    live: &[&str],
) -> Fake {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "App - Google Chrome")]),
        live_urls: Some(live.iter().map(|u| u.to_string()).collect()),
        browser_windows: RefCell::new(vec![open_window(12, "chrome", "y")]),
        ..Default::default()
    };
    run(&d, payload, &fast());
    d
}

#[test]
fn a_running_browser_still_gets_another_page_of_a_web_app_that_is_already_open() {
    // `#/inbox` is open; `#/settings` of the same app is a different page.
    let payload = spa_payload(&[
        ("https://app.example/#/inbox", false),
        ("https://app.example/#/settings", false),
    ]);
    let d = spa_run(&payload, &["https://app.example#/inbox"]);
    assert_eq!(
        *d.browser_opens.borrow(),
        vec![vec!["https://app.example/#/settings".to_string()]]
    );
}

#[test]
fn a_saved_address_without_a_fragment_is_open_whatever_fragment_the_app_added() {
    let payload = spa_payload(&[("https://app.example/", false)]);
    let d = spa_run(&payload, &["https://app.example#/inbox"]);
    assert!(d.browser_opens.borrow().is_empty(), "{:?}", d.browser_opens);
}

#[test]
fn a_saved_fragment_is_not_open_when_only_the_bare_address_is() {
    let payload = spa_payload(&[("https://app.example/#/settings", false)]);
    let d = spa_run(&payload, &["https://app.example"]);
    assert_eq!(
        *d.browser_opens.borrow(),
        vec![vec!["https://app.example/#/settings".to_string()]]
    );
}

#[test]
fn a_page_saved_twice_asks_for_one_pin_and_one_group_slot() {
    use cf_browser::protocol::TabGroup;
    let mut window = saved_tabs_window("App - Google Chrome", &[]);
    let mut first = tab("https://app.example/#a");
    first.pinned = true;
    let mut second = tab("https://APP.example/#a");
    second.group = Some(TabGroup {
        title: "Work".into(),
        color: "blue".into(),
    });
    window.tabs = vec![first, second, tab("https://other.example/")];
    let payload = SnapshotPayload {
        applications: vec![browser_app(vec![window])],
        windows: vec![saved_window("chrome", "App - Google Chrome", r(0, 0, 900, 800), "M1")],
        ..Default::default()
    };
    let d = spa_run(&payload, &[]);
    // Opened once, as a pinned tab; the repeat's group is not asked for.
    assert_eq!(
        *d.pin_requests.borrow(),
        vec![("chrome".to_string(), vec!["https://app.example/#a".to_string()])]
    );
    assert!(d.group_requests.borrow().iter().all(Vec::is_empty));
}

#[test]
fn a_page_cut_by_the_tab_limit_is_not_asked_to_be_pinned() {
    // Two pinned pages of one app, but only one tab fits: the one that is cut
    // must not be asked for, or a later unrelated tab at that address would be
    // pinned by the extension.
    let payload = spa_payload(&[
        ("https://app.example/#a", true),
        ("https://app.example/#b", true),
    ]);
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![open_window(11, "chrome", "x")]),
        ..Default::default()
    };
    let opts = RestoreOptions {
        max_tabs_per_window: 1,
        ..fast()
    };
    let result = run(&d, &payload, &opts);
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.pin_requests.borrow(),
        vec![("chrome".to_string(), vec!["https://app.example/#a".to_string()])]
    );
}

#[test]
fn browser_with_extension_tabs_never_uses_plain_copy_launches() {
    // Closed browser with two saved windows and saved tabs: only
    // `open_browser_window` runs, never bare `launch` or `--new-window` copies.
    let closed = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(11, "chrome", "Drive - Google Chrome"),
            open_window(12, "chrome", "Docs - Google Chrome"),
        ]),
        ..Default::default()
    };
    let result = run(&closed, &chrome_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert!(closed.launched.borrow().is_empty());
    assert_eq!(closed.browser_opens.borrow().len(), 2);
    assert!(!result.steps[0].message.contains("tabs were not saved"));

    // Running browser with one window open and all saved tabs already open:
    // neither `launch` nor `open_browser_window` is called (never duplicates
    // tabs or triggers the no-extension copy path).
    let running = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Docs - Google Chrome")]),
        live_urls: Some(vec![
            "https://drive.google.com/drive/x".into(),
            "https://mail.google.com".into(),
            "https://docs.rs".into(),
        ]),
        ..Default::default()
    };
    let result = run(&running, &chrome_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::PartialSuccess, "{result:#?}");
    assert_eq!(result.steps[0].code, Some("FEWER_WINDOWS"));
    assert!(running.launched.borrow().is_empty());
    assert!(running.browser_opens.borrow().is_empty());
    assert!(!result.steps[0].message.contains("tabs were not saved"));
}

#[test]
fn finishing_early_keeps_a_running_browsers_window_and_opens_no_more() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "chrome", "Docs - Google Chrome")]),
        live_urls: Some(vec!["https://docs.rs".into()]),
        // The window asked for never appears.
        ..Default::default()
    };
    let finish = std::sync::Arc::new(FinishEarly::new(|_| {}));
    let opts = RestoreOptions {
        timeout: Duration::from_secs(30),
        offer_finish_after: Duration::from_millis(60),
        finish_early: Some(finish.clone()),
        ..fast()
    };
    let result = restore(&d, &chrome_payload(), &opts, &mut |m| {
        if m.starts_with("still waiting for") {
            finish.ask();
        }
    });
    assert_eq!(d.browser_opens.borrow().len(), 1, "no retry");
    assert!(
        d.placed.borrow().iter().any(|(h, ..)| *h == 1),
        "the window that was already open still goes into place"
    );
    let step = &result.steps[0];
    assert_eq!(step.status, RestoreStatus::PartialSuccess, "{step:#?}");
    assert!(step.message.contains("you finished"), "{}", step.message);
}
