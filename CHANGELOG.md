# Changelog

All notable changes to ContextFlow are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[Unreleased]: https://github.com/MaxMil45/ContextFlow/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/MaxMil45/ContextFlow/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/MaxMil45/ContextFlow/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/MaxMil45/ContextFlow/releases/tag/v0.1.0
