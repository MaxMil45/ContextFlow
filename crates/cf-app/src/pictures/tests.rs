use super::*;
use cf_core::{CaptureStatus, Rect, SnapshotPayload};

fn window(app: &str, title: &str) -> WindowState {
    WindowState {
        application_id: app.into(),
        title: title.into(),
        window_class: None,
        monitor_id: None,
        rect: Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        },
        display_state: DisplayState::Normal,
        process_group: None,
    }
}

fn ids(n: usize) -> Vec<(isize, u32)> {
    (1..=n).map(|i| (i as isize * 10, 7)).collect()
}

struct Desk {
    _dir: tempfile::TempDir,
    db: Database,
    file: PathBuf,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("contextflow.db");
        Self {
            db: Database::open(&file).unwrap(),
            file,
            _dir: dir,
        }
    }

    fn save(&mut self, workspace: &str, windows: Vec<WindowState>) -> Snapshot {
        let ctx = match self.db.find_context(workspace) {
            Ok(ctx) => ctx,
            Err(_) => self.db.create_context(workspace, None).unwrap(),
        };
        let payload = SnapshotPayload {
            windows,
            ..Default::default()
        };
        (self.db)
            .create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap()
    }

    /// Pretend pictures of all its windows were taken.
    fn pictures(&self, saved: &Snapshot) {
        let ids = ids(saved.payload.windows.len());
        let all = jobs(&CaptureConfig::default(), &saved.payload.windows, &ids, &[]);
        let look = |j: &Job| Some([&[0xFF, 0xD8], j.title.as_bytes()].concat());
        write(&folder(&self.file), saved.id, all, Arc::new(look), WAIT).unwrap();
    }

    fn titles(&self, saved: &Snapshot) -> Option<Vec<(u32, String)>> {
        let read = read(&self.file, saved.id)?;
        let title = |b: Vec<u8>| String::from_utf8(b[2..].to_vec()).unwrap();
        Some(read.into_iter().map(|(i, b)| (i, title(b))).collect())
    }
}

#[test]
fn only_windows_that_may_be_shown_are_looked_at() {
    let rules = CaptureConfig {
        excluded_processes: vec!["Diary.exe".into()],
        excluded_title_patterns: vec!["payslip".into()],
        hidden_title_patterns: vec!["bank".into()],
        ..Default::default()
    };
    let mut windows = vec![
        window("notepad", "Plans"),
        window("diary", "Today"),
        window("notepad", "Payslip May"),
        window("chrome", HIDDEN_TITLE),
        window("chrome", "My Bank"),
        window(
            "msedge",
            "Trip and 2 more pages - [InPrivate] - Microsoft Edge",
        ),
        window("firefox", "Trip — Mozilla Firefox Private Browsing"),
        window("notepad", "Small"),
        window("chrome", "Incognito, by the extension"),
        window("notepad", "Kept, but closed"),
        window("notepad", "[InPrivate] in a text file"),
    ];
    windows[7].display_state = DisplayState::Minimized;
    let mut open = ids(windows.len());
    open[9] = (0, 0);
    let places = |w: &[WindowState], ids: &[(isize, u32)]| -> Vec<usize> {
        let jobs = jobs(&rules, w, ids, &[90]);
        jobs.iter().map(|j| j.index).collect()
    };
    assert_eq!(places(&windows, &open), [0, 10]);
    // Without knowing which window is which, none.
    assert!(places(&windows, &open[1..]).is_empty());
    // Very many: the top of the stack.
    let many = vec![window("notepad", "x"); 300];
    assert_eq!(places(&many, &ids(300)).len(), MOST_WINDOWS);
}

#[test]
fn a_program_that_hangs_costs_only_its_own_picture() {
    let windows: Vec<_> = (0..6).map(|i| window("notepad", &i.to_string())).collect();
    let all = jobs(&CaptureConfig::default(), &windows, &ids(6), &[]);
    let (hold, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let look = move |j: &Job| {
        if j.index == 1 {
            let _ = held.lock().unwrap().recv();
        }
        Some(vec![j.index as u8])
    };
    let began = Instant::now();
    let mut got = look_at_all(all, Arc::new(look), Duration::from_millis(200));
    assert!(began.elapsed() < Duration::from_secs(2));
    got.sort();
    let places: Vec<usize> = got.iter().map(|(i, _)| *i).collect();
    assert_eq!(places, [0, 2, 3, 4, 5]);
    drop(hold);
}

#[test]
fn one_colour_is_no_picture() {
    let picture = |marks: usize| {
        let mut rgb = vec![250; 100 * 100 * 3];
        rgb[..marks * 3].fill(0);
        WindowPicture {
            width: 100,
            height: 100,
            rgb,
        }
    };
    assert!(compressed(&picture(0)).is_none());
    assert!(compressed(&picture(99)).is_none());
    assert!(compressed(&picture(100))
        .unwrap()
        .starts_with(&[0xFF, 0xD8]));
    assert!(is_one_colour(&[]));
}

#[test]
fn only_the_newest_versions_and_the_pinned_one_keep_pictures() {
    let mut desk = Desk::new();
    let work: Vec<Snapshot> = (0..8)
        .map(|i| desk.save("Work", vec![window("notepad", &i.to_string())]))
        .collect();
    let other = desk.save("Other", vec![window("notepad", "o")]);
    desk.db
        .set_pinned_version(work[0].context_id, Some(1))
        .unwrap();
    for s in work.iter().chain([&other]) {
        desk.pictures(s);
    }
    let root = folder(&desk.file);
    fs::write(root.join("stray.jpg"), "x").unwrap();
    let writing = root.join(format!("{}{PARTIAL}", SnapshotId::new()));
    fs::create_dir(&writing).unwrap();
    tidy(&desk.db);
    let kept: Vec<bool> = work.iter().map(|s| desk.titles(s).is_some()).collect();
    assert_eq!(kept, [true, false, false, true, true, true, true, true]);
    assert_eq!(desk.titles(&other).unwrap(), [(0, "o".to_string())]);
    assert!(!root.join("stray.jpg").exists());
    assert!(writing.exists(), "another save may be writing it");

    // Left by a crash an hour ago.
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    let handle = {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_FLAG_BACKUP_SEMANTICS opens a folder.
        fs::OpenOptions::new()
            .write(true)
            .custom_flags(0x0200_0000)
            .open(&writing)
            .unwrap()
    };
    handle.set_modified(old).unwrap();
    drop(handle);
    desk.db.delete_snapshot(work[7].context_id, 8).unwrap();
    tidy(&desk.db);
    assert!(!writing.exists());
    assert!(desk.titles(&work[7]).is_none());

    // The workspace is deleted.
    crate::workspace::delete_workspace(&desk.db, &desk.file, "Work", false).unwrap();
    let left: Vec<_> = fs::read_dir(&root).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "only the other workspace's");

    delete_all(&desk.file).unwrap();
    assert!(!root.exists());
    delete_all(&desk.file).unwrap();
}

#[test]
fn an_edited_version_keeps_the_pictures_of_the_windows_it_still_has() {
    let mut desk = Desk::new();
    let (a, b, c) = (
        window("notepad", "a"),
        window("chess", "b"),
        window("notepad", "c"),
    );
    let first = desk.save("Work", vec![a.clone(), b, c.clone(), a.clone()]);
    let second = desk.save("Work", vec![a.clone(), c, a]);
    // Nothing was taken: nothing is made.
    carry_over(&desk.db, &first, &second);
    assert!(desk.titles(&second).is_none());
    desk.pictures(&first);
    carry_over(&desk.db, &first, &second);
    let title = |i: u32, t: &str| (i, t.to_string());
    assert_eq!(
        desk.titles(&second).unwrap(),
        [title(0, "a"), title(1, "c"), title(2, "a")]
    );
}

#[test]
fn turned_off_while_pictures_are_taken_leaves_none() {
    let mut desk = Desk::new();
    let saved = desk.save("Work", vec![window("notepad", "a")]);
    let root = folder(&desk.file);
    let gone = root.clone();
    let look = move |_: &Job| {
        fs::remove_dir_all(&gone).unwrap();
        Some(vec![0xFF, 0xD8])
    };
    let all = jobs(
        &CaptureConfig::default(),
        &saved.payload.windows,
        &ids(1),
        &[],
    );
    assert!(write(&root, saved.id, all, Arc::new(look), WAIT).is_err());
    assert!(!root.exists());
}

#[test]
fn nothing_is_taken_while_they_are_off() {
    let mut desk = Desk::new();
    let saved = desk.save("Work", vec![window("notepad", "a")]);
    let mut cfg = Config::default();
    cfg.capture.window_pictures = false;
    take(&desk.db, &cfg, &saved, &ids(1), &[]);
    assert!(!folder(&desk.file).exists());
    // On, with a window that isn't there: taken, and there is none.
    cfg.capture.window_pictures = true;
    take(&desk.db, &cfg, &saved, &[(0, 0)], &[]);
    assert_eq!(desk.titles(&saved).unwrap(), []);
}

#[test]
fn damaged_and_foreign_files_are_not_shown() {
    let mut desk = Desk::new();
    let saved = desk.save("Work", vec![window("notepad", "a")]);
    assert!(read(&desk.file, saved.id).is_none());
    desk.pictures(&saved);
    let own = folder(&desk.file).join(saved.id.to_string());
    fs::write(own.join("1.jpg"), "not a picture").unwrap();
    fs::write(own.join("x.jpg"), [0xFF, 0xD8]).unwrap();
    fs::write(own.join("2.jpg"), vec![0xFF; MOST_BYTES as usize + 1]).unwrap();
    fs::create_dir(own.join("3.jpg")).unwrap();
    assert_eq!(desk.titles(&saved).unwrap(), [(0, "a".to_string())]);
}

#[test]
fn two_databases_in_one_place_have_their_own_pictures() {
    let of = |name: &str| folder(&Path::new("x").join(name));
    assert_eq!(of("ContextFlow.db"), Path::new("x").join("pictures"));
    assert_eq!(of("test.db"), Path::new("x").join("pictures-test.db"));
}
