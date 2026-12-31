# Changelog

All notable changes to ContextFlow are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.5.1] - 2026-12-31

### Added

- **Your note is on the card when you switch back**: the card in the corner
  shows the note you left, above how many apps came back, and stays up longer
  so you can read it. It does for every way back, **Resume** included. Before,
  you had to open ContextFlow to see it. The note boxes now ask "What's next?"
  instead of what you were doing.
- **See how a workspace looked before you switch**: the workspace page and the
  switcher (Ctrl+Alt+W) show a small drawing of the displays and where each
  window was, in the version a restore would use. Minimized windows, and windows
  that were off every display, are listed under it. It is drawn from what was
  already saved, and window titles are not shown. The switcher is wider to make
  room for it.
- **Real pictures in that drawing, if you want them**: **Show real pictures**
  on the workspace page (or Settings → Capture) keeps a small picture of each
  window you save, so you recognise a workspace at a glance. This is off until
  you choose it, because pictures can show private things such as emails or
  messages: they stay on this computer and are deleted when you turn them off.
  Only the newest five versions of a workspace and its pinned one keep theirs,
  and they are in no export or automatic backup. Programs and window titles you
  exclude or hide get no picture, but a private browser window can't always be
  recognised (see docs/USING.md).
- **Leave out single windows when saving**: when a program has several windows
  open, **Choose windows** in the save review lets you untick each one. The
  automatic saves after it leave out what you unticked too, for as long as that
  window stays open.

### Fixed

- **A note is no longer lost when leaving saves nothing**: in a workspace set to
  always restore as you captured it, or with none of its programs open, the note
  you typed as you left was dropped.
- **"What comes back" shows the version a restore would use**: on the workspace
  page it could describe another version than **How it looked** beside it.
- **OBS is called OBS**, not "Obs64". Other programs whose file name ends in 64
  lose the number as well.
- **A saved File Explorer folder that is gone no longer turns into Documents**:
  when the folder was renamed, moved or deleted, Windows opened Documents, the
  result said "ready", and leaving the workspace saved Documents in its place.
  Now the folder isn't opened, the result names it as missing, and it stays in
  the workspace. The same goes for a folder on a drive or network place that
  isn't connected; checking takes at most two seconds.
- **Something that failed to come back is no longer dropped from the
  workspace**: the automatic save when you leave kept only what was open. It now
  also keeps what the restore couldn't bring back, including after **Finish
  without it**, until it is open again. What did come back and you then closed
  is still left out. A save you ask for holds what is open at that moment, as
  before.
- **No "didn't close normally" after an upgrade**: installing a new version
  while ContextFlow was running, or the same one again, made it offer to pick up
  where you left off, as after a crash. It still does after a real crash or a
  restart of Windows, and then describes the pinned version if there is one, as
  that is what comes back.
- **Cancelling an uninstall changes nothing**: when it asked to close
  ContextFlow and you answered Cancel, the `contextflow` command was already
  gone.
- **An old result no longer stays on screen after a switch**: switching with the
  switcher, a shortcut or a desktop icon left the previous workspace's result in
  the app window. It is cleared now, and a window that was showing it goes along
  to the workspace you switch to.

## [0.5.0] - 2026-12-29

In short: a restore that can't bring everything back now says what is missing
and what to do, you can finish it without the missing window, and programs and
browsers with several windows come back more completely. Your saved workspaces
carry over from 0.4.0; there is nothing to convert or save again, except for a
program that was open twice (see below).

### Added

- **What to do after the first save**: with only one workspace saved, its page
  now says how to make a second one and has a button for it, until you have two
  or dismiss it. Before, a message said so for 15 seconds and was gone.
- **A warning before you save the same desk twice**: the first save of a new
  workspace says when you are still in another one, so its windows aren't saved
  into both by mistake.

- **Finish a restore without a window that isn't coming**: when nothing is left
  but waiting for missing windows, the app names them and offers **Finish
  without it**. Everything already in place stays, nothing more is started, and
  the result says what is missing. When the switch was started from the
  switcher, a desktop icon or the command line, press the switcher's shortcut.
  The command line has nothing new: it prints what it is waiting for when it
  runs the restore itself, and Ctrl+C does what it did before.

### Changed

- **A restore that couldn't bring everything back says so first**: the result
  now starts with the programs that didn't come back, why, and what to do next,
  instead of starting with "Restored" and listing the failure last. The message
  of a desktop shortcut does the same, and the app lists those programs first.

- **A restore names the windows that didn't come back**, by their titles,
  instead of only saying how many.

- **The new teal logo** is used inside the app too.

### Fixed

- **A long workspace name no longer hides its marks in the sidebar**: the name
  now ends in "..." and the lock and the green dot stay visible. Point at it to
  read the full name.

- **A restore from a desktop icon or the command line couldn't be stopped**
  while the app was running: neither the window nor the switcher's shortcut
  reached it. Both now cancel it, or finish it without a missing window.
- **The window ignored a switch it hadn't started**: one from the switcher, a
  desktop icon or the command line now shows on that workspace's page while it
  runs, with Cancel and Finish, even if you open the window halfway through.
- **A cancelled restore said a program was skipped when its windows were
  already back**: it now says what was put in place and what is missing.
- **The on-screen card only counted what needs attention**: it now names it.
- **Long names ran off the bottom of the on-screen card**: they now end in "…".
- **A second Edge or Chrome window didn't come back without the extension**:
  browsers keep all ordinary windows in one process, so a restore opened only
  one window (or none if one was still open). It now reuses open windows and
  starts only the missing ones with `--new-window`, and says that their tabs
  were not saved. Without the extension, other profiles, installed web apps and
  private windows can't be told apart, so they come back as ordinary windows.
- **A program that was open twice came back once**: when the same program ran
  as two or more separate copies, a restore started it only once, or not at all
  if one copy was still open. It now starts the missing copies one after
  another and puts each window in its own place; a copy that is still open
  keeps its place. If a program doesn't open another window when started again,
  the restore says which window is missing. Workspaces saved before this
  version need to be saved once more first.
- **A second window that opened more slowly than usual was left where it was**:
  ContextFlow learns how long a program takes to open its windows, and stopped
  waiting after that time even when a saved window was still missing. It now
  waits the full time until all of them are there.
- **Two windows with the same title could swap places**: if you dragged each
  one onto the other's place, a restore left them there, because it matched
  such windows only by the nearest place. While a window stays open, ContextFlow
  now recognises it and puts it back in its own place. After the window was
  closed, or for versions saved before this one, the nearest place still counts.
- **"Delete older versions" said it deleted everything but the newest**: it has
  always kept more, such as the newest 5 automatic saves. What it deletes is
  unchanged, but it now lists first which versions go, which stay and why, and
  can't be pressed when there is nothing to delete.
- **The number of windows left out by your settings was too low**: a capture
  counted only windows hidden by their title, not those of excluded or
  always-on programs.
- **`capture --only` said "not open" about programs that were open**: it now
  says when your settings leave a program out or its windows belong to another
  workspace.
- **Two databases in one folder shared their automatic backups**: a second one,
  opened with `CONTEXTFLOW_DB` or `--db`, could stop the first from being backed
  up that day and remove its older copies. A database that isn't called
  `contextflow.db` now has its own folder, `backups\automatic-<its name>`. The
  backups 0.4.0 made for it move there, unless another database is beside it;
  then they stay where they are and can still be restored.
- **Updated zbus**, a Linux-only part of two dependencies with a published security
  notice. The Windows app doesn't contain it.
- **Importing a workspace whose name is taken** no longer shows a command-line
  option in the app. It says to rename the existing one first.

## [0.4.0] - 2026-12-25

### Added

- **A keyboard shortcut for a workspace**: give a workspace its own key
  combination in **Edit name, description and shortcut…** (F2) and press it from
  anywhere in Windows to switch to it, exactly as if you had picked it in the
  switcher. Off until you set one. ContextFlow says so if the combination is
  already used by another workspace, by its own shortcuts or by another program.
  An imported workspace arrives without one.
- **Automatic backups**: while the app runs it keeps a checked copy of your saved
  data, at most one a day and only when something changed. The newest seven stay
  in `backups\automatic` next to the database; backups you make yourself are
  never touched. **Settings → Your data** shows when the last one was made, says
  so if one failed, restores one, and switches them off (`automatic_backups`
  under `[app]` in `config.toml`). A backup is not encrypted and holds the same
  private information as the app; environment variables are left out.

### Fixed

- **The automatic save no longer replaces a workspace with a half-changed
  desk**: when at least half of a workspace's programs are closed, the save made
  every 20 minutes is kept in its History, marked **Set aside**, and restoring
  still gives the version before it. Saving it yourself, or leaving or switching
  away, makes what is open the newest version as before.
- `SHA256SUMS.txt` in a release can be checked with `sha256sum -c`.

## [0.3.0] - 2026-12-25

### Added

- **The old desk goes away when you switch**: the windows of the workspace you
  leave are minimized instead of staying open behind the new ones, and come back
  when you switch back. Nothing is closed, and always-on and excluded programs,
  programs a Focus rule is closing, and windows that aren't clearly part of that
  workspace are left alone. On by default: **Settings → Restore → Minimize the
  workspace I leave** (`minimize_on_switch` under `[app]` in `config.toml`).
- **Microsoft Office documents (opt-in, off by default)**: turn on
  **Settings → Capture → Microsoft Office documents (Word, Excel, PowerPoint)**
  (or `office_documents = true` under `[capture]` in `config.toml`) to reopen
  local Word, Excel and PowerPoint files in their saved window positions using
  read-only `File MRU` registry lookup. Ambiguous names, unsaved documents,
  Protected View, missing files, cloud-only URLs and network paths fall back to
  normal app restore and are reported plainly.
- **Put windows back**: run **Put windows back** from the command palette
  (**Ctrl+K**) to reposition open windows of the active workspace back to their
  saved layout without launching or closing anything. An opt-in setting in
  **Settings → Restore** (**Put windows back when screens change**, off by
  default) runs the same layout-only recovery once after docking, undocking or
  waking from sleep when your screens settle into a setup with a saved layout.
- **Layout-only restore** (`contextflow restore <workspace> --layout-only`):
  reposition windows of already-running apps back to their saved layout
  (including the layout matching your current screens) without launching closed
  apps, reopening tabs or folders, auto-saving, running Focus rules or commands,
  or changing the active workspace.
- **Closing the window asks once** whether ContextFlow should keep running in the
  tray, so the switcher shortcut and the automatic saves keep working. The answer
  is the existing **Keep running in the tray** setting. It isn't asked if that
  setting is on, or after you change it in Settings.
- **Restore a backup**: Settings → Your data → **Restore a backup…**, or
  `contextflow restore-backup FILE --yes`, replaces your data with a backup.
  A copy of what you have now is kept first, and it also works when the
  database is damaged. Workspaces from a file outside ContextFlow's backups
  folder must be approved before they can be restored.

### Security

- Approving a workspace that came from a backup file shows its Focus rules
  (programs closed on entering or leaving, including force-close warnings), and
  switching away from an unapproved workspace skips its leaving Focus rules.
- Approving a workspace that came from a backup file shows the start and stop
  commands it would run. They ran after approval without ever being listed, and
  one on a network share did not ask for the extra confirmation.

### Fixed

- **Saving the desk as another workspace puts you in it.** You used to stay in
  the workspace you were in, so the next switch saved the new desk over it. That
  one now keeps its last save, and the message says where you are. The same goes
  for `contextflow capture`. Rules, commands and windows are left alone. A save
  without any programs doesn't change where you are.
- An app started on a separate data folder (`CONTEXTFLOW_DB` or
  `CONTEXTFLOW_CONFIG`) no longer changes the installed app's browser connection
  or its start with Windows.
- Every update that changes the database first makes a copy of it as it is then.
  A damaged copy, or an old one from an update you undid, used to stand in its
  way. Copies already there are never replaced.
- After Windows restarts or signs you out, ContextFlow offers to bring back the
  workspace you were in. It used to take the shutdown for a normal Quit.
- Leaving a workspace while the browser extension is disconnected keeps the tabs
  saved before. The automatic save used to replace them with none, so the
  browser came back empty. This also holds for one browser profile that is
  disconnected while another isn't, and saving yourself now warns about it. The
  tabs of a profile you closed are still left out.
- Windows snapped to a side or filling a corner come back exactly where they
  were, instead of a few pixels in from the edge.
- Windows you moved to the front during a restore are no longer covered by one
  that had already closed, and a window placed twice ends in its last place.
- When the tab in front has a private title or address, the window's other tabs
  are still saved. With an excluded title, the window's tabs no longer end up
  in another window. Tabs are matched to the best fitting window overall.
- **Park** puts a workspace aside only once you have left it. If the switch
  failed or was cancelled, it used to be listed under Resume while you were
  still in it.
- Taking something out of a workspace also takes it out of the layouts saved
  with your other screens, so it no longer comes back when you dock.
- A start command that is a console program (a dev server) runs in its own
  window and keeps running, instead of ending with ContextFlow or the terminal
  it was started from.
- The layout saved with your current screens is found however long ago it was
  saved. Restore, **Put windows back** and taking an app out of a workspace used
  to look at the newest 20 versions only.
- Several Notepad++ windows come back as separate windows, Sublime Text folders
  are found when both version 3 and version 4 are installed, and Android Studio
  projects are found.
- Renaming or deleting a workspace and changing its picture work again when the
  desktop has a shortcut to a Store app or a Control Panel item.
- You can leave a workspace whose environment variables can't be read.
- The approval dialog names the workspace being approved and shows control
  characters in an imported file as text, as the command line already did.
- A database made by a newer version of ContextFlow is refused without being
  touched, and the app says why when it can't start.
- The capture review shows conflicted files and how far a branch is ahead of or
  behind its remote. Every folder of a terminal window is listed.
- **Ctrl+1…9** counts only the workspaces in the list, not archived ones.
- Screen readers announce the row picked in the switcher and in **Ctrl+K**, and
  the name of the button that changes a workspace's icon.
- The browser extension (0.4.3) reports a moved or resized window at once.

- Tidying old versions keeps the newest layout for each display setup. A few
  days on the laptop screen used to delete the automatic saves made at your
  desk, so docking again brought back an old layout or the laptop's.

### Changed

- Saving a workspace yourself leaves out windows a switch left open that belong
  to another workspace. The capture review lists them unticked, a quick save
  says how many it left out, and `contextflow capture` has
  `--include-other-workspaces`. A window that can't clearly be tied to another
  workspace is saved as before. What you do save stays in the workspace's
  automatic saves.
- Settings added since 0.2.2 are written to `config.toml` only when they differ
  from the default. 0.2.2 and older don't start with a setting they don't know;
  going back to them now works unless you changed one of these: remove
  `minimize_on_switch`, `restore_layout_on_display_change` and
  `office_documents` from the file first if you did.
- A calmer look for the app, the switcher and the notification card: neutral
  greys, thin borders instead of shadows, and colour kept for the main action
  and for status. The app, window and monitor counts moved from three tiles
  into the heading of **What comes back**, so the list sits higher.

## [0.2.2] - 2026-12-21

### Security

- Opening the review of an imported workspace no longer looks at programs on a
  network share. Only looking for such a file is enough to send your Windows
  sign-in details to that computer, before you have approved anything.
- `contextflow workspace trust` shows control characters in an imported file as
  text, so they can't hide or disguise what you are approving.
- The diagnostics report leaves out your profile folder, which carries your
  Windows user name, and custom database and backup paths from its health
  check and log as well.

### Fixed

- "Force close" no longer ends the other processes of a program that is asking
  whether to save. Browsers and editors run in many processes; the one showing
  the question was left alone, but the ones holding the unsaved work were not.
  Another, separate copy of the same program is still closed.
- `contextflow terminal hook install` and `uninstall` no longer damage accented
  characters in a PowerShell profile saved in an older (ANSI) encoding.
- Desktop icons and PowerShell profiles whose path has accented characters are
  found, so renaming a workspace, changing its icon, removing its desktop icons
  and installing the terminal hook work for them.
- Taking something out of a workspace no longer replaces your own note with
  "Removed …" in "Where you left off" and in the restore report, and the next
  automatic save keeps your note.
- If the database can't be read while switching, the workspace you leave is
  reported as not saved, and its "when I leave" rules don't run, instead of it
  being treated as if there were nothing to save.
- The card after a switch from a desktop icon or the command line no longer
  counts waiting for a slow cleanup, like the app's own switches.
- A browser whose first saved window has only pages that can't be reopened gets
  the full time to start with the next one.
- A start or stop command written as a relative path (`scripts\dev.cmd`) is
  looked up in the command's own folder, and empty or relative entries in PATH
  are ignored.
- A program that the workspace you leave closes politely and the one you enter
  force-closes is now force-closed.
- `contextflow leave` says you are still in the workspace, and exits with an
  error, when it could not be saved. It used to say you had left.
- `contextflow doctor` reports a database that can't be opened instead of
  stopping with an error before the check.
- Opening another workspace, Settings or the Timeline during a restore no
  longer loses its progress, its Cancel button and its result. A message says
  how it ended.
- Unsaved settings are kept while you look at another page, and edits made
  while settings are being saved are no longer overwritten.
- "Choose what to keep…" stays on the version it was opened with. A save made
  meanwhile could move the ticks onto other tabs, and the wrong ones were
  removed.
- App shortcuts (Ctrl+1 to 9, Ctrl+N, `?` and so on) do nothing behind an open
  dialog, where they could discard what you had typed or ticked.
- Archived workspaces open from the Timeline and from search.
- Leave and Park say so when they can't work out what would be closed (nothing
  is closed then).
- A command or focus rule you are adding stays on screen when saving it fails.
- Deleting a workspace waits until its desktop icons have been looked for, so
  they aren't left behind, but never longer than a few seconds.
- Enter in the command palette no longer also presses the button behind it.
- If the first "Save what's open now" fails after the workspace was created,
  the reason stays on screen. A failed "Undo" of archiving says so too.
- "Run now" cleanup is refused while a switch or restore is running, instead of
  closing programs in the middle of it.
- `contextflow leave` no longer says an imported, unapproved workspace has no
  "when leaving" rules when it has some that were not run.
- The terminal hook commands leave a damaged PowerShell profile untouched and
  say so, and still handle the others.
- In the switcher, the command palette and dialogs, Enter while typing with an
  input method (Japanese, Chinese, Korean) picks the character instead of
  switching.
- Durations no longer read "1 min 60 s" or "60.0 s".
- `contextflow config init` writes the two capture settings it left out,
  `always_on` and `hidden_title_patterns`.

## [0.2.1] - 2026-12-20

### Changed

- A new app icon: two rows of window panes sliding past each other, in deep
  teal, off-white and mint, with a simpler version for the tray and other small
  sizes. The website uses it too.

### Fixed

- The "ready" time of a switch (the card, the restore report and the health
  check) no longer counts waiting for a cleanup that was still going after the
  windows were in place, such as a program that hid to the tray. The cleanup
  time is still listed on its own.

## [0.2.0] - 2026-12-20

### Added

- The installer puts `contextflow` on your PATH (your user only, through a
  `bin` folder that holds only the command-line programs), and the uninstaller
  takes it off again. Other PATH entries are left exactly as they were.
- Uninstalling takes the workspace icons ContextFlow put on your Desktop off
  it (they would no longer work) and keeps them in
  `%APPDATA%\ContextFlow\desktop-icons`. Installing again, or upgrading (which
  uninstalls the old version first), puts them back.
- The desktop approval dialog for an imported workspace now shows everything
  the command line does: each program's working folder and Store package, the
  folders, files, web addresses and git repositories it would open, and a
  warning for network paths (`\\server\share`). Both use one shared review.
- Approving an imported workspace that uses network paths needs a second,
  explicit yes (`workspace trust --yes --allow-network`, or a checkbox in the
  dialog), because opening one can run a program from another computer.
- The browser extension is now version 0.4.1, so it is clear after reloading it
  that the newer one is running.
- `contextflow capture --allow-empty` saves a workspace even when nothing is
  open.
- CI checks that the workspace still builds with the minimum Rust version
  (1.90), and the Rust toolchain is pinned in `rust-toolchain.toml` so a new
  Rust release can't break the build overnight.
- Releases include `contextflow-cli-<version>-windows-x64.zip` (the three
  command-line programs, which need each other) and `SHA256SUMS.txt`.
- Licence files (MIT and Apache-2.0), contributing guide, security policy,
  code of conduct, issue and pull request templates, and Dependabot updates.

- Each restore's history now records how windows behaved while ContextFlow
  waited for them: whether placing a new browser or editor window a second
  time was needed, and how long each started program's windows kept changing.
  This is the evidence for shortening those waits later; nothing that is shown
  changes.

### Changed

- A window that is slow to appear is noticed within 50 ms of showing up
  (the wait between looks used to grow to 500 ms), so a switch that starts
  programs finishes up to about 0.45 s sooner.
- `restore --dry-run`, and the cleanup preview in the app, no longer spend
  0.6 s measuring CPU use when the workspace has no cleanup rules (a dry run
  of such a workspace went from about 0.68 s to about 0.02 s).
- Distinct multi-window apps (browsers, VS Code, Visual Studio, Windows
  Terminal, File Explorer) now launch concurrently during a restore instead of
  waiting for one app to finish opening before starting the next.
- New browser and editor windows that stay at their target position now settle
  after a 250 ms quiet period instead of always waiting out the 750 ms recheck
  ceiling, and started apps learn per-app settle times from recent history
  (clamped between 250 ms and 1.5 s after two settled runs). Only runs that
  waited the full default count, so a shortened wait can't teach itself an
  even shorter one and miss a window that opens after a splash screen.
- The workspace switcher (`Ctrl+Alt+W`) and on-screen toast card now stay warm
  in the background for 5 minutes between uses (with pre-pushed workspace lists
  and automatic idle eviction), avoiding WebView2 cold starts on repeat opens.

### Fixed

- Taking a folder out of a workspace now names the folder's path in the version's
  note; it used to name File Explorer's front tab ("Home") instead.

Found on a real desk (10 December 2026):

- Force close no longer ends a program that is asking whether to save when the
  question is shown *inside* its window, as the new Paint and Notepad (and other
  modern apps) do. A program that still shows a window after being asked to
  close is left running and reported; one that hid to the tray, or stopped
  responding, is still ended.
- Restoring a workspace while only some of its Windows Terminal windows are
  open reopens the ones that were closed, in their places. It used to open a
  copy of one that was already open and put the windows in the wrong places.
- Uninstalling left an empty `shells` folder (from the PowerShell folder hook),
  so the install folder was never removed.
- `capture` counts every terminal tab's folder in its summary, not one per
  window.
- The quick switcher (Ctrl+Alt+W) opens again. Windows sometimes gave the
  newly made, still hidden window the focus and took it straight back, which
  closed it before it was ever shown.
- In the quick switcher, Tab now goes from the search box straight to the note.
  It used to stop on a workspace row, so the first space typed in the note
  started the switch.
- Restoring a workspace no longer adds another copy of a pinned tab each time
  when Chrome starts with no window open and puts back its own pinned tabs.
- Rules that close a Store app, such as Calculator, now close it. They used to
  miss it, because its window belongs to Windows' app frame host and not to the
  app itself.
- The README's command for building the installer had a broken path, and
  `docs/NEXT_TASKS.md` had a stray NUL byte that made GitHub show it as binary.
- The minimum Rust version is now stated as 1.90, which Tauri needs; it said
  1.80.
- The README starts with installing, and says where installer users find the
  browser extension's folder.
- Leave rules no longer run when saving the workspace you leave failed, so a
  failed save can never be followed by its programs being closed.
- Automatic saves no longer take in the windows the previous workspace left
  open, nor those windows' browser tabs or editor folders, also when both
  workspaces use the same program. Windows you open after switching are saved
  as usual, even of a program that was already open.
- A capture that finds nothing to save is refused instead of becoming the
  newest version (which the next switch would then restore as an empty desk).
  `contextflow capture --only` names a program that isn't open in a warning.
- A restore or checkpoint started by ContextFlow running as administrator is
  now seen by one that isn't, so the two never overlap and a second restore
  reports "already running" instead of "Access is denied".
- A background checkpoint and a restore or switch can no longer run at the
  same time (they now share a lock and the switch waits for a running save).
- Start and stop commands share one minute per switch instead of a minute
  each, and a cancelled switch starts no more of them. Once the minute is used
  up the remaining commands are not started (they may need the earlier ones),
  and each says so in the switch report.
- When a switch ran the old workspace's stop commands but then failed to
  restore the new one, the old workspace is no longer shown as active.
- The release workflow checks the tag before using it, and no longer uploads
  the bare program next to the installer.
- Switching from a desktop icon or the command line while the app runs no
  longer reports a failure after five minutes when a long restore is still
  going; the wait now matches what the switch may take.
- Saving a browser tab whose address has non-English letters near the start
  no longer crashes the address cleaner.
- Re-ordering pinned browser tabs no longer misplaces some of them when
  several move at once.
- Many robustness fixes across storage (atomic imports and backups), the
  named-pipe connection (time limits on every read and write), cleanup
  (a reused process id is never closed), terminal folders, the browser
  extension's profile detection, and the settings and switcher windows.

## [0.1.0] - 2026-12-09

Published as a preview: the features below pass their tests but most have not
yet been through a real desk (see [docs/ROADMAP.md](docs/ROADMAP.md), section 3).

The first version: everything in the [README](README.md).

- Save and restore workspaces: apps, window positions across screens, Chrome
  and Edge tabs (pinned tabs, tab groups and browser profiles), VS Code,
  Visual Studio, JetBrains and File Explorer folders, and Windows Terminal tabs.
- One-key switching (Ctrl+Alt+W) with auto-save of the workspace you leave,
  quick capture (Ctrl+Alt+X), notes, park and resume, and a timeline.
- Desktop app with themes, capture review, history and compare, Focus rules
  that close distracting programs, and start and stop commands per workspace.
- Command-line interface (`contextflow`) and desktop icons that switch with a
  double-click.
- Immutable, hash-verified snapshots in SQLite, encrypted exports, backups and
  a health check.
- Per-user Windows installer.

[Unreleased]: https://github.com/MaxMil45/ContextFlow/compare/v0.5.1...HEAD
[0.5.1]: https://github.com/MaxMil45/ContextFlow/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/MaxMil45/ContextFlow/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/MaxMil45/ContextFlow/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/MaxMil45/ContextFlow/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/MaxMil45/ContextFlow/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/MaxMil45/ContextFlow/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/MaxMil45/ContextFlow/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/MaxMil45/ContextFlow/releases/tag/v0.1.0
