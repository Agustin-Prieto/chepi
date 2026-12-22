//! The store: configuration, open (→ WAL → migrate → ready), and the
//! shared connection.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::StoreError;
use crate::migrate;
use crate::transcript::Transcripts;

/// Where the store lives: the SQLite file plus the state dir the work
/// transcripts are written under (design §7: all state in SQLite under
/// `~/.local/state/chepi/`, JSONL one file per work).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreConfig {
    pub db_path: PathBuf,
    pub state_dir: PathBuf,
}

impl Default for StoreConfig {
    fn default() -> Self {
        let state = home_dir().join(".local").join("state").join("chepi");
        Self {
            db_path: state.join("chepi.db"),
            state_dir: state,
        }
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The open store. Cheap to clone behind a mutex: one SQLite connection
/// guarded for the daemon's threads.
pub struct Store {
    config: StoreConfig,
    conn: Mutex<Connection>,
    transcripts: Transcripts,
}

impl Store {
    /// Opens (creating if needed) the database, turns on WAL, and runs the
    /// versioned migrations. Idempotent: opening an already-migrated
    /// database is a no-op.
    pub fn open(config: StoreConfig) -> Result<Self, StoreError> {
        if let Some(parent) = config.db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir_all(&config.state_dir)?;
        let conn = Connection::open(&config.db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // A second writer (another daemon, a busy checkpoint) waits up to
        // five seconds instead of failing with SQLITE_BUSY at once.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate::run(&conn)?;
        let transcripts = Transcripts::new(config.state_dir.clone());
        Ok(Self {
            config,
            conn: Mutex::new(conn),
            transcripts,
        })
    }

    /// Liveness: answers whether the connection still executes a query.
    pub fn ping(&self) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            conn.query_row("SELECT 1", [], |_row| Ok(()))?;
            Ok(())
        })
    }

    pub fn config(&self) -> &StoreConfig {
        &self.config
    }

    /// The JSONL transcript writer for this store's state dir.
    pub fn transcripts(&self) -> &Transcripts {
        &self.transcripts
    }

    /// The applied schema version.
    pub fn schema_version(&self) -> Result<u64, StoreError> {
        self.with_conn(migrate::current_version)
    }

    /// Runs `f` with the connection; a poisoned mutex (a panic in another
    /// thread while a query ran) still yields the connection rather than
    /// wedging the daemon.
    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let guard: MutexGuard<'_, Connection> = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// Runs `f` inside one `IMMEDIATE` transaction and commits: the write
    /// lock is taken up front (a deferred read that upgrades mid-transaction
    /// fails on WAL with SQLITE_BUSY_SNAPSHOT). The lock is held for the
    /// whole closure: `f` must call the repo `*_on(conn, …)` helpers, never
    /// the public repo methods (the mutex is not reentrant).
    pub(crate) fn with_tx<T, E>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<rusqlite::Error>,
    {
        let mut guard: MutexGuard<'_, Connection> = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }
}

/// Connection-taking twins of the repo helpers, for use inside
/// `Store::with_tx` closures. Each repo module exposes them as `pub(crate)
/// fn …_on(conn: &Connection, …)`.
///
/// This module re-exports nothing by itself: see `repos::*`.
pub(crate) mod tx_helpers {
    // Marker module documenting the convention; the helpers live next to
    // their public methods in `repos::*`.
}
