//! The runs repository (§7): one row per agent run with the usage the run
//! produced. Plain records — the daemon maps them to API JSON later.

use chepi_core::domain::Usage;
use chepi_core::ids::{BotId, WorkId};

use rusqlite::{Row, params};

use crate::error::StoreError;
use crate::store::Store;

/// One agent run. `id` is `None` until `insert_run` assigns it;
/// `finished_at_secs` stays `None` while the run is in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub id: Option<i64>,
    pub bot: BotId,
    pub work: Option<WorkId>,
    pub usage: Usage,
    pub started_at_secs: u64,
    pub finished_at_secs: Option<u64>,
}

impl Store {
    /// Records a run and returns its row id.
    pub fn insert_run(&self, run: &RunRecord) -> Result<i64, StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO runs (bot, work, usage_input, usage_output, usage_cost_micros,
                                   started_at, finished_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    run.bot.as_str(),
                    run.work.as_ref().map(WorkId::as_str),
                    run.usage.input_tokens as i64,
                    run.usage.output_tokens as i64,
                    run.usage.cost_micros as i64,
                    run.started_at_secs as i64,
                    run.finished_at_secs.map(|secs| secs as i64),
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Lists runs, newest last, optionally for one bot.
    pub fn list_runs(&self, bot: Option<&BotId>) -> Result<Vec<RunRecord>, StoreError> {
        self.with_conn(|conn| {
            let (sql, filter) = match bot {
                Some(bot) => (
                    "SELECT id, bot, work, usage_input, usage_output, usage_cost_micros,
                            started_at, finished_at
                     FROM runs WHERE bot = ?1 ORDER BY id",
                    params![bot.as_str()],
                ),
                None => (
                    "SELECT id, bot, work, usage_input, usage_output, usage_cost_micros,
                            started_at, finished_at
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
    })
}
