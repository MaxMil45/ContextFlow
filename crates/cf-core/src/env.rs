//! Per-workspace environment variables passed to terminals, editors, and start/stop
//! commands that ContextFlow launches.
//!
//! Values may be secrets (API keys, connection strings, tokens), so:
//! * `Debug` implementations redact every value.
//! * Validation error messages name the variable, never its value.
//! * Storage keeps them local to this database only — never exported, never
//!   copied into backups, and never logged.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{CoreError, Result};

/// Most environment variables one workspace may hold.
pub const MAX_ENV_VARS: usize = 64;
/// Longest variable name (in characters).
pub const MAX_ENV_NAME: usize = 128;
/// Longest variable value (in characters).
pub const MAX_ENV_VALUE: usize = 8192;
/// Maximum combined UTF-16 code units across all workspace variables
/// (`NAME=value\0` per entry), leaving headroom below Windows' 32,767-unit
/// `CreateProcessW` environment block limit.
pub const MAX_ENV_TOTAL_UTF16: usize = 24_000;

/// Reserved Windows / editor variables whose wholesale replacement breaks
/// process resolution, the OS shell, or Electron-based editors.
const BLOCKED_NAMES: &[&str] = &[
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "ELECTRON_RUN_AS_NODE",
];

/// One environment variable (`NAME=value`). `Debug` always redacts `value`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for EnvVar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvVar")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .finish()
    }
}

/// A workspace's local environment variables. `Debug` prints only variable names.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEnv {
    #[serde(default)]
    pub vars: Vec<EnvVar>,
}

impl fmt::Debug for WorkspaceEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.vars.iter().map(|v| v.name.as_str()).collect();
        f.debug_struct("WorkspaceEnv")
            .field("vars", &names)
            .finish()
    }
}

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidEnv(msg.into())
}

fn entry_utf16_units(name: &str, value: &str) -> usize {
    // NAME=value\0
    name.encode_utf16().count() + 1 + value.encode_utf16().count() + 1
}

fn check_total_size(vars: &[EnvVar]) -> Result<()> {
    let total: usize = vars
        .iter()
        .map(|v| entry_utf16_units(&v.name, &v.value))
        .sum();
    if total > MAX_ENV_TOTAL_UTF16 {
        return Err(bad(format!(
            "workspace environment variables exceed the combined size limit ({MAX_ENV_TOTAL_UTF16} characters)"
        )));
    }
    Ok(())
}

/// Validate and normalize one variable name.
pub fn normalize_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(bad("environment variable name cannot be empty"));
    }
    if name.chars().count() > MAX_ENV_NAME {
        return Err(bad(format!(
            "environment variable name can be at most {MAX_ENV_NAME} characters"
        )));
    }
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !first_ok || !rest_ok {
        return Err(bad(format!(
            "“{name}” is not a valid environment variable name (use letters, digits and underscores, starting with a letter or underscore)"
        )));
    }
    if BLOCKED_NAMES
        .iter()
        .any(|blocked| name.eq_ignore_ascii_case(blocked))
    {
        return Err(bad(format!(
            "“{name}” cannot be overridden per workspace because Windows or editors rely on it"
        )));
    }
    Ok(name.to_string())
}

/// Validate one variable value without echoing it in any error message.
pub fn validate_value(name: &str, value: &str) -> Result<()> {
    if value.chars().count() > MAX_ENV_VALUE {
        return Err(bad(format!(
            "value for “{name}” exceeds {MAX_ENV_VALUE} characters"
        )));
    }
    if value.contains('\0') || value.contains('\r') || value.contains('\n') {
        return Err(bad(format!(
            "value for “{name}” cannot contain NUL or newline characters"
        )));
    }
    Ok(())
}

impl WorkspaceEnv {
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// Borrow `(name, value)` pairs ready to pass to `Command::envs`.
    pub fn as_pairs(&self) -> Vec<(String, String)> {
        self.vars
            .iter()
            .map(|v| (v.name.clone(), v.value.clone()))
            .collect()
    }

    /// Look up a variable by name (case-insensitive, matching Windows).
    pub fn get(&self, name: &str) -> Option<&EnvVar> {
        let target = name.trim();
        self.vars
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(target))
    }

    /// Insert or replace one variable (matched case-insensitively) and validate.
    pub fn upsert(mut self, name: &str, value: String) -> Result<Self> {
        let name = normalize_name(name)?;
        validate_value(&name, &value)?;
        if let Some(existing) = self
            .vars
            .iter_mut()
            .find(|v| v.name.eq_ignore_ascii_case(&name))
        {
            existing.name = name;
            existing.value = value;
        } else {
            if self.vars.len() >= MAX_ENV_VARS {
                return Err(bad(format!(
                    "a workspace can have at most {MAX_ENV_VARS} environment variables"
                )));
            }
            self.vars.push(EnvVar { name, value });
        }
        check_total_size(&self.vars)?;
        Ok(self)
    }

    /// Remove one variable by name (matched case-insensitively).
    pub fn remove(mut self, name: &str) -> Self {
        let target = name.trim();
        self.vars.retain(|v| !v.name.eq_ignore_ascii_case(target));
        self
    }

    /// Checked and tidied, ready to store. Rejects case-insensitive duplicates.
    pub fn normalized(self) -> Result<Self> {
        if self.vars.len() > MAX_ENV_VARS {
            return Err(bad(format!(
                "a workspace can have at most {MAX_ENV_VARS} environment variables"
            )));
        }
        let mut seen = HashSet::with_capacity(self.vars.len());
        let mut out = Vec::with_capacity(self.vars.len());
        for var in self.vars {
            let name = normalize_name(&var.name)?;
            validate_value(&name, &var.value)?;
            let key = name.to_ascii_uppercase();
            if !seen.insert(key) {
                return Err(bad(format!(
                    "duplicate environment variable “{name}” (names are case-insensitive on Windows)"
                )));
            }
            out.push(EnvVar {
                name,
                value: var.value,
            });
        }
        check_total_size(&out)?;
        Ok(Self { vars: out })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_values() {
        let env = WorkspaceEnv::default()
            .upsert("API_TOKEN", "super-secret-value-123".into())
            .unwrap();
        let rendered = format!("{env:?}");
        assert!(rendered.contains("API_TOKEN"));
        assert!(!rendered.contains("super-secret-value-123"));
        let item_rendered = format!("{:?}", env.vars[0]);
        assert!(item_rendered.contains("<redacted>"));
        assert!(!item_rendered.contains("super-secret-value-123"));
    }

    #[test]
    fn validates_names_blocklist_duplicates_and_values() {
        let ok = WorkspaceEnv {
            vars: vec![
                EnvVar {
                    name: "  RUST_LOG ".into(),
                    value: "info\tmodule=debug".into(),
                },
                EnvVar {
                    name: "_PRIVATE_2".into(),
                    value: "".into(),
                },
            ],
        }
        .normalized()
        .unwrap();
        assert_eq!(ok.vars[0].name, "RUST_LOG");
        assert_eq!(ok.vars[0].value, "info\tmodule=debug");

        // Invalid names and reserved OS/editor variables are rejected.
        for bad_name in [
            "",
            "1ABC",
            "FOO=BAR",
            "FOO BAR",
            "PATH",
            "path",
            "Pathext",
            "COMSPEC",
            "SYSTEMROOT",
            "WINDIR",
            "ELECTRON_RUN_AS_NODE",
        ] {
            assert!(
                WorkspaceEnv::default()
                    .upsert(bad_name, "x".into())
                    .is_err(),
                "expected error for {bad_name:?}"
            );
        }

        // Case-insensitive duplicates are rejected by normalized().
        let dup = WorkspaceEnv {
            vars: vec![
                EnvVar {
                    name: "FOO".into(),
                    value: "1".into(),
                },
                EnvVar {
                    name: "foo".into(),
                    value: "2".into(),
                },
            ],
        };
        assert!(dup.normalized().is_err());

        // NUL and newlines in values are rejected without echoing the secret.
        let secret_bad = "sk-live-secret\nline2";
        let err = WorkspaceEnv::default()
            .upsert("API_KEY", secret_bad.into())
            .unwrap_err()
            .to_string();
        assert!(err.contains("API_KEY"));
        assert!(!err.contains("sk-live-secret"));
    }

    #[test]
    fn upsert_and_remove_match_case_insensitively() {
        let env = WorkspaceEnv::default()
            .upsert("AWS_PROFILE", "dev".into())
            .unwrap()
            .upsert("aws_profile", "prod".into())
            .unwrap();
        assert_eq!(env.vars.len(), 1);
        assert_eq!(env.get("AWS_PROFILE").unwrap().value, "prod");

        let env = env.remove("AWS_PROFILE");
        assert!(env.is_empty());
    }
}
