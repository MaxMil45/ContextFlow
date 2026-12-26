//! Edge and Chrome without the ContextFlow extension: two windows saved and
//! closed, and two windows with one still open, plus a control check that
//! fails when a window is missing, doubled or out of place.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cf_core::Rect;

use crate::app::App;
use crate::check::{compare_places, off_by, Verdict};
use crate::desk::{self, look, Seen, State};
use crate::run::Bench;

struct Browser {
    name: &'static str,
    app: App,
    exe: &'static [&'static str],
}

const EDGE: &[&str] = &[r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"];
const CHROME: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
];
const BROWSER_WINDOW: &str = "Chrome_WidgetWin_1";

/// The runner is thrown away afterwards, so the browser's normal profile is a
/// throwaway one; it is what a restore opens.
const BLANK: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--new-window",
    "about:blank",
];

const BROWSERS: [Browser; 2] = [
    Browser {
        name: "Edge",
        app: App::installed("msedge", BROWSER_WINDOW),
        exe: EDGE,
    },
    Browser {
        name: "Chrome",
        app: App::installed("chrome", BROWSER_WINDOW),
        exe: CHROME,
    },
];

fn place(area: Rect, cycle: i32, i: i32) -> Rect {
    Rect {
        x: area.x + 5 + (cycle * 37 + i * 173) % (area.width - 620),
        y: area.y + 5 + (cycle * 23 + i * 89) % (area.height - 500),
        width: 540 + (cycle * 13 + i * 31) % 60,
        height: 430 + (cycle * 17 + i * 19) % 50,
    }
}

fn find_exe(browser: &Browser) -> Option<PathBuf> {
    browser.exe.iter().map(PathBuf::from).find(|e| e.is_file())
}

fn open_n(browser: &Browser, exe: &Path, count: usize) -> Result<Vec<Seen>, String> {
    let apps = [&browser.app];
    for n in 0..count {
        desk::start(exe, BLANK)?;
        desk::wait_until(&apps, |s| s.len() == n + 1)?;
    }
    std::thread::sleep(Duration::from_millis(1000));
    let seen = look(&apps);
    if seen.len() != count {
        return Err(format!("opened {} window(s), expected {count}", seen.len()));
    }
    Ok(seen)
}

/// Record empirically what a second start of an already-running browser does
/// with no arguments versus `--new-window`.
fn probe_second_start(browser: &Browser, exe: &Path, report: &mut String) {
    let apps = [&browser.app];
    for (label, extra) in [
        ("no args", &[][..]),
        ("--new-window", &["--new-window"][..]),
    ] {
        let line = match open_n(browser, exe, 1) {
            Ok(_) => {
                let procs_before = desk::processes(&apps);
                let result = desk::start(exe, extra);
                std::thread::sleep(Duration::from_secs(3));
                let wins_after = look(&apps).len();
                let procs_after = desk::processes(&apps);
                match result {
                    Ok(()) => format!(
                        "- {} second start ({label}): windows 1 -> {wins_after}, processes {procs_before} -> {procs_after}",
                        browser.name
                    ),
                    Err(e) => format!("- {} second start ({label}): launch failed: {e}", browser.name),
                }
            }
            Err(e) => format!(
                "- {} second start ({label}): setup failed: {e}",
                browser.name
            ),
        };
        let _ = desk::close_windows(&apps);
        println!("{line}");
        let _ = writeln!(report, "{line}");
    }
}

/// Verify the check itself fails when a browser window is moved too far,
/// missing, or doubled.
fn control(b: &Bench, browser: &Browser, exe: &Path, report: &mut String) -> Result<(), String> {
    let apps = [&browser.app];
    let opened = open_n(browser, exe, 2)?;
    for (i, w) in (0..).zip(&opened) {
        desk::put(w.hwnd, place(b.area, 0, i), State::Normal);
    }
    std::thread::sleep(Duration::from_millis(500));
    let good = look(&apps);
    if !compare_places(&good, &good, b.tolerance).passed() {
        let _ = desk::close_windows(&apps);
        return Err("baseline comparison failed on identical browser windows".into());
    }

    let mut check_fails = |what: &str, v: Verdict| {
        let said = v.problems.join("; ");
        let _ = writeln!(
            report,
            "- {} control ({what}): check says `{said}`",
            browser.name
        );
        if v.passed() {
            Err(format!("the check passed with {what}"))
        } else {
            Ok(())
        }
    };

    // Moved beyond tolerance.
    let mut moved = good.clone();
    moved[0].normal.x += b.tolerance + 1;
    check_fails(
        &format!("one window moved {} px", b.tolerance + 1),
        compare_places(&good, &moved, b.tolerance),
    )?;

    // Missing one window.
    desk::close_window(good[0].hwnd);
    desk::wait_until(&apps, |s| s.len() == 1)?;
    check_fails(
        "one window closed",
        compare_places(&good, &look(&apps), b.tolerance),
    )?;

    // Doubled (3 open when 2 were saved).
    desk::start(exe, BLANK)?;
    desk::wait_until(&apps, |s| s.len() == 2)?;
    desk::start(exe, BLANK)?;
    desk::wait_until(&apps, |s| s.len() == 3)?;
    check_fails(
        "one window doubled",
        compare_places(&good, &look(&apps), b.tolerance),
    )?;

    desk::close_windows(&apps)
}

fn summary_lines(text: &str, app_id: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| l.contains(app_id) && !l.ends_with("...") && !l.contains(" is back "))
        .collect::<Vec<_>>()
        .join("<br>")
}

fn run_case(
    b: &Bench,
    browser: &Browser,
    exe: &Path,
    cycles: i32,
    closed: usize,
    report: &mut String,
) -> bool {
    let label = if closed == 2 {
        format!("{} two windows, both closed", browser.name)
    } else {
        format!("{} two windows, one still open", browser.name)
    };
    let _ = writeln!(report, "### {label}\n");
    let mut table = String::from(
        "| Cycle | Expected | Found | Largest error (px) | Restore (s) | Result |\n|--:|--:|--:|--:|--:|---|\n",
    );
    let mut passed_cycles = 0;
    let mut said: Vec<String> = Vec::new();
    let apps = [&browser.app];

    for n in 1..=cycles {
        let outcome = (|| -> Result<(Verdict, f64, String), String> {
            let opened = open_n(browser, exe, 2)?;
            for (i, w) in (0..).zip(&opened) {
                desk::put(w.hwnd, place(b.area, n, i), State::Normal);
            }
            std::thread::sleep(Duration::from_millis(500));
            let saved = look(&apps);
            b.capture(&apps)?;

            let mut order: Vec<&Seen> = saved.iter().collect();
            order.sort_by_key(|w| w.rect.x);
            order.rotate_left(n as usize % saved.len());
            let (to_close, kept) = order.split_at(closed);
            for w in to_close {
                desk::close_window(w.hwnd);
            }
            desk::wait_until(&apps, |s| s.len() == kept.len())?;
            if kept.is_empty() {
                // Let the browser finish exiting before restore starts it.
                std::thread::sleep(Duration::from_millis(1500));
            } else {
                for w in kept {
                    let mut away = w.rect;
                    away.x += 25;
                    away.y += 15;
                    desk::put(w.hwnd, away, State::Normal);
                }
            }

            let started = Instant::now();
            let text = b.restore().unwrap_or_else(|e| e);
            let seconds = started.elapsed().as_secs_f64();
            std::thread::sleep(Duration::from_millis(1500));
            let now = look(&apps);
            if n == 1 {
                let tag = if closed == 2 {
                    "both-closed"
                } else {
                    "one-open"
                };
                b.picture(&format!("{}-{tag}.png", browser.name.to_lowercase()));
            }
            let mut v = compare_places(&saved, &now, b.tolerance);
            for w in kept {
                let own = now.iter().find(|x| x.hwnd == w.hwnd);
                if own.is_none_or(|x| off_by(&x.normal, &w.normal) > b.tolerance) {
                    v.problems
                        .push("the window left open was not kept in its saved place".into());
                }
            }
            if !v.passed() {
                b.picture(&format!(
                    "{}-{}-fail-{n}.png",
                    browser.name.to_lowercase(),
                    if closed == 2 {
                        "both-closed"
                    } else {
                        "one-open"
                    }
                ));
                let details: Vec<String> = now
                    .iter()
                    .map(|w| {
                        format!(
                            "hwnd={} title_len={} rect={:?} state={:?}",
                            w.hwnd,
                            w.title.len(),
                            w.rect,
                            w.state
                        )
                    })
                    .collect();
                v.problems
                    .push(format!("open now: [{}]", details.join(", ")));
            }
            Ok((v, seconds, summary_lines(&text, browser.app.id)))
        })();

        let row = match outcome {
            Ok((v, seconds, msg)) => {
                if !msg.is_empty() && !said.contains(&msg) {
                    said.push(msg);
                }
                let result = if v.passed() {
                    passed_cycles += 1;
                    "pass".to_string()
                } else {
                    format!(
                        "FAIL: {}",
                        v.problems
                            .join("; ")
                            .replace('\n', "<br>")
                            .replace('|', "/")
                    )
                };
                format!(
                    "| {n} | {} | {} | {} | {seconds:.1} | {result} |",
                    v.expected, v.found, v.worst_px
                )
            }
            Err(e) => format!(
                "| {n} | | | | | FAIL: {} |",
                e.replace('\n', "<br>").replace('|', "/")
            ),
        };
        println!("{row}");
        let _ = writeln!(table, "{row}");
        if let Err(e) = desk::close_windows(&apps) {
            let _ = writeln!(report, "\n**FAIL** cleanup after cycle {n}: {e}\n");
            let _ = writeln!(report, "{table}");
            return false;
        }
    }

    let ok = passed_cycles == cycles;
    let summary_ok = said
        .iter()
        .all(|s| s.contains("tabs were not saved") && s.contains("can't be told apart"));
    if ok && !summary_ok {
        let _ = writeln!(
            report,
            "**FAIL** {label}: summary wording missing expected no-extension note\n"
        );
    }
    let ok = ok && summary_ok;
    let status = if ok { "PASS" } else { "FAIL" };
    let header = format!("**{status}** {label}: {passed_cycles} of {cycles} cycles\n");
    println!("{header}");
    let _ = writeln!(report, "{header}");
    let _ = writeln!(report, "{table}");
    if !said.is_empty() {
        let _ = writeln!(report, "ContextFlow said:\n");
        for line in said {
            let _ = writeln!(report, "- {}", line.replace("<br>", " | "));
        }
        let _ = writeln!(report);
    }
    ok
}

pub fn all(b: &Bench, cycles: i32, report: &mut String) -> bool {
    let _ = writeln!(report, "## Browsers without extension\n");
    let mut passed = true;
    for browser in &BROWSERS {
        let Some(exe) = find_exe(browser) else {
            let _ = writeln!(
                report,
                "**FAIL** {}: not installed on this runner\n",
                browser.name
            );
            passed = false;
            continue;
        };
        probe_second_start(browser, &exe, report);
        let _ = writeln!(report);
        match control(b, browser, &exe, report) {
            Ok(()) => {
                let _ = writeln!(
                    report,
                    "**PASS** {} control check fails when it should\n",
                    browser.name
                );
            }
            Err(e) => {
                let _ = writeln!(report, "**FAIL** {} control check: {e}\n", browser.name);
                passed = false;
            }
        }
        let _ = desk::close_windows(&[&browser.app]);
        passed &= run_case(b, browser, &exe, cycles, 2, report);
        passed &= run_case(b, browser, &exe, cycles, 1, report);
    }
    passed
}
