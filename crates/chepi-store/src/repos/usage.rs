//! The usage repository (§7): tokens and cost per call, plain records —
//! the daemon maps them to API JSON later. Measured and displayed, never
//! auto-enforced (§5).

use chepi_core::domain::Usage;
use chepi_core::ids::{BotId, WorkId};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter};

use crate::error::StoreError;
use crate::store::Store;

/// One usage entry at call granularity. `id` is `None` until
/// `insert_usage` assigns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageEntry {
    pub id: Option<i64>,
    pub bot: BotId,
    pub work: Option<WorkId>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Measured cost in millionths of a dollar (no float money, §7).
    pub cost_micros: u64,
    pub at_secs: u64,
}

impl Store {
    /// Records a usage entry and returns its row id.
    pub fn insert_usage(&self, entry: &UsageEntry) -> Result<i64, StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO usage (bot, work, input_tokens, output_tokens, cost_micros, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    entry.bot.as_str(),
                    entry.work.as_ref().map(WorkId::as_str),
                    entry.input_tokens as i64,
                    entry.output_tokens as i64,
                    entry.cost_micros as i64,
                    entry.at_secs as i64,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Lists usage entries in the window [`from_secs`, `to_secs`] (both
    /// ends optional), optionally for one bot, oldest first.
    pub fn list_usage(
        &self,
        bot: Option<&BotId>,
        from_secs: Option<u64>,
        to_secs: Option<u64>,
    ) -> Result<Vec<UsageEntry>, StoreError> {
        self.with_conn(|conn| {
            let (where_sql, filter) = usage_filter(bot, from_secs, to_secs);
            let sql = format!(
                "SELECT id, bot, work, input_tokens, output_tokens, cost_micros, at
                 FROM usage{where_sql} ORDER BY id"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(filter), |row| {
                usage_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }

    /// Totals over the same window: the shape `GET /api/usage?period=today`
    /// needs (§9).
    pub fn usage_totals(
        &self,
        bot: Option<&BotId>,
        from_secs: Option<u64>,
        to_secs: Option<u64>,
    ) -> Result<Usage, StoreError> {
        self.with_conn(|conn| {
            let (where_sql, filter) = usage_filter(bot, from_secs, to_secs);
            let sql = format!(
                "SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), \
                 COALESCE(SUM(cost_micros), 0) FROM usage{where_sql}"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            stmt.query_row(params_from_iter(filter), |row| {
                Ok(Usage {
                    input_tokens: row.get::<_, i64>(0)? as u64,
                    output_tokens: row.get::<_, i64>(1)? as u64,
                    cost_micros: row.get::<_, i64>(2)? as u64,
                })
            })
            .map_err(StoreError::from)
        })
    }

    /// Totals for one work: the sum of its per-call usage entries (§7:
    /// the ledger is at call granularity; the work JSON shows the sum).
    pub fn usage_for_work(&self, work: &WorkId) -> Result<Usage, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), \
                 COALESCE(SUM(cost_micros), 0) FROM usage WHERE work = ?1",
            )?;
            stmt.query_row(params![work.as_str()], |row| {
                Ok(Usage {
                    input_tokens: row.get::<_, i64>(0)? as u64,
                    output_tokens: row.get::<_, i64>(1)? as u64,
                    cost_micros: row.get::<_, i64>(2)? as u64,
                })
            })
            .map_err(StoreError::from)
        })
    }

    /// How many agent runs (rows of the `runs` table, one per work —
    /// never per model call) started in the window, per bot. This is the
    /// `runs` count the usage JSON reports (§9): model calls are ledger
    /// rows, runs are what the UI counts.
    pub fn run_counts(
        &self,
        bot: Option<&BotId>,
        from_secs: Option<u64>,
        to_secs: Option<u64>,
    ) -> Result<Vec<(BotId, u64)>, StoreError> {
        self.with_conn(|conn| {
            let mut clauses: Vec<&'static str> = Vec::new();
            let mut filter: Vec<SqlValue> = Vec::new();
            if let Some(bot) = bot {
                clauses.push("bot = ?");
                filter.push(SqlValue::Text(bot.as_str().to_string()));
            }
            if let Some(from) = from_secs {
                clauses.push("started_at >= ?");
                filter.push(SqlValue::Integer(from as i64));
            }
            if let Some(to) = to_secs {
                clauses.push("started_at <= ?");
                filter.push(SqlValue::Integer(to as i64));
            }
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", clauses.join(" AND "))
            };
            let sql =
                format!("SELECT bot, COUNT(*) FROM runs{where_sql} GROUP BY bot ORDER BY bot");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(filter), |row| {
                Ok((
                    BotId::new(row.get::<_, String>(0)?),
                    row.get::<_, i64>(1)? as u64,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

/// Builds the WHERE clause and its dynamic parameters.
fn usage_filter(
    bot: Option<&BotId>,
    from_secs: Option<u64>,
    to_secs: Option<u64>,
) -> (String, Vec<SqlValue>) {
    let mut clauses: Vec<&'static str> = Vec::new();
    let mut filter: Vec<SqlValue> = Vec::new();
    if let Some(bot) = bot {
        clauses.push("bot = ?");
        filter.push(SqlValue::Text(bot.as_str().to_string()));
    }
    if let Some(from) = from_secs {
        clauses.push("at >= ?");
        filter.push(SqlValue::Integer(from as i64));
    }
    if let Some(to) = to_secs {
        clauses.push("at <= ?");
        filter.push(SqlValue::Integer(to as i64));
    }
    let sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (sql, filter)
}

fn usage_from_row(row: &rusqlite::Row<'_>) -> Result<UsageEntry, StoreError> {
    Ok(UsageEntry {
        id: Some(row.get(0)?),
        bot: BotId::new(row.get::<_, String>(1)?),
        work: row.get::<_, Option<String>>(2)?.map(WorkId::new),
        input_tokens: row.get::<_, i64>(3)? as u64,
        output_tokens: row.get::<_, i64>(4)? as u64,
        cost_micros: row.get::<_, i64>(5)? as u64,
        at_secs: row.get::<_, i64>(6)? as u64,
    })
}
