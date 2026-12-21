//! `contextflow terminal hook ...`: the opt-in PowerShell hook that lets
//! ContextFlow see which folder each PowerShell tab is in.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use cf_app::terminal_hook::{self, Outcome};

use crate::{HookCmd, TerminalCmd};

/// The profile files to work on: the one asked for with `--profile`, or the
/// all-hosts profile of each PowerShell installed here.
fn targets(profile: &Option<PathBuf>) -> Result<Vec<PathBuf>> {
    if let Some(p) = profile {
        return Ok(vec![p.clone()]);
    }
    let found = terminal_hook::profile_paths();
    if found.is_empty() {
        bail!("couldn't find a PowerShell on this computer; name a profile file with --profile");
    }
    Ok(found)
}

/// Run `work` on every profile and say what happened to each. One that fails
/// is named with why, the others are still handled, and the command then fails.
fn each_profile(
    files: &[PathBuf],
    work: impl Fn(&Path) -> std::io::Result<&'static str>,
) -> Result<()> {
    let mut failed = 0;
    for file in files {
        match work(file) {
            Ok(state) => println!("{state:<14}{}", file.display()),
            Err(e) => {
                failed += 1;
                eprintln!("{:<14}{}: {e}", "failed", file.display());
            }
        }
    }
    if failed > 0 {
        bail!("{failed} profile(s) could not be handled");
    }
    Ok(())
}

pub(crate) fn terminal_cmd(cmd: &TerminalCmd) -> Result<()> {
    let TerminalCmd::Hook(hook) = cmd;
    match hook {
        HookCmd::Install { profile } => {
            let files = targets(profile)?;
            println!(
                "This adds a short, marked block to your PowerShell profile so ContextFlow can\n\
                 see which folder each PowerShell tab is in. It wraps your prompt and doesn't\n\
                 change what it shows. Remove it any time with `contextflow terminal hook uninstall`.\n"
            );
            each_profile(&files, |file| {
                Ok(match terminal_hook::install_into(file)? {
                    Outcome::Added => "added to",
                    _ => "already there",
                })
            })?;
            println!("\nOpen a new PowerShell tab for it to take effect; tabs already open aren't changed.");
        }
        HookCmd::Uninstall { profile } => {
            each_profile(&targets(profile)?, |file| {
                Ok(match terminal_hook::uninstall_from(file)? {
                    Outcome::Removed => "removed from",
                    _ => "not there",
                })
            })?;
        }
        HookCmd::Status { profile } => {
            each_profile(&targets(profile)?, |file| {
                Ok(if terminal_hook::is_installed(file)? {
                    "installed"
                } else {
                    "not installed"
                })
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_profile_does_not_stop_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let damaged = dir.path().join("damaged.ps1");
        let good = dir.path().join("good.ps1");
        std::fs::write(&damaged, [0xFF, 0xFE, 0x00]).unwrap();
        let done = each_profile(&[damaged.clone(), good.clone()], |file| {
            terminal_hook::install_into(file).map(|_| "added to")
        });
        assert!(done.is_err());
        assert!(terminal_hook::is_installed(&good).unwrap());
        assert_eq!(std::fs::read(&damaged).unwrap(), [0xFF, 0xFE, 0x00]);
    }
}
