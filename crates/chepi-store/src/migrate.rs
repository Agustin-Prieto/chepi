//! Versioned migrations: embedded `.sql` files plus a `schema_migrations`
//! table (design §7). Opening the store runs `run` on every connect; each
//! migration applies at most once, so opening is idempotent.

use rusqlite::Connection;

use crate::error::StoreError;

/// One migration: its version, its name, and its embedded SQL.
pub struct Migration {
    pub version: u64,
    pub name: &'static str,
    pub sql: &'static str,
}

/// The migration list, in order. New migrations append here with the next
/// version; applied ones must never be edited again.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "runs_origin_model",
        sql: include_str!("migrations/0002_runs_origin_model.sql"),
    },
    Migration {
        version: 3,
        name: "session_kv",
        sql: include_str!("migrations/0003_session_kv.sql"),
    },
    Migration {
        version: 4,
        name: "question_input",
        sql: include_str!("migrations/0004_question_input.sql"),
    },
    Migration {
        version: 5,
        name: "bus_messages",
        sql: include_str!("migrations/0005_bus_messages.sql"),
    },
];

/// The highest applied version, or 0 on a fresh database.
pub fn current_version(conn: &Connection) -> Result<u64, StoreError> {
    ensure_table(conn)?;
    let version: Option<i64> = conn
        .query_row(
            "SELECT MAX(version) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
    Ok(version.unwrap_or(0) as u64)
}

/// Applies every migration newer than the current version, one
/// transaction each. Safe to call on every open: an already-applied
/// migration is skipped, so re-opening is a no-op.
pub fn run(conn: &Connection) -> Result<(), StoreError> {
    ensure_table(conn)?;
    let current = current_version(conn)?;
    for migration in MIGRATIONS {
        if migration.version <= current {
            continue;
        }
        // One transaction per migration: the schema change and its
        // bookkeeping row land together or not at all.
        let batch = format!(
            "BEGIN IMMEDIATE;\n{}\nINSERT INTO schema_migrations (version, name, applied_at) \
             VALUES ({}, '{}', CAST(strftime('%s', 'now') AS INTEGER));\nCOMMIT;",
            migration.sql, migration.version, migration.name
        );
        conn.execute_batch(&batch).map_err(|error| {
            StoreError::new(format!(
                "migration {} ({}) failed: {error}",
                migration.version, migration.name
            ))
        })?;
    }
    Ok(())
}

/// The bookkeeping table itself; `IF NOT EXISTS` keeps it idempotent.
fn ensure_table(conn: &Connection) -> Result<(), StoreError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version    INTEGER PRIMARY KEY,
             name       TEXT NOT NULL,
             applied_at INTEGER NOT NULL
         )",
    )?;
    Ok(())
}
