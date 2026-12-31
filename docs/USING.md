# Using ContextFlow

Everything the app and the command line can do, in detail. New here? Start with the [README](../README.md).

## The desktop app

<p align="center"><img src="images/app.png" alt="The ContextFlow app showing a workspace: where you left off, the apps that come back, and its Git repository" width="900"></p>

The app (see [app/README.md](../app/README.md)) does everything the command line does, and more:

* **Switch with one keystroke:** press **Ctrl+Alt+W** (change it in Settings) from anywhere, type a few letters and press Enter. ContextFlow saves the workspace you're in (skipped if none of its programs are open, so an emptied desktop never overwrites it), runs its leave rules, restores the other one and runs its enter rules. A card in the corner says how long it took ("“Focus” is ready · 6.2 s"). In the app, the main button on any workspace you're not in is **Switch to this**, and the restore ends with a "Welcome back" card: your note, how long ago it was saved and the Git branch with changed files. Turn auto-save off in Settings → General.
* **See how it looked first:** the workspace page (**How it looked**) and the switcher draw the displays and where each window was, in the version a restore would use. Unless you turn on real pictures (next point), it is a drawing from the saved positions, not a screenshot, and it shows program names, never window titles. It shows where windows were saved, not a promise that every one comes back.
* **Real pictures of your windows (off by default):** With a small picture of each saved window, you recognise a workspace at a glance. This is off until you choose it, because pictures can show private things such as emails or messages: they stay on this computer and are deleted when you turn them off. Turn them on with **Show real pictures** on the workspace page, or in Settings → Capture; each version you save from then on gets its pictures. They are small JPEG files in the `pictures` folder next to the database, not encrypted. Only the newest five versions of a workspace and its pinned one keep theirs. Some windows keep the plain box: minimized ones, programs that block being captured, windows whose title you hide, programs that show one plain colour or don't answer in time, and anything you exclude or untick, which isn't saved at all. ContextFlow can't always tell that a browser window is private or incognito, so it may take a picture of one. Edge is recognised by its title, and Chrome only while the ContextFlow extension is connected and browser tabs are saved. In Brave, Opera and Vivaldi private windows are not recognised. If you exclude or hide something later, pictures taken before that stay: turn pictures off and on again to remove them.
* **A shortcut per workspace:** press **F2** on a workspace and give it its own key combination, such as **Ctrl+Alt+1**. From then on that shortcut switches straight to it from anywhere, saving the workspace you're in just as the switcher does. None is set until you choose one.
* **The old desk goes away:** after a switch, the windows of the workspace you left go down to the taskbar, and they come back when you switch back. Nothing is closed. Always-on and excluded programs stay, and so does any window that isn't clearly part of the workspace you left. Turn it off in Settings → Restore (**Minimize the workspace I leave**).
* **Stays ready:** the shortcuts and automatic saves work while ContextFlow runs. The first time you close its window it asks once whether to keep running in the tray (change it in Settings → General).
* **Pick up after a restart:** if Windows restarts (or ContextFlow stops without Quit), the next start offers to bring back the workspace you were in. A quiet checkpoint every 20 minutes keeps that restore point fresh (Settings → General).
* **Leave a note:** the switcher and Leave have an optional note box; the note is saved with the workspace you leave and shown on the corner card and on the workspace's page when you come back (`contextflow leave --note "..."`).
* **Always-on apps:** apps you use everywhere (music, chat) are never saved into a workspace and never closed by Focus rules (Settings → Capture).
* **A layout per display setup:** capture once docked and once on the laptop screen; restore uses the newest layout saved with the screens connected now. A pinned version always wins. Use **Put windows back** in **Ctrl+K** to reposition open windows of the active workspace without launching or closing anything, or turn on **Put windows back when screens change** in Settings → Restore (off by default) to do it automatically once your screens settle.
* **File Explorer folders** reopen where they were (for a window with several tabs, the folder of the tab in front), like VS Code folders and Visual Studio solutions. A folder that was renamed, moved or deleted, or whose drive isn't connected, is named as missing instead of opened.
* **What didn't come back stays saved:** if a window or program couldn't be brought back, the automatic save when you leave keeps it in the workspace, so the next restore tries again. Something you close yourself is left out. To drop a missing item for good, take it out of the workspace or use **Save what's open now**.
* **Health check:** Settings → Advanced (or `contextflow doctor`) checks the database, backups, the browser extension, shortcuts and more, and can save a diagnostics report for bug reports. The database is copied next to itself before any update changes its schema. **Settings → Your data → Restore a backup…** (or `contextflow restore-backup FILE --yes`) goes back to a backup, keeping a copy of what you have now.
* **Park and resume:** Park puts the workspace you're in aside (with a note) to deal with something else; Resume (sidebar, tray or Ctrl+K) brings you straight back, even through several interruptions.
* **Timeline:** every switch, park, resume and leave, with your notes and a way back.
* **Start and stop commands** per workspace (Focus rules tab): start a dev server or containers when you enter, stop them when you leave. Run exactly as written (never through a shell, never elevated), only for workspaces you created or approved, and never exported. They are also how to open a particular project in an app that is already running, such as an Obsidian vault (`Obsidian.exe "obsidian://open?vault=Work"`): see [docs/COMMANDS.md](COMMANDS.md#opening-a-specific-project-in-a-one-window-app-obsidian-vaults-and-similar).
* **Search what you saved:** Ctrl+K also finds tabs, folders, notes and branches inside your workspaces.
* **JetBrains IDEs** (IntelliJ, PyCharm, CLion, WebStorm, Rider...) reopen their projects.
* **Privacy:** keep chosen window titles private (stored as "(hidden)", and browser tabs with such a title are not saved), and protect exports with a passphrase (AES-256-GCM, Argon2id). CLI: `export --encrypt` with `CONTEXTFLOW_PASSPHRASE`.
* **Keyboard first:** **Ctrl+K** finds any workspace or action, **Ctrl+N** creates one, **Ctrl+1…9** jumps between them, **Ctrl+Enter** restores, **F2** renames, **Ctrl+,** opens Settings.
* **Dashboard and restore:** your workspaces with their last version, a Preview restore (preflight), live progress, Cancel, **Finish without it** when all that's left is waiting for a window that may never come, and Retry for anything that didn't come back. A Windows notification tells you when it finishes.
* **Quick capture:** press **Ctrl+Alt+X** (change it in Settings, or turn it off) from anywhere and the workspace you're in is saved in the background, with no window in the way. A small card in the corner of the screen confirms it at once ("Saving…", then "Saved “Focus” v3 · 7 programs") and fades away; it never takes focus or blocks clicks. The tray's **Capture now** does the same. With no active workspace it saves into the one you used last.
* **Capture review:** a checklist of everything a capture would save (programs, windows, browser tabs, VS Code folders, Git repositories), so you choose what goes in. When a program has several windows, **Choose windows** lets you leave out single ones. From the tray, **Capture current…** is two clicks to a saved snapshot.
* **History and compare:** the compare button on a version shows what changed since the one before it, or compare a version with your screen right now. Advice about what restoring would do comes first.
* **Workspace management:** edit the name and description (its desktop icon is renamed too), archive with undo, delete (optionally exporting a copy first, and with its desktop icon), pin a version, delete a version, take an app out of what a workspace brings back (the **×** on its row, or **Choose what to keep…** for single tabs, folders and repositories, saves a new version without it; the old one stays in History), see recent restores, approve imported workspaces, export and import.
* **Settings:** what is captured and excluded, browser tabs and the extension setup, timeouts, how long history is kept, notifications, close-to-tray and start with Windows. Saved into `config.toml`.
* **Automatic backups:** at most once a day, and only when something changed, the running app keeps a checked copy of your saved data next to the database. The newest 7 stay; backups you make yourself are never touched. Settings → Your data shows when the last one was made, restores one, and turns them off. Backups are not encrypted and hold the same private information as the app (window titles, web addresses, folder paths, notes), but not your environment variables or the pictures of your windows.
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
