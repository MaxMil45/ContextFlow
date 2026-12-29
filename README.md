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
2. **The installer is not signed**, so Windows doesn't know who made it and may
   show a blue box saying **Windows protected your PC**. Click **More info**,
   then **Run anyway**. Your browser may also ask whether to keep the file. To
   check the download first, compare it with `SHA256SUMS.txt` on the release.
3. **The browser extension is installed by hand** (once, and only if you want
   your tabs back): it isn't in the Chrome or Edge store yet. In ContextFlow
   open **Settings → Capture → Open extension folder**, then in
   `chrome://extensions` (or `edge://extensions`) turn on **Developer mode**,
   click **Load unpacked** and pick that folder.

> **Unsaved work is never restored.** ContextFlow reopens programs, files and
> tabs; it does not save what you were typing. Save your files before you close
> a program or shut down.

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
2. Open what you use for something else, press **New workspace**, and tick only what belongs in it. You are now in that one, and the first keeps its save.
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
  it (see [Workspace Cleanup](docs/USING.md#workspace-cleanup-focus-rules-in-the-app)), and a
  workspace can run its own start and stop commands, such as a dev server.

<p align="center">
<img src="docs/images/switch.gif" alt="Animation: Ctrl+Alt+W opens the switcher, typing “uni” picks the Uni workspace, the coding windows go away and the study windows come back in place, then a card says “Uni” is ready" width="900">
<br><sub>An illustration of another switch. <a href="docs/demo/switch-demo.html">docs/demo</a> has the source.</sub>
</p>

## The desktop app

<p align="center"><img src="docs/images/app.png" alt="The ContextFlow app showing a workspace: where you left off, the apps that come back, and its Git repository" width="900"></p>

* **Switch from anywhere** with **Ctrl+Alt+W**, or give a workspace its own shortcut with **F2**.
* **Leave yourself a note.** It is the first thing you see when you come back.
* **The old desk goes down to the taskbar.** Nothing is closed unless you ask for it.
* **Go back to an earlier save.** Every save is kept as a version you can compare or restore, up to the limit you set.
* **Close distractions.** A workspace can close programs such as Discord or Steam as you enter it. You choose which.
* **Back up, export and import** your workspaces, with a passphrase if you like.

Everything else, in detail: [Using ContextFlow](docs/USING.md).

## Good to know

* Windows 10 and 11 only.
* For apps not listed above, the window comes back but not what was inside it.
* Store apps such as Teams are started again, but older built-in ones (Calculator, Photos) aren't saved yet.
* Word, Excel and PowerPoint files can reopen too. That is off until you turn it on.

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

The database lives in `%APPDATA%\ContextFlow\ContextFlow\data\contextflow.db`, and logs, backups and pictures of windows (only if you turn those on) sit next to it. Override the location with `--db` or `CONTEXTFLOW_DB`, and the config file with `--config` or `CONTEXTFLOW_CONFIG`.

## Development

How it is built: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), which also lists the crates. What is left to do and ideas: [docs/ROADMAP.md](docs/ROADMAP.md). How to test, including on a real desktop: [docs/TESTING.md](docs/TESTING.md).

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

## Safety principles

ContextFlow never mutates Git repositories, never overwrites newer files and never stores credentials or cookies. Every restore step reports an explicit status.

It closes a program only if you listed it in a workspace's [cleanup rules](docs/USING.md#workspace-cleanup-focus-rules-in-the-app). Closing always asks the program first; ending one that ignores the request ("force close") is a separate choice you make per program, and the preview and confirmation say that unsaved work in it is lost. A program that answers the request with a dialog box is not ended. Critical Windows programs, and any program running ContextFlow itself, are never closed.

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
