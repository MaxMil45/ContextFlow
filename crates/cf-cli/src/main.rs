//! `contextflow`: command-line front end to the ContextFlow engine.
//!
//! The CLI is a thin layer: all behaviour lives in `cf-app` and the library
//! crates so the Tauri desktop app reuses it unchanged. This file only defines
//! the command-line arguments and dispatches to `commands::*`.

mod commands;

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::{Parser, Subcommand};

use cf_app::logging;
use cf_app::session::{self, Paths};
use cf_config::Config;
use cf_core::redact;
use cf_storage::Database;

/// Shown at the end of `contextflow --help`: the commands that are hidden from
/// the list above so the everyday ones stand out. They all still work.
const ADVANCED_HELP: &str = "Advanced commands (each has its own --help):
  snapshots, show, diff     Look at a workspace's saved versions
  delete-snapshot, prune    Remove old versions
  verify, backup            Check and copy the database
  restore-backup            Go back to a backup
  export, import            Move workspaces between computers
  config, info              Settings and where things are kept
  terminal hook             Make PowerShell tabs in Windows Terminal remember their folder
  windows                   List the windows ContextFlow can see (names for --only)

Everything is described in docs/COMMANDS.md.";

#[derive(Parser)]
#[command(
    name = "contextflow",
    version,
    about = "Capture your environment. Preserve your progress. Resume exactly where you left off.",
    after_help = ADVANCED_HELP
)]
struct Cli {
    /// Database file. Overrides `storage.database_path` in the config.
    #[arg(long, global = true, env = "CONTEXTFLOW_DB")]
    db: Option<PathBuf>,

    /// Config file (default: config.toml in the per-user config directory).
    #[arg(long, global = true, env = "CONTEXTFLOW_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create, list, archive and delete workspaces.
    #[command(subcommand)]
    Workspace(WorkspaceCmd),

    /// Save the applications and windows that are open right now.
    Capture {
        workspace: String,
        /// Save only these applications, e.g. --only code,chrome (see `windows`
        /// for the names). Default: everything that is open.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Optional extra: also record a Git repository's branch and changes
        /// (repeatable). Not needed to restore your applications.
        #[arg(long = "repo")]
        repos: Vec<PathBuf>,
        /// Progress note to store with this snapshot.
        #[arg(long)]
        note: Option<String>,
        /// Skip window and monitor capture.
        #[arg(long)]
        no_windows: bool,
        /// Save minimized windows as normal windows.
        #[arg(long)]
        unminimize: bool,
        /// Show what would be captured without saving it.
        #[arg(long)]
        dry_run: bool,
        /// Save even when nothing is open (a workspace that starts empty).
        /// Without it an empty capture is refused, so a mistyped --only can't
        /// become the version the next switch restores.
        #[arg(long)]
        allow_empty: bool,
        /// Also save windows left open by a switch that belong to another
        /// workspace. Without it they are left out and counted.
        #[arg(long)]
        include_other_workspaces: bool,
    },

    /// Reopen a workspace's applications and put their windows back.
    Restore {
        workspace: String,
        /// Snapshot version to restore (default: the latest).
        #[arg(long)]
        version: Option<u32>,
        /// Restore only these applications, e.g. --only code,chrome.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Show what would happen without starting or moving anything.
        #[arg(long)]
        dry_run: bool,
        /// Seconds to wait for each application's window.
        #[arg(long, default_value_t = 30)]
        timeout: u64,
        /// Don't close any programs, whatever the workspaces' cleanup rules say.
        #[arg(long)]
        no_cleanup: bool,
        /// Don't save the workspace you are leaving first.
        #[arg(long)]
        no_save: bool,
        /// Only reposition windows of apps that are already running (don't
        /// launch apps, add tabs or folders, save, or run Focus rules or
        /// commands).
        #[arg(long)]
        layout_only: bool,
    },

    /// Create a desktop icon that restores a workspace with a double-click.
    Shortcut {
        workspace: String,
        /// Shortcut name (default: the workspace name).
        #[arg(long)]
        name: Option<String>,
        /// Folder for the shortcut (default: your Desktop).
        #[arg(long)]
        folder: Option<PathBuf>,
        /// Replace an existing shortcut.
        #[arg(long)]
        force: bool,
        /// Picture to use as the icon (PNG, JPEG, BMP or ICO). It is kept for
        /// this workspace, and an existing shortcut just gets the new icon.
        #[arg(long, conflicts_with = "default_icon")]
        icon: Option<PathBuf>,
        /// Go back to the standard ContextFlow icon.
        #[arg(long)]
        default_icon: bool,
    },

    /// Leave the active workspace: save it, then run its "when leaving" cleanup.
    Leave {
        /// A note for the workspace, shown first when you come back.
        #[arg(long)]
        note: Option<String>,
    },

    /// Programs a workspace closes when you enter or leave it.
    #[command(subcommand)]
    Cleanup(CleanupCmd),

    /// Check what commonly stops ContextFlow from working, and how to fix it.
    Doctor,

    /// Make restore (and the desktop icon) always use one snapshot version
    /// (default: the latest).
    Pin {
        workspace: String,
        #[arg(long)]
        version: Option<u32>,
    },

    /// Go back to restoring the latest snapshot.
    Unpin { workspace: String },

    /// Set up and check the Chrome/Edge extension that saves your open tabs.
    #[command(subcommand)]
    Browser(BrowserCmd),

    /// List a workspace's snapshot history.
    #[command(hide = true)]
    Snapshots { workspace: String },

    /// Show a snapshot (latest by default).
    #[command(hide = true)]
    Show {
        workspace: String,
        #[arg(long)]
        version: Option<u32>,
        #[arg(long)]
        json: bool,
    },

    /// Compare two snapshots, or a snapshot with the live environment.
    #[command(hide = true)]
    Diff {
        workspace: String,
        /// Base snapshot version.
        #[arg(long)]
        from: u32,
        /// Snapshot to compare against (default: latest).
        #[arg(long, conflicts_with = "live")]
        to: Option<u32>,
        /// Compare against the live environment instead of a snapshot.
        #[arg(long)]
        live: bool,
        #[arg(long)]
        json: bool,
    },

    /// Permanently delete one snapshot version.
    #[command(hide = true)]
    DeleteSnapshot {
        workspace: String,
        #[arg(long)]
        version: u32,
        /// Confirm the deletion.
        #[arg(long)]
        yes: bool,
    },

    /// Delete old snapshots according to the retention rules. Shows what would
    /// be deleted unless --yes is given. The latest snapshot is always kept,
    /// and so is the latest for each display setup.
    #[command(hide = true)]
    Prune {
        /// Workspace to prune (omit with --all).
        workspace: Option<String>,
        #[arg(long, conflicts_with = "workspace")]
        all: bool,
        /// Override retention.keep_last.
        #[arg(long)]
        keep_last: Option<u32>,
        /// Override retention.max_age_days.
        #[arg(long)]
        max_age_days: Option<u32>,
        #[arg(long)]
        yes: bool,
    },

    /// Export workspaces (with full history) to a JSON file.
    #[command(hide = true)]
    Export {
        workspaces: Vec<String>,
        #[arg(long, conflicts_with = "workspaces")]
        all: bool,
        #[arg(long)]
        out: PathBuf,
        /// Overwrite an existing file.
        #[arg(long)]
        force: bool,
        /// Protect the file with a passphrase, read from CONTEXTFLOW_PASSPHRASE.
        #[arg(long)]
        encrypt: bool,
    },

    /// Import workspaces from an export file. Hashes are verified first.
    #[command(hide = true)]
    Import {
        file: PathBuf,
        /// Import under a different name (single-workspace files only).
        #[arg(long = "as")]
        rename: Option<String>,
    },

    /// Write a consistent copy of the whole database.
    #[command(hide = true)]
    Backup {
        /// Destination file (default: backups folder next to the database).
        #[arg(long)]
        out: Option<PathBuf>,
    },

    /// Replace all of ContextFlow's data with a backup (made with `backup`, or
    /// in the app). A copy of what is there now is kept.
    #[command(hide = true)]
    RestoreBackup {
        /// The backup file.
        file: PathBuf,
        /// Do it. Without this, it only says what would happen.
        #[arg(long)]
        yes: bool,
    },

    /// Verify snapshot hashes and database health (all workspaces by default).
    #[command(hide = true)]
    Verify {
        workspace: Option<String>,
        #[arg(long, requires = "workspace")]
        version: Option<u32>,
    },

    /// Show or create the configuration file.
    #[command(hide = true)]
    #[command(subcommand)]
    Config(ConfigCmd),

    /// Windows Terminal: the opt-in PowerShell hook (see `terminal hook --help`).
    #[command(subcommand, hide = true)]
    Terminal(TerminalCmd),

    /// Show where ContextFlow keeps its database, config and logs.
    #[command(hide = true)]
    Info,

    /// Debug: list the windows ContextFlow can currently see.
    #[command(hide = true)]
    Windows {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum CleanupCmd {
    /// Show a workspace's cleanup rules and what they would close right now.
    Show { workspace: String },
    /// Add a program to a workspace's cleanup list.
    Add {
        workspace: String,
        /// Program name, like `discord` (see `contextflow cleanup apps`).
        process: String,
        /// Close it when the workspace is left, instead of when it is entered.
        #[arg(long)]
        on_exit: bool,
        /// End it if it doesn't close when asked (unsaved work in it is lost).
        #[arg(long)]
        force: bool,
    },
    /// Remove a program from a workspace's cleanup list.
    Remove {
        workspace: String,
        process: String,
        #[arg(long)]
        on_exit: bool,
    },
    /// List the programs running now, with their memory and CPU use.
    Apps,
}

#[derive(Subcommand)]
pub(crate) enum WorkspaceCmd {
    Create {
        name: String,
        #[arg(long)]
        description: Option<String>,
    },
    List {
        /// Include archived workspaces.
        #[arg(long)]
        all: bool,
    },
    /// Change a workspace's name (snapshots, pin and icon are kept).
    Rename {
        name: String,
        new_name: String,
    },
    Archive {
        name: String,
    },
    Unarchive {
        name: String,
    },
    /// Permanently delete a workspace and all its snapshots.
    Delete {
        name: String,
        #[arg(long)]
        yes: bool,
        /// Leave the workspace's desktop icon(s) in place. By default they are
        /// moved to the Recycle Bin, since they stop working without the workspace.
        #[arg(long)]
        keep_shortcuts: bool,
    },
    /// Review and approve an imported workspace so it can be restored.
    Trust {
        name: String,
        #[arg(long)]
        yes: bool,
        /// Also allow the network paths (starting with two backslashes) the review lists. Needed on top of
        /// --yes when a workspace uses any, because they can run programs from another computer.
        #[arg(long)]
        allow_network: bool,
    },
    /// What happens to a workspace when you switch away from it: `auto` (save its
    /// changes), `notify` (save and say so) or `fixed` (never save: it always
    /// restores as captured).
    SaveMode {
        name: String,
        #[arg(value_parser = ["auto", "notify", "fixed"])]
        mode: Option<String>,
    },
    /// Save a new version of a workspace without some apps, browser tabs,
    /// folders or repositories. The version you start from is kept.
    #[command(hide = true)]
    Remove {
        name: String,
        /// An application id to take out, with all its windows (repeatable).
        #[arg(long = "app")]
        apps: Vec<String>,
        /// A browser tab, as `APP:WINDOW:TAB` with numbers counted from 0.
        #[arg(long = "tab")]
        tabs: Vec<String>,
        /// A window's folder, as `APP:WINDOW`; the window itself stays.
        #[arg(long = "folder")]
        folders: Vec<String>,
        /// A tracked Git repository, by path.
        #[arg(long = "repo")]
        repos: Vec<String>,
        /// Start from this version instead of the newest.
        #[arg(long)]
        version: Option<u32>,
        /// Show what would be removed and save nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum TerminalCmd {
    /// Let ContextFlow see which folder each PowerShell tab is in. PowerShell
    /// doesn't report `cd` to Windows, so without this a tab is saved with the
    /// folder it started in.
    #[command(subcommand)]
    Hook(HookCmd),
}

#[derive(Subcommand)]
pub(crate) enum HookCmd {
    /// Add the hook to your PowerShell profile (Windows PowerShell and
    /// PowerShell 7, whichever are installed).
    Install {
        /// Use this profile file instead of looking for them.
        #[arg(long)]
        profile: Option<PathBuf>,
    },
    /// Take the hook out again; the rest of the profile is untouched.
    Uninstall {
        /// Use this profile file instead of looking for them.
        #[arg(long)]
        profile: Option<PathBuf>,
    },
    /// Show whether the hook is in your PowerShell profile.
    Status {
        /// Use this profile file instead of looking for them.
        #[arg(long)]
        profile: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub(crate) enum BrowserCmd {
    /// Register ContextFlow with Chrome and Edge and unpack the extension.
    Install,
    /// Show whether the integration is set up and which tabs are visible now.
    Status,
    /// Remove the registration (remove the extension in the browser itself).
    Uninstall,
}

#[derive(Subcommand)]
pub(crate) enum ConfigCmd {
    /// Print the config file location.
    Path,
    /// Print the effective configuration (file merged with defaults).
    Show,
    /// Write a commented starter config file.
    Init {
        #[arg(long)]
        force: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    cf_windows::init_dpi_awareness();

    let config_path = match cli.config.clone() {
        Some(p) => p,
        None => session::default_config_path()?,
    };

    // `config init/path` must work even when the existing file is broken.
    if let Command::Config(cmd @ (ConfigCmd::Init { .. } | ConfigCmd::Path)) = &cli.command {
        return commands::config::config_cmd(cmd, &config_path, None);
    }

    let cfg = Config::load(&config_path)?;
    let paths = session::resolve_paths(cli.db.clone(), config_path, &cfg)?;
    let _log_guard = logging::init(&cfg.logging, &paths.logs);
    tracing::debug!(db = %redact::home(&paths.db.display().to_string()), "starting");

    if let Command::Config(cmd) = &cli.command {
        return commands::config::config_cmd(cmd, &paths.config, Some(&cfg));
    }
    if let Command::Windows { json } = cli.command {
        return commands::config::windows(json);
    }
    if let Command::Browser(cmd) = &cli.command {
        return commands::browser::browser_cmd(cmd);
    }
    if let Command::Terminal(cmd) = &cli.command {
        return commands::terminal::terminal_cmd(cmd);
    }
    // The running app serves only the per-user database and config; with --db
    // or --config (or their environment variables) the work stays in this process.
    let pipe = cf_app::service::pipe_for(cli.db.is_some() || cli.config.is_some());

    // Before the database is opened for good: a database that can't be opened is
    // one of the things `doctor` is there to report. (Opening it here still
    // creates a missing one and brings an old one up to date.)
    if let Command::Doctor = cli.command {
        let _ = Database::open(&paths.db);
        return commands::config::doctor(&paths, &cfg);
    }

    // Also before the database is opened: it may be the damaged one the backup
    // is to replace.
    if let Command::RestoreBackup { file, yes } = &cli.command {
        return commands::maintenance::restore_backup(&paths, file, *yes);
    }

    let mut db = Database::open(&paths.db)
        .with_context(|| format!("opening database {}", paths.db.display()))?;

    let result = run(
        cli.command,
        &mut db,
        &cfg,
        &paths,
        &cli.db,
        &cli.config,
        pipe.as_deref(),
    );
    if let Err(e) = &result {
        tracing::error!(target: logging::EXIT_TARGET, "{e:#}");
    }
    result
}

fn run(
    command: Command,
    db: &mut Database,
    cfg: &Config,
    paths: &Paths,
    db_flag: &Option<PathBuf>,
    config_flag: &Option<PathBuf>,
    pipe: Option<&str>,
) -> Result<()> {
    match command {
        Command::Workspace(cmd) => commands::workspace::workspace(db, paths, cmd),
        Command::Capture {
            workspace,
            only,
            repos,
            note,
            no_windows,
            unminimize,
            dry_run,
            allow_empty,
            include_other_workspaces,
        } => commands::capture_cmd::capture_cmd(
            db,
            cfg,
            &workspace,
            only,
            repos,
            note,
            no_windows,
            unminimize,
            dry_run,
            allow_empty,
            include_other_workspaces,
        ),
        Command::Cleanup(cmd) => {
            commands::cleanup::cleanup_cmd(db, cmd, &cfg.capture.normalized_always_on())
        }
        Command::Leave { note } => commands::cleanup::leave(db, paths, pipe, note.as_deref()),
        Command::Pin { workspace, version } => commands::history::pin(db, &workspace, version),
        Command::Unpin { workspace } => commands::history::unpin(db, &workspace),
        Command::Restore {
            workspace,
            version,
            only,
            dry_run,
            timeout,
            no_cleanup,
            no_save,
            layout_only,
        } => commands::restore::restore_cmd(
            db,
            paths,
            pipe,
            &workspace,
            commands::restore::RestoreOpts {
                version,
                only,
                dry_run,
                timeout,
                no_cleanup,
                no_save,
                layout_only,
            },
            cfg,
        ),
        Command::Shortcut {
            workspace,
            name,
            folder,
            force,
            icon,
            default_icon,
        } => commands::restore::shortcut_cmd(
            db,
            paths,
            db_flag,
            config_flag,
            &workspace,
            commands::restore::ShortcutOpts {
                name,
                folder,
                force,
                icon,
                default_icon,
            },
        ),
        Command::Snapshots { workspace } => commands::history::snapshots(db, &workspace),
        Command::Show {
            workspace,
            version,
            json,
        } => commands::history::show(db, &workspace, version, json),
        Command::Diff {
            workspace,
            from,
            to,
            live,
            json,
        } => commands::history::diff(db, cfg, &workspace, from, to, live, json),
        Command::DeleteSnapshot {
            workspace,
            version,
            yes,
        } => commands::maintenance::delete_snapshot(db, &workspace, version, yes),
        Command::Prune {
            workspace,
            all,
            keep_last,
            max_age_days,
            yes,
        } => commands::maintenance::prune(db, cfg, workspace, all, keep_last, max_age_days, yes),
        Command::Export {
            workspaces,
            all,
            out,
            force,
            encrypt,
        } => commands::maintenance::export(db, workspaces, all, &out, force, encrypt),
        Command::Import { file, rename } => {
            commands::maintenance::import(db, &file, rename.as_deref())
        }
        Command::Backup { out } => commands::maintenance::backup(db, paths, out),
        Command::Verify { workspace, version } => {
            commands::maintenance::verify(db, workspace.as_deref(), version)
        }
        Command::Info => commands::maintenance::info(db, paths),
        Command::Config(_)
        | Command::Doctor
        | Command::RestoreBackup { .. }
        | Command::Windows { .. }
        | Command::Browser(_)
        | Command::Terminal(_) => {
            unreachable!("handled in main")
        }
    }
}
