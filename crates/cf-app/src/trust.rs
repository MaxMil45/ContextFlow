//! What approving an imported workspace would allow, in one place.
//!
//! Approval covers the whole workspace, and a restore can pick any snapshot,
//! so the review lists what **all** versions could start or open. The command
//! line (`workspace trust`) and the desktop approval dialog both show this, so
//! what a person is asked to approve does not depend on where they approve it.

use std::collections::{BTreeMap, BTreeSet};

use cf_storage::Database;

/// Text from a workspace file as it is safe to show in the review. A control
/// character, or an invisible one that reverses the reading order, in an
/// imported path or argument could otherwise make a line read as something
/// else than what the person is about to approve. Those are spelled out.
pub fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let invisible = matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{180E}'
            // Zero-width characters and the marks for reading direction.
            | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
            | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{E0000}'..='\u{E007F}');
        if invisible || c.is_control() {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// `X:` or `X:\...` (either slash): a plain local drive path.
fn is_drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\')
}

/// True for a network path (`\\server\share`, `//server/share`, any mix of the
/// two slashes, or an extended `\\?\UNC\...` form). Opening one can run a
/// program from another machine or hand this computer's credentials to it, so
/// the review points them out.
///
/// Win32 device and extended prefixes (`\\?\`, `\\.\`, `\??\`) are only taken
/// as local when a drive letter follows (`\\?\C:\x`): `UNC\...`,
/// `GLOBALROOT\Device\Mup\...`, `Volume{..}` and the rest can all reach another
/// machine, so they are treated as network paths.
pub fn is_unc(path: &str) -> bool {
    // Windows accepts either slash anywhere, so decide on one spelling.
    let p: String = path
        .trim_start()
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();
    for prefix in [r"\\?\", r"\\.\", r"\??\"] {
        if let Some(rest) = p.strip_prefix(prefix) {
            return !is_drive_path(rest);
        }
    }
    p.starts_with(r"\\")
}

fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A `file:` address that points at another computer: a named host
/// (`file://server/share`), or an empty host with a network path behind it
/// (`file://///server/share`, `file:///%5C%5Cserver%5Cshare`).
fn file_uri_is_network(s: &str) -> bool {
    let s = s.trim();
    let Some(rest) = s
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("file:"))
        .map(|_| &s[5..])
    else {
        return false;
    };
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find(['/', '\\']).unwrap_or(after.len());
            let host = &after[..end];
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return true;
            }
            &after[end..]
        }
        None => rest,
    };
    // `/C:/x` -> `C:/x`; `//server/share` -> still starts with a slash.
    let decoded = percent_decoded(path);
    let local = decoded.strip_prefix(['/', '\\']).unwrap_or(&decoded);
    is_unc(local) || local.starts_with(['/', '\\'])
}

/// A folder, project, file, program or repository location that is a network
/// path or a `file:` address of one.
fn location_is_network(s: &str) -> bool {
    is_unc(s) || file_uri_is_network(s)
}

/// Whether a launch argument points at a network location: a UNC path on its
/// own, as the value of `--opt=\\server\x`, or a `file://server/...` URI.
fn arg_is_network(arg: &str) -> bool {
    let arg = arg.trim().trim_matches('"');
    let value = arg.split_once('=').map(|(_, v)| v.trim_matches('"'));
    [Some(arg), value]
        .into_iter()
        .flatten()
        .any(location_is_network)
}

/// Arguments as one line for the review, quoting any that contain spaces or
/// quotes (a quote inside written `\"`), so where one ends and the next
/// begins stays visible. Programs are grouped by the arguments themselves,
/// never by this text.
fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() || a.contains(char::is_whitespace) || a.contains('"') {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One program the workspace could start.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Program {
    pub application_id: String,
    pub executable_path: String,
    pub arguments: String,
    pub working_directory: Option<String>,
    /// The Store package id, when the program is a Store app.
    pub aumid: Option<String>,
    /// The program a restore starts in its place, when `executable_path` is a
    /// helper process that is started through its app (`Steam.exe`).
    pub starts_instead: Option<String>,
    /// Snapshot versions that contain it.
    pub versions: Vec<u32>,
}

/// A folder, project or file an editor, terminal or Explorer window would open.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Opened {
    pub application_id: String,
    pub path: String,
    pub network: bool,
    pub versions: Vec<u32>,
}

/// A web address a browser would open.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address {
    pub application_id: String,
    pub url: String,
    pub versions: Vec<u32>,
}

/// A git repository the workspace would look at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Repo {
    pub path: String,
    pub network: bool,
    pub versions: Vec<u32>,
}

/// A start or stop command the workspace would run. An export never has any,
/// but a backup does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Runs on leaving the workspace, not on entering it.
    pub on_leave: bool,
    pub program: String,
    pub arguments: String,
    pub folder: Option<String>,
}

/// A Focus rule (program closed on entering or leaving) the workspace would
/// run. An export never has any, but a backup does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupRule {
    /// Runs on leaving the workspace, not on entering it.
    pub on_leave: bool,
    /// Program name without `.exe`, e.g. `discord`.
    pub process: String,
    /// Ask first, then end the process if it stays open (unsaved work can be lost).
    pub force: bool,
}

/// Everything approving the workspace would allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustReview {
    pub workspace: String,
    pub programs: Vec<Program>,
    /// Start commands, then stop commands, in the order they run.
    pub commands: Vec<Command>,
    /// Focus rules: programs closed on entering, then on leaving, in order.
    pub cleanup: Vec<CleanupRule>,
    pub opened: Vec<Opened>,
    pub addresses: Vec<Address>,
    pub repos: Vec<Repo>,
    /// Every network path above, described, in a stable order. Empty when the
    /// workspace stays on this computer.
    pub network_paths: Vec<String>,
}

fn sorted(mut versions: Vec<u32>) -> Vec<u32> {
    versions.sort_unstable();
    versions
}

/// Read the review for `workspace` (a name or id).
pub fn review(db: &Database, workspace: &str) -> anyhow::Result<TrustReview> {
    review_with(db, workspace, &cf_engine::helper_launch_target)
}

/// [`review`] with the lookup of the program a helper is started through (it
/// looks at the disk) as a parameter, for tests.
fn review_with(
    db: &Database,
    workspace: &str,
    starts_instead: &dyn Fn(&str) -> Option<String>,
) -> anyhow::Result<TrustReview> {
    let ctx = db.find_context(workspace)?;

    type ProgramKey = (String, String, Vec<String>, Option<String>, Option<String>);
    let mut programs: BTreeMap<ProgramKey, Vec<u32>> = BTreeMap::new();
    let mut opened: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    let mut addresses: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    let mut repos: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut network: BTreeSet<String> = BTreeSet::new();

    for s in db.list_snapshots(ctx.id)? {
        let snapshot = db.get_snapshot(ctx.id, Some(s.version))?;
        for a in &snapshot.payload.applications {
            let aumid = a
                .adapter_state
                .get("aumid")
                .and_then(|v| v.as_str())
                .map(String::from);
            if location_is_network(&a.executable_path) {
                network.insert(format!("program: {}", a.executable_path));
            }
            if let Some(wd) = a
                .working_directory
                .as_deref()
                .filter(|d| location_is_network(d))
            {
                network.insert(format!("working directory: {wd}"));
            }
            for arg in a.launch_arguments.iter().filter(|x| arg_is_network(x)) {
                network.insert(format!("{} argument: {arg}", a.application_id));
            }
            programs
                .entry((
                    a.application_id.clone(),
                    a.executable_path.clone(),
                    a.launch_arguments.clone(),
                    a.working_directory.clone(),
                    aumid,
                ))
                .or_default()
                .push(s.version);

            if let Some((_, state)) = cf_detect::saved(a.adapter_id.as_deref(), &a.adapter_state) {
                for w in &state.windows {
                    for path in w.path.iter().chain(w.tabs.iter()) {
                        if location_is_network(path) {
                            network.insert(format!("{}: {path}", a.application_id));
                        }
                        opened
                            .entry((a.application_id.clone(), path.clone()))
                            .or_default()
                            .push(s.version);
                    }
                }
            }
            if a.adapter_id.as_deref() == Some(cf_browser::ADAPTER_ID) {
                if let Some(state) = cf_browser::BrowserAppState::from_value(&a.adapter_state) {
                    for t in state.windows.iter().flat_map(|w| &w.tabs) {
                        addresses
                            .entry((a.application_id.clone(), t.url.clone()))
                            .or_default()
                            .push(s.version);
                    }
                }
            }
        }
        for g in &snapshot.payload.git {
            if location_is_network(&g.repository_path) {
                network.insert(format!("git repository: {}", g.repository_path));
            }
            repos
                .entry(g.repository_path.clone())
                .or_default()
                .push(s.version);
        }
    }

    let specs = db.workspace_commands(ctx.id)?;
    let mut commands = Vec::new();
    for (on_leave, list) in [(false, &specs.on_enter), (true, &specs.on_leave)] {
        for c in list {
            if location_is_network(&c.program) {
                network.insert(format!("command: {}", c.program));
            }
            for arg in c.args.iter().filter(|a| arg_is_network(a)) {
                network.insert(format!("{} argument: {arg}", c.program));
            }
            if let Some(folder) = c.folder.as_deref().filter(|f| location_is_network(f)) {
                network.insert(format!("command folder: {folder}"));
            }
            commands.push(Command {
                on_leave,
                program: c.program.clone(),
                arguments: join_args(&c.args),
                folder: c.folder.clone(),
            });
        }
    }

    // List every stored Focus rule, without filtering out protected programs or
    // apps in the current snapshot: snapshots and always-on settings can change,
    // and the review must err on the side of showing more.
    let rules = db.cleanup_config(ctx.id)?;
    let mut cleanup = Vec::new();
    for (on_leave, list) in [(false, &rules.on_enter), (true, &rules.on_exit)] {
        for t in list {
            cleanup.push(CleanupRule {
                on_leave,
                process: t.process.clone(),
                force: t.mode == cf_core::CloseMode::Force,
            });
        }
    }

    Ok(TrustReview {
        workspace: ctx.name,
        commands,
        cleanup,
        programs: programs
            .into_iter()
            .map(
                |(
                    (application_id, executable_path, arguments, working_directory, aumid),
                    versions,
                )| {
                    Program {
                        // Review must never probe an unapproved network share:
                        // looking for a file on one hands this computer's
                        // sign-in details to it. (A program started instead is
                        // always in the same folders, so it needs no check of
                        // its own.)
                        starts_instead: if location_is_network(&executable_path) {
                            None
                        } else {
                            starts_instead(&executable_path)
                        },
                        application_id,
                        executable_path,
                        arguments: join_args(&arguments),
                        working_directory,
                        aumid,
                        versions: sorted(versions),
                    }
                },
            )
            .collect(),
        opened: opened
            .into_iter()
            .map(|((application_id, path), versions)| Opened {
                network: location_is_network(&path),
                application_id,
                path,
                versions: sorted(versions),
            })
            .collect(),
        addresses: addresses
            .into_iter()
            .map(|((application_id, url), versions)| Address {
                application_id,
                url,
                versions: sorted(versions),
            })
            .collect(),
        repos: repos
            .into_iter()
            .map(|(path, versions)| Repo {
                network: location_is_network(&path),
                path,
                versions: sorted(versions),
            })
            .collect(),
        network_paths: network.into_iter().collect(),
    })
}

/// Approve `workspace` so it can be restored.
///
/// A workspace that reaches for network paths needs `allow_network` as well:
/// opening a program or folder on another computer can run code from it or hand
/// this computer's sign-in details to it, so a plain "yes" to the review is not
/// taken as a yes to that. Workspaces captured here never need approval.
pub fn approve(db: &Database, workspace: &str, allow_network: bool) -> anyhow::Result<()> {
    let review = review(db, workspace)?;
    if !allow_network && !review.network_paths.is_empty() {
        anyhow::bail!(
            "'{}' uses network paths ({}), which can run programs from another computer. \
             Approve it only if you trust where it came from, and say so explicitly",
            review.workspace,
            review.network_paths.join("; ")
        );
    }
    let ctx = db.find_context(workspace)?;
    db.set_trusted(ctx.id, true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_could_disguise_itself_is_spelled_out() {
        assert_eq!(shown("a\u{1b}[2K\rb\nc"), r"a\u{1b}[2K\u{d}b\u{a}c");
        assert_eq!(shown("x\u{202e}exe.txt"), r"x\u{202e}exe.txt");
        assert_eq!(
            shown("a\u{200b}b\u{200f}\u{feff}"),
            r"a\u{200b}b\u{200f}\u{feff}"
        );
        assert_eq!(shown("C:\\Zoë\\日本 app.exe"), "C:\\Zoë\\日本 app.exe");
    }

    #[test]
    fn network_paths_are_recognised() {
        assert!(is_unc(r"\\server\share\tool.exe"));
        assert!(is_unc("//server/share"));
        assert!(is_unc(r"  \\server\share"));
        assert!(!is_unc(r"C:\Program Files\tool.exe"));
        assert!(
            !is_unc(r"\\?\C:\long"),
            "an extended local path is not a network path"
        );
        assert!(is_unc(r"\\?\UNC\server\share"));
        // Other spellings of the same thing.
        assert!(is_unc(r"\/server\share"));
        assert!(is_unc(r"/\server/share"));
        assert!(is_unc(r"\\?\UNC/server/share"));
        assert!(is_unc(r"//?/UNC/server/share"));
        assert!(is_unc(r"\\?\GLOBALROOT\Device\Mup\server\share"));
        assert!(is_unc(r"\??\UNC\server\share"));
        assert!(is_unc(r"\\.\pipe\x"));
        assert!(!is_unc(r"\\.\C:\x"));
        assert!(!is_unc("C:/Program Files/x.exe"));

        assert!(arg_is_network(r"\\server\share\notes.txt"));
        assert!(arg_is_network(r"--file=\\server\share\x"));
        assert!(arg_is_network("file://server/share/x"));
        assert!(!arg_is_network("file:///C:/x"));
        assert!(!arg_is_network("file:///c%3A/work/app"));
        assert!(!arg_is_network("file://localhost/C:/x"));
        // An empty host with a network path behind it, plain or percent-encoded.
        assert!(arg_is_network("file://///server/share"));
        assert!(arg_is_network("file:///%5C%5Cserver%5Cshare"));
        assert!(arg_is_network("file:////server/share"));
        assert!(arg_is_network("FILE://server/share"));
        assert!(location_is_network("file://///server/share/folder"));
        assert!(!arg_is_network(r"--file=C:\x"));
    }

    use cf_core::{ApplicationState, CaptureStatus, GitState, SnapshotPayload};

    fn program(id: &str, exe: &str, dir: Option<&str>) -> ApplicationState {
        ApplicationState {
            application_id: id.into(),
            executable_path: exe.into(),
            launch_arguments: vec!["--flag".into()],
            working_directory: dir.map(String::from),
            adapter_id: None,
            adapter_state: serde_json::json!({ "aumid": "Pkg_1!App" }),
        }
    }

    #[test]
    fn the_review_lists_everything_and_flags_network_paths() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![
                program(
                    "tool",
                    r"\\server\share\tool.exe",
                    Some(r"\\server\share\work"),
                ),
                program("local", r"C:\Apps\local.exe", None),
            ],
            git: vec![GitState {
                repository_path: r"\\server\share\repo".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload.clone(), CaptureStatus::Complete)
            .unwrap();
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();

        let review = review(&db, "Imported").unwrap();
        assert_eq!(review.workspace, "Imported");
        assert_eq!(review.programs.len(), 2);
        let tool = review
            .programs
            .iter()
            .find(|p| p.application_id == "tool")
            .unwrap();
        assert_eq!(tool.aumid.as_deref(), Some("Pkg_1!App"));
        assert_eq!(tool.arguments, "--flag");
        assert_eq!(
            tool.working_directory.as_deref(),
            Some(r"\\server\share\work")
        );
        assert_eq!(tool.versions, vec![1, 2], "every version is listed");
        assert_eq!(review.repos.len(), 1);
        assert!(review.repos[0].network);
        assert_eq!(
            review.network_paths,
            vec![
                r"git repository: \\server\share\repo".to_string(),
                r"program: \\server\share\tool.exe".to_string(),
                r"working directory: \\server\share\work".to_string(),
            ]
        );
    }

    #[test]
    fn the_review_shows_the_program_a_helper_is_started_through() {
        let root = tempfile::tempdir().unwrap();
        let app_dir = root.path().join("Acme");
        let helper_dir = app_dir.join("bin");
        std::fs::create_dir_all(&helper_dir).unwrap();
        std::fs::write(app_dir.join("Acme.exe"), b"").unwrap();
        let helper = helper_dir.join("acmewebhelper.exe");
        std::fs::write(&helper, b"").unwrap();

        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![
                program("acme", &helper.to_string_lossy(), None),
                program("plain", r"C:\Apps\plain.exe", None),
            ],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        let review = review(&db, "Imported").unwrap();
        let acme = review
            .programs
            .iter()
            .find(|p| p.application_id == "acme")
            .unwrap();
        assert!(
            acme.starts_instead
                .as_deref()
                .is_some_and(|s| s.to_lowercase().ends_with("acme.exe")),
            "{:?}",
            acme.starts_instead
        );
        let plain = review
            .programs
            .iter()
            .find(|p| p.application_id == "plain")
            .unwrap();
        assert_eq!(plain.starts_instead, None);
    }

    /// Merely looking for a file on a share signs in to that computer.
    #[test]
    fn the_review_never_looks_at_a_network_path() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![
                program("foo", r"\\evil\share\app\foohelper.exe", None),
                program("bar", "//evil/share/app/barhelper.exe", None),
                program("local", r"C:\Apps\localhelper.exe", None),
            ],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        let looked = std::cell::RefCell::new(Vec::new());
        let review = review_with(&db, "Imported", &|p| {
            looked.borrow_mut().push(p.to_string());
            None
        })
        .unwrap();
        assert_eq!(*looked.borrow(), vec![r"C:\Apps\localhelper.exe"]);
        assert_eq!(review.network_paths.len(), 2);
    }

    #[test]
    fn network_locations_in_file_addresses_are_flagged_in_the_review() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        let mut code = program("code", r"C:\Apps\code.exe", None);
        code.adapter_id = Some("vscode".into());
        code.adapter_state = serde_json::json!({
            "schema_version": 1,
            "windows": [{
                "window_title": "x - Visual Studio Code",
                "name": "x",
                "path": "file://///attacker/share",
                "tabs": []
            }]
        });
        let payload = SnapshotPayload {
            applications: vec![code],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        let review = review(&db, "Imported").unwrap();
        assert!(
            review.opened.iter().all(|o| o.network),
            "{:?}",
            review.opened
        );
        assert!(!review.network_paths.is_empty());
        assert!(approve(&db, "Imported", false).is_err());
    }

    #[test]
    fn a_workspace_that_stays_local_has_no_network_warning() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Local", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![program("local", r"C:\Apps\local.exe", Some(r"C:\work"))],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        assert!(review(&db, "Local").unwrap().network_paths.is_empty());
    }

    #[test]
    fn approving_network_paths_needs_an_explicit_yes() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Imported", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![program("tool", r"\\server\share\tool.exe", None)],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        db.set_trusted(ctx.id, false).unwrap();

        let e = approve(&db, "Imported", false).unwrap_err().to_string();
        assert!(e.contains("network paths"), "{e}");
        assert!(!db.is_trusted(ctx.id).unwrap(), "nothing was approved");

        approve(&db, "Imported", true).unwrap();
        assert!(db.is_trusted(ctx.id).unwrap());
    }

    #[test]
    fn a_local_workspace_is_approved_without_the_network_yes() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Local", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![program("local", r"C:\Apps\local.exe", None)],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        db.set_trusted(ctx.id, false).unwrap();
        approve(&db, "Local", false).unwrap();
        assert!(db.is_trusted(ctx.id).unwrap());
    }

    #[test]
    fn focus_rules_are_all_listed_including_force_close_and_snapshot_apps() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Backup", None).unwrap();
        let payload = SnapshotPayload {
            applications: vec![program("discord", r"C:\Apps\discord.exe", None)],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        db.set_cleanup_config(
            ctx.id,
            cf_core::CleanupConfig {
                on_enter: vec![
                    cf_core::CleanupTarget {
                        process: "discord".into(),
                        mode: cf_core::CloseMode::Force,
                    },
                    cf_core::CleanupTarget {
                        process: "steam".into(),
                        mode: cf_core::CloseMode::Graceful,
                    },
                ],
                on_exit: vec![cf_core::CleanupTarget {
                    process: "docker".into(),
                    mode: cf_core::CloseMode::Force,
                }],
            },
        )
        .unwrap();

        let r = review(&db, "Backup").unwrap();
        assert_eq!(
            r.cleanup,
            vec![
                CleanupRule {
                    on_leave: false,
                    process: "discord".into(),
                    force: true,
                },
                CleanupRule {
                    on_leave: false,
                    process: "steam".into(),
                    force: false,
                },
                CleanupRule {
                    on_leave: true,
                    process: "docker".into(),
                    force: true,
                },
            ]
        );
    }

    #[test]
    fn unreadable_focus_rules_block_review_and_approval() {
        let db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Damaged", None).unwrap();
        db.set_trusted(ctx.id, false).unwrap();
        db.raw_connection()
            .execute(
                "UPDATE contexts SET cleanup_json = '{not valid json' WHERE id = ?1",
                [ctx.id.to_string()],
            )
            .unwrap();

        assert!(review(&db, "Damaged").is_err());
        assert!(approve(&db, "Damaged", true).is_err());
        assert!(!db.is_trusted(ctx.id).unwrap());
    }

    #[test]
    fn office_and_libreoffice_documents_are_listed_and_network_paths_are_flagged() {
        let mut db = Database::open_in_memory().unwrap();
        let ctx = db.create_context("Docs", None).unwrap();

        let mut word = program("winword", r"C:\Apps\WINWORD.EXE", None);
        word.adapter_id = Some(cf_detect::WORD.into());
        word.adapter_state = serde_json::json!({
            "schema_version": 1,
            "windows": [{
                "window_title": "Report.docx - Word",
                "name": "Report.docx",
                "path": r"C:\Work\Report.docx",
                "tabs": []
            }, {
                "window_title": "Net.docx - Word",
                "name": "Net.docx",
                "path": r"\\server\share\Net.docx",
                "tabs": []
            }]
        });

        let mut lo = program("soffice", r"C:\Apps\soffice.bin", None);
        lo.adapter_id = Some(cf_detect::LIBREOFFICE.into());
        lo.adapter_state = serde_json::json!({
            "schema_version": 1,
            "windows": [{
                "window_title": "Budget.ods - LibreOffice Calc",
                "name": "Budget.ods",
                "path": r"C:\Work\Budget.ods",
                "tabs": []
            }, {
                "window_title": "Remote.odt - LibreOffice Writer",
                "name": "Remote.odt",
                "path": r"\\evil\share\Remote.odt",
                "tabs": []
            }]
        });

        let payload = SnapshotPayload {
            applications: vec![word, lo],
            ..Default::default()
        };
        db.create_snapshot(ctx.id, payload, CaptureStatus::Complete)
            .unwrap();
        db.set_trusted(ctx.id, false).unwrap();

        let r = review(&db, "Docs").unwrap();
        let opened: Vec<(&str, &str, bool)> = r
            .opened
            .iter()
            .map(|o| (o.application_id.as_str(), o.path.as_str(), o.network))
            .collect();
        assert_eq!(
            opened,
            vec![
                ("soffice", r"C:\Work\Budget.ods", false),
                ("soffice", r"\\evil\share\Remote.odt", true),
                ("winword", r"C:\Work\Report.docx", false),
                ("winword", r"\\server\share\Net.docx", true),
            ]
        );
        assert_eq!(
            r.network_paths,
            vec![
                r"soffice: \\evil\share\Remote.odt".to_string(),
                r"winword: \\server\share\Net.docx".to_string(),
            ]
        );
        assert!(approve(&db, "Docs", false).is_err());
        assert!(!db.is_trusted(ctx.id).unwrap());
    }
}
