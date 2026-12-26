//! Programs that are already on the runner, with nothing in them: what comes
//! back of each, counted over a few cycles.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use cf_core::Rect;

use crate::app::App;
use crate::check::off_by;
use crate::desk::{self, look, Seen, State};
use crate::run::Bench;

struct Program {
    name: &'static str,
    app: App,
    /// The first of these that is on the runner.
    exe: &'static [&'static str],
    /// The arguments of each start, one start per window. `{}` is a folder
    /// for the test's own files.
    starts: &'static [&'static [&'static str]],
}

const NOTEPAD: &[&str] = &[r"C:\Windows\System32\notepad.exe"];
const PAINT: &[&str] = &[r"C:\Windows\System32\mspaint.exe"];
const EXPLORER: &[&str] = &[r"C:\Windows\explorer.exe"];
const EDGE: &[&str] = &[r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"];
const CHROME: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
];
/// The runner is thrown away afterwards, so the browser's normal profile is a
/// throwaway one; it is what a restore opens.
const BLANK: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--new-window",
    "about:blank",
];
const BROWSER_WINDOW: &str = "Chrome_WidgetWin_1";

/// Not Command Prompt: Windows opens it in Windows Terminal, which the runner
/// itself runs in, so closing its windows ends the job.
const PROGRAMS: [Program; 8] = [
    Program {
        name: "Notepad, one window",
        app: App::installed("notepad", "Notepad"),
        exe: NOTEPAD,
        starts: &[&[]],
    },
    Program {
        name: "Notepad, started twice",
        app: App::installed("notepad", "Notepad"),
        exe: NOTEPAD,
        starts: &[&[], &[]],
    },
    Program {
        name: "Paint, started twice",
        app: App::installed("mspaint", "MSPaintApp"),
        exe: PAINT,
        starts: &[&[], &[]],
    },
    Program {
        name: "File Explorer, two folders",
        app: App::installed("explorer", "CabinetWClass"),
        exe: EXPLORER,
        starts: &[&[r"{}\Dove Papers"], &[r"{}\Elm Papers"]],
    },
    Program {
        name: "Edge, one window",
        app: App::installed("msedge", BROWSER_WINDOW),
        exe: EDGE,
        starts: &[BLANK],
    },
    Program {
        name: "Edge, two windows",
        app: App::installed("msedge", BROWSER_WINDOW),
        exe: EDGE,
        starts: &[BLANK, BLANK],
    },
    Program {
        name: "Chrome, one window",
        app: App::installed("chrome", BROWSER_WINDOW),
        exe: CHROME,
        starts: &[BLANK],
    },
    Program {
        name: "Chrome, two windows",
        app: App::installed("chrome", BROWSER_WINDOW),
        exe: CHROME,
        starts: &[BLANK, BLANK],
    },
];

/// What came back over all cycles of one program.
#[derive(Default)]
struct Count {
    cycles: usize,
    expected: usize,
    returned: usize,
    misplaced: usize,
    doubled: usize,
    /// Every different thing ContextFlow said about it.
    said: Vec<String>,
    errors: Vec<String>,
}

/// Real programs have a smallest size, so these are larger than the test
/// windows.
fn place(area: Rect, cycle: i32, i: i32) -> Rect {
    Rect {
        x: area.x + 5 + (cycle * 37 + i * 173) % (area.width - 620),
        y: area.y + 5 + (cycle * 23 + i * 89) % (area.height - 500),
        width: 540 + (cycle * 13 + i * 31) % 60,
        height: 430 + (cycle * 17 + i * 19) % 50,
    }
}

fn open(b: &Bench, p: &Program, exe: &std::path::Path) -> Result<Vec<Seen>, String> {
    let files = b.root.path().join("files");
    for (n, args) in p.starts.iter().enumerate() {
        let args: Vec<String> = (args.iter())
            .map(|a| a.replace("{}", &files.display().to_string()))
            .collect();
        for a in args.iter().filter(|a| a.contains("Papers")) {
            std::fs::create_dir_all(a).map_err(|e| e.to_string())?;
        }
        desk::start(exe, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
        desk::wait_until(&[&p.app], |s| s.len() == n + 1)?;
    }
    // Let a slow program finish putting itself somewhere.
    std::thread::sleep(Duration::from_millis(1000));
    Ok(look(&[&p.app]))
}

fn cycle(
    b: &Bench,
    p: &Program,
    exe: &std::path::Path,
    n: i32,
    c: &mut Count,
) -> Result<(), String> {
    let apps = [&p.app];
    for (i, w) in (0..).zip(open(b, p, exe)?) {
        desk::put(w.hwnd, place(b.area, n, i), State::Normal);
    }
    std::thread::sleep(Duration::from_millis(500));
    let saved = look(&apps);
    b.capture(&apps)?;
    desk::close_windows(&apps)?;

    // A restore that brought nothing back counts too: its text says why.
    let text = b.restore().unwrap_or_else(|e| e);
    std::thread::sleep(Duration::from_millis(1500));
    let mut now = look(&apps);
    if n == 1 {
        let name = p.name.replace([',', ' '], "-");
        b.picture(&format!("{name}.png"));
    }
    c.cycles += 1;
    c.expected += saved.len();
    c.returned += now.len().min(saved.len());
    c.doubled += now.len().saturating_sub(saved.len());
    let back = now.len().min(saved.len());
    let mut in_place = 0;
    for s in &saved {
        let at = now
            .iter()
            .position(|n| n.state == s.state && off_by(&n.rect, &s.rect) <= b.tolerance);
        if let Some(i) = at {
            now.swap_remove(i);
            in_place += 1;
        }
    }
    c.misplaced += back - in_place.min(back);
    // Left in `now`: what is in no saved place, which can be a window the
    // program opened by itself.
    let gone = saved.len() - in_place;
    if now.len() > gone || back > in_place {
        b.picture(&format!(
            "{}-extra-{n}.png",
            p.name.replace([',', ' '], "-")
        ));
        std::thread::sleep(Duration::from_secs(3));
        for w in &now {
            let still = look(&apps).iter().any(|n| n.hwnd == w.hwnd);
            c.said.push(format!(
                "cycle {n}: in no saved place: '{}' {:?} (still there: {still})",
                w.title, w.rect
            ));
        }
    }
    let said: Vec<&str> = (text.lines())
        .map(str::trim)
        .filter(|l| l.contains(p.app.id) && !l.ends_with("...") && !l.contains(" is back "))
        .collect();
    let said = said.join("<br>");
    if !c.said.contains(&said) {
        c.said.push(said);
    }
    Ok(())
}

/// The table for the report.
pub fn all(b: &Bench, cycles: i32) -> String {
    let mut table = String::from(
        "| Program | Cycles | Windows expected | Returned | Misplaced | Doubled | What ContextFlow said |\n|---|--:|--:|--:|--:|--:|---|\n",
    );
    for p in &PROGRAMS {
        let found = p.exe.iter().map(PathBuf::from).find(|e| e.is_file());
        let mut c = Count::default();
        match found {
            None => c.errors.push("not on this machine".into()),
            Some(exe) => {
                for n in 1..=cycles {
                    if let Err(e) = cycle(b, p, &exe, n, &mut c) {
                        c.errors.push(format!("cycle {n}: {e}"));
                    }
                    if let Err(e) = desk::close_windows(&[&p.app]) {
                        c.errors.push(format!("after cycle {n}: {e}"));
                        break;
                    }
                }
            }
        }
        c.said.extend(c.errors);
        let row = format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            p.name,
            c.cycles,
            c.expected,
            c.returned,
            c.misplaced,
            c.doubled,
            c.said.join("<br>").replace('\n', "<br>").replace('|', "/")
        );
        println!("{row}");
        let _ = writeln!(table, "{row}");
    }
    table
}
