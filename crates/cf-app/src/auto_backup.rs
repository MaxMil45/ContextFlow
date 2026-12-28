//! Automatic backups: a copy of the saved data, made by the desktop app at most
//! once a day and only when something changed. The newest [`KEEP`] stay.
//!
//! They live in a folder of their own next to the database, never in a backup
//! folder the user chose, which may be synced to the cloud. Only files with
//! exactly the name this module gives them are ever removed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::NaiveDateTime;

use cf_storage::Database;

use crate::maintenance::backup_verified;

/// How many automatic backups are kept.
pub const KEEP: usize = 7;

const NAME: &str = "contextflow-auto-%Y%m%d-%H%M%S.db";

/// Where the automatic backups of the database at `db` are.
///
/// A database with another name than the usual one has a folder of its own, so
/// two in the same place never count or remove each other's backups.
pub fn folder(db: &Path) -> PathBuf {
    let own = match db.file_name() {
        Some(name) if !name.eq_ignore_ascii_case("contextflow.db") => {
            let mut own = OsString::from("automatic-");
            own.push(name);
            own
        }
        _ => "automatic".into(),
    };
    db.with_file_name("backups").join(own)
}

/// Where 0.4.0 kept the automatic backups of every database in that place,
/// whatever its name.
pub fn folder_of_0_4_0(db: &Path) -> PathBuf {
    db.with_file_name("backups").join("automatic")
}

/// The folder whose automatic backups to show and offer for `db`: its own, or
/// 0.4.0's while its own has none.
pub fn folder_to_offer(db: &Path) -> PathBuf {
    let (own, old) = (folder(db), folder_of_0_4_0(db));
    if last_made(&own).is_none() && last_made(&old).is_some() {
        old
    } else {
        own
    }
}

/// After an update from 0.4.0, make the folder it used this database's own, so
/// the backups in it stay in the list and count towards the newest [`KEEP`].
///
/// With another database beside this one nobody can tell whose they are. Then
/// they stay where they are, and [`folder_to_offer`] still finds them.
pub fn take_over_from_0_4_0(db: &Path) -> std::io::Result<()> {
    let (own, old) = (folder(db), folder_of_0_4_0(db));
    if own == old || own.exists() || last_made(&old).is_none() {
        return Ok(());
    }
    let is_another = |path: &Path| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("db"))
            && !(path.file_name().zip(db.file_name()))
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    let beside = std::fs::read_dir(db.parent().unwrap_or(db))?;
    if beside.flatten().any(|e| is_another(&e.path())) {
        return Ok(());
    }
    std::fs::rename(old, own)
}

/// When the newest automatic backup in `folder` was made, in local time.
pub fn last_made(folder: &Path) -> Option<NaiveDateTime> {
    made(folder).last().map(|(at, _)| *at)
}

/// The automatic backups in `folder`, oldest first.
fn made(folder: &Path) -> Vec<(NaiveDateTime, PathBuf)> {
    let mut made: Vec<_> = files(folder)
        .filter_map(|(name, path)| Some((made_at(&name)?, path)))
        .collect();
    made.sort();
    made
}

/// The files (no folders or links) in `folder`.
fn files(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
}

/// When the automatic backup called `name` was made; `None` for any other file.
fn made_at(name: &str) -> Option<NaiveDateTime> {
    let at = NaiveDateTime::parse_from_str(name, NAME).ok()?;
    // Reading a date is lenient, so it must also be written exactly like this.
    (at.format(NAME).to_string() == name).then_some(at)
}

/// Remove copies that were cut short, for example by Windows shutting down.
fn clear_unfinished(folder: &Path) {
    for (name, path) in files(folder) {
        // `.<name of the backup>.<random>.tmp`, as `Database::backup_to` names them.
        let of = (name.strip_prefix('.'))
            .and_then(|n| n.strip_suffix(".tmp"))
            .and_then(|n| n.rsplit_once('.'));
        if of.is_some_and(|(backup, _)| made_at(backup).is_some()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Back up the database at `db` if today has no automatic backup yet and
/// something changed since the last one. Returns the new file, or `None` when
/// none was needed. `now` is local time.
///
/// Older ones are removed only after the new one is written and checked.
pub fn run(db: &Path, now: NaiveDateTime) -> Result<Option<PathBuf>> {
    // Opening a missing database would create one.
    if !db.exists() {
        return Ok(None);
    }
    let dir = folder(db);
    let earlier = made(&dir);
    if earlier.iter().any(|(at, _)| at.date() == now.date()) {
        return Ok(None);
    }
    let db = Database::open_existing(db)?;
    // Data that is gone must not push out the copies that still have it.
    if db.list_contexts(true)?.is_empty() {
        return Ok(None);
    }
    if let Some((_, newest)) = earlier.last() {
        // One that can't be read is no backup: make a new one.
        if db.same_content(newest).unwrap_or(false) {
            return Ok(None);
        }
    }
    clear_unfinished(&dir);
    let dest = dir.join(now.format(NAME).to_string());
    if let Err(e) = backup_verified(&db, &dest) {
        // Today has no file of ours (see above), so this can only be the bad one.
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    let extra = (earlier.len() + 1).saturating_sub(KEEP);
    for (_, old) in &earlier[..extra] {
        if let Err(e) = std::fs::remove_file(old) {
            tracing::warn!("could not remove an old automatic backup: {e}");
        }
    }
    Ok(Some(dest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Days, NaiveDate};

    struct Desk {
        _dir: tempfile::TempDir,
        db: PathBuf,
    }

    fn day(n: u64) -> NaiveDateTime {
        let first = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        (first + Days::new(n)).and_hms_opt(9, 30, 0).unwrap()
    }

    impl Desk {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let desk = Self {
                db: dir.path().join("contextflow.db"),
                _dir: dir,
            };
            desk.change("Work");
            desk
        }

        /// Something worth backing up.
        fn change(&self, name: &str) {
            let db = Database::open(&self.db).unwrap();
            db.create_context(name, None).unwrap();
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(folder(&self.db))
                .into_iter()
                .flatten()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn one_a_day_and_only_when_something_changed() {
        let desk = Desk::new();
        // As the running app has it: open, with changes not yet in the main file.
        let open = Database::open(&desk.db).unwrap();
        let first = run(&desk.db, day(0)).unwrap().expect("the first one");
        assert_eq!(desk.files(), ["contextflow-auto-20260301-093000.db"]);
        assert_eq!(last_made(&folder(&desk.db)), Some(day(0)));

        open.create_context("Uni", None).unwrap();
        let later = day(0) + chrono::TimeDelta::hours(14);
        assert_eq!(run(&desk.db, later).unwrap(), None, "one a day");

        let second = run(&desk.db, day(1)).unwrap().expect("Uni is new");
        assert_eq!(run(&desk.db, day(2)).unwrap(), None, "nothing changed");
        // Starting ContextFlow marks its session; that is no change.
        open.set_state_value("session_open", Some("x")).unwrap();
        assert_eq!(run(&desk.db, day(3)).unwrap(), None);
        assert_eq!(last_made(&folder(&desk.db)), Some(day(1)));

        let names = |f: &Path| {
            Database::open(f)
                .unwrap()
                .list_contexts(true)
                .unwrap()
                .len()
        };
        assert_eq!((names(&first), names(&second)), (1, 2));
    }

    #[test]
    fn the_newest_seven_stay_and_nothing_else_is_touched() {
        let desk = Desk::new();
        let dir = folder(&desk.db);
        std::fs::create_dir_all(dir.join("contextflow-auto-20200101-000000.db")).unwrap();
        let theirs = [
            "contextflow-20200101-000000.db",
            "contextflow-auto-20200101-000000 - Copy.db",
            "contextflow-auto-20200101-0000.db",
            "contextflow-auto-20209901-000000.db",
            "contextflow-before-restore-20200101-000000-000.db",
            "my contextflow-auto-20200101-000000.db",
        ];
        for name in theirs {
            std::fs::write(dir.join(name), "theirs").unwrap();
        }
        let manual = dir.with_file_name("contextflow-auto-20200101-000000.db");
        std::fs::write(&manual, "in the backups folder").unwrap();

        for n in 0..10 {
            desk.change(&format!("W{n}"));
            run(&desk.db, day(n)).unwrap().unwrap();
        }
        let ours: Vec<NaiveDateTime> = made(&dir).into_iter().map(|(at, _)| at).collect();
        assert_eq!(ours, (3..10).map(day).collect::<Vec<_>>());
        for name in theirs {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"theirs", "{name}");
        }
        assert!(manual.exists());
        assert_eq!(desk.files().len(), KEEP + theirs.len() + 1);
    }

    #[test]
    fn two_databases_in_one_folder_keep_their_own_backups() {
        let desk = Desk::new();
        let other = desk.db.with_file_name("test.db");
        run(&desk.db, day(0)).unwrap().unwrap();
        for n in 0..9 {
            let db = Database::open(&other).unwrap();
            db.create_context(&format!("T{n}"), None).unwrap();
            drop(db);
            // The other one's copy of today must not count as this one's.
            assert!(run(&other, day(n)).unwrap().is_some(), "day {n}");
        }
        assert_eq!(desk.files(), ["contextflow-auto-20260301-093000.db"]);
        assert_eq!(made(&folder(&other)).len(), KEEP);
        // Windows does not care about capitals in a file name.
        let capitals = desk.db.with_file_name("ContextFlow.DB");
        assert_eq!(folder(&capitals), folder(&desk.db));
    }

    /// 0.4.0 kept them all in `automatic`, whatever the database was called.
    #[test]
    fn backups_0_4_0_made_for_a_renamed_database_are_still_there() {
        let mut desk = Desk::new();
        let usual = desk.db.clone();
        for n in 0..KEEP as u64 {
            desk.change(&format!("W{n}"));
            run(&usual, day(n)).unwrap().unwrap();
        }
        let old = folder_of_0_4_0(&usual);
        desk.db = usual.with_file_name("my-desk.db");
        std::fs::copy(&usual, &desk.db).unwrap();

        // Beside another database they could be either's: only offered.
        take_over_from_0_4_0(&desk.db).unwrap();
        assert!(!folder(&desk.db).exists());
        assert_eq!(folder_to_offer(&desk.db), old);
        assert_eq!(last_made(&old), Some(day(6)));

        // Alone, even when the data itself is damaged, they are its own.
        std::fs::remove_file(&usual).unwrap();
        let good = std::fs::read(&desk.db).unwrap();
        std::fs::write(&desk.db, "damaged").unwrap();
        take_over_from_0_4_0(&desk.db).unwrap();
        assert!(!old.exists());
        assert_eq!(folder_to_offer(&desk.db), folder(&desk.db));
        assert_eq!(desk.files().len(), KEEP);

        // The next one pushes out the oldest, and nothing is taken over again.
        std::fs::write(&desk.db, good).unwrap();
        desk.change("New");
        run(&desk.db, day(9)).unwrap().unwrap();
        assert_eq!(made(&folder(&desk.db)).len(), KEEP);
        take_over_from_0_4_0(&desk.db).unwrap();
        assert_eq!(last_made(&folder_to_offer(&desk.db)), Some(day(9)));
    }

    #[test]
    fn a_failed_backup_is_an_error_and_removes_nothing() {
        let desk = Desk::new();
        for n in 0..7 {
            desk.change(&format!("W{n}"));
            run(&desk.db, day(n)).unwrap().unwrap();
        }
        let before = desk.files();
        std::fs::remove_file(desk.db.with_file_name("contextflow.db-wal")).ok();
        std::fs::write(&desk.db, "damaged ".repeat(2000)).unwrap();
        assert!(run(&desk.db, day(8)).is_err());
        assert_eq!(desk.files(), before);
        assert_eq!(last_made(&folder(&desk.db)), Some(day(6)));
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_an_error() {
        let desk = Desk::new();
        std::fs::write(desk.db.with_file_name("backups"), "a file").unwrap();
        assert!(run(&desk.db, day(0)).is_err());
        assert_eq!(last_made(&folder(&desk.db)), None);
    }

    #[test]
    fn missing_or_empty_data_is_never_backed_up_over_the_good_copies() {
        let desk = Desk::new();
        run(&desk.db, day(0)).unwrap().unwrap();
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(desk.db.with_file_name(format!("contextflow.db{ext}")));
        }
        assert_eq!(run(&desk.db, day(1)).unwrap(), None);
        assert!(!desk.db.exists(), "looking must not create one");
        Database::open(&desk.db).unwrap();
        assert_eq!(run(&desk.db, day(1)).unwrap(), None);
        assert_eq!(desk.files().len(), 1);
    }

    #[test]
    fn a_damaged_last_backup_is_replaced_and_leftovers_are_cleared() {
        let desk = Desk::new();
        let file = run(&desk.db, day(0)).unwrap().unwrap();
        std::fs::write(&file, "damaged").unwrap();
        let cut_short = folder(&desk.db).join(".contextflow-auto-20260301-093000.db.1a2b.tmp");
        std::fs::write(&cut_short, "half").unwrap();
        assert!(run(&desk.db, day(1)).unwrap().is_some());
        assert!(!cut_short.exists());
    }

    /// With the clock set back, a copy "from the future" stays the newest.
    /// The one just made must not be the one removed.
    #[test]
    fn the_one_just_made_is_never_removed() {
        let desk = Desk::new();
        for n in 20..27 {
            desk.change(&format!("W{n}"));
            run(&desk.db, day(n)).unwrap().unwrap();
        }
        desk.change("Now");
        assert!(run(&desk.db, day(1)).unwrap().unwrap().exists());
        assert_eq!(made(&folder(&desk.db)).len(), KEEP);
    }
}
