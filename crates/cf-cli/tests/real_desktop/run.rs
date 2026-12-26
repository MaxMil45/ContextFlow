//! The runs: prove the desktop is usable, prove the check can fail, then the
//! cycles and the unusual cases. Everything runs even after a failure, so one
//! report shows all of them.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cf_core::Rect;

use crate::app::{App, DESK, TWICE};
use crate::check::{compare, tolerance, Verdict};
use crate::desk::{self, look, Seen, State};

const WORKSPACE: &str = "Test desk";

type Outcome = Result<(), String>;

struct Bench {
    root: tempfile::TempDir,
    /// Where the report and the pictures go.
    out: PathBuf,
    area: Rect,
    tolerance: i32,
}

fn desk_apps() -> Vec<&'static App> {
    DESK.iter().collect()
}

impl Bench {
    /// Each program in a folder of its own, like an installed one.
    fn exe(&self, app: &App) -> PathBuf {
        let name = format!("{}.exe", app.id);
        self.root.path().join("apps").join(app.id).join(name)
    }

    fn install(&self) -> std::io::Result<()> {
        for app in DESK.iter().chain([&TWICE]) {
            let exe = self.exe(app);
            fs::create_dir_all(exe.parent().unwrap())?;
            fs::copy(std::env::current_exe()?, exe)?;
        }
        Ok(())
    }

    /// Run one ContextFlow command as a new process on the test's own data.
    /// Its output goes through a file: the programs it starts could hold a
    /// pipe open for as long as they run.
    fn contextflow(&self, args: &[&str]) -> Result<String, String> {
        let path = self.root.path().join("output.txt");
        let out = File::create(&path).map_err(|e| e.to_string())?;
        let status = Command::new(env!("CARGO_BIN_EXE_contextflow"))
            .env(
                "CONTEXTFLOW_DB",
                self.root.path().join("data").join("cf.db"),
            )
            .env("CONTEXTFLOW_CONFIG", self.root.path().join("none.toml"))
            .args(args)
            .stdin(Stdio::null())
            .stderr(out.try_clone().map_err(|e| e.to_string())?)
            .stdout(out)
            .status()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&fs::read(&path).unwrap_or_default()).into_owned();
        if status.success() {
            Ok(text)
        } else {
            Err(format!("`contextflow {}` failed:\n{text}", args.join(" ")))
        }
    }

    fn capture(&self, apps: &[&App]) -> Outcome {
        let only: Vec<&str> = apps.iter().map(|a| a.id).collect();
        self.contextflow(&["capture", WORKSPACE, "--only", &only.join(",")])
            .map(drop)
    }

    fn restore(&self) -> Result<String, String> {
        self.contextflow(&["restore", WORKSPACE])
    }

    /// A different arrangement for every cycle, so a window can't be in the
    /// right place because it was there last time. Some windows are maximized,
    /// minimized or snapped to the left edge.
    fn arrange(&self, seen: &[Seen], cycle: i32) -> Result<Vec<Seen>, String> {
        let a = self.area;
        for (i, w) in (0..).zip(seen) {
            let state = match (w.app.as_str(), cycle % 5) {
                ("amberdesk", 2) => State::Maximized,
                ("cedarboard", 4) => State::Minimized,
                _ => State::Normal,
            };
            let mut to = Rect {
                x: a.x + 11 + (cycle * 37 + i * 173) % (a.width - 460),
                y: a.y + 7 + (cycle * 23 + i * 89) % (a.height - 380),
                width: 300 + (cycle * 13 + i * 31) % 130,
                height: 220 + (cycle * 17 + i * 19) % 130,
            };
            if i == 1 && cycle % 4 == 3 {
                // Where Windows itself puts a window snapped to the left half:
                // its invisible border lies past the edge.
                to = Rect {
                    x: a.x - 7,
                    y: a.y,
                    width: a.width / 2 + 14,
                    height: a.height + 7,
                };
            }
            desk::put(w.hwnd, to, state);
        }
        std::thread::sleep(Duration::from_millis(300));
        let apps = desk_apps();
        let placed = look(&apps);
        if placed.len() == seen.len() {
            Ok(placed)
        } else {
            Err("a test window disappeared while it was being arranged".into())
        }
    }

    /// Open the desk, arrange it, save it. What was saved.
    fn save_a_desk(&self, cycle: i32) -> Result<Vec<Seen>, String> {
        let apps = desk_apps();
        let opened = desk::open(&apps, |a| self.exe(a))?;
        let saved = self.arrange(&opened, cycle)?;
        self.capture(&apps)?;
        Ok(saved)
    }

    /// Compare now, after a moment in which anything late can still show.
    fn verdict(&self, apps: &[&App], saved: &[Seen], processes: usize) -> Verdict {
        std::thread::sleep(Duration::from_millis(500));
        let mut v = compare(saved, &look(apps), self.tolerance);
        let running = desk::processes(apps);
        if running != processes {
            v.problems
                .push(format!("{running} programs running, expected {processes}"));
        }
        v
    }

    /// Save, close, start ContextFlow again, restore, measure.
    fn cycle(&self, cycle: i32) -> Result<(Verdict, f64), String> {
        let apps = desk_apps();
        let saved = self.save_a_desk(cycle)?;
        desk::close(&apps)?;
        let started = Instant::now();
        let text = self.restore()?;
        let seconds = started.elapsed().as_secs_f64();
        let mut v = self.verdict(&apps, &saved, apps.len());
        if !text.contains("Result: success") {
            v.problems.push(format!("ContextFlow said:\n{text}"));
        }
        Ok((v, seconds))
    }

    fn picture(&self, name: &str) {
        desk::picture(&self.out.join(name));
    }
}

/// Can this session show three windows, and move them?
fn probe(b: &Bench) -> Outcome {
    let apps = desk_apps();
    let opened = desk::open(&apps, |a| b.exe(a))?;
    for (i, w) in (0..).zip(&opened) {
        let to = Rect {
            x: b.area.x + 40 + i * 60,
            y: b.area.y + 30 + i * 50,
            width: 400,
            height: 260,
        };
        desk::put(w.hwnd, to, State::Normal);
        let now = look(&apps);
        let at = now.iter().find(|n| n.hwnd == w.hwnd).map(|n| n.rect);
        if at != Some(to) {
            return Err(format!("'{}' is at {at:?}, asked for {to:?}", w.title));
        }
    }
    b.picture("1-desktop.png");
    desk::close(&apps)
}

/// The check has to fail when a window is moved a little, missing or doubled.
fn control(b: &Bench, report: &mut String) -> Outcome {
    let apps = desk_apps();
    let (v, _) = b.cycle(0)?;
    if !v.passed() {
        return Err(format!("the plain cycle failed: {}", v.problems.join("; ")));
    }
    let good = look(&apps);
    let amber = good.iter().find(|w| w.app == "amberdesk").unwrap();
    let mut wrong = |what: &str, v: Verdict| {
        let said = v.problems.join("; ");
        let _ = writeln!(report, "- {what}: check says `{said}`");
        if v.passed() {
            Err(format!("the check passed with {what}"))
        } else {
            Ok(())
        }
    };

    let mut nudged = amber.rect;
    nudged.x += b.tolerance + 1;
    desk::put(amber.hwnd, nudged, State::Normal);
    let what = format!("one window moved {} px", b.tolerance + 1);
    wrong(&what, b.verdict(&apps, &good, apps.len()))?;

    desk::put(amber.hwnd, amber.rect, State::Normal);
    if !b.verdict(&apps, &good, apps.len()).passed() {
        return Err("the check still fails with the window put back".into());
    }

    desk::close(&[&DESK[0]])?;
    wrong("one window closed", b.verdict(&apps, &good, apps.len() - 1))?;

    desk::open(&[&DESK[0], &DESK[0]], |a| b.exe(a))?;
    wrong(
        "one window doubled",
        b.verdict(&apps, &good, apps.len() + 1),
    )?;
    desk::close(&apps)
}

/// One program wasn't closed: it is moved back, not opened a second time.
fn leftover(b: &Bench) -> Outcome {
    let apps = desk_apps();
    let saved = b.save_a_desk(1)?;
    desk::close(&[&DESK[0], &DESK[2]])?;
    for w in look(&apps) {
        let mut away = w.rect;
        away.x += 55;
        away.y += 35;
        desk::put(w.hwnd, away, State::Normal);
    }
    b.restore()?;
    let v = b.verdict(&apps, &saved, apps.len());
    desk::close(&apps)?;
    if v.passed() {
        Ok(())
    } else {
        Err(v.problems.join("; "))
    }
}

/// A second window takes longer than it did every time before. ContextFlow has
/// learned by now how long this program usually takes; the late window still
/// has to be put back. 1.2 s is within the 1.5 s it waits before it has learned.
fn slower_than_usual(b: &Bench) -> Outcome {
    let apps = desk_apps();
    let saved = b.save_a_desk(1)?;
    desk::close(&apps)?;
    let slow = b.exe(&DESK[1]).with_file_name("slow.txt");
    fs::write(&slow, "1200").map_err(|e| e.to_string())?;
    let text = b.restore();
    let v = b.verdict(&apps, &saved, apps.len());
    fs::remove_file(&slow).map_err(|e| e.to_string())?;
    let text = text?;
    if v.passed() && text.contains("Result: success") {
        Ok(())
    } else {
        Err(format!("{}\n\n```text\n{text}```", v.problems.join("; ")))
    }
}

/// One program is no longer installed. The others come back, and the result
/// starts with the one that didn't and what to do about it.
fn missing(b: &Bench, report: &mut String) -> Outcome {
    let apps = desk_apps();
    let saved = b.save_a_desk(1)?;
    desk::close(&apps)?;
    let gone = &DESK[2];
    let folder = b.exe(gone).parent().unwrap().to_path_buf();
    let away = folder.with_file_name("uninstalled");
    fs::rename(&folder, &away).map_err(|e| e.to_string())?;

    let text = b.restore()?;
    let _ = writeln!(report, "\n```text\n{}\n```\n", text.trim_end());
    let rest: Vec<Seen> = saved.into_iter().filter(|w| w.app != gone.id).collect();
    let mut problems = b.verdict(&apps, &rest, apps.len() - 1).problems;
    b.picture("3-one-app-missing.png");

    // What a desktop shortcut shows for the same thing.
    desk::close(&apps)?;
    let mut launch = Command::new(env!("CARGO_BIN_EXE_contextflow-launch"))
        .arg("--db")
        .arg(b.root.path().join("data").join("cf.db"))
        .arg("--config")
        .arg(b.root.path().join("none.toml"))
        .arg(WORKSPACE)
        .spawn()
        .map_err(|e| e.to_string())?;
    match desk::wait_for_window(launch.id(), "ContextFlow") {
        Some(hwnd) => {
            std::thread::sleep(Duration::from_millis(500));
            b.picture("4-shortcut-message.png");
            desk::close_window(hwnd);
            let _ = launch.wait();
        }
        None => {
            let _ = launch.kill();
            problems.push("the shortcut showed no message".into());
        }
    }
    desk::close(&apps)?;
    fs::rename(&away, &folder).map_err(|e| e.to_string())?;

    // Progress lines ("  starting x...") come first; then the result.
    let result: Vec<&str> = text.lines().filter(|l| !l.ends_with("...")).collect();
    if !result.first().is_some_and(|l| l.contains(gone.id)) {
        problems.push(format!("the result does not start with {}", gone.id));
    }
    let before_ok: Vec<&str> = (result.iter().copied())
        .take_while(|l| !l.trim_start().starts_with("ok "))
        .collect();
    if !before_ok.join("\n").contains("nstall it again") {
        problems.push("the result does not say first what to do".into());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// The same program started twice. ContextFlow starts a program once, so one
/// window is missing afterwards; the result has to say so.
fn started_twice(b: &Bench, report: &mut String) -> Outcome {
    let apps = [&TWICE];
    let opened = desk::open(&[&TWICE, &TWICE], |a| b.exe(a))?;
    for (i, w) in (0..).zip(&opened) {
        let to = Rect {
            x: b.area.x + 30 + i * 350,
            y: b.area.y + 60,
            width: 320,
            height: 240,
        };
        desk::put(w.hwnd, to, State::Normal);
    }
    let saved = look(&apps);
    b.capture(&apps)?;
    desk::close(&apps)?;
    let text = b.restore()?;
    let back = look(&apps);
    let _ = writeln!(
        report,
        "\n{} of {} windows came back:\n\n```text\n{}\n```\n",
        back.len(),
        saved.len(),
        text.trim_end()
    );
    desk::close(&apps)?;
    if !back.iter().all(|n| saved.iter().any(|s| s.rect == n.rect)) {
        return Err("the window that came back is not where either was".into());
    }
    if back.len() < saved.len() && !text.contains("arranged 1 of 2") {
        return Err("a window is missing and the result does not say so".into());
    }
    Ok(())
}

/// Add `outcome` to the report; whether it passed. Never leaves windows for
/// the next part.
fn note(report: &mut String, name: &str, outcome: Outcome) -> bool {
    let left = desk::close(&DESK.iter().chain([&TWICE]).collect::<Vec<_>>());
    let line = match outcome.and(left) {
        Ok(()) => format!("**PASS** {name}\n"),
        Err(e) => format!("**FAIL** {name}: {e}\n"),
    };
    println!("{line}");
    let _ = writeln!(report, "{line}");
    line.starts_with("**PASS**")
}

fn write_report(out: &Path, report: &str) {
    fs::write(out.join("report.md"), report).expect("write the report");
}

pub fn all() -> i32 {
    cf_windows::init_dpi_awareness();
    let env = |k: &str| std::env::var(k).ok();
    let out = PathBuf::from(env("CONTEXTFLOW_REAL_DESKTOP_OUT").expect("where to put the report"));
    fs::create_dir_all(&out).expect("make the report folder");
    let cycles: i32 = env("CONTEXTFLOW_REAL_DESKTOP_CYCLES")
        .map_or(20, |v| v.parse().expect("a number of cycles"));

    let mut report = format!(
        "# ContextFlow {} on a real desktop\n\n- commit: {}\n- runner: {} {}\n- {}\n",
        env!("CARGO_PKG_VERSION"),
        env("GITHUB_SHA").unwrap_or_default(),
        env("ImageOS").unwrap_or_default(),
        env("ImageVersion").unwrap_or_default(),
        desk::describe_session(),
    );
    let monitors = cf_windows::enumerate_monitors().unwrap_or_default();
    for m in &monitors {
        let (r, w) = (m.rect, m.work_area);
        let _ = writeln!(
            report,
            "- screen {}: {}x{} (usable {}x{}), dpi {:?}, primary {}",
            m.id, r.width, r.height, w.width, w.height, m.dpi, m.primary
        );
    }
    let Some(screen) = monitors.iter().find(|m| m.primary) else {
        let _ = writeln!(report, "\n**FAIL** this session has no screen");
        println!("{report}");
        write_report(&out, &report);
        return 2;
    };
    let b = Bench {
        root: tempfile::tempdir().expect("temporary folder"),
        out,
        area: screen.work_area,
        tolerance: tolerance(screen.dpi.unwrap_or(96)),
    };
    let _ = writeln!(report, "- allowed difference: {} px\n", b.tolerance);
    println!("{report}");
    b.install().expect("copy the test programs");
    b.contextflow(&["workspace", "create", WORKSPACE])
        .expect("create the workspace");

    if !note(
        &mut report,
        "three programs can be seen and moved",
        probe(&b),
    ) {
        write_report(&b.out, &report);
        return 2;
    }

    let mut passed = true;
    let mut said = String::new();
    let outcome = control(&b, &mut said);
    passed &= note(&mut report, "the check fails when it should", outcome);
    println!("{said}");
    let _ = writeln!(report, "{said}");

    let mut table = String::from(
        "| Cycle | Expected | Found | Largest error (px) | Restore (s) | Result |\n|--:|--:|--:|--:|--:|---|\n",
    );
    let mut good = 0;
    for n in 1..=cycles {
        let row = match b.cycle(n) {
            Ok((v, seconds)) => {
                let result = if v.passed() {
                    good += 1;
                    "pass".to_string()
                } else {
                    format!("FAIL: {}", v.problems.join("; ").replace('\n', "<br>"))
                };
                format!(
                    "| {n} | {} | {} | {} | {seconds:.1} | {result} |",
                    v.expected, v.found, v.worst_px
                )
            }
            Err(e) => format!("| {n} | | | | | FAIL: {} |", e.replace('\n', "<br>")),
        };
        println!("{row}");
        let _ = writeln!(table, "{row}");
        if n == 1 {
            b.picture("2-restored.png");
        }
        if let Err(e) = desk::close(&desk_apps()) {
            println!("{e}");
        }
    }
    let _ = writeln!(report, "{table}");
    let all = if good == cycles {
        Ok(())
    } else {
        Err(format!("{} failed", cycles - good))
    };
    passed &= note(&mut report, &format!("{good} of {cycles} cycles"), all);

    passed &= note(&mut report, "a program left open", leftover(&b));
    let outcome = slower_than_usual(&b);
    passed &= note(&mut report, "a window slower than usual", outcome);

    for (name, case) in [
        (
            "one program missing",
            missing as fn(&Bench, &mut String) -> Outcome,
        ),
        ("the same program started twice", started_twice),
    ] {
        let mut said = String::new();
        let outcome = case(&b, &mut said);
        passed &= note(&mut report, name, outcome);
        println!("{said}");
        let _ = writeln!(report, "{said}");
    }
    write_report(&b.out, &report);
    i32::from(!passed)
}
