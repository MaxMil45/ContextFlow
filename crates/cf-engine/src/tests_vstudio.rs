// Visual Studio solution restore tests. Included at the end of tests.rs, so they
// share its helpers (`Fake`, `app`, `r`, `monitor`, `open_window`, ...).

use cf_detect::{State as VisualStudioState, Window as VsWindow};

const SLN: &str = r"C:\work\CorpusAudit\CorpusAudit.sln";
const FOLDER: &str = r"C:\work\Notes";
const SLN_TITLE: &str = "CorpusAudit - README.md - Microsoft Visual Studio";
const FOLDER_TITLE: &str = "Notes - Microsoft Visual Studio";

fn studio_app(windows: Vec<VsWindow>) -> ApplicationState {
    let mut a = app("devenv");
    a.adapter_id = Some("visualstudio".into());
    a.adapter_state = VisualStudioState {
        schema_version: 1,
        windows,
    }
    .to_value();
    a
}

fn studio_window(title: &str, name: &str, path: Option<&str>) -> VsWindow {
    VsWindow {
        window_title: title.into(),
        name: Some(name.into()),
        path: path.map(String::from),
        tabs: Vec::new(),
    }
}

fn studio_payload() -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![studio_app(vec![
            studio_window(SLN_TITLE, "CorpusAudit", Some(SLN)),
            studio_window(FOLDER_TITLE, "Notes", Some(FOLDER)),
        ])],
        windows: vec![
            saved_window("devenv", SLN_TITLE, r(0, 0, 1200, 900), "M1"),
            saved_window("devenv", FOLDER_TITLE, r(1200, 0, 700, 900), "M1"),
        ],
        ..Default::default()
    }
}

#[test]
fn closed_visual_studio_reopens_each_solution_in_place() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![
            open_window(21, "devenv", "x"),
            open_window(22, "devenv", "y"),
        ]),
        ..Default::default()
    };
    let result = run(&d, &studio_payload(), &fast());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.app_window_opens.borrow(),
        vec![vec![SLN.to_string()], vec![FOLDER.to_string()]],
        "devenv.exe <path> for each saved window"
    );
    let placed = d.placed.borrow();
    assert!(placed.contains(&(21, r(0, 0, 1200, 900), DisplayState::Normal)));
    assert!(placed.contains(&(22, r(1200, 0, 700, 900), DisplayState::Normal)));
    assert!(
        result.steps[0].message.contains("solution(s) or folder(s)"),
        "{}",
        result.steps[0].message
    );
}

#[test]
fn running_visual_studio_only_opens_what_is_not_open() {
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        // The solution is already open (its document changed since: still the same solution).
        open: RefCell::new(vec![open_window(1, "devenv", "CorpusAudit - Program.cs - Microsoft Visual Studio")]),
        browser_windows: RefCell::new(vec![open_window(2, "devenv", "Notes")]),
        ..Default::default()
    };
    run(&d, &studio_payload(), &fast());
    assert_eq!(*d.app_window_opens.borrow(), vec![vec![FOLDER.to_string()]]);
}

#[test]
fn unsafe_saved_paths_are_never_put_on_a_command_line() {
    let payload = SnapshotPayload {
        applications: vec![studio_app(vec![studio_window(SLN_TITLE, "CorpusAudit", Some("--evil"))])],
        windows: vec![saved_window("devenv", SLN_TITLE, r(0, 0, 900, 800), "M1")],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        ..Default::default()
    };
    run(&d, &payload, &fast());
    assert!(d.app_window_opens.borrow().is_empty());
}

// File Explorer folders use the same restore path. Explorer is always running
// (it is also the Windows shell), so only folders without a window are opened.
#[test]
fn explorer_opens_only_the_folders_that_are_not_open() {
    use cf_detect::{State as ExplorerState, Window as FolderWindow};
    let folder = |title: &str, name: &str, path: &str| FolderWindow {
        window_title: title.into(),
        name: Some(name.into()),
        path: Some(path.into()),
        tabs: Vec::new(),
    };
    let mut a = app("explorer");
    a.adapter_id = Some("explorer".into());
    a.adapter_state = ExplorerState {
        schema_version: 1,
        windows: vec![
            folder("Local - File Explorer", "Local", r"C:\Users\me\AppData\Local"),
            folder("Downloads - File Explorer", "Downloads", r"C:\Users\me\Downloads"),
        ],
    }
    .to_value();
    let payload = SnapshotPayload {
        applications: vec![a],
        windows: vec![
            saved_window("explorer", "Local - File Explorer", r(0, 0, 900, 700), "M1"),
            saved_window("explorer", "Downloads - File Explorer", r(900, 0, 900, 700), "M1"),
        ],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(1, "explorer", "Local - File Explorer")]),
        browser_windows: RefCell::new(vec![open_window(2, "explorer", "Downloads")]),
        ..Default::default()
    };
    run(&d, &payload, &fast());
    assert_eq!(
        *d.app_window_opens.borrow(),
        vec![vec![r"C:\Users\me\Downloads".to_string()]]
    );
    let placed = d.placed.borrow();
    assert!(placed.contains(&(2, r(900, 0, 900, 700), DisplayState::Normal)));
}

/// Two Explorer windows with the same name that were dragged across each other
/// go back to their own places. One that shows another folder by now isn't the
/// saved one any more: it is matched as before.
#[test]
fn a_known_explorer_window_goes_back_only_while_it_shows_the_same_folder() {
    use cf_detect::{State as ExplorerState, Window as FolderWindow};
    let (left, right) = (r(0, 0, 900, 700), r(900, 0, 900, 700));
    let folder = |path: &str| FolderWindow {
        window_title: "Docs".into(),
        name: Some("Docs".into()),
        path: Some(path.into()),
        tabs: Vec::new(),
    };
    let mut a = app("explorer");
    a.adapter_id = Some("explorer".into());
    a.adapter_state = ExplorerState {
        schema_version: 1,
        windows: vec![folder(r"C:\A\Docs"), folder(r"C:\B\Docs")],
    }
    .to_value();
    let payload = SnapshotPayload {
        applications: vec![a],
        windows: vec![
            saved_window("explorer", "Docs", left, "M1"),
            saved_window("explorer", "Docs", right, "M1"),
        ],
        ..Default::default()
    };
    let at = |hwnd, title: &str, rect| cf_windows::DiscoveredWindow {
        rect,
        ..open_window(hwnd, "explorer", title)
    };
    let known = RestoreOptions {
        same_windows: vec![(0, 1), (1, 2)],
        ..fast()
    };
    let end = |first: &str| {
        let d = Fake {
            monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
            open: RefCell::new(vec![at(1, first, right), at(2, "Docs", left)]),
            place_moves: true,
            ..Default::default()
        };
        run(&d, &payload, &known);
        assert!(d.app_window_opens.borrow().is_empty());
        let open = d.open.borrow();
        (open[0].rect, open[1].rect)
    };
    assert_eq!(end("Docs"), (left, right));
    // Window 2 is known, so window 1 gets the place that is left.
    assert_eq!(end("Music"), (left, right));
}
