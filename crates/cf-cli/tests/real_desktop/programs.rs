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

/// Not Command Prompt: Windows opens it in Windows Terminal, which the runner
/// itself runs in, so closing its windows ends the job.
const PROGRAMS: [Program; 4] = [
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

/// One of two saved folders was renamed. It must not come back as Documents,
/// must be named as missing, and must still be in the workspace after leaving:
/// once the folder has its name again, both windows return.
pub fn gone_folder(b: &Bench) -> Result<(), String> {
    let p = &PROGRAMS[3];
    let apps = [&p.app];
    let exe = PathBuf::from(p.exe[0]);
    for (i, w) in (0..).zip(open(b, p, &exe)?) {
        desk::put(w.hwnd, place(b.area, 1, i), State::Normal);
    }
    std::thread::sleep(Duration::from_millis(500));
    b.capture(&apps)?;
    desk::close_windows(&apps)?;
    let folder = b.root.path().join("files").join("Elm Papers");
    let away = folder.with_file_name("Fir Papers");
    std::fs::rename(&folder, &away).map_err(|e| e.to_string())?;

    let text = b.restore()?;
    std::thread::sleep(Duration::from_millis(1500));
    b.picture("5-one-folder-gone.png");
    let titles = |windows: &[Seen]| -> Vec<String> {
        let mut t: Vec<String> = windows.iter().map(|w| w.title.clone()).collect();
        t.sort();
        t
    };
    let now = look(&apps);
    if now.len() != 1 || !now[0].title.contains("Dove Papers") {
        return Err(format!("opened {:?}:\n{text}", titles(&now)));
    }
    if !(text.lines()).any(|l| l.contains("Elm Papers") && l.contains("isn't there any more")) {
        return Err(format!("the folder is not named as missing:\n{text}"));
    }
    // A change, so that leaving has something to save.
    desk::put(now[0].hwnd, place(b.area, 2, 1), State::Normal);
    std::thread::sleep(Duration::from_millis(500));
    let left = b.contextflow(&["leave"])?;
    desk::close_windows(&apps)?;
    std::fs::rename(&away, &folder).map_err(|e| e.to_string())?;

    let text = b.restore()?;
    std::thread::sleep(Duration::from_millis(1500));
    let back = titles(&look(&apps));
    desk::close_windows(&apps)?;
    let both = |name: &str| back.iter().any(|t| t.contains(name));
    if back.len() == 2 && both("Dove Papers") && both("Elm Papers") {
        Ok(())
    } else {
        Err(format!(
            "after leaving, {back:?} came back:\n{left}\n{text}"
        ))
    }
}

/// With pictures turned on, a saved Notepad window gets one that shows
/// something, and Paint, which the settings leave out, gets none.
pub fn pictures(b: &Bench) -> Result<(), String> {
    let (notepad, paint) = (&PROGRAMS[0], &PROGRAMS[2]);
    let apps = [&notepad.app, &paint.app];
    let folder = b.root.path().join("data").join("pictures-cf.db");
    if folder.exists() {
        return Err("pictures were taken while they were off".into());
    }
    let text = |e: std::io::Error| e.to_string();
    let note = b.root.path().join("Dove note.txt");
    std::fs::write(&note, "Buy apples\r\nWater the plants\r\n".repeat(12)).map_err(text)?;
    let config = b.root.path().join("pictures.toml");
    let on = "[capture]\nwindow_pictures = true\nexcluded_processes = [\"mspaint\"]\n";
    std::fs::write(&config, on).map_err(text)?;

    let note = note.display().to_string();
    desk::start(notepad.exe[0].as_ref(), &[&note])?;
    desk::start(paint.exe[0].as_ref(), &[])?;
    desk::wait_until(&apps, |s| s.len() == 2)?;
    std::thread::sleep(Duration::from_millis(1000));
    for (i, w) in (0..).zip(look(&apps)) {
        desk::put(w.hwnd, place(b.area, 1, i), State::Normal);
    }
    std::thread::sleep(Duration::from_millis(500));

    b.contextflow(&["workspace", "create", "Pictures"])?;
    let config = config.display().to_string();
    let only = format!("{},{}", notepad.app.id, paint.app.id);
    let said = b.contextflow(&["--config", &config, "capture", "Pictures", "--only", &only])?;
    desk::close_windows(&apps)?;

    // One folder for the one version, and in it one picture: Notepad's.
    let inside = |p: &std::path::Path| -> Result<Vec<PathBuf>, String> {
        let entries = std::fs::read_dir(p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(entries.flatten().map(|e| e.path()).collect())
    };
    let versions = inside(&folder)?;
    let [version] = versions.as_slice() else {
        return Err(format!("one version with pictures expected: {versions:?}"));
    };
    let files = inside(version)?;
    let [file] = files.as_slice() else {
        // How many were asked for, and how long that took.
        let logs = inside(&b.root.path().join("data").join("logs")).unwrap_or_default();
        let logged: Vec<String> = (logs.iter())
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>())
            .filter(|line| line.contains("picture"))
            .collect();
        return Err(format!(
            "one picture expected: {files:?}\n{said}\n{}",
            logged.join("\n")
        ));
    };
    std::fs::copy(file, b.out.join("6-picture-of-notepad.jpg")).map_err(text)?;
    let picture = image::open(file).map_err(|e| e.to_string())?.to_luma8();
    let (dark, light) = (picture.pixels()).fold((0, 0), |(dark, light), p| {
        (
            dark + usize::from(p.0[0] < 100),
            light + usize::from(p.0[0] > 200),
        )
    });
    if dark < 50 || light < 50 {
        return Err(format!(
            "the picture shows no text: {dark} dark and {light} light pixels"
        ));
    }
    Ok(())
}

/// The table for the report, and whether every program passed cleanly.
pub fn all(b: &Bench, cycles: i32) -> (String, bool) {
    let mut table = String::from(
        "| Program | Cycles | Windows expected | Returned | Misplaced | Doubled | What ContextFlow said |\n|---|--:|--:|--:|--:|--:|---|\n",
    );
    let mut passed = true;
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
        if c.cycles != cycles as usize
            || c.returned != c.expected
            || c.misplaced > 0
            || c.doubled > 0
            || !c.errors.is_empty()
        {
            passed = false;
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
    (table, passed)
}
