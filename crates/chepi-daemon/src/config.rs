//! Daemon configuration from the environment (task T2). The bearer
//! token is required: the daemon refuses to serve an unauthenticated
//! API, and there is no insecure default.

use std::env;
use std::path::PathBuf;

/// Where everything lives and what protects the API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonConfig {
    /// The state dir (design §7): the SQLite db and the work transcripts
    /// and key files live under it.
    pub state_dir: PathBuf,
    /// The SQLite file; `<state_dir>/chepi.db` unless overridden.
    pub db_path: PathBuf,
    /// The single bearer token (design §9). Required.
    pub token: String,
    /// The built SPA directory served at `/`.
    pub ui_dist: PathBuf,
    /// The listen address; the SPA's dev proxy targets 8787.
    pub addr: String,
}

impl DaemonConfig {
    /// Reads `CHEPI_STATE_DIR`, `CHEPI_DB`, `CHEPI_TOKEN`, `CHEPI_UI_DIST`
    /// and `CHEPI_ADDR`, falling back to the design defaults. A missing or
    /// empty `CHEPI_TOKEN` is a hard error naming the variable.
    pub fn from_env() -> Result<Self, String> {
        let state_dir = env_path("CHEPI_STATE_DIR").unwrap_or_else(default_state_dir);
        let db_path = env_path("CHEPI_DB").unwrap_or_else(|| state_dir.join("chepi.db"));
        let token = env::var("CHEPI_TOKEN").unwrap_or_default();
        if token.trim().is_empty() {
            return Err(
                "CHEPI_TOKEN is not set: the daemon refuses to serve the API without a bearer \
                 token (design §9). Set it to a long random value, e.g. `openssl rand -hex 32`."
                    .to_string(),
            );
        }
        let ui_dist = env_path("CHEPI_UI_DIST")
            .unwrap_or_else(|| PathBuf::from("crates/chepi-daemon/ui/dist"));
        let addr = env::var("CHEPI_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
        Ok(Self {
            state_dir,
            db_path,
            token,
            ui_dist,
            addr,
        })
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The design default: `~/.local/state/chepi` (§7).
fn default_state_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("state")
        .join("chepi")
}
