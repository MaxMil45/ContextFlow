//! Small pictures of the saved windows, for the drawing of how a workspace
//! looked. Off until the person turns them on (`capture.window_pictures`).
//!
//! They are files beside the database, `pictures\<version id>\<window>.jpg`,
//! where `<window>` is its place in the version's windows. They are in no
//! export, backup, log or diagnostics file. A version has a folder once
//! pictures were taken for it, also when no window gave one.
//!
//! A picture is only taken of a window saved in that version, never of one
//! whose title is hidden, one that may be private, or one that asked Windows
//! not to be captured. Everything is decided before anything is written, and
//! checked again with the title the window has just after its picture was
//! taken. Nothing here ever makes a save fail or wait long.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};

use cf_config::{CaptureConfig, Config};
use cf_core::{DisplayState, Snapshot, SnapshotId, WindowState, HIDDEN_TITLE};
use cf_storage::Database;
use cf_windows::WindowPicture;

use crate::capture::CaptureResult;

/// Versions of each workspace that keep their pictures: the newest ones, and
/// the pinned one as well.
pub const VERSIONS_KEPT: u32 = 5;
/// Widest picture, in pixels.
const WIDEST: u32 = 640;
const JPEG_QUALITY: u8 = 80;
/// Most windows of one version that get a picture, from the top of the stack.
const MOST_WINDOWS: usize = 40;
/// Longest a save waits for all its pictures together.
const WAIT: Duration = Duration::from_millis(120);
const WORKERS: usize = 4;
/// A worker stays behind when a program stops answering halfway. With this many
/// about, no more are started.
const MOST_WORKERS: usize = 12;
/// Larger than any picture made here.
const MOST_BYTES: u64 = 1024 * 1024;
const PARTIAL: &str = ".partial";
/// A folder still being written is never this old: it was left by a crash.
const LEFT_BEHIND: Duration = Duration::from_secs(60);

static ALIVE: AtomicUsize = AtomicUsize::new(0);

/// Where the pictures of the database at `db` are. A database with another name
/// than the usual one has a folder of its own, so two in the same place never
/// remove each other's pictures.
pub fn folder(db: &Path) -> PathBuf {
    db.with_file_name(match db.file_name() {
        Some(name) if !name.eq_ignore_ascii_case("contextflow.db") => {
            let mut own = OsString::from("pictures-");
            own.push(name);
            own
        }
        _ => "pictures".into(),
    })
}

/// One window to take a picture of.
struct Job {
    /// Its place in the version's windows.
    index: usize,
    hwnd: isize,
    pid: u32,
    app: String,
    /// The title it was saved with.
    title: String,
}

/// Take the pictures of a version just saved. `ids` are the handles and process
/// ids of its windows, in their order, and `never` the handles of windows that
/// must not have one. Call it before any window is moved or minimized.
pub fn take(db: &Database, cfg: &Config, saved: &Snapshot, ids: &[(isize, u32)], never: &[isize]) {
    if !cfg.capture.window_pictures {
        return;
    }
    let Some(root) = db.file().map(|f| folder(&f)) else {
        return;
    };
    let began = Instant::now();
    let mut jobs = jobs(&cfg.capture, &saved.payload.windows, ids, never);
    leave_out_private_firefox(&mut jobs);
    let asked = jobs.len();
    let rules = cfg.capture.clone();
    let look = move |job: &Job| picture_of(job, &rules);
    match write(&root, saved.id, jobs, Arc::new(look), WAIT) {
        Ok(taken) => tracing::info!(
            taken,
            of = asked,
            ms = began.elapsed().as_millis() as u64,
            "pictures of the saved windows taken"
        ),
        Err(e) => tracing::warn!("the pictures of the saved windows were not kept: {e}"),
    }
}

/// The desk was found unchanged, so no new version was saved. Take the pictures
/// of `newest` only if it has none yet: it is from before they were turned on.
pub fn take_if_none(db: &Database, cfg: &Config, newest: &Snapshot, now: &CaptureResult) {
    let has = (db.file()).is_none_or(|f| folder(&f).join(newest.id.to_string()).exists());
    if !cfg.capture.window_pictures || has {
        return;
    }
    let (saved, open) = (&newest.payload.windows, &now.payload.windows);
    if let Some(ids) = crate::same_windows::in_order_of(saved, open, &now.window_ids) {
        take(db, cfg, newest, &ids, &now.no_picture);
    }
}

/// The windows a picture may be taken of, the top of the stack first.
fn jobs(
    rules: &CaptureConfig,
    windows: &[WindowState],
    ids: &[(isize, u32)],
    never: &[isize],
) -> Vec<Job> {
    if windows.len() != ids.len() {
        return Vec::new();
    }
    let excluded = rules.normalized_excluded_processes();
    (windows.iter().zip(ids).enumerate())
        .filter(|(_, (w, &(hwnd, pid)))| {
            // Kept in the version, but not open: there is nothing to look at.
            hwnd != 0
                && pid != 0
                && w.display_state != DisplayState::Minimized
                && !excluded.contains(&w.application_id)
                && !never.contains(&hwnd)
                && !is_private(rules, &w.application_id, &w.title)
        })
        .take(MOST_WINDOWS)
        .map(|(index, (w, &(hwnd, pid)))| Job {
            index,
            hwnd,
            pid,
            app: w.application_id.clone(),
            title: w.title.clone(),
        })
        .collect()
}

/// By its title: one the person hides or leaves out, or the private window of a
/// browser that says so there (Edge and Firefox do, Chrome doesn't).
fn is_private(rules: &CaptureConfig, app: &str, title: &str) -> bool {
    title == HIDDEN_TITLE
        || rules.title_is_hidden(title)
        || rules.title_is_excluded(title)
        || match app {
            "msedge" => title.to_lowercase().contains("[inprivate]"),
            "firefox" => title.to_lowercase().contains("private browsing"),
            _ => false,
        }
}

/// Firefox translates what it says in the title, but not the taskbar id that
/// its private windows get.
fn leave_out_private_firefox(jobs: &mut Vec<Job>) {
    let firefox: Vec<isize> = (jobs.iter().filter(|j| j.app == "firefox"))
        .map(|j| j.hwnd)
        .collect();
    if firefox.is_empty() {
        return;
    }
    let ids = cf_windows::window_app_ids(firefox);
    jobs.retain(|j| !(ids.get(&j.hwnd)).is_some_and(|id| id.contains("PrivateBrowsing")));
}

/// The compressed picture of one window, or `None`. Runs on a worker.
fn picture_of(job: &Job, rules: &CaptureConfig) -> Option<Vec<u8>> {
    let still_allowed = || {
        let now = cf_windows::window_title(job.hwnd);
        // Another tab in front may be one that isn't saved.
        !is_private(rules, &job.app, &now) && (!is_a_browser(&job.app) || now == job.title)
    };
    if !still_allowed() {
        return None;
    }
    let picture = cf_windows::window_picture(job.hwnd, job.pid, WIDEST)?;
    if !still_allowed() {
        return None;
    }
    compressed(&picture)
}

fn is_a_browser(app: &str) -> bool {
    cf_browser::is_browser(app) || app == "firefox"
}

/// `None` for a picture that shows nothing: some programs give one colour.
fn compressed(p: &WindowPicture) -> Option<Vec<u8>> {
    if is_one_colour(&p.rgb) {
        return None;
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode(&p.rgb, p.width, p.height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

/// Fewer than one in a hundred pixels differ from the one in the middle.
fn is_one_colour(rgb: &[u8]) -> bool {
    let pixels = rgb.len() / 3;
    let rgb = rgb.as_chunks::<3>().0;
    let Some(middle) = rgb.get(pixels / 2) else {
        return true;
    };
    let others = (rgb.iter())
        .filter(|p| p.iter().zip(middle).any(|(a, b)| a.abs_diff(*b) > 8))
        .count();
    others * 100 < pixels
}

type Look = Arc<dyn Fn(&Job) -> Option<Vec<u8>> + Send + Sync>;

/// Look at each window and write what comes back within `wait` to the version's
/// folder, which only appears once it is complete. Returns how many there are.
fn write(
    root: &Path,
    id: SnapshotId,
    jobs: Vec<Job>,
    look: Look,
    wait: Duration,
) -> io::Result<usize> {
    fs::create_dir_all(root)?;
    let pictures = look_at_all(jobs, look, wait);
    save_folder(root, id, |partial| {
        for (index, jpeg) in &pictures {
            fs::write(partial.join(file_name(*index)), jpeg)?;
        }
        Ok(pictures.len())
    })
}

fn file_name(index: usize) -> String {
    format!("{index}.jpg")
}

/// Fill the folder of version `id`. It fails when `root` is gone: then the
/// pictures were turned off in the meantime.
fn save_folder(
    root: &Path,
    id: SnapshotId,
    fill: impl FnOnce(&Path) -> io::Result<usize>,
) -> io::Result<usize> {
    let partial = root.join(format!("{id}{PARTIAL}"));
    fs::create_dir(&partial)?;
    let done = fill(&partial).and_then(|n| {
        fs::rename(&partial, root.join(id.to_string()))?;
        Ok(n)
    });
    if done.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    done
}

/// Counts a worker for as long as it lives, also when it panics.
struct Alive;

impl Drop for Alive {
    fn drop(&mut self) {
        ALIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

fn look_at_all(jobs: Vec<Job>, look: Look, wait: Duration) -> Vec<(usize, Vec<u8>)> {
    let until = Instant::now() + wait;
    let workers = WORKERS.min(jobs.len());
    let queue = Arc::new(Mutex::new(jobs.into_iter()));
    let too_late = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    for _ in 0..workers {
        if ALIVE.fetch_add(1, Ordering::SeqCst) >= MOST_WORKERS {
            ALIVE.fetch_sub(1, Ordering::SeqCst);
            break;
        }
        let alive = Alive;
        let (queue, look, too_late, send) =
            (queue.clone(), look.clone(), too_late.clone(), send.clone());
        let work = move || {
            let _alive = alive;
            while !too_late.load(Ordering::SeqCst) {
                let next = queue.lock().unwrap_or_else(|p| p.into_inner()).next();
                let Some(job) = next else { return };
                if let Some(jpeg) = look(&job) {
                    let _ = send.send((job.index, jpeg));
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().spawn(work) {
            tracing::warn!("a picture could not be taken: {e}");
        }
    }
    drop(send);
    let mut taken = Vec::new();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match receive.recv_timeout(left) {
            Ok(picture) => taken.push(picture),
            Err(_) => break,
        }
    }
    // What comes later is dropped with the channel, never written.
    too_late.store(true, Ordering::SeqCst);
    taken
}

/// `to` was made from `from` by taking things out of it: the windows it still
/// has keep their pictures.
pub fn carry_over(db: &Database, from: &Snapshot, to: &Snapshot) {
    let Some(root) = db.file().map(|f| folder(&f)) else {
        return;
    };
    let old = root.join(from.id.to_string());
    if !old.is_dir() {
        return;
    }
    let mut left: Vec<Option<&WindowState>> = from.payload.windows.iter().map(Some).collect();
    let copied = save_folder(&root, to.id, |partial| {
        let mut copied = 0;
        for (index, w) in to.payload.windows.iter().enumerate() {
            let Some(was) = left.iter().position(|o| *o == Some(w)) else {
                continue;
            };
            left[was] = None;
            match fs::copy(old.join(file_name(was)), partial.join(file_name(index))) {
                Ok(_) => copied += 1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(copied)
    });
    if let Err(e) = copied {
        tracing::warn!("the pictures of the saved windows were not kept: {e}");
    }
}

/// The pictures of a version: each with the place of its window. `None` when
/// none were ever taken for it, or they were removed since.
pub fn read(db: &Path, version: SnapshotId) -> Option<Vec<(u32, Vec<u8>)>> {
    let files = fs::read_dir(folder(db).join(version.to_string())).ok()?;
    let mut pictures: Vec<(u32, Vec<u8>)> = files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name();
            let index = name.to_str()?.strip_suffix(".jpg")?.parse().ok()?;
            let about = f.metadata().ok()?;
            if !about.is_file() || about.len() > MOST_BYTES {
                return None;
            }
            let bytes = fs::read(f.path()).ok()?;
            bytes.starts_with(&[0xFF, 0xD8]).then_some((index, bytes))
        })
        .take(MOST_WINDOWS)
        .collect();
    pictures.sort_unstable_by_key(|(index, _)| *index);
    Some(pictures)
}

/// Delete the pictures of versions that are gone or no longer among the newest,
/// and what a crash left behind. A failure is only logged: the next save tries
/// again.
pub fn tidy(db: &Database) {
    let Some(root) = db.file().map(|f| folder(&f)) else {
        return;
    };
    // Listed before asking which versions there are: a version saved right now
    // is then either not listed or known.
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    let entries: Vec<_> = entries.flatten().collect();
    if entries.is_empty() {
        return;
    }
    let kept = match db.newest_versions(VERSIONS_KEPT) {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!("old pictures of windows were not tidied up: {e}");
            return;
        }
    };
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let about = entry.metadata().ok();
        let being_written = name.ends_with(PARTIAL)
            && (about.as_ref().and_then(|m| m.modified().ok()))
                .and_then(|at| at.elapsed().ok())
                .is_none_or(|age| age < LEFT_BEHIND);
        if being_written || kept.iter().any(|id| id.to_string() == *name) {
            continue;
        }
        let gone = if about.is_some_and(|m| m.is_dir()) {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        };
        if let Err(e) = gone {
            tracing::warn!("an old picture of a window was not deleted: {e}");
        }
    }
}

/// Delete every picture there is for the database at `db`.
pub fn delete_all(db: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder(db)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// After turning them off: a save that had already begun may have added some
/// since [`delete_all`]. Waits for it, then deletes those too, unless they were
/// turned on again in the meantime.
pub fn delete_late_ones(db: &Path, still_off: impl Fn() -> bool) {
    if let Err(e) = crate::session::wait_for_background_capture(&mut |_| {}) {
        tracing::warn!("{e:#}");
    }
    if !still_off() {
        return;
    }
    if let Err(e) = delete_all(db) {
        tracing::warn!("the pictures of windows were not all deleted: {e}");
    }
}

#[cfg(test)]
mod tests;
