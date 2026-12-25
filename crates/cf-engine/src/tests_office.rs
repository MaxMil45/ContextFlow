// Microsoft Office (Word, Excel, PowerPoint) document restore tests.
// Included at the end of tests.rs, sharing its Fake desktop and helpers.

use cf_detect::{State as OfficeState, Window as OfficeWindow};

const WORD_A: &str = r"C:\Users\alice\My Docs\O'Brien's Plan (2026).docx";
const WORD_B: &str = r"C:\Users\alice\My Docs\Résumé d'été — “Final”.docx";
const WORD_A_TITLE: &str = "O'Brien's Plan (2026).docx - Word";
const WORD_B_TITLE: &str = "Résumé d'été — “Final”.docx - Word";

fn office_window(title: &str, name: &str, path: Option<&str>) -> OfficeWindow {
    OfficeWindow {
        window_title: title.into(),
        name: Some(name.into()),
        path: path.map(String::from),
        tabs: Vec::new(),
    }
}

fn office_app(app_id: &str, adapter_id: &str, windows: Vec<OfficeWindow>) -> ApplicationState {
    let mut a = app(app_id);
    a.adapter_id = Some(adapter_id.into());
    a.adapter_state = OfficeState {
        schema_version: 1,
        windows,
    }
    .to_value();
    a
}

fn office_opts() -> RestoreOptions {
    RestoreOptions {
        office_documents: true,
        ..fast()
    }
}

fn two_word_docs_payload() -> SnapshotPayload {
    SnapshotPayload {
        applications: vec![office_app(
            "winword",
            cf_detect::WORD,
            vec![
                office_window(WORD_A_TITLE, "O'Brien's Plan (2026).docx", Some(WORD_A)),
                office_window(WORD_B_TITLE, "Résumé d'été — “Final”.docx", Some(WORD_B)),
            ],
        )],
        windows: vec![
            saved_window("winword", WORD_A_TITLE, r(0, 0, 900, 800), "M1"),
            saved_window("winword", WORD_B_TITLE, r(960, 0, 900, 800), "M1"),
        ],
        ..Default::default()
    }
}

#[test]
fn office_setting_off_behaves_identically_to_plain_app_launch() {
    // Even if a snapshot carries Office adapter state, when `office_documents`
    // is false (the default), restore launches the bare app with no document args.
    assert!(!RestoreOptions::default().office_documents);
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![(
            "winword".into(),
            vec![open_window(1, "winword", "Word")],
        )],
        ..Default::default()
    };
    let result = run(&d, &two_word_docs_payload(), &fast());
    assert_eq!(*d.launched.borrow(), vec!["winword".to_string()]);
    assert!(
        d.app_window_opens.borrow().is_empty(),
        "no document paths may be passed when setting is off"
    );
    assert_eq!(result.steps[0].application_id, "winword");
}

#[test]
fn office_reopens_two_documents_with_spaces_quotes_and_non_ascii_in_place() {
    // A transient MsoSplash window appears shortly after cold launch, before
    // the real document window: Office splash screens must never be claimed or
    // placed as document windows.
    let mut splash = open_window(99, "winword", "Opening - Word");
    splash.class_name = "MsoSplash".into();

    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        appear_after: Some(Duration::from_millis(30)),
        late: RefCell::new(vec![(
            std::time::Instant::now() + Duration::from_millis(10),
            splash,
        )]),
        browser_windows: RefCell::new(vec![
            open_window(11, "winword", WORD_A_TITLE),
            open_window(12, "winword", WORD_B_TITLE),
        ]),
        ..Default::default()
    };
    let result = run(&d, &two_word_docs_payload(), &office_opts());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    // Each document path is passed verbatim as a single separate argument.
    assert_eq!(
        *d.app_window_opens.borrow(),
        vec![vec![WORD_A.to_string()], vec![WORD_B.to_string()]]
    );
    let placed = d.placed.borrow();
    assert!(placed.contains(&(11, r(0, 0, 900, 800), DisplayState::Normal)));
    assert!(placed.contains(&(12, r(960, 0, 900, 800), DisplayState::Normal)));
    assert!(
        !placed.iter().any(|(h, ..)| *h == 99),
        "MsoSplash must never be claimed or placed"
    );
    assert!(
        result.steps[0]
            .message
            .contains("2 document(s) opened in 2 window(s)"),
        "{}",
        result.steps[0].message
    );
    assert!(d.launched.borrow().is_empty());
}

#[test]
fn office_does_not_open_already_open_document_twice() {
    // Document A is already open (even with hidden extension + status tag in its
    // live title); Document B is not open yet.
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![open_window(
            1,
            "winword",
            "O'Brien's Plan (2026) - Saved - Word",
        )]),
        browser_windows: RefCell::new(vec![open_window(2, "winword", WORD_B_TITLE)]),
        ..Default::default()
    };
    let result = run(&d, &two_word_docs_payload(), &office_opts());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(*d.app_window_opens.borrow(), vec![vec![WORD_B.to_string()]]);
    assert!(
        result.steps[0]
            .message
            .contains("added 1 missing document(s) in 1 new window(s)"),
        "{}",
        result.steps[0].message
    );

    // When both documents are already open, nothing is launched at all.
    let d2 = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        open: RefCell::new(vec![
            open_window(1, "winword", WORD_A_TITLE),
            open_window(2, "winword", WORD_B_TITLE),
        ]),
        ..Default::default()
    };
    let r2 = run(&d2, &two_word_docs_payload(), &office_opts());
    assert_eq!(r2.overall, RestoreStatus::Success, "{r2:#?}");
    assert!(d2.app_window_opens.borrow().is_empty());
    assert!(d2.launched.borrow().is_empty());
}

#[test]
fn office_missing_document_at_restore_falls_back_and_reports_plainly() {
    let missing_doc = r"C:\Work\Deleted.xlsx";
    let p = SnapshotPayload {
        applications: vec![office_app(
            "excel",
            cf_detect::EXCEL,
            vec![office_window(
                "Deleted.xlsx - Excel",
                "Deleted.xlsx",
                Some(missing_doc),
            )],
        )],
        windows: vec![saved_window(
            "excel",
            "Deleted.xlsx - Excel",
            r(0, 0, 800, 600),
            "M1",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_files: HashSet::from([missing_doc.to_string()]),
        on_launch: vec![("excel".into(), vec![open_window(1, "excel", "Excel")])],
        ..Default::default()
    };
    let result = run(&d, &p, &office_opts());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.launched.borrow(),
        vec!["excel".to_string()],
        "falls back to bare Excel launch"
    );
    assert!(d.app_window_opens.borrow().is_empty());
    assert!(
        result.steps[0]
            .message
            .contains("a saved document no longer exists and was skipped"),
        "{}",
        result.steps[0].message
    );
}

#[test]
fn office_unsafe_or_duplicate_saved_paths_are_rejected_or_deduplicated() {
    let good = r"C:\Work\Deck.pptx";
    let p = SnapshotPayload {
        applications: vec![office_app(
            "powerpnt",
            cf_detect::POWERPOINT,
            vec![
                office_window("Bad.pptx - PowerPoint", "Bad.pptx", Some("/mEvilMacro")),
                office_window(
                    "Net.pptx - PowerPoint",
                    "Net.pptx",
                    Some(r"\\attacker\share\Net.pptx"),
                ),
                office_window(
                    "Cloud.pptx - PowerPoint",
                    "Cloud.pptx",
                    Some("https://d.docs.live.net/abc/Cloud.pptx"),
                ),
                office_window("Deck.pptx - PowerPoint", "Deck.pptx", Some(good)),
                // Duplicate entry for the exact same file must not be opened twice.
                office_window("Deck.pptx - PowerPoint", "Deck.pptx", Some(good)),
            ],
        )],
        windows: vec![saved_window(
            "powerpnt",
            "Deck.pptx - PowerPoint",
            r(0, 0, 1000, 700),
            "M1",
        )],
        ..Default::default()
    };
    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        browser_windows: RefCell::new(vec![open_window(1, "powerpnt", "Deck.pptx - PowerPoint")]),
        ..Default::default()
    };
    let result = run(&d, &p, &office_opts());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(
        *d.app_window_opens.borrow(),
        vec![vec![good.to_string()]],
        "only the one safe path is opened, once"
    );
    assert!(
        result.steps[0]
            .message
            .contains("a saved document was not safe to open and was skipped"),
        "{}",
        result.steps[0].message
    );
}

#[test]
fn old_office_snapshot_without_adapter_fields_still_loads_and_restores() {
    // JSON snapshot captured before Office adapter existed (no adapter_id / adapter_state).
    let old_json = serde_json::json!({
        "schema_version": 1,
        "applications": [{
            "application_id": "winword",
            "executable_path": "C:\\Apps\\winword.exe"
        }],
        "windows": [{
            "application_id": "winword",
            "title": "Legacy.docx - Word",
            "rect": { "x": 10, "y": 20, "width": 800, "height": 600 },
            "display_state": "normal"
        }]
    });
    let payload: SnapshotPayload = serde_json::from_value(old_json).unwrap();
    assert_eq!(payload.applications[0].adapter_id, None);
    assert_eq!(payload.applications[0].adapter_state, serde_json::Value::Null);

    let d = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![(
            "winword".into(),
            vec![open_window(1, "winword", "Word")],
        )],
        ..Default::default()
    };
    let result = run(&d, &payload, &office_opts());
    assert_eq!(result.overall, RestoreStatus::Success, "{result:#?}");
    assert_eq!(*d.launched.borrow(), vec!["winword".to_string()]);
    assert!(d.app_window_opens.borrow().is_empty());
}

#[test]
fn libreoffice_reopens_missing_documents_skips_open_and_respects_setting() {
    let odt = r"C:\Users\alice\O'Brien's Plan.odt";
    let ods = r"C:\Users\alice\Budget.ods";
    let missing = r"C:\Users\alice\Gone.odp";
    let odt_title = "O'Brien's Plan.odt - LibreOffice Writer";
    let ods_title = "Budget.ods - LibreOffice Calc";
    let missing_title = "Gone.odp - LibreOffice Impress";

    let p = SnapshotPayload {
        applications: vec![office_app(
            "soffice",
            cf_detect::LIBREOFFICE,
            vec![
                office_window(odt_title, "O'Brien's Plan.odt", Some(odt)),
                office_window(ods_title, "Budget.ods", Some(ods)),
                office_window(missing_title, "Gone.odp", Some(missing)),
                office_window("Bad.odt - LibreOffice Writer", "Bad.odt", Some("macro:///Std.M.F()")),
            ],
        )],
        windows: vec![
            saved_window("soffice", odt_title, r(0, 0, 900, 800), "M1"),
            saved_window("soffice", ods_title, r(960, 0, 900, 800), "M1"),
            saved_window("soffice", missing_title, r(0, 0, 800, 600), "M1"),
        ],
        ..Default::default()
    };

    // Setting off: launches bare app with no document arguments.
    let d_off = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        on_launch: vec![("soffice".into(), vec![open_window(1, "soffice", "LibreOffice")])],
        ..Default::default()
    };
    let r_off = run(&d_off, &p, &fast());
    assert_eq!(r_off.steps[0].code.as_deref(), Some("FEWER_WINDOWS"), "{r_off:#?}");
    assert_eq!(*d_off.launched.borrow(), vec!["soffice".to_string()]);
    assert!(d_off.app_window_opens.borrow().is_empty());

    // Setting on: skips already-open Writer doc (with hidden extension + read-only tag),
    // opens Calc doc once, skips missing Impress doc and unsafe macro URI with plain notes.
    let d_on = Fake {
        monitors: vec![monitor("M1", true, r(0, 0, 1920, 1080))],
        missing_files: HashSet::from([missing.to_string()]),
        open: RefCell::new(vec![open_window(
            1,
            "soffice",
            "O'Brien's Plan (read-only) - LibreOffice Writer",
        )]),
        browser_windows: RefCell::new(vec![open_window(2, "soffice", ods_title)]),
        ..Default::default()
    };
    let r_on = run(&d_on, &p, &office_opts());
    assert_eq!(*d_on.app_window_opens.borrow(), vec![vec![ods.to_string()]]);
    assert!(
        r_on.steps[0]
            .message
            .contains("a saved document no longer exists and was skipped"),
        "{}",
        r_on.steps[0].message
    );
    assert!(
        r_on.steps[0]
            .message
            .contains("a saved document was not safe to open and was skipped"),
        "{}",
        r_on.steps[0].message
    );
}
