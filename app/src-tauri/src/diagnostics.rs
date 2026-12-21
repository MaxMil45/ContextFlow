//! Health check and diagnostics report (Settings → Advanced).

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use ts_rs::TS;

use crate::commands::blocking;
use crate::dto::FileResult;
use crate::error::{CmdResult, CommandError, ErrorCode};
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum HealthStatus {
    Ok,
    Warn,
    Bad,
}

impl HealthStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
        }
    }
}

impl std::fmt::Display for HealthStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<cf_app::health::Status> for HealthStatus {
    fn from(s: cf_app::health::Status) -> Self {
        match s {
            cf_app::health::Status::Ok => Self::Ok,
            cf_app::health::Status::Warn => Self::Warn,
            cf_app::health::Status::Bad => Self::Bad,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct HealthCheck {
    pub name: String,
    pub status: HealthStatus,
    pub message: String,
}

fn checks(app: &AppHandle) -> Vec<HealthCheck> {
    let state = app.state::<AppState>();
    let cfg = state.config();
    let mut out: Vec<HealthCheck> =
        cf_app::health::run(&state.paths.db, &state.paths.backups, &cfg)
            .into_iter()
            .map(|c| HealthCheck {
                name: c.name,
                status: c.status.into(),
                message: c.message,
            })
            .collect();
    let keys = state.hotkeys.lock().map(|k| k.clone()).unwrap_or_default();
    out.push(match keys.summary() {
        Some(problem) => HealthCheck {
            name: "Shortcuts".into(),
            status: HealthStatus::Warn,
            message: problem,
        },
        None => HealthCheck {
            name: "Shortcuts".into(),
            status: HealthStatus::Ok,
            message: format!(
                "switcher {} · quick capture {}",
                or_off(&cfg.app.switcher_hotkey),
                or_off(&cfg.app.capture_hotkey)
            ),
        },
    });
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    out.push(HealthCheck {
        name: "Start with Windows".into(),
        status: HealthStatus::Ok,
        message: if autostart {
            "on: ContextFlow starts in the tray when you sign in".into()
        } else {
            "off: shortcuts and restart recovery work only after you start ContextFlow".into()
        },
    });
    out
}

fn or_off(k: &str) -> String {
    if k.trim().is_empty() {
        "off".into()
    } else {
        k.to_string()
    }
}

/// Run the health check.
#[tauri::command]
pub async fn health_check(app: AppHandle) -> CmdResult<Vec<HealthCheck>> {
    blocking(move || Ok(checks(&app))).await
}

/// Write a plain-text report for a bug report: versions, the health check,
/// settings and the end of today's log. Nothing is sent anywhere; the user
/// picks where it is saved and can read it before sharing it.
#[tauri::command]
pub async fn save_diagnostics(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<Option<FileResult>> {
    let logs = state.paths.logs.clone();
    let cfg = state.config();
    blocking(move || {
        let name = format!(
            "contextflow-diagnostics-{}.txt",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let Some(dest) = app
            .dialog()
            .file()
            .set_title("Save a diagnostics report")
            .set_file_name(name)
            .add_filter("Text", &["txt"])
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let dest = dest
            .into_path()
            .map_err(|e| CommandError::new(ErrorCode::Conflict, e.to_string()))?;
        let mut text = String::new();
        text.push_str(&format!(
            "ContextFlow {} diagnostics, {}\nWindows ({}), {}\n\n",
            env!("CARGO_PKG_VERSION"),
            chrono::Local::now().to_rfc3339(),
            std::env::consts::ARCH,
            if cfg!(debug_assertions) {
                "debug build"
            } else {
                "release build"
            }
        ));
        let private = custom_paths(&cfg);
        let mut health = String::new();
        for c in checks(&app) {
            health.push_str(&format!("[{}] {}: {}\n", c.status, c.name, c.message));
        }
        text.push_str("== Health check\n");
        text.push_str(&scrubbed(&health, &private));
        text.push_str("\n== Settings (config.toml, private patterns redacted)\n");
        match redacted(cfg).to_toml() {
            Ok(toml) => text.push_str(&toml),
            Err(e) => text.push_str(&format!("# could not serialize config: {e}\n")),
        }
        text.push_str(
            "\n== End of the newest log (logs never contain window titles, addresses or notes)\n",
        );
        text.push_str(&scrubbed(&newest_log_tail(&logs, 300), &private));
        std::fs::write(&dest, text)
            .map_err(|e| CommandError::new(ErrorCode::Conflict, e.to_string()))?;
        Ok(Some(FileResult {
            message: "Diagnostics report saved. Read it before you share it.".into(),
            path: dest.display().to_string(),
        }))
    })
    .await
}

/// The settings with the user's private patterns (window titles and
/// addresses they chose to hide or leave out) and custom local paths replaced
/// by placeholders: the report shows what is configured, never private details.
fn redacted(mut cfg: cf_config::Config) -> cf_config::Config {
    for list in [
        &mut cfg.capture.excluded_title_patterns,
        &mut cfg.capture.hidden_title_patterns,
        &mut cfg.browser.excluded_url_patterns,
    ] {
        list.iter_mut().for_each(|p| *p = "(redacted)".into());
    }
    if cfg.storage.database_path.is_some() {
        cfg.storage.database_path = Some(std::path::PathBuf::from("(redacted)"));
    }
    if cfg.storage.backup_dir.is_some() {
        cfg.storage.backup_dir = Some(std::path::PathBuf::from("(redacted)"));
    }
    cfg
}

/// The database and backup locations the user chose, if any.
fn custom_paths(cfg: &cf_config::Config) -> Vec<String> {
    [&cfg.storage.database_path, &cfg.storage.backup_dir]
        .into_iter()
        .flatten()
        .map(|p| p.display().to_string())
        // A single name would also match ordinary words.
        .filter(|p| p.contains(['\\', '/']))
        .collect()
}

/// `text` without the custom paths and without the user's profile folder,
/// which carries their account name.
fn scrubbed(text: &str, private: &[String]) -> String {
    let mut text = text.to_string();
    for path in private {
        text = cf_core::redact::path_in_text(&text, path, "(redacted)");
    }
    cf_core::redact::home_in_text(&text)
}

fn newest_log_tail(dir: &std::path::Path, lines: usize) -> String {
    let newest = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let Some(file) = newest else {
        return "(no log file)\n".into();
    };
    let text = std::fs::read_to_string(file.path()).unwrap_or_default();
    // Logs written before this version could name a workspace command with
    // its arguments (which can hold tokens): those lines are left out.
    let all: Vec<&str> = text
        .lines()
        .filter(|l| !(l.contains("running start command") || l.contains("running stop command")))
        .collect();
    let start = all.len().saturating_sub(lines);
    let mut out = all[start..].join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_report_never_shows_private_patterns() {
        let mut cfg = cf_config::Config::default();
        cfg.capture
            .excluded_title_patterns
            .push("SENTINEL-TITLE".into());
        cfg.capture
            .hidden_title_patterns
            .push("SENTINEL-HIDDEN".into());
        cfg.browser
            .excluded_url_patterns
            .push("SENTINEL-URL".into());
        let toml = super::redacted(cfg).to_toml().unwrap();
        assert!(!toml.contains("SENTINEL"), "{toml}");
        assert!(toml.contains("(redacted)"));
    }

    #[test]
    fn health_and_log_text_loses_the_profile_and_custom_paths() {
        let mut cfg = cf_config::Config::default();
        cfg.storage.database_path = Some(r"D:\SENTINEL-DB\cf.db".into());
        cfg.storage.backup_dir = Some(r"E:\SENTINEL-BACKUPS".into());
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap();
        let text = format!(
            "can't open {home}\\x.db\nd:/sentinel-db/CF.DB {:?}\n",
            r"E:\SENTINEL-BACKUPS\a.db"
        );
        let out = super::scrubbed(&text, &super::custom_paths(&cfg));
        assert!(!out.to_lowercase().contains("sentinel"), "{out}");
        assert!(!out.contains(&home), "{out}");
        assert!(out.starts_with("can't open ~"), "{out}");
    }

    #[test]
    fn the_report_redacts_custom_storage_paths() {
        let mut cfg = cf_config::Config::default();
        cfg.storage.database_path = Some(std::path::PathBuf::from(
            r"C:\Users\alice\Private\contextflow.db",
        ));
        cfg.storage.backup_dir = Some(std::path::PathBuf::from(r"C:\Users\alice\Backups"));
        let toml = super::redacted(cfg).to_toml().unwrap();
        assert!(!toml.contains("alice"), "{toml}");
        assert!(!toml.contains("Private"), "{toml}");
        assert!(toml.contains("(redacted)"), "{toml}");
    }
}
