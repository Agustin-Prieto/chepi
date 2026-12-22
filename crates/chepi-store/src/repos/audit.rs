//! The audit log repository (§6, §7): every auto-approved tool execution,
//! what it was, on which computer, and its outcome. Plain records — the
//! daemon maps them to API JSON later.

use chepi_core::domain::AuditOutcome;
use chepi_core::ids::BotId;

use rusqlite::params;

use crate::error::StoreError;
use crate::store::Store;

/// One audited tool execution. `id` is `None` until `insert_audit`
/// assigns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    pub id: Option<i64>,
    pub at_secs: u64,
    pub bot: BotId,
    /// What ran (the tool call summary).
    pub what: String,
    /// Which computer it ran on, when tools went through one.
    pub computer: Option<String>,
    pub outcome: AuditOutcome,
}

impl Store {
    /// Records an audited execution and returns its row id.
    pub fn insert_audit(&self, entry: &AuditRecord) -> Result<i64, StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO audit_log (at, bot, what, computer, outcome)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    entry.at_secs as i64,
                    entry.bot.as_str(),
                    entry.what,
                    entry.computer,
                    outcome_str(entry.outcome),
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Lists audit rows, newest last, optionally for one bot.
    pub fn list_audit(&self, bot: Option<&BotId>) -> Result<Vec<AuditRecord>, StoreError> {
        self.with_conn(|conn| {
            let (sql, filter) = match bot {
                Some(bot) => (
                    "SELECT id, at, bot, what, computer, outcome
                     FROM audit_log WHERE bot = ?1 ORDER BY id",
                    params![bot.as_str()],
                ),
                None => (
                    "SELECT id, at, bot, what, computer, outcome FROM audit_log ORDER BY id",
                    params![],
                ),
            };
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(filter, |row| {
                audit_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn outcome_str(outcome: AuditOutcome) -> &'static str {
    match outcome {
        AuditOutcome::Ok => "ok",
        AuditOutcome::Error => "error",
    }
}

fn audit_from_row(row: &rusqlite::Row<'_>) -> Result<AuditRecord, StoreError> {
    let outcome: String = row.get(5)?;
    let outcome = match outcome.as_str() {
        "ok" => AuditOutcome::Ok,
        "error" => AuditOutcome::Error,
        other => {
            return Err(StoreError::new(format!(
                "unknown audit outcome \"{other}\""
            )));
        }
    };
    Ok(AuditRecord {
        id: Some(row.get(0)?),
        at_secs: row.get::<_, i64>(1)? as u64,
        bot: BotId::new(row.get::<_, String>(2)?),
        what: row.get(3)?,
        computer: row.get(4)?,
        outcome,
    })
}
