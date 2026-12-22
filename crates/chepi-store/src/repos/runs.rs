//! The runs repository (§7): one row per agent run with the usage the run
//! produced. Plain records — the daemon maps them to API JSON later.

use chepi_core::domain::{Usage, WorkStatus};
use chepi_core::ids::{BotId, WorkId};

use rusqlite::{Row, params};

use crate::error::StoreError;
use crate::store::Store;

/// One agent run. `id` is `None` until `insert_run` assigns it;
/// `finished_at_secs` stays `None` while the run is in progress. `origin`
/// is the trigger (`chat` | `routine`, §7) and `model` the brain model
/// pinned at run time; both may be `None` on pre-0002 rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub id: Option<i64>,
    pub bot: BotId,
    pub work: Option<WorkId>,
    pub usage: Usage,
    pub started_at_secs: u64,
    pub finished_at_secs: Option<u64>,
    pub origin: Option<String>,
    pub model: Option<String>,
}

/// A run joined with the status of the work it produced, so the API can
/// derive the outcome (§9 S6). `work_status` is `None` when the run has
/// no work row (or the work row is gone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunListing {
    pub run: RunRecord,
    pub work_status: Option<WorkStatus>,
}

impl Store {
    /// Records a run and returns its row id.
    pub fn insert_run(&self, run: &RunRecord) -> Result<i64, StoreError> {
        self.with_conn(|conn| insert_run_on(conn, run))
    }

    /// Connection-taking twin of [`Self::insert_run`], for `with_tx`
    /// closures.
    pub(crate) fn insert_run_on(
        &self,
        conn: &rusqlite::Connection,
        run: &RunRecord,
    ) -> Result<i64, StoreError> {
        insert_run_on(conn, run)
    }

    /// Lists runs, newest last, optionally for one bot.
    pub fn list_runs(&self, bot: Option<&BotId>) -> Result<Vec<RunRecord>, StoreError> {
        self.with_conn(|conn| {
            let (sql, filter) = match bot {
                Some(bot) => (
                    "SELECT id, bot, work, usage_input, usage_output, usage_cost_micros,
                            started_at, finished_at, origin, model
                     FROM runs WHERE bot = ?1 ORDER BY id",
                    params![bot.as_str()],
                ),
                None => (
                    "SELECT id, bot, work, usage_input, usage_output, usage_cost_micros,
                            started_at, finished_at, origin, model
                     FROM runs ORDER BY id",
                    params![],
                ),
            };
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(filter, |row| {
                run_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }

    /// The recent runs, newest first, capped at `limit` rows, each joined
    /// with its work's status for the outcome (§9 S6 `GET /api/runs`).
    pub fn list_recent_runs(&self, limit: u32) -> Result<Vec<RunListing>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT r.id, r.bot, r.work, r.usage_input, r.usage_output,
                        r.usage_cost_micros, r.started_at, r.finished_at,
                        r.origin, r.model, w.status
                 FROM runs r LEFT JOIN works w ON w.id = r.work
                 ORDER BY r.id DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], |row| {
                let run = run_from_row(row).map_err(StoreError::into_sqlite)?;
                let work_status: Option<String> = row.get(10)?;
                Ok(RunListing {
                    run,
                    work_status: work_status.as_deref().map(work_status_from),
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

/// The stored status string back to the enum (the canonical parse lives
/// in the works repo; this one only reads joined values).
fn work_status_from(status: &str) -> WorkStatus {
    match status {
        "done" => WorkStatus::Done,
        "failed" => WorkStatus::Failed,
        _ => WorkStatus::Running,
    }
}

fn run_from_row(row: &Row<'_>) -> Result<RunRecord, StoreError> {
    Ok(RunRecord {
        id: Some(row.get(0)?),
        bot: BotId::new(row.get::<_, String>(1)?),
        work: row.get::<_, Option<String>>(2)?.map(WorkId::new),
        usage: Usage {
            input_tokens: row.get::<_, i64>(3)? as u64,
            output_tokens: row.get::<_, i64>(4)? as u64,
            cost_micros: row.get::<_, i64>(5)? as u64,
        },
        started_at_secs: row.get::<_, i64>(6)? as u64,
        finished_at_secs: row.get::<_, Option<i64>>(7)?.map(|secs| secs as u64),
        origin: row.get(8)?,
        model: row.get(9)?,
    })
}

/// The `insert_run` statements on a caller-provided connection.
pub(crate) fn insert_run_on(
    conn: &rusqlite::Connection,
    run: &RunRecord,
) -> Result<i64, StoreError> {
    conn.execute(
        "INSERT INTO runs (bot, work, usage_input, usage_output, usage_cost_micros,
                           started_at, finished_at, origin, model)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            run.bot.as_str(),
            run.work.as_ref().map(WorkId::as_str),
            run.usage.input_tokens as i64,
            run.usage.output_tokens as i64,
            run.usage.cost_micros as i64,
            run.started_at_secs as i64,
            run.finished_at_secs.map(|secs| secs as i64),
            run.origin.as_deref(),
            run.model.as_deref(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
