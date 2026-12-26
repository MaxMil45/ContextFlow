<div align="center">

<img src="app/app-icon.png" alt="" width="96" height="96">

# ContextFlow

**Press one key and your whole desk changes.**

The apps, windows, browser tabs and project folders of the work you are
switching to come back exactly where they were, and the work you are leaving
is saved for later. Windows only, and everything stays on your computer.

[![CI](https://github.com/MaxMil45/ContextFlow/actions/workflows/ci.yml/badge.svg)](https://github.com/MaxMil45/ContextFlow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/MaxMil45/ContextFlow?include_prereleases&sort=semver)](https://github.com/MaxMil45/ContextFlow/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
![Platform: Windows 10/11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows)
![Rust 1.90+](https://img.shields.io/badge/rust-1.90%2B-orange?logo=rust)

[Website](https://contextflow-site.vercel.app/) · [Install](#install) · [What comes back](#what-comes-back) · [Desktop app](#the-desktop-app) · [Commands](docs/COMMANDS.md) · [Architecture](docs/ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md)

<img src="docs/images/switch-demo.gif" alt="Screen recording: on the Writing desk, Ctrl+Alt+W and “de” switch to Dev; Calculator closes, VS Code, Chrome and Windows Terminal come back in place, and a card says “Dev” is ready, 3 apps, 3.4 s. Then Ctrl+Alt+W and “wr” switch back to Writing" width="900">
<br><sub>A switch, recorded on a real desk.</sub>

</div>

## Install

1. **Download** `ContextFlow_<version>_x64-setup.exe` from the
   [Releases page](../../releases) and run it. It installs for your user only,
   with no admin prompt.
2. The installer is not code-signed yet, so Windows SmartScreen may say it
   protected your PC. Click **More info**, then **Run anyway**.
3. **For browser tabs** (optional, once): the extension isn't in the Chrome or
   Edge store yet. In ContextFlow open **Settings → Capture → Open extension
   folder**, then in `chrome://extensions` (or `edge://extensions`) turn on
   **Developer mode**, click **Load unpacked** and pick that folder.

The installer also puts `contextflow` on your PATH (its `bin` folder, for your
user only), so it works in any terminal you open afterwards. Uninstall from
**Settings → Apps** in Windows: it takes ContextFlow off your PATH and takes
the workspace icons it made off your Desktop. Your saved workspaces (and those
icons) stay in `%APPDATA%\ContextFlow` until you delete them, so installing
again or upgrading brings everything back.

<details>
<summary>Other ways to install</summary>

**Command-line programs only** (no desktop app): download
`contextflow-cli-<version>-windows-x64.zip` from the Releases page and unzip
the three programs into one folder on your PATH, or build them with Rust 1.90+
(MSVC toolchain):

```bash
cargo install --path crates/cf-cli
```

**Build the installer yourself** from this source (see [app/README.md](app/README.md)):

```bash
powershell -File scripts\build-installer.ps1
```

Every download has its SHA-256 in `SHA256SUMS.txt` on the release.

</details>

## Try it

In the desktop app:

1. Open what you work with, arranged how you like, and press **Save what's open now**.
2. Set your desk up for something else and save that as a second workspace. You are now in that one, and the first keeps its save.
3. Press **Ctrl+Alt+W**, type a few letters of a workspace's name, and press **Enter**.

The workspace you leave is saved first, the other one comes back, and a card in
the corner says when it is ready ("“Focus” is ready · 7 apps · 2.1 s"). Apps
that are already running are put in place at once; the rest arrive as they open.

Or from a terminal:

```bash
contextflow workspace create "Focus"
```

```bash
contextflow capture "Focus"
```

```bash
contextflow restore "Focus"
```

`contextflow shortcut "Focus"` puts an icon on your Desktop that does the same
switch with a double-click, and `restore --dry-run` shows what a switch would do
without doing it.

## What comes back

* **Every saved app** that isn't running is started, and every window goes back
  to where it was, falling back to a connected screen if one has gone. Nothing
  opens twice if you switch again, and anything that didn't come back is named.
* **Chrome and Edge tabs, VS Code and File Explorer folders, Visual Studio
  solutions and JetBrains projects** reopen in their own windows. Pinned tabs
  come back pinned and tab groups come back with their title and colour while
  the extension is connected, and each browser window
  reopens in the profile (Work, Personal) it was saved from.
* **Windows Terminal windows** reopen with a tab per folder. `cmd` tabs come
  back in the folder they were in. PowerShell doesn't report a `cd`, so its
  tabs come back in the folder they were started in, unless you run
  `contextflow terminal hook install` once: it adds a small block to your
  PowerShell profile (removable with `uninstall`) that tells ContextFlow where
  each tab is.
* **Programs that distract from a workspace** can close themselves as you enter
  it (see [Workspace Cleanup](#workspace-cleanup-focus-rules-in-the-app)), and a
  workspace can run its own start and stop commands, such as a dev server.

<p align="center">
<img src="docs/images/switch.gif" alt="Animation: Ctrl+Alt+W opens the switcher, typing “uni” picks the Uni workspace, the coding windows go away and the study windows come back in place, then a card says “Uni” is ready" width="900">
<br><sub>An illustration of another switch. <a href="docs/demo/switch-demo.html">docs/demo</a> has the source.</sub>
</p>

## The desktop app

<p align="center"><img src="docs/images/app.png" alt="The ContextFlow app showing a workspace: where you left off, the apps that come back, and its Git repository" width="900"></p>

The app (see [app/README.md](app/README.md)) does everything the command line does, and more:

* **Switch with one keystroke:** press **Ctrl+Alt+W** (change it in Settings) from anywhere, type a few letters and press Enter. ContextFlow saves the workspace you're in (skipped if none of its programs are open, so an emptied desktop never overwrites it), runs its leave rules, restores the other one and runs its enter rules. A card in the corner says how long it took ("“Focus” is ready · 6.2 s"). In the app, the main button on any workspace you're not in is **Switch to this**, and the restore ends with a "Welcome back" card: your note, how long ago it was saved and the Git branch with changed files. Turn auto-save off in Settings → General.
* **A shortcut per workspace:** press **F2** on a workspace and give it its own key combination, such as **Ctrl+Alt+1**. From then on that shortcut switches straight to it from anywhere, saving the workspace you're in just as the switcher does. None is set until you choose one.
* **The old desk goes away:** after a switch, the windows of the workspace you left go down to the taskbar, and they come back when you switch back. Nothing is closed. Always-on and excluded programs stay, and so does any window that isn't clearly part of the workspace you left. Turn it off in Settings → Restore (**Minimize the workspace I leave**).
* **Stays ready:** the shortcuts and automatic saves work while ContextFlow runs. The first time you close its window it asks once whether to keep running in the tray (change it in Settings → General).
* **Pick up after a restart:** if Windows restarts (or ContextFlow stops without Quit), the next start offers to bring back the workspace you were in. A quiet checkpoint every 20 minutes keeps that restore point fresh (Settings → General).
* **Leave a note:** the switcher and Leave have an optional note box; the note is saved with the workspace you leave and shown first when you come back (`contextflow leave --note "..."`).
* **Always-on apps:** apps you use everywhere (music, chat) are never saved into a workspace and never closed by Focus rules (Settings → Capture).
* **A layout per display setup:** capture once docked and once on the laptop screen; restore uses the newest layout saved with the screens connected now. A pinned version always wins. Use **Put windows back** in **Ctrl+K** to reposition open windows of the active workspace without launching or closing anything, or turn on **Put windows back when screens change** in Settings → Restore (off by default) to do it automatically once your screens settle.
* **File Explorer folders** reopen where they were (for a window with several tabs, the folder of the tab in front), like VS Code folders and Visual Studio solutions.
* **Health check:** Settings → Advanced (or `contextflow doctor`) checks the database, backups, the browser extension, shortcuts and more, and can save a diagnostics report for bug reports. The database is copied next to itself before any update changes its schema. **Settings → Your data → Restore a backup…** (or `contextflow restore-backup FILE --yes`) goes back to a backup, keeping a copy of what you have now.
* **Park and resume:** Park puts the workspace you're in aside (with a note) to deal with something else; Resume (sidebar, tray or Ctrl+K) brings you straight back, even through several interruptions.
* **Timeline:** every switch, park, resume and leave, with your notes and a way back.
* **Start and stop commands** per workspace (Focus rules tab): start a dev server or containers when you enter, stop them when you leave. Run exactly as written (never through a shell, never elevated), only for workspaces you created or approved, and never exported. They are also how to open a particular project in an app that is already running, such as an Obsidian vault (`Obsidian.exe "obsidian://open?vault=Work"`): see [docs/COMMANDS.md](docs/COMMANDS.md#opening-a-specific-project-in-a-one-window-app-obsidian-vaults-and-similar).
* **Search what you saved:** Ctrl+K also finds tabs, folders, notes and branches inside your workspaces.
* **JetBrains IDEs** (IntelliJ, PyCharm, CLion, WebStorm, Rider...) reopen their projects.
* **Privacy:** keep chosen window titles private (stored as "(hidden)", and browser tabs with such a title are not saved), and protect exports with a passphrase (AES-256-GCM, Argon2id). CLI: `export --encrypt` with `CONTEXTFLOW_PASSPHRASE`.
* **Keyboard first:** **Ctrl+K** finds any workspace or action, **Ctrl+N** creates one, **Ctrl+1…9** jumps between them, **Ctrl+Enter** restores, **F2** renames, **Ctrl+,** opens Settings.
* **Dashboard and restore:** your workspaces with their last version, a Preview restore (preflight), live progress, Cancel, **Finish without it** when all that's left is waiting for a window that may never come, and Retry for anything that didn't come back. A Windows notification tells you when it finishes.
* **Quick capture:** press **Ctrl+Alt+X** (change it in Settings, or turn it off) from anywhere and the workspace you're in is saved in the background, with no window in the way. A small card in the corner of the screen confirms it at once ("Saving…", then "Saved “Focus” v3 · 7 programs") and fades away; it never takes focus or blocks clicks. The tray's **Capture now** does the same. With no active workspace it saves into the one you used last.
* **Capture review:** a checklist of everything a capture would save (programs, windows, browser tabs, VS Code folders, Git repositories), so you choose what goes in. From the tray, **Capture current…** is two clicks to a saved snapshot.
* **History and compare:** the compare button on a version shows what changed since the one before it, or compare a version with your screen right now. Advice about what restoring would do comes first.
* **Workspace management:** edit the name and description (its desktop icon is renamed too), archive with undo, delete (optionally exporting a copy first, and with its desktop icon), pin a version, delete a version, take an app out of what a workspace brings back (the **×** on its row, or **Choose what to keep…** for single tabs, folders and repositories, saves a new version without it; the old one stays in History), see recent restores, approve imported workspaces, export and import.
* **Settings:** what is captured and excluded, browser tabs and the extension setup, timeouts, how long history is kept, notifications, close-to-tray and start with Windows. Saved into `config.toml`.
* **Automatic backups:** at most once a day, and only when something changed, the running app keeps a checked copy of your saved data next to the database. The newest 7 stay; backups you make yourself are never touched. Settings → Your data shows when the last one was made, restores one, and turns them off. Backups are not encrypted and hold the same private information as the app (window titles, web addresses, folder paths, notes), but not your environment variables.
* **Your data:** back up, restore a backup, check integrity, export and import, from the Settings screen.

## More about saving and restoring

Store apps such as Teams and Claude are started by their package id; the older built-in kind (Calculator, Photos) isn't saved yet. **Chrome and Edge also come back with their tabs** (see below), and **VS Code windows reopen the folder they had open**. For other apps ContextFlow reopens the windows, not what was inside them.

**Visual Studio solutions.** Each Visual Studio window's solution or folder name is taken from its title and looked up in Visual Studio's own list of recent solutions (`ApplicationPrivateSettings.xml`); on restore each one reopens with `devenv.exe <path>` in its own window, put back where it was. If two entries share the name, the one opened most recently is used; if they are equally recent, none is saved rather than guessing.

**VS Code folders.** At capture, each VS Code window's folder name is taken from its title and looked up in VS Code's own `storage.json`; on restore the folder is reopened with `code --folder-uri`. If a name could mean more than one folder, no folder is saved for that window (capture says so) rather than guessing.

**Microsoft Office documents (opt-in, off by default).** Enable **Microsoft Office documents (Word, Excel, PowerPoint)** in **Settings → Capture** (or `office_documents = true` under `[capture]` in `config.toml`) to reopen saved local Word, Excel and PowerPoint files in their original window positions instead of opening empty apps. ContextFlow reads Office's recent-documents list in `HKCU\Software\Microsoft\Office` read-only—it never edits the registry, modifies documents, or runs macros. It handles multiple open documents per app, skips files already open, and supports spaces, single/typographic quotes, non-ASCII filenames, classic Office 2007/2010 titles, and common localized status labels. It refuses to guess—falling back to opening the app normally and reporting the skipped window—for unsaved documents (`Document1`, `Book1`, `Presentation1`, and common localized equivalents), Protected View, missing files, cloud-only OneDrive/SharePoint URLs, network (`\\server\share`) paths, two existing recent files sharing the same name, PowerPoint Slide Show windows, recovered/autosaved copies, or unrecognized localized status suffixes. It does not restore unsaved edits, scroll/cursor position, active sheet/slide, or multiple views (`:1`/`:2`) of one file.

**Pinning.** The icon restores the *latest* snapshot, so one bad capture would change it. `contextflow pin <workspace> --version N` makes restore (and the icon) always use version N until you `unpin`. A pinned version can't be deleted or pruned. `capture --unminimize` saves minimized windows as normal windows, so they don't reopen minimized.

**Imported workspaces must be approved.** A workspace brought in with `import` could name any program, so it can't be restored until you review it with `contextflow workspace trust <name>` (it lists every program in every version) and approve it with `--yes` (the desktop app shows the same review in its approval dialog). A workspace that reaches for network paths (`\\server\share`) needs `--allow-network` too, because opening one can run a program from another computer. Dry runs are always allowed.

### Reopening browser tabs (one-time setup)

The installer has already registered ContextFlow with Chrome and Edge and
unpacked the extension; open its folder from **Settings → Capture → Open
extension folder**. Without the installer, run:

```bash
contextflow browser install
```

Then in Chrome or Edge open `chrome://extensions` (or `edge://extensions`), turn on **Developer mode**, click **Load unpacked** and choose that folder. `contextflow browser status` should then say the extension is connected. After that, `capture` saves each browser window's tabs and the desktop icon reopens them. The extension sees only tab addresses and titles; it cannot read cookies, history, passwords or page content, and it ignores private windows. Keep a tab out of saves with `excluded_url_patterns` in the config, or by its title with `excluded_title_patterns` or `hidden_title_patterns`.

## Commands

Every command and option is in [docs/COMMANDS.md](docs/COMMANDS.md).

| Command | Purpose |
|---|---|
| `workspace create/list/archive/unarchive/delete` | Manage workspaces |
| `capture <ws> [--only a,b] [--note N] [--unminimize] [--dry-run]` | Save the open applications and windows as a new snapshot version (`--unminimize` saves minimized windows as normal; `--repo P` optionally adds Git info) |
| `restore <ws> [--version N] [--only a,b] [--dry-run] [--no-save]` | Switch to the workspace: save the one you're in (unless `--no-save`), then reopen the saved applications and put their windows back (uses the pinned version if there is one) |
| `browser install/status/uninstall` | Set up and check the Chrome/Edge extension |
| `shortcut <ws> [--name N] [--folder DIR] [--force]` | Create a desktop icon that restores the workspace |
| `leave` | Leave the active workspace: save it, then run its "when leaving" cleanup |

### Advanced

History, comparing, retention, backups and checks:

| Command | Purpose |
|---|---|
| `workspace trust <name> [--yes] [--allow-network]` | Review and approve an imported workspace so it can be restored |
| `pin <ws> [--version N]` / `unpin <ws>` | Make restore always use one snapshot version / go back to the latest |
| `snapshots <ws>` | Version history |
| `show <ws> [--version N] [--json]` | Inspect a snapshot |
| `diff <ws> --from N [--to M \| --live] [--json]` | Deterministic Context Diff |
| `delete-snapshot <ws> --version N --yes` | Permanently delete one version |
| `prune [<ws> \| --all] [--keep-last N] [--max-age-days D] [--yes]` | Apply retention (dry run without `--yes`; the latest, and the latest for each display setup, is always kept) |
| `export <ws>... \| --all --out FILE` / `import FILE [--as NAME]` | Portable, hash-verified export and import |
| `backup [--out FILE]` | Consistent, verified copy of the whole database |
| `restore-backup FILE --yes` | Replace all data with a backup; a copy of what was there is kept |
| `verify [<ws>] [--version N]` | Re-hash snapshots and check database health |
| `config path/show/init` | Configuration file |
| `cleanup add/remove/show/apps` | Programs a workspace closes when you enter or leave it |
| `info` | Where the database, config, logs and backups live |
| `windows [--json]` | Debug: windows ContextFlow can see |
| `doctor` | Check what commonly stops ContextFlow from working, and how to fix it |

The database lives in `%APPDATA%\ContextFlow\ContextFlow\data\contextflow.db`, and logs and backups sit next to it. Override the location with `--db` or `CONTEXTFLOW_DB`, and the config file with `--config` or `CONTEXTFLOW_CONFIG`.

## Workspace Cleanup ("Focus rules" in the app)

Each workspace can close the programs that distract from it, and free their memory and CPU:

* **When I enter this workspace** (when you restore it): for example Discord, Steam, the Epic launcher.
* **When I leave this workspace** (when you restore a different one, or choose *Leave workspace*): for example Docker Desktop.

Each program is either **Close nicely** (ask it to close like its close button; if it stays open, for example because it hides to the tray, it is left running and reported) or **Force close** (ask first, wait a few seconds, then end it if it is still running; a program that is showing a dialog, such as "Save changes?", is left running and reported instead). Before anything closes, the app shows what is running now, how many processes, how much memory and CPU closing it would free, and asks you to confirm when you close programs by hand. Programs the workspace itself restores are never closed by its own cleanup.

```bash
contextflow cleanup apps                              # what is running, with memory and CPU
contextflow cleanup add Focus discord                 # close Discord when entering Focus
contextflow cleanup add Focus steam --force           # ...and end Steam if it doesn't close
contextflow cleanup add Focus docker --on-exit        # close Docker when leaving Focus
contextflow cleanup show Focus                        # rules and what they'd free right now
contextflow restore Focus --dry-run                   # includes the cleanup preview
contextflow restore Focus --no-cleanup                # restore without closing anything
contextflow leave                                     # leave the active workspace
```

Cleanup also runs when a desktop icon restores the workspace. Matching is by program name, so every running copy of that program (all of Chrome's processes, say) is affected.

## Workspace layout

| Crate | Role |
|---|---|
| `cf-core` | Domain model, canonical SHA-256 hashing, validation, placement geometry (no I/O) |
| `cf-storage` | SQLite (WAL, FK, migrations), immutable snapshots enforced by triggers |
| `cf-config` | `config.toml` loading and validation |
| `cf-browser` | Browser extension protocol, native-messaging host, tab matching and install |
| `cf-detect` | Works out which folder, solution or project each VS Code, Visual Studio, JetBrains IDE and File Explorer window has open, and the folder of each Windows Terminal tab |
| `cf-git` | Read-only Git inspection (`status --porcelain=v2`, `--no-optional-locks`) |
| `cf-diff` | Context Diff across apps, windows, monitors, Git and notes |
| `cf-windows` | Win32 window and monitor discovery (per-monitor DPI aware) |
| `cf-engine` | The restore pipeline: launch, wait for windows, place them, report per app |
| `cf-cleanup` | Workspace cleanup: running programs with memory and CPU, the preview, protected programs, close and force close |
| `cf-app` | Application services shared by every front end: capture, restore sessions, shortcuts, icons, maintenance, logging |
| `cf-ipc` | The per-user pipe the running app serves the desktop icon and CLI over: protocol and access checks (see [docs/AGENT.md](docs/AGENT.md)) |
| `cf-cli` | `contextflow` (CLI) and `contextflow-launch` (windowless, started by desktop icons): thin adapters over `cf-app` |
| `app/src-tauri` | Tauri desktop app (`contextflow-app`): thin commands over `cf-app` and the crates above, React UI in `app/src` |

## Development

How it is built: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). What is left to do and ideas: [docs/ROADMAP.md](docs/ROADMAP.md). How to test, including on a real desktop: [docs/TESTING.md](docs/TESTING.md).

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

## Safety principles

ContextFlow never mutates Git repositories, never overwrites newer files and never stores credentials or cookies. Every restore step reports an explicit status.

It closes a program only if you listed it in a workspace's cleanup rules (see above). Closing always asks the program first; ending one that ignores the request ("force close") is a separate choice you make per program, and the preview and confirmation say that unsaved work in it is lost. A program that answers the request with a dialog box is not ended. Critical Windows programs, and any program running ContextFlow itself, are never closed.

## Contributing

Bug reports, ideas and pull requests are welcome: see
[CONTRIBUTING.md](CONTRIBUTING.md). Please report security problems privately,
as described in [SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. Unless you explicitly state
otherwise, any contribution you intentionally submit for inclusion in this
project, as defined in the Apache-2.0 license, is dual licensed as above,
without any additional terms or conditions.
