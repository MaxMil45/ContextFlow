//! Create a desktop shortcut that restores a workspace with a double-click.
//!
//! The shortcut starts `contextflow-launch.exe` (a windowless program) with the
//! workspace id, so no console window flashes and renaming the workspace later
//! does not break it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context as _, Result};

const LAUNCHER: &str = "contextflow-launch.exe";

/// Where the launcher is: next to the running program (`contextflow.exe` or
/// the desktop app), else on `PATH` (e.g. `~/.cargo/bin` after
/// `cargo install`).
pub fn launcher_path() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("could not locate the running program")?;
    let beside = exe.with_file_name(LAUNCHER);
    if beside.is_file() {
        return Ok(beside);
    }
    if let Some(found) = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(LAUNCHER))
        .find(|p| p.is_file())
    {
        return Ok(found);
    }
    bail!(
        "{LAUNCHER} was not found next to {} or on PATH. Install it with: cargo install --path crates/cf-cli",
        exe.display()
    )
}

/// Returned by [`create`] when a shortcut with that name is already there and
/// `overwrite` is off.
#[derive(Debug)]
pub struct ShortcutExists(pub PathBuf);

impl std::fmt::Display for ShortcutExists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} already exists; use --force to replace it",
            self.0.display()
        )
    }
}

impl std::error::Error for ShortcutExists {}

/// Make a workspace name safe to use as a Windows file name.
pub fn file_safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim().to_string();
    if cleaned.is_empty() {
        "ContextFlow".into()
    } else if is_reserved_device_name(&cleaned) {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

/// Windows file names that are really devices (`CON`, `NUL`, `COM1`, ...), also
/// when followed by an extension: a file called `CON.lnk` cannot be created.
fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        upper
            .strip_prefix(p)
            .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
    })
}

/// Quote one argument for a Windows command line (rejects embedded quotes).
fn quote_arg(a: &str) -> Result<String> {
    if a.contains('"') || a.contains('\0') {
        bail!("'{a}' contains characters that cannot be used in a shortcut");
    }
    Ok(format!("\"{a}\""))
}

pub struct ShortcutSpec<'a> {
    pub workspace_id: &'a str,
    pub display_name: &'a str,
    pub folder: Option<&'a Path>,
    pub db: Option<&'a Path>,
    pub config: Option<&'a Path>,
    pub overwrite: bool,
    /// `.ico` to show (see [`crate::icons`]); `None` = the launcher's own icon.
    pub icon: Option<&'a Path>,
}

/// Create the shortcut and return its path.
pub fn create(spec: &ShortcutSpec<'_>) -> Result<PathBuf> {
    let launcher = launcher_path()?;
    let mut args = vec![quote_arg(spec.workspace_id)?];
    // The shortcut starts in the launcher's folder, so a relative path would
    // point somewhere else when it is double-clicked: make it absolute now.
    if let Some(db) = spec.db {
        args.push("--db".into());
        args.push(quote_arg(&std::path::absolute(db)?.display().to_string())?);
    }
    if let Some(cfg) = spec.config {
        args.push("--config".into());
        args.push(quote_arg(&std::path::absolute(cfg)?.display().to_string())?);
    }

    // Values go in through the environment, never spliced into the script text.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = if ($env:CF_FOLDER) { $env:CF_FOLDER } else { [Environment]::GetFolderPath('Desktop') }
if (-not (Test-Path -LiteralPath $dir)) { throw "folder not found: $dir" }
$path = Join-Path $dir ($env:CF_NAME + '.lnk')
if ((Test-Path -LiteralPath $path) -and ($env:CF_OVERWRITE -ne '1')) { [Console]::Out.Write("EXISTS:$path"); exit 3 }
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($path)
$s.TargetPath = $env:CF_TARGET
$s.Arguments = $env:CF_ARGS
$s.WorkingDirectory = Split-Path -Parent $env:CF_TARGET
$s.IconLocation = $(if ($env:CF_ICON) { $env:CF_ICON } else { $env:CF_TARGET }) + ',0'
$s.Description = 'Restore ' + $env:CF_NAME + ' with ContextFlow'
$s.Save()
[Console]::Out.Write($path)
"#;
    let mut cmd = powershell(SCRIPT);
    cmd.env("CF_NAME", file_safe_name(spec.display_name))
        .env("CF_TARGET", &launcher)
        .env("CF_ARGS", args.join(" "))
        .env("CF_OVERWRITE", if spec.overwrite { "1" } else { "0" })
        .env(
            "CF_ICON",
            spec.icon.map(|p| p.as_os_str()).unwrap_or_default(),
        )
        .env(
            "CF_FOLDER",
            spec.folder.map(|f| f.as_os_str()).unwrap_or_default(),
        );
    let out = cmd.output().context("could not run PowerShell")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(existing) = stdout.trim().strip_prefix("EXISTS:") {
        return Err(ShortcutExists(PathBuf::from(existing)).into());
    }
    if !out.status.success() {
        bail!(
            "could not create the shortcut: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(PathBuf::from(stdout.trim()))
}

// The scripts below look at every shortcut on the Desktop. One that points to no
// file (a Store app's, or a Control Panel item) has an empty `TargetPath`, which
// `Split-Path` refuses, so that is checked first.

/// Shortcuts that restore workspace `workspace_id`: `.lnk` files in `folder`
/// (default: the Desktop) that run the ContextFlow launcher with that id.
///
/// They are found by id, not by file name, so a shortcut is still found after
/// the workspace or the file has been renamed. Only the top level of the folder
/// is searched.
pub fn find_for_workspace(workspace_id: &str, folder: Option<&Path>) -> Result<Vec<PathBuf>> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = if ($env:CF_FOLDER) { $env:CF_FOLDER } else { [Environment]::GetFolderPath('Desktop') }
if (-not (Test-Path -LiteralPath $dir)) { exit 0 }
$sh = New-Object -ComObject WScript.Shell
Get-ChildItem -LiteralPath $dir -Filter '*.lnk' -File | ForEach-Object {
  try {
    $s = $sh.CreateShortcut($_.FullName)
    if ($s.TargetPath -and (Split-Path -Leaf $s.TargetPath) -ieq 'contextflow-launch.exe' -and $s.Arguments.Contains($env:CF_ID)) {
      [Console]::Out.WriteLine($_.FullName)
    }
  } catch { }
}
"#;
    let out = powershell(SCRIPT)
        .env("CF_ID", workspace_id)
        .env(
            "CF_FOLDER",
            folder.map(|f| f.as_os_str()).unwrap_or_default(),
        )
        .output()
        .context("could not run PowerShell")?;
    if !out.status.success() {
        bail!(
            "could not look for the workspace's shortcuts: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// After a workspace is renamed, rename its desktop icons that still carry the
/// old name (icons the user renamed themselves are left alone). Returns the
/// icons' paths after renaming.
pub fn rename_for_workspace(
    workspace_id: &str,
    old_name: &str,
    new_name: &str,
) -> Result<Vec<PathBuf>> {
    let old_file = format!("{}.lnk", file_safe_name(old_name));
    let new_file = format!("{}.lnk", file_safe_name(new_name));
    let mut out = Vec::new();
    for path in find_for_workspace(workspace_id, None)? {
        let current_name = path.file_name().and_then(|f| f.to_str());
        let matches_old = current_name.is_some_and(|f| f.eq_ignore_ascii_case(&old_file));
        let same_case_insensitive =
            current_name.is_some_and(|f| f.eq_ignore_ascii_case(&new_file) && f != new_file);
        let target = path.with_file_name(&new_file);
        if matches_old && (!target.exists() || same_case_insensitive) {
            std::fs::rename(&path, &target)
                .with_context(|| format!("could not rename {}", path.display()))?;
            out.push(target);
        } else {
            out.push(path);
        }
    }
    Ok(out)
}

/// Send shortcuts to the Recycle Bin, so deleting one is not final.
pub fn recycle(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName Microsoft.VisualBasic
foreach ($p in ($env:CF_PATHS -split "`n")) {
  $p = $p.Trim()
  if ($p -and (Test-Path -LiteralPath $p)) {
    [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($p, 'OnlyErrorDialogs', 'SendToRecycleBin')
  }
}
"#;
    let joined = paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let out = powershell(SCRIPT)
        .env("CF_PATHS", joined)
        .output()
        .context("could not run PowerShell")?;
    if !out.status.success() {
        bail!(
            "could not remove the shortcut: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Find and send every shortcut for `workspace_id` in `folder` (default: the
/// Desktop) to the Recycle Bin in a single PowerShell invocation.
/// Returns the paths that were recycled.
pub fn recycle_for_workspace(workspace_id: &str, folder: Option<&Path>) -> Result<Vec<PathBuf>> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = if ($env:CF_FOLDER) { $env:CF_FOLDER } else { [Environment]::GetFolderPath('Desktop') }
if (-not (Test-Path -LiteralPath $dir)) { exit 0 }
Add-Type -AssemblyName Microsoft.VisualBasic
$sh = New-Object -ComObject WScript.Shell
Get-ChildItem -LiteralPath $dir -Filter '*.lnk' -File | ForEach-Object {
  $path = $_.FullName
  $s = $null
  try { $s = $sh.CreateShortcut($path) } catch { }
  if ($s -and $s.TargetPath -and (Split-Path -Leaf $s.TargetPath) -ieq 'contextflow-launch.exe' -and $s.Arguments.Contains($env:CF_ID)) {
    [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($path, 'OnlyErrorDialogs', 'SendToRecycleBin')
    [Console]::Out.WriteLine($path)
  }
}
"#;
    let out = powershell(SCRIPT)
        .env("CF_ID", workspace_id)
        .env(
            "CF_FOLDER",
            folder.map(|f| f.as_os_str()).unwrap_or_default(),
        )
        .output()
        .context("could not run PowerShell")?;
    if !out.status.success() {
        bail!(
            "could not remove the shortcut: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// Change the icon of every shortcut for `workspace_id` in `folder` (default:
/// the Desktop). `icon = None` goes back to the launcher's own icon. Returns
/// the shortcuts that were changed; empty if there are none (nothing is created).
pub fn update_icon(
    workspace_id: &str,
    folder: Option<&Path>,
    icon: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    // One PowerShell start for both steps (find, then change): starting it
    // twice made every icon change wait for a second process.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = if ($env:CF_FOLDER) { $env:CF_FOLDER } else { [Environment]::GetFolderPath('Desktop') }
if (-not (Test-Path -LiteralPath $dir)) { exit 0 }
$sh = New-Object -ComObject WScript.Shell
Get-ChildItem -LiteralPath $dir -Filter '*.lnk' -File | ForEach-Object {
  $path = $_.FullName
  $s = $null
  try { $s = $sh.CreateShortcut($path) } catch { }
  if ($s -and $s.TargetPath -and (Split-Path -Leaf $s.TargetPath) -ieq 'contextflow-launch.exe' -and $s.Arguments.Contains($env:CF_ID)) {
    $s.IconLocation = $(if ($env:CF_ICON) { $env:CF_ICON } else { $s.TargetPath }) + ',0'
    $s.Save()
    [Console]::Out.WriteLine($path)
  }
}
"#;
    let out = powershell(SCRIPT)
        .env("CF_ID", workspace_id)
        .env(
            "CF_FOLDER",
            folder.map(|f| f.as_os_str()).unwrap_or_default(),
        )
        .env("CF_ICON", icon.map(|p| p.as_os_str()).unwrap_or_default())
        .output()
        .context("could not run PowerShell")?;
    if !out.status.success() {
        bail!(
            "could not change the shortcut's icon: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// Windows PowerShell by its full path under `%SystemRoot%`, so a `powershell.exe`
/// planted in the working directory or earlier on `PATH` is never run. Falls
/// back to `C:\Windows` when `SystemRoot` is not set.
pub(crate) fn system_powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// Put in front of a script whose output is read back. PowerShell otherwise
/// writes in the console's old code page, which turns "Café.lnk" into a file
/// name that doesn't exist.
pub(crate) const UTF8_OUTPUT: &str =
    "try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { };";

fn powershell(script: &str) -> Command {
    let mut cmd = Command::new(system_powershell());
    cmd.args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("{UTF8_OUTPUT}{script}"))
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(file_safe_name("Uni: Dev/Work?"), "Uni_ Dev_Work_");
        assert_eq!(file_safe_name("  ...  "), "ContextFlow");
        assert_eq!(file_safe_name("Personal Projects"), "Personal Projects");
    }

    #[test]
    fn device_names_cannot_be_file_names() {
        for name in ["CON", "con", "Nul", "COM1", "lpt9", "aux.txt", "PRN . "] {
            let safe = file_safe_name(name);
            assert!(safe.starts_with('_'), "{name} -> {safe}");
        }
        for name in ["COM0", "COM10", "CONSOLE", "Console Work", "LPT", "My CON"] {
            assert_eq!(file_safe_name(name), name, "{name}");
        }
    }

    #[test]
    fn powershell_is_resolved_to_an_absolute_system_path() {
        let p = system_powershell();
        assert!(p.is_absolute(), "{p:?}");
        assert!(p.ends_with(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    }

    #[test]
    fn a_shortcut_with_an_accented_name_is_found_under_its_real_name() {
        let dir = tempfile::tempdir().unwrap();
        let made = powershell(
            "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:CF_LNK); \
             $s.TargetPath = 'C:\\nowhere\\contextflow-launch.exe'; \
             $s.Arguments = 'some-id'; $s.Save()",
        )
        .env("CF_LNK", dir.path().join("plain.lnk"))
        .output()
        .unwrap();
        assert!(made.status.success(), "{made:?}");
        let accented = dir.path().join("Café.lnk");
        std::fs::rename(dir.path().join("plain.lnk"), &accented).unwrap();

        let found = find_for_workspace("some-id", Some(dir.path())).unwrap();
        // PowerShell may spell out a short folder name (`RUNNER~1`), so compare
        // the files themselves. A garbled name would not resolve at all.
        let real = |p: &Path| std::fs::canonicalize(p).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(real(&found[0]), real(&accented));
    }

    /// One shortcut to a Store app or a Control Panel item used to stop every
    /// icon change and removal with an error.
    #[test]
    fn a_shortcut_that_points_to_no_file_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let made = powershell(
            "$sh = New-Object -ComObject WScript.Shell; \
             $s = $sh.CreateShortcut((Join-Path $env:CF_FOLDER 'a.lnk')); $s.Save(); \
             $s = $sh.CreateShortcut((Join-Path $env:CF_FOLDER 'b.lnk')); \
             $s.TargetPath = 'C:\\nowhere\\contextflow-launch.exe'; \
             $s.Arguments = 'some-id'; $s.Save()",
        )
        .env("CF_FOLDER", dir.path())
        .output()
        .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(dir.path().join("a.lnk").exists());

        let folder = Some(dir.path());
        let names = |paths: Vec<PathBuf>| -> Vec<String> {
            paths
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names(find_for_workspace("some-id", folder).unwrap()),
            ["b.lnk"]
        );
        let icon = Path::new(r"C:\nowhere\icon.ico");
        assert_eq!(
            names(update_icon("some-id", folder, Some(icon)).unwrap()),
            ["b.lnk"]
        );
        // Looks at every shortcut too; none is this workspace's.
        assert!(recycle_for_workspace("other-id", folder)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn quoting_rejects_quotes() {
        assert_eq!(quote_arg("abc def").unwrap(), "\"abc def\"");
        assert!(quote_arg("a\"b").is_err());
    }
}
