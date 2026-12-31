# Roadmap: what is left, what to improve, and ideas

This is the one list of work still to do. The next coding tasks, ready to
pick up one by one, are in [NEXT_TASKS.md](NEXT_TASKS.md). Other documents link here instead of
keeping lists of their own. Written 16 November 2026, re-evaluated 1 December 2026; update it when an
item is done or a decision changes.

How the project is built is in [ARCHITECTURE.md](ARCHITECTURE.md) (short) and
[SOFTWARE_ARCHITECTURE.md](SOFTWARE_ARCHITECTURE.md) (full).

---

## 1. Where the project stands, and the evaluation of 1 December 2026

* The six-step plan of November 2026 is finished, and so are the fixes and
  features made after it (see ARCHITECTURE.md, section 3).
* `cargo fmt`, `cargo clippy -D warnings` and the test suite pass, and CI runs
  them on every push. About 410 Rust tests, 12 interface tests and the
  extension's tests.
* Distribution is through GitHub for now: an unsigned installer attached to a
  Release, and a browser extension installed with Developer mode.
* Version in the code is `0.5.1`. The newest release is on the Releases page;
  releases have not been marked pre-release since `v0.2.0`.

**The honest evaluation.**

1. **The biggest risk is not missing features; it is that 12 features have
   never been seen on a real desk** (section 3). Every one passes its tests,
   but development never runs a real switch on the live desktop, so the first
   real run will find problems that tests can't. Each new feature added before
   that makes the first real run harder to untangle. **Nothing new should be
   started before the owner has been through section 3**, except what the
   owner asks for.
2. **The roadmap's old "next" item was not supported by evidence.** "Telling
   windows apart by more than their title" was listed as 3 days. A real
   capture of the owner's desk found one window per program, so the problem
   did not occur; and the worst case it described (two windows swapping
   places) came from one cause that was cheap to fix: tied windows were paired
   by stacking order, which changes whenever the user clicks. That is fixed
   (windows are paired by title, then by nearest position; see
   SOFTWARE_ARCHITECTURE.md, 8.3). The rest (editors whose title changed or
   repeats) only costs a folder not being saved, which is reported, so it moved
   to "Only with evidence".
3. **The most useful next feature comes from the owner's own words:** "if I
   removed the web pages and apps, that should mean it has been shut off".
   Today the contents of a workspace can only be changed by capturing again;
   there is no way to take one app, tab or folder out of what a workspace
   brings back. That is task 9 in [NEXT_TASKS.md](NEXT_TASKS.md).
4. **The rest of the old list is speculative** (environment variables,
   Explorer tabs, more apps, virtual desktops): each is a guess about what
   users want, and the project has one user so far. They stay, ordered, but
   none is started without a reason from real use.

**Order of work from here:** (a) the owner's real-desk pass and release
(section 2 and 3); (b) task 9, editing what a workspace brings back; (c) fix
whatever (a) finds; (d) only then anything from section 4.

---

## 2. Tasks only the owner can do

In order.

| # | Task | How | Done when |
|---|---|---|---|
| 1 | **Try the current build on a real desk** | `powershell -File scripts\build-installer.ps1`, quit ContextFlow from the tray, run the installer. Then go through section O of [TESTING.md](TESTING.md). | Every line of section O behaves as written, or a problem is noted here. **Partly done 10 December 2026:** checks 1, 3, 4, 12, 13, 14, 16 and 17 pass (3 and 4/12 after fixes, see CHANGELOG), and the real-machine `--ignored` tests pass. **Finished 20 December 2026:** 2, 5, 6, 7, 8, 9, 10, 11 and 15 pass too (on a test database, with test windows only; 5 by switching Windows to the laptop screen only, 7, 11 and 15 by driving the app's interface, 8 and 9 in Chrome with Chrome closed and with it open). Not covered: 11 with Obsidian itself (not installed; a quoted program with a quoted argument was used), and 9's "a tab you already had open is not pulled into a group". Found, see the list under this table. Found: Calculator, Photos and other classic Store apps are left out of captures (they run inside a shared Windows host process), which the README now says. |
| 2 | **Record the switch**: **done** (a real recording, `docs/images/switch-demo.gif`, opens the README) | An illustration is in place (`docs/images/switch.gif`, drawn by `docs/demo/switch-demo.html`). A real recording is still better once the real-desk pass is done: 15 to 20 seconds, about 900 px wide, a few MB at most (ScreenToGif exports one); save it over `docs/images/switch.gif`. | The README shows a real switch. |
| 3 | **Tag the first release**: **done 9 December 2026 as a pre-release; `v0.2.0` tagged 20 December 2026 as the first full release** | `v0.1.0` built and published by the release workflow (installer, standalone programs, checksums). For the first full release, after task 1: raise the version in `Cargo.toml`, `app/package.json` and `app/src-tauri/tauri.conf.json`, move CHANGELOG's Unreleased under it, then `git tag vX.Y.Z` and `git push origin vX.Y.Z`. | The Releases page has a release that is not marked pre-release. |
| 4 | **Replace the placeholder app icon**: **done 20 December 2026** (source in `app/icon-source/`: two rows of panes sliding past each other; deep teal `#096D70`, paper `#F4F2EC`, mint `#7DE5CB`, with a simpler version for 16–32 px) | Put the real picture in `app/app-icon.png` and run `npx tauri icon app-icon.png` in `app/`. | The installer and tray show the real icon. |
| 5 | **Install and uninstall once on a clean Windows** (a virtual machine is enough) | Run the installer, do the main flow, uninstall. | Nothing is left behind and nothing needed a developer tool. |

**Found in the real-desk pass of 20 December 2026** (none blocks a release):

* **Fixed:** taking a folder out of a workspace wrote the window's name in the
  version's note ("Removed the folder 'Home'" for `C:\Windows`); it now writes
  the path, as the dialog shows it.
* **A removed pinned tab can come back from Chrome itself.** Chrome reopens a
  profile's pinned tabs from its last session when that profile's first window
  opens. ContextFlow opened only the kept tab, but the tab taken out of the
  workspace was still pinned in Chrome's last session, so it came back. It goes
  away once Chrome's session no longer has it pinned. Worth a line in the
  README if it is seen in real use; not something ContextFlow can stop.
* **Fixed after 0.2.0:** the "ready in" time included waiting for cleanup. A cleanup rule for a
  program that hides to the tray (Discord) made a switch report "ready in
  6.1 s" although the windows were in place after 2 ms (the report waits for
  the cleanup by design, `cf-app/src/session/restore.rs`). If the ready card
  feels slow with cleanup rules, show the time without the cleanup wait.
* **Fixed in 0.2.2:** removal notes showed as "Your note". A version made by
  taking something out keeps the earlier version's notes and adds its own, and
  a restore printed the last one as "Your note: Removed explorer". It also hid
  the note you had written, and the next automatic save then dropped it. The
  added lines are now counted, and your own last note is shown and kept.

Deliberately later, when the project goes beyond GitHub: publish the extension
to the Chrome and Edge stores (their extension ids then go in
`crates/cf-browser/src/install.rs`, which today allows only the unpacked id),
and sign the installer (`CONTEXTFLOW_SIGN_THUMBPRINT` is already supported by
the build script and both workflows).

---

## 3. Built but not yet seen working on a real desk

These pass their tests with a fake desktop, and where possible a small real
probe. On 20 December 2026 the ones covered by section O of TESTING.md were
seen working on a real desk (pinned tabs, tab groups, browser profiles, Explorer
tabs, a smaller screen, cleanup alongside the restore, taking things out,
"Delete older versions"). Not yet seen: virtual desktops, per-workspace
environment variables and the extra editor adapters.

| Feature | What was checked | What to look for |
|---|---|---|
| Stacking order and focus after a switch | Fake desktop; a harmless call on an invalid window | The window that was on top is on top, and typing goes into it. |
| Cleanup running alongside the restore, both cleanups together | Unit tests of the threading | With cleanup rules, the new desk appears without waiting for old programs to close. |
| Force close leaves a program that is asking to save | Fake tests, and a real message box was detected | An editor showing "Save changes?" is not ended and is reported. |
| Windows Terminal tabs | A real capture and a real launch of a test window | A full switch reopens the window with a tab per folder, in place. |
| Windows saved on a larger display | Unit and engine tests | Side-by-side windows stay side by side on the laptop screen. |
| Explorer windows with several tabs | Tests with made-up data | Each tab of one window reports the same window; check with `cargo test -p cf-detect real_explorer -- --ignored --nocapture`. |
| PowerShell tabs come back in their current folder | The hook text is tested in a real Windows PowerShell; a real Windows Terminal tab that moved was saved with its new folder (temporary profile and database) | `contextflow terminal hook install`, open a new PowerShell tab, `cd`, capture, restore: the tab comes back in the folder you moved to. |
| Tab groups come back | Engine tests, the extension against a fake browser, and the capture and request data | Group tabs in Chrome (a title and a colour), capture, close the window, restore: the same tabs are grouped with the same title and colour. Needs the extension reloaded (0.4.0: it asks for a new permission, "tab groups") and the new build installed. |
| Tabs reopen in their own browser profile | Resolver and engine tests; a real read-only capture found the right profile folder | Restore a window from each of two profiles: each opens in its own. |
| Pinned tabs come back pinned | Engine tests, the extension against a fake browser, and the real helper program passing a request on | Restore a window with pinned tabs, once with Chrome closed and once with it open: the same tabs are pinned again. Needs the extension reloaded (version 0.3.0) and the new build installed. |
| Two same-titled windows keep their own places | A pure pairing function with tests, and an engine test that fails on the old code | Check 14 in section O of TESTING.md. |
| Taking things out of a workspace (**×** on an app row, "Choose what to keep…") | Unit tests, interface tests against the sample backend, and a command-line run on a temporary database | Check 15 in section O of TESTING.md. |
| Leaving a workspace says nothing about not saving (and a save switch) | Interface tests and autosave tests | Check 13 in section O of TESTING.md. |
| "Delete older versions" in the History tab | Interface tests and the storage tests behind it | Check 7 in section O of TESTING.md. |
| Virtual desktop awareness (skip apps already open on another desktop) | Fake-desktop engine tests (real restore, dry run, current-desktop priority, error fallback) and a Windows smoke test; probe with `cargo test -p cf-windows real_other_desktop_windows -- --ignored --nocapture` | Move an app to Desktop 2, restore a workspace containing it on Desktop 1: ContextFlow leaves it on Desktop 2, starts no second copy, and reports `Other desktop` (`OTHER_DESKTOP`). |
| Per-workspace environment variables (Focus rules tab) | Core validation/redaction tests, storage export + raw-file backup scrubbing tests, engine cold-start vs running-editor tests, real PowerShell child-command env test, and masked/reveal UI tests | Add a variable in Focus rules, cold-start a terminal/editor or start command via restore: the child sees the variable, while exports, backups and logs never contain it. |
| Additional editor adapters (Cursor, Windsurf, VS Code Insiders, Sublime Text, Notepad++) | Unit tests in `cf-detect` for titles, session/storage parsers, and `build_state` | Capture a workspace with any of these open and verify their folders/files are saved and reopened. |
| Opt-in Microsoft Office document restore (Word, Excel, PowerPoint) | Unit and engine tests in `cf-detect`, `cf-engine`, `cf-app`, and `cf-config` with mock MRU data and temp files | Enable `capture.office_documents` in Settings → Capture, capture a test Word/Excel/PowerPoint document, close it, and restore: verify it reopens in place, skips already-open files, and falls back cleanly on unsaved/ambiguous/Protected View/cloud windows. |

---

## 4. Improvements, in order of value

Sizes are estimates. "Done when" is the test for finishing.

### Worth doing next

| # | Improvement | Why | Size | Done when |
|---|---|---|---|---|
| 1 | **Edit what a workspace brings back** (task 9 in NEXT_TASKS.md): **done 2 December 2026** | The owner asked for it: take an app, a tab or a folder out of a workspace, so what no longer belongs there isn't reopened or saved. Done: the logic, the command line, a **×** on each app row and a "Choose what to keep…" dialog for tabs, folders and repositories. | Done | Unticking Chess saves a new version without it, and the next switch doesn't open it (check 15, TESTING.md). |

### Good, but only after the owner's real-desk pass

None of these has a real user asking for it yet.

| # | Improvement | Why | Size |
|---|---|---|---|
| 2 | **Virtual desktops**: **done 2 December 2026** | Windows on another virtual desktop are detected via `IVirtualDesktopManager` (shell-cloaked, non-UWP-frame windows only), left where they are, and reported as `Other desktop` (`OTHER_DESKTOP`) instead of launching a second copy. | Done |
| 3 | **Environment variables per workspace**: **done 2 December 2026** | Local-only SQLite storage (`env_json`, migration 10), redacted `Debug`, scrubbed from user backups, excluded from exports and logs, masked on load with on-demand reveal in Focus rules, and injected only into freshly launched terminals, editors, and workspace start/stop commands. | Done |
| 4 | **Every tab of an Explorer window** | Only the front tab is saved. Reopening tabs needs a reliable way to drive Explorer, which is not known yet. | Unknown |
| 5 | **More apps**: **editors + opt-in Office done** | Added `cf-detect` adapters for **Cursor**, **Windsurf**, **VS Code Insiders**, **Sublime Text** (`Session.sublime_session`), **Notepad++** (full-path titles + `session.xml`), and opt-in **Microsoft Office** (Word, Excel, PowerPoint via read-only `File MRU` registry lists; off by default). | Done |
| 6 | **An updater** | People on an old build stay on it. Tauri has an updater; it needs signed update files. | 2 days, after signing |

### Only with evidence

Do these when a measurement or a report shows the need, not before.

| Improvement | The evidence to wait for |
|---|---|
| Telling editor windows apart by more than their title | A capture that warns "couldn't be worked out" for a window the owner cares about. (Two same-titled windows already keep their places at restore; this is about saving a folder for them.) |
| Event-driven window detection instead of polling | A measured switch where polling is a real share of the time. The first poll is already at 25 ms. |
| One database connection owned by the tray app | Database contention or slow start-up actually seen. |
| Progress streamed to the plain command line | People using long restores from a terminal and asking. The on-screen card already shows progress for icon launches. |
| One placement instead of two for new windows | Someone seeing a window visibly jump. |
| Encrypting the database | A real requirement. It needs an encrypted SQLite build, not just a key store; a stolen laptop is already covered by disk encryption, and exports can already be encrypted. |

---

## 5. Ideas, not yet weighed

Each needs a short look before it becomes a plan.

* **Switch automatically**: when docking or undocking, on a known Wi-Fi
  network, at a time of day, or before a calendar meeting. Only once a manual
  switch is trusted, because an automatic one that goes wrong is more
  surprising.
* **Sound and power per workspace**: mute or pause on entering a meeting
  workspace, a power plan for heavy work. Useful, but a different kind of
  feature from putting windows back.
* **A workspace per virtual desktop**: bind a workspace to one of Windows'
  own desktops and switch both together.
* **A first-run demo**: a sample workspace that shows a switch before the user
  has saved anything.
* **Checklists and bullet points in the return note** (asked for by the owner,
  31 December 2026): the note you leave is plain text today. It could hold
  bullet points, or a short checklist to tick off when you come back. To work
  out: how it fits on the small corner card, whether items can be ticked there,
  and whether unfinished ones carry over to the next note.
* **Switch timings over time**: `doctor` shows the last switch; a short
  history would show whether a change made things faster or slower.
* **Share a workspace as a template**: export exists; a template would leave
  out personal paths and ask for them on import.
* **Other languages**: Explorer's window titles are read in English to tell
  whether a folder is already open. Matching by window handle is language
  free; this last use of the title could go the same way.

---

## 6. Looked at and turned down

So they are not proposed again without new facts.

| Idea | Why not |
|---|---|
| A helper with `uiAccess` to move administrator windows | Needs a signed program in a protected folder; the installer is per-user and unsigned. The report already says which window needs moving by hand. |
| Reading all processes in one kernel call | A full window scan takes about 65 ms and happens a few times per switch. No visible gain for unsafe, poorly documented calls. |
| Replacing the two reader threads in the Git helper | They are what make the timeout possible, and cost almost nothing. |
| Matching VS Code windows by command line or window class | One process hosts every VS Code window, and every window of an app has the same class. |
| A new feature for "open this vault or project" | A workspace's start command already does it; see [COMMANDS.md](COMMANDS.md). |

---

## 7. Housekeeping notes

* Four small helpers exist only for tests (`content_hash`, `dacl_entries`,
  `stop_handle`, `raw_connection`). They are small and used; leave them.
* The pipe and its protocol still carry the name "Agent" from an earlier
  design. Renaming would change the protocol for no gain.
* `docs/history/` holds the original plan and blueprint, unchanged. They
  describe the past.
* Every capture starts from `CaptureOptions::from_config` (in `cf-app`) and
  changes only what differs. Don't build the options by hand again: five
  hand-built copies had drifted (the CLI's `diff --live` looked up no editor
  folders).
* Known duplication left on purpose: the "close on outside click or Escape"
  code in `IconPicker.tsx` and the menu in `ui.tsx` (the menu also handles
  arrow keys, so a shared hook would split its key handling). `WorkspaceView.tsx`
  has been split into `WorkspaceView.tsx`, `WorkspaceOverview.tsx`,
  `WorkspaceHistory.tsx`, and `WorkspaceDialogs.tsx`.

---

## 8. Working on this project

1. Read [ARCHITECTURE.md](ARCHITECTURE.md), then this page.
2. Before saying anything is done, run `cargo fmt --all`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, and `npm run typecheck` in `app/` when the
   interface or its generated types changed. `powershell -File scripts\check.ps1`
   runs all of them the way CI does.
3. Never test with a real restore, switch or leave on the desktop you are
   working on. Use tests, `--dry-run`, or a separate database (`--db`).
4. Prefer removing and reusing to adding. Check whether the feature already
   exists before building it.
5. Update the documents in the same change, and tick the item off here.

## Readiness review · 30 December 2026

**8/10** across core usefulness (3/3), reliability evidence (2/3), ease of use (1.5/2) and release readiness (1.5/2).

Automated restore tests cover many cases. Section 3 still needs evidence that switching and undo work on a real desktop.

- [ ] During the owner’s section 3 pass, record expected and actual results for the remaining unverified features in the updated section 3 table. Include a switch back after disconnecting a monitor, using disposable windows.
- [ ] For each mismatch, save a redacted layout and add a regression test. Repeat the switch and undo three times with no windows stranded off-screen before starting new features.

The automated engine suite now repeats a two-window restore three times after
removing a left-hand external display and reversing window order. The December
20 observations in section 3 still stand. Real undo, virtual desktops, environment
variables and extra editor checks remain separate from this simulation.

## What would earn 10/10

Switching workspaces restores the intended windows and leaves a dependable way back when the desk changes.

- [ ] **Core usefulness (3 points)** — Follow section 3 before new feature work. Record which windows should move, stay put or reopen for each scenario. Use disposable documents so the owner can check unsaved work safely.
- [ ] **Reliability evidence (3 points)** — Include two similar titles, a closed application, a changed display scale and a missing monitor. Save expected versus actual placements and the undo result without personal titles.
- [ ] **Ease of use (2 points)** — After the owner pass, address observed confusion first. Check that a partial restore names the affected app, explains what was left alone and offers a clear recovery action.
- [ ] **Release readiness (2 points)** — Run the installer and extension together on a clean Windows account, then upgrade with saved desks. Verify backup restoration and extension reconnection. Document manual steps and any remaining unsigned-build warnings.

Reassess from 8/10 against the four categories above. Keep credit for existing evidence. For each completed check, record the build, environment, expected and observed result, and a link to the test or anonymised notes. Reserve full marks for demonstrated results with no unresolved critical failures in the supported workflow.

## Critical review · 30 December 2026

The tray already has Resume for parked workspaces (`shell.rs:71`), and `RestorePanel.tsx` already shows per-step results with retry for failed programs. All **163** `cf-engine` tests pass locally.

- **ADD (`partial`, after section 3):** Extend `RestorePanel.tsx` with a clearer summary of skipped/failed apps and reasons.
- **CUT:** Freeze new editor/Office adapters, auto-switching triggers (Wi-Fi/calendar/time), sound/power plans, DB encryption, and Explorer multi-tab hacks.
- **Real-world run:** Finish section 3's remaining checks (virtual desktops, environment variables, extra editor adapters), plus additional checks for monitor disconnect, DPI change, and repeated undo, then clean-Windows install and upgrade.
