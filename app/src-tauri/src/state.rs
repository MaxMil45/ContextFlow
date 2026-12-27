//! Process-wide state shared by every command.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use cf_app::session::{self, Paths};
use cf_config::Config;

const IMPORT_TOKEN_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_IMPORT_TOKENS: usize = 16;

/// Commands open their own database connection each time: SQLite in WAL mode
/// allows readers alongside one writer, so a long restore never blocks the
/// dashboard and there is no connection lock to contend on.
pub struct AppState {
    pub paths: Paths,
    config: RwLock<Config>,
    /// Cancel flag of the restore in progress, if any.
    pub restore_cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// Ends the wait of the restore in progress for missing windows.
    pub restore_finish: Mutex<Option<Arc<cf_engine::FinishEarly>>>,
    /// The restore in progress that the main window didn't start, if any.
    pub outside: Mutex<Option<crate::dto::OutsideRestore>>,
    /// Which global shortcuts are working (Settings shows the ones that aren't).
    pub hotkeys: Mutex<crate::hotkey::HotkeyStatus>,
    /// Server-side map from opaque token -> native-dialog-picked import file
    /// path, so passphrase retries never accept an arbitrary path from the UI.
    pending_imports: Mutex<HashMap<String, (PathBuf, Instant)>>,
    /// Stop handle for the named-pipe server, signalled on app exit.
    pub pipe_stop: Mutex<Option<cf_ipc::StopHandle>>,
    /// Keeps the log file writer alive for the life of the process.
    _log_guard: Option<cf_app::logging::WorkerGuard>,
}

/// Whether this app runs on its own database or settings (`CONTEXTFLOW_DB` /
/// `CONTEXTFLOW_CONFIG`), beside the ones ContextFlow normally uses. What there
/// is only one of per user then stays the normal one's: the pipe, the browser
/// connection and starting with Windows.
pub fn separate_data() -> bool {
    ["CONTEXTFLOW_DB", "CONTEXTFLOW_CONFIG"]
        .iter()
        .any(|v| std::env::var_os(v).is_some())
}

impl AppState {
    /// Resolve the same config, database and log locations as the CLI, honouring
    /// `CONTEXTFLOW_CONFIG` and `CONTEXTFLOW_DB`, so both front ends share data.
    pub fn load() -> Result<Self> {
        let config_path = match std::env::var_os("CONTEXTFLOW_CONFIG") {
            Some(p) => PathBuf::from(p),
            None => session::default_config_path()?,
        };
        let config = Config::load(&config_path)
            .with_context(|| format!("loading config {}", config_path.display()))?;
        let db_override = std::env::var_os("CONTEXTFLOW_DB").map(PathBuf::from);
        let paths = session::resolve_paths(db_override, config_path, &config)?;
        let log_guard = cf_app::logging::init(&config.logging, &paths.logs);
        // Ensure the database exists, WAL mode is active, and schema migrations
        // run once at startup instead of lazily on the first UI command.
        if let Err(e) = cf_storage::Database::open(&paths.db) {
            tracing::warn!("database initialization at startup failed: {e}");
        }
        Ok(Self {
            paths,
            config: RwLock::new(config),
            restore_cancel: Mutex::new(None),
            restore_finish: Mutex::new(None),
            outside: Mutex::new(None),
            hotkeys: Mutex::new(Default::default()),
            pending_imports: Mutex::new(HashMap::new()),
            pipe_stop: Mutex::new(None),
            _log_guard: log_guard,
        })
    }

    /// Store a native-dialog-picked path behind an opaque short-lived token.
    pub fn store_import_token(&self, path: PathBuf) -> String {
        let mut map = self
            .pending_imports
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        map.retain(|_, (_, at)| now.duration_since(*at) < IMPORT_TOKEN_TTL);
        if map.len() >= MAX_IMPORT_TOKENS {
            if let Some(oldest) = map
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest);
            }
        }
        let token = cf_core::ContextId::new().to_string();
        map.insert(token.clone(), (path, now));
        token
    }

    /// Look up a previously picked import file by token without consuming it
    /// yet (so a wrong passphrase can retry until success or expiry).
    pub fn peek_import_token(&self, token: &str) -> Option<PathBuf> {
        let mut map = self
            .pending_imports
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        map.retain(|_, (_, at)| now.duration_since(*at) < IMPORT_TOKEN_TTL);
        map.get(token).map(|(p, _)| p.clone())
    }

    /// Remove a pending import token after a successful import.
    pub fn remove_import_token(&self, token: &str) {
        let mut map = self
            .pending_imports
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        map.remove(token);
    }

    /// A copy of the current settings. Settings can change while the app runs
    /// (the Settings screen), so commands read them per call.
    pub fn config(&self) -> Config {
        self.config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Write `config` to `config.toml` and use it from now on. The file is
    /// written to a temporary name first under the config write lock, so
    /// concurrent saves never collide and a failure never leaves a half-written
    /// config.
    pub fn save_config(&self, config: Config) -> Result<()> {
        config.validate()?;
        let mut guard = self.config.write().unwrap_or_else(|p| p.into_inner());
        let path = &self.paths.config;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let text = format!(
            "# Written by the ContextFlow app's Settings. Comments are not kept.\n{}",
            config.to_toml()?
        );
        let tmp = path.with_extension(format!("toml.{}.partial", cf_core::ContextId::new()));
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("writing {}", path.display()));
        }
        *guard = config;
        Ok(())
    }
}

/// Centralized database opener for all Tauri commands and background workers.
/// Startup initializes and migrates the database once in [`AppState::load`],
/// so subsequent per-command opens use [`cf_storage::Database::open_existing`].
pub(crate) fn open_db(path: &std::path::Path) -> cf_storage::Result<cf_storage::Database> {
    cf_storage::Database::open_existing(path)
}
