# Next tasks

Reviews of the project were pasted in and checked against the code (26 and
27 November 2026). This page is the result: what is worth doing, in order,
with enough detail to do each task without the conversation it came from.
What was turned down, and why, is at the end, so it isn't proposed again.

**No coding task is open.** Tasks 1 to 9 are done; their record is at the end. Do
not start anything else from [ROADMAP.md](ROADMAP.md) before the owner has been
through its section 3 (the real-desk pass).

When a task is done, tick it here and update [ROADMAP.md](ROADMAP.md).

---

## Rules for working on these

* Work in `C:\Users\mmurp\ContextFlow` on `main`. Don't commit, push, branch or
  create worktrees unless the owner says so. Leave changes uncommitted and say
  which files are new.
* Never run a real restore, switch or leave on the desktop. Use tests,
  `--dry-run`, a separate database (`--db`), or `npm run preview:mock`.
* Before calling a task done, run all of these and report the real counts:
  * `cargo fmt --all`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
  * `node extensions/browser/test/pinning.test.js`
  * in `app/`: `npm run typecheck` and `npm test`
* If `cargo test` fails with "Access is denied" on
  `target\debug\contextflow-browser-host.exe`, Chrome is running that file.
  Close Chrome, or run `cargo test --workspace --exclude cf-cli` plus
  `cargo test -p cf-cli --bin contextflow --bin contextflow-launch`, and
  say that the helper's own tests did not run.
* Use the Edit and Write tools for file changes. Shell heredocs break on
  quotes and Windows backslashes.

---

## [DONE 27 Nov] Task 6. Tabs reopen in the browser profile they were saved from

**Size:** 3 days. **Why first:** the owner has five Chrome profiles. Today a
restored window opens in whichever profile Chrome used last, so work tabs can
open signed in as the wrong person. Of the three tasks, this one is a
correctness and privacy problem; the other two are polish.

**The hard part, and why the review's version doesn't work.** To open a window
in a profile, Chrome needs the profile's folder name:
`chrome.exe --profile-directory="Profile 2" --new-window <urls>`. Nothing tells
ContextFlow that name today:
* The `profile_id` the extension sends is a random id it made up and keeps in
  `chrome.storage.local`. It is not the folder name.
* An extension can't read its own profile's folder name.
* Chrome's `Local State` file (`%LOCALAPPDATA%\Google\Chrome\User Data\Local State`,
  JSON, key `profile.info_cache`) lists every folder with its display name and
  signed-in email, but says nothing about which one a given extension runs in.

**Step 1: find the mapping, by measuring first.** The random id is stored by
Chrome in the profile's own folder:
`<User Data>\<profile folder>\Local Extension Settings\dklnklfompfninkhpanjobnohejplfnj\`
(a LevelDB folder; `dklnk…` is `EXTENSION_ID` in `crates/cf-browser/src/install.rs`).
Before writing code, check on this machine whether the id can be found there
as plain text:
1. `contextflow browser status` shows the extension connected; read the id from
   the live file name in `%APPDATA%\ContextFlow\ContextFlow\data\browser\live\`
   (`chrome-<id>.json`).
2. Search each profile folder's `Local Extension Settings\dklnk…\` files
   (`*.log` and `*.ldb`) for that id as bytes. Do it read-only, with Chrome
   open (copy the files first if they are locked).
3. Write down which folder has it. If it is found in exactly one folder, use
   this way. If it isn't found as plain text (LevelDB can compress), use the
   fallback: the extension asks for its signed-in email
   (`chrome.identity.getProfileUserInfo`, the `identity.email` permission) and
   sends it, and the helper matches it to `user_name` in `Local State`.
   Profiles with nobody signed in then get no folder.
Record what was measured in this file before going on.

**Measured 27 November 2026 (Sonnet), on the owner's machine:** the id is
stored as plain text. In `Local Extension Settings\dklnk…\000003.log` (the
LevelDB log, readable while the browser runs) the bytes are `profileId` followed
by `"<the id>"`. Chrome has the extension in exactly one of five profiles
(`Profile 2`), Edge in `Default`, and in each the id matched the live file the
helper wrote for that browser. So the first way works and the email fallback is
not needed for now. Risk: when LevelDB compacts, the value moves into `.ldb`
files; those may be compressed, so a profile can stop matching. The resolver
returns `None` then (nothing is guessed), and capture tells the user.

**Step 2: save the folder with each window.**
* A small resolver in `cf-browser` (new module `profiles.rs`): given the
  browser and the extension's profile id, return the folder name or `None`.
  Pure function over (a list of profile folders, a way to read a file), so it
  is tested with a temporary folder, not the real Chrome folder.
* At capture, put it on `SavedWindow` as `profile: Option<String>`, with
  `#[serde(default, skip_serializing_if = "Option::is_none")]` so old
  snapshots and their hashes don't change. `None` when unknown, ambiguous
  (found in two folders) or Edge without a match. Never guess.
* Only folder names made of letters, digits, spaces, `_` and `-`, and at most
  64 characters, are saved (they go on a command line).

**Step 3: open each window in its profile.**
* `Desktop::open_browser_window` gets the profile:
  `fn open_browser_window(&self, exe: &str, profile: Option<&str>, urls: &[String])`.
  The real desktop (`crates/cf-engine/src/desktop.rs`) puts
  `--profile-directory=<folder>` before `--new-window` when there is one. Update
  the fake in `crates/cf-engine/src/tests.rs` and the example in
  `crates/cf-engine/examples/real_chrome.rs`.
* Already-open tabs are still worked out across all profiles, as now.

**Tests:** the resolver (one match, none, two, unsafe names); a saved snapshot
without `profile` still loads and hashes the same; the engine passes the
profile of each window to the fake and none for old snapshots; the argument
list for the real desktop. **Real check, safely:** capture with
`--dry-run --only chrome` and `contextflow show` (on a temporary `--db`) shows
the right folder for a window you know the profile of. Don't do a real
restore.

**Docs:** section 5.4 and 8.5 of `docs/SOFTWARE_ARCHITECTURE.md`, the README's
browser section, `docs/TESTING.md` (a section O check: windows from two
profiles come back in their own profiles), and remove "Browser profiles" from
`docs/ROADMAP.md`.

---

## [DONE 27 Nov] Task 7. Tab groups come back

**Size:** 2 to 3 days. **Why:** a restored window loses its groups, which for
heavy tab users is most of its order. The channel built for pinned tabs does
most of the work.

**Capture:**
* `extensions/browser/manifest.json`: add the `tabGroups` permission and bump
  the version (to 0.4.0). The unpacked extension must be reloaded once; say so.
* `extensions/browser/background.js`, in `collect()`: for each tab, send
  `group` as `null` or `{ title, color }`, read with `chrome.tabGroups.get` for
  each distinct `tab.groupId` (not `-1`). Also listen to
  `chrome.tabGroups.onUpdated` so renaming a group triggers a push.
* `crates/cf-browser/src/protocol.rs`: `IncomingTab` and `LiveTab` get
  `group: Option<TabGroup>` (`title: String`, `color: String`), validated: a
  title of at most 100 characters, and a colour from Chrome's fixed list
  (`grey`, `blue`, `red`, `yellow`, `green`, `pink`, `purple`, `cyan`,
  `orange`), anything else dropped.
* `crates/cf-browser/src/saved.rs`: `SavedTab` gets `group`, default `None`
  and left out when empty (old snapshots and hashes unchanged).

**Restore:**
* Generalise the pin request in `crates/cf-browser/src/request.rs` into a
  "tidy" request carrying, for one window: the addresses to pin, and the
  groups (title, colour, addresses in order). Keep the file format versioned
  (`"kind": "pin"` files written by the current build should still be read,
  or simply let them expire; they live 60 s).
* `crates/cf-engine/src/browser.rs`: next to `pinned_among`, collect the
  groups of the tabs being reopened, and send them in the same request,
  before the window opens.
* Extension: for a group, find the unpinned, ungrouped tabs with those
  addresses (same rule as pinning: restore reopens only tabs that were not
  open, so a match is a tab it just opened), call `chrome.tabs.group`, then
  `chrome.tabGroups.update(groupId, { title, color })`.

**Tests:** extend `extensions/browser/test/pinning.test.js` (or add
`groups.test.js` beside it, and add it to CI and `scripts/check.ps1`): the
fake `chrome` gets `tabs.group` and `tabGroups.update`; a request groups the
right tabs with the right title and colour, once, and ignores tabs already in
a group. Rust: protocol validation, saved state round trip, the engine sends
the groups of reopened tabs only.

**Docs:** section 5.4 of `docs/SOFTWARE_ARCHITECTURE.md`, the README, a
section O check in `docs/TESTING.md`, and tick "Tab groups" in the roadmap.

---

## [DONE 27 Nov] Task 8. PowerShell tabs come back in the folder they were in (opt-in)

**Size:** 1 to 2 days. **Why:** PowerShell doesn't tell Windows when you
`cd`, so a PowerShell tab is saved with the folder it started in. `cmd` tabs
are already right.

**Why the review's version doesn't work.** It has the prompt send an escape
sequence (OSC 9;9) to Windows Terminal. Windows Terminal keeps that inside
itself; no other program can read it (it only reaches a file when the
terminal closes, and only with "restore previous session" turned on). And it
replaces the user's prompt function, which would break Oh My Posh, Starship
or any custom prompt.

**What to build instead:** the shell tells ContextFlow directly.
* A new command, `contextflow terminal hook install` (and `uninstall`,
  `status`), in `crates/cf-cli`. It adds a clearly marked block to the user's
  PowerShell profile (`$PROFILE.CurrentUserAllHosts`; find the path by asking
  `pwsh` and `powershell` with `-NoProfile -Command`, for each that is
  installed). The block **wraps** the existing prompt instead of replacing it:
  it keeps the old `prompt` function, and the new one writes the current
  folder to `%LOCALAPPDATA%\ContextFlow\shells\<PID of the shell>.txt` when it
  changed, then calls the old one and returns what it returned. Only
  file-system folders (`$PWD.Provider.Name -eq 'FileSystem'`).
* `uninstall` removes exactly the marked block and nothing else; `install`
  run twice doesn't add it twice. Both show what they change. Nothing is
  installed by the app or the installer on its own.
* Capture (`crates/cf-windows/src/shells.rs`, `window_shell_folders`): for a
  `pwsh.exe` or `powershell.exe` shell, use that file if it exists, the
  process is still alive, and the file is newer than the process; otherwise
  the folder read from the process, as today. The same safety rules as now
  apply to what comes out (absolute path, no `;`, must exist).
* Old files for processes that are gone are deleted by capture.

**Tests:** the block is added once, removed exactly, and keeps a custom prompt
working (test the text transformation as a pure function on a sample profile);
capture prefers a fresh file and ignores a stale one or one for a dead process
(pure function with a fake clock and fake process table). **Real check,
safely:** install the hook into a temporary profile file (point the command at
a test path with a flag such as `--profile <path>`), start a `pwsh -NoProfile
-Command ". <that file>; Set-Location C:\Windows; prompt; Start-Sleep 3"`,
and check the file appears with `C:\Windows`. Don't touch the real profile in
testing.

**Docs:** `docs/TESTING.md` (section O), the README's Windows Terminal line,
`docs/COMMANDS.md` (the new command), section 7.4 of
`docs/SOFTWARE_ARCHITECTURE.md`, and remove "PowerShell's current folder" from
the roadmap.

---

## [DONE 2 Dec] Task 9. Take an app, a tab or a folder out of a workspace

**Size:** 1 to 2 days. **Why:** the owner asked for it. A workspace like Chess
brings back an app (and some web pages) it doesn't need any more, and the only
way to change that today is to close everything else and capture again. The
owner's words: removing the pages and apps should mean it is switched off.
(Leaving a workspace with nothing saved in it already does nothing, silently;
see SOFTWARE_ARCHITECTURE.md 6.3.)

**What it does.** A snapshot is never changed (that is a rule of the project).
Removing something saves a **new version**, a copy of the version you start from
without the removed items, marked as made by hand, with a note such as "Removed
Chess". Old versions stay; the History tab can go back.

**Where the logic goes:** `crates/cf-app` (shared by the app and the command
line), as a pure function over `SnapshotPayload`, tested without a database:

```rust
pub enum Removal {
    App(String),                          // application_id: the app, all its windows
    Tab { app: String, window: usize, tab: usize },  // one browser tab
    Folder { app: String, window: usize },           // one editor/Explorer/terminal window's folder
    Repo(String),                         // a tracked Git repository path
}
pub fn remove(payload: &SnapshotPayload, what: &[Removal]) -> Result<SnapshotPayload>
```

Rules (each one is a test):
* `App` removes the application and every window of it (`payload.windows`
  entries with that `application_id`).
* `Tab` removes the tab from the browser state (`cf_browser::BrowserAppState`);
  keep `active_tab` pointing at the same tab, or `None` if it was removed. A
  browser window left with no tabs is removed from the state, and with it the
  matching desktop window entry keeps being saved as a plain window (the
  browser still reopens a window, just with no saved tabs); if the user also
  wants the window gone, they remove the app.
* `Folder` removes that window's folder from the adapter state of an editor,
  Explorer or terminal (`cf_detect::State`); the window itself stays.
* Unknown ids or out-of-range numbers are an error, never ignored.
* The result must pass `cf_core` validation, and **removing nothing is an
  error** (no empty new versions).
* Snapshot hashes are made from the new payload as for any save.

**Saving:** a function in `cf-app` taking the database, the workspace and the
version to start from (default: the latest; refuse if the workspace is archived
or untrusted), calling `Database::create_snapshot_as(..., SnapshotOrigin::Manual)`
and adding the note. Remember a pinned version stays pinned (the new version is
not the pinned one; say so in the result).

**In the app:** `app/src-tauri` command `remove_from_workspace(workspace,
version?, removals)` (add it to `build.rs`, `lib.rs` and
`capabilities/main.json`, as `delete_old_snapshots` was), a wrapper in
`app/src/ipc/client.ts`. In `WorkspaceView.tsx`, the "What comes back" list
(`AppList`) gets a small remove button (an `X` icon with the label "Remove
Chess from this workspace") on each app row, and a confirmation dialog saying
what will be saved ("Saves version N+1 without Chess. Version N is kept.").
Browser tabs and folders can follow in a second step: a "Choose what to keep"
dialog listing each tab, folder and repository with a tick box (the capture
review dialog `components/CaptureReview.tsx` is the model to copy).
Add the sample answer to `src/dev/mockBackend.ts` and tests in
`src/App.test.tsx`: removing an app asks first, then the app's row is gone and
the history shows a new version.

**On the command line:** `contextflow workspace remove <WORKSPACE> --app
chess [--app ...]` (hidden, advanced); `--dry-run` shows what would go.

**Tests to write first:** the rules above for `remove`; saving makes version
N+1 and leaves N untouched (use `Database::open_in_memory`); removing the last
app of a workspace leaves a version with no applications, and then
`autosave::decide` returns `NothingTracked` for it (leaving that workspace
saves nothing and says nothing). Real check, safely: on a temporary database
(`--db`), capture, remove an app with the command, `show` the new version.

**Docs:** README (what you can do with a workspace), COMMANDS.md,
SOFTWARE_ARCHITECTURE.md section 7.3 (versions: a hand-edited version), a check
in section O of TESTING.md, and tick the item in ROADMAP.md.

---

## Looked at and turned down

| Review point | Verdict | Evidence |
|---|---|---|
| Batch files (`npm`, `build.cmd`) can't be started without `cmd /c` | **Wrong.** | Tested on 26 November: a `.cmd` file with a space in its path and its argument ran and received the argument intact, and `npm --version` ran, both through the start-command code as it is. Rust's standard library starts `.bat` and `.cmd` files through `cmd.exe` itself, with safe quoting. |
| Elevated windows fail silently | **Already handled.** | Moving a window of a program running as administrator is reported as "needs your attention" with the reason; force-ending one says "(it may be running as administrator)". |
| Dialogs lack `role="dialog"`, `aria-modal` and a focus trap | **Mostly wrong.** | All dialogs have all three. Only the palette let Tab out (task 3). |
| Virtual desktops: restore moves windows on other desktops | **Partly wrong.** | Windows on other desktops are hidden ("cloaked") and skipped, so they are not moved. The real gap is that a program open only on another desktop can be started a second time. It is already on the roadmap and needs a decision first. |
| Placing a maximized window on another monitor three times causes flicker | **Wait for evidence.** | It happens only for maximized or minimized windows moving to a monitor with another DPI, and the repeat is there because those windows rescale themselves. Change it only if flicker is actually seen. |
| Merge 13 crates into 4 or 5 | **No.** | The review itself names the strict layering as a strength. Build time is not a problem in practice, and the merge would touch every file for no user-visible gain. |
| A state store (Zustand) because `App.tsx` has eight state values | **No.** | Eight values in the top component is normal for React. No slowness has been seen, and the change would add a dependency and rewrite the app's wiring. |
| Signing, an updater, store-listed extension | **Later, as decided.** | Distribution is through GitHub for now. An updater needs signed update files, so it comes after signing. |
| A cache of program paths, and a stack buffer, in the window scan (27 Nov) | **No: measured.** | One scan of this desk found 5 windows from 5 programs and took 0.29 ms (`cargo test -p cf-windows --release window_scan_cost -- --ignored --nocapture`). A program's path is only looked up for windows that pass the filters, not for every window the system lists, so the "80–120 windows" premise doesn't apply. Even polling every 25 ms, this is noise. |
| A test that the export key is wiped (27 Nov) | **No.** | The proposed test calls `zeroize()` on its own array and checks it, which tests the `zeroize` library, not ContextFlow. Whether the compiler removes the wipe is exactly what that library guarantees. |
| Compress snapshots in the database (27 Nov) | **No: measured.** | The owner's real database: 26 snapshots, 86 KB of snapshot text in all (largest 6 KB), a 252 KB file. Auto-saves are only written when something changed, and only the newest five per workspace are kept. Compressing would save tens of kilobytes and make the stored snapshots unreadable with ordinary tools. |
| Have the PowerShell prompt send OSC 9;9 to Windows Terminal (27 Nov) | **Changed into task 8.** | Windows Terminal keeps that to itself, and the proposed prompt replaces the user's own. Task 8 has the shell report to ContextFlow instead, and wraps the existing prompt. |

---

## Done: tasks 1 to 5 (26 November 2026)

Cleanup listing once less, no input-queue join for hung windows, Tab kept in
the palette, interface tests (`npm test`), and the export key wiped. What was
and wasn't checked:

* **Task 1:** `running_apps` lists twice, not three times. The new test fails
  on the old code (3 listings) and passes now (2). On the real system the
  count is higher, because `protected_pids` lists once more on its own; that
  one is left alone.
* **Task 2:** `focus_window` no longer joins the input queue of a window that
  is not responding. A hung window can't be made safely in a test, so this
  was checked by reading the code and by the existing invalid-handle test.
* **Task 3:** Tab stays on the palette's search box. Checked by an automated
  test, which fails if the fix is removed.
* **Task 4:** `npm test` in `app/` (Vitest, jsdom 26, Testing Library) runs
  8 tests against the sample backend. Each of three fixes was undone in turn
  and a test failed each time; restored, all 8 pass. CI and
  `scripts/check.ps1` run it. jsdom 26 and not 27, because 27 needs a newer
  Node than the 20.18 on this machine.
* **Task 5:** the export key is wiped when dropped (`Zeroizing`, plus
  aes-gcm's `zeroize` feature for the cipher's own copy). The passphrase
  itself is not wiped. The existing seal tests prove encryption still works;
  that the memory is wiped is not tested.

## Done: task 6, browser profiles (27 November 2026)

`cf-browser/src/profiles.rs` finds the profile folder; `SavedWindow.profile`
carries it (left out when unknown, so old snapshots and hashes are unchanged);
`Desktop::open_browser_window` takes the profile and the real desktop adds
`--profile-directory=<folder>` (only `Default` or `Profile <n>` is ever used).
* **Checked for real, read-only:** `cargo test -p cf-browser real_profiles --
  --ignored --nocapture` finds Chrome's extension in `Profile 2` and Edge's in
  `Default`; a real capture into a temporary database saved `Profile 2` on the
  Chrome window.
* **Checked with fakes:** the resolver (one match, none, two, unsafe names),
  saved state with and without a profile, the engine passing each window's
  profile, and the command-line arguments.
* **Not checked:** a real restore into a profile (no real restores during
  development). Do check 10 in section O of `docs/TESTING.md` on a real desk.
* **Changed from the plan:** the folder-name rule is stricter than planned
  (`Default` or `Profile <number>` only), because a name with a space could
  otherwise carry an extra word to the browser.

## Done: task 7, tab groups (27 November 2026)

* **Capture:** the extension (0.4.0, new `tabGroups` permission) reports each
  tab's group; `TabGroup { title, color }` is checked in `cf-browser`
  (`protocol.rs`: a known colour, a clean title of at most 100 characters, never
  on a pinned tab) and saved as `SavedTab.group` (left out when none, so old
  snapshots and hashes are unchanged).
* **Restore:** the request file now carries `groups` (`request.rs`,
  `GroupRequest`; `write_pin_request` is kept as a wrapper, and old request
  files still read); `Desktop::request_pins` takes the groups; the engine
  collects the groups of the tabs it is reopening (`groups_among`); the
  extension pins, then groups.
* **Checked with fakes:** the extension against a fake browser (capture of
  groups; grouping in one window with title and colour; refusing a bad colour,
  pinned and already-grouped tabs; a late tab joining the group; pins before
  groups), the protocol and saved-state round trips, the request file, and the
  engine's group list. **Not checked:** a real Chrome grouping real tabs.
  Do check 9 in section O of `docs/TESTING.md`.

## Done: task 8, the PowerShell hook (27 November 2026)

* `cf-app/src/terminal_hook.rs`: the block (it runs the existing prompt first
  and returns its text unchanged, then writes the folder), adding and removing
  it as text functions, and install/uninstall on a file. `contextflow terminal
  hook install | uninstall | status [--profile <file>]` is a hidden
  (advanced) command, listed at the end of `contextflow --help`.
* `cf-windows/src/shells.rs`: a report in
  `%LOCALAPPDATA%\ContextFlow\shells\<pid>.txt` is used when it is small,
  has a folder on its first line and was written after the process started;
  otherwise the process's own folder. Capture deletes reports of ended shells.
* **Changed from the plan:** the block runs the existing prompt *first*, so
  tools that read the result of the last command (Starship, Oh My Posh) see it
  untouched; and tidying happens in capture, not only when a terminal is open.
* **Checked for real:** the block run in a real Windows PowerShell with a
  custom prompt (the prompt text is unchanged and the folder is written; part
  of the normal test run, skipped if PowerShell can't start). End to end with a
  temporary profile and database: a real Windows Terminal PowerShell tab that
  started in the project folder and moved to `C:\Windows` was saved as
  `C:\Windows`; both files were removed by the next capture; `uninstall` left
  nothing behind (a profile that was only the hook is deleted).
* **Not checked:** the real profile (never touched), PowerShell 7 (not
  installed here), and Starship or Oh My Posh (not installed). Do check 12 in
  section O of `docs/TESTING.md` on a real desk.
* **A trap found while testing, for whoever tests this next:** Windows
  Terminal reads `;` in a command line as its own separator, so a PowerShell
  command passed through `wt` must not contain one. Use a script file with
  `-File`.

## Done: pairing identical windows by position (1 December 2026)

Not one of the numbered tasks: the roadmap's old "telling windows apart" item,
cut down to the part the evidence supported. `crates/cf-engine/src/pairing.rs`
pairs saved and open windows by title and then nearest position (a pure
function, 7 tests); `finish` uses it. A test with two same-titled windows
listed in the opposite stacking order fails on the old code and passes now.
Not changed: how editors' folders are found (see ROADMAP.md, "Only with
evidence"). Checked with fakes only; the real-desk check is two windows of one
app with the same title, moved around, then restored.

## Done: fixes from the owner's real-desk pass (1 December 2026)

Found by the owner while going through section O, then reproduced and checked on
the real desk (with permission, on the owner's own windows):

* **A window not in the workspace stayed on top (Steam over a restored VS
  Code).** Cause: `raise_window` used `HWND_TOP`, which Windows ignores for
  another program's window that is not in front, while still reporting success.
  Reproduced (Steam above VS Code after a restore), fixed (top-most then
  ordinary), and re-checked: after the restore the windows came out in the saved
  order with Steam below all of them. `raise_window` in
  `crates/cf-windows/src/control.rs`.
* **Windows Terminal was not saved when two windows were open.** Cause: the
  window's shells were found below its process, but Windows Terminal keeps all
  windows in one process, so every tab looked like it belonged to every window,
  and the rule "windows that can't be told apart save nothing" removed them.
  Fixed by asking which terminal window owns each tab's console window
  (`PseudoConsoleWindow`, `shells.rs`). Checked for real: two windows in one
  process (one with two tabs) were saved with the right folders each, the whole
  terminal was killed, and the restore brought back two windows in their places
  with the right tabs.
* **Not fixed, not understood:** twice Claude's own window showed as minimized
  after a restore served by the *installed* (older) app, and not after restores
  run in-process with the new build (five runs). The older raise is the likely
  cause; check it on the next pass.
* **Test mistake, so you know:** a first attempt at an automated test of the
  raise opened two Notepad files. New Notepad keeps all files as tabs in one
  window, so it left two extra tabs (`cf-raise-a.txt`, `cf-raise-b.txt`) in the
  owner's Notepad. That test was removed; close those two tabs.

## Done so far in task 9: taking things out of a workspace (2 December 2026)

* `cf-app/src/edit.rs`: `remove` (pure) and `remove_from_workspace` (saves the
  next version, origin manual, note per removal), with 12 tests. Apps, tabs,
  folders and repositories all work there.
* `contextflow workspace remove <WS> --app/--tab/--folder/--repo [--version N]
  [--dry-run]` (hidden). **Checked for real** on a temporary database: capture,
  dry run, remove, version 2 saved without the app, version 1 untouched, an
  unknown name refused.
* App: command `remove_from_workspace` (build.rs, lib.rs, main.json capability),
  `api.removeFromWorkspace`, and a **×** on each app row of the Overview with a
  confirmation dialog. Two interface tests against the sample backend, which now
  remembers removals.
* **Choose what to keep…** (`components/KeepDialog.tsx`): every app, tab,
  folder and repository of the shown version as a checklist; unticked things go
  into one `remove_from_workspace` call. The snapshot detail now lists each tab
  and folder with its position. One more interface test.
* **Not checked:** the dialog and the new command in the real Tauri app (only
  the sample backend and compiling). Do check 15 in section O of
  `docs/TESTING.md`.
