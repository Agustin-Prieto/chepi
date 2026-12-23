//! The works repository over the core `Work` (§7). Starting a work sets
//! its JSONL transcript pointer under the state dir; the row keeps the
//! pointer and the line count as index fields. `running` for a bot is
//! derived from the works in `Running` status here, never stored on bots.

use chepi_core::domain::{ChatSession, Work, WorkStatus};
use chepi_core::ids::{BotId, ChatSessionId, WorkId};

use std::fmt;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Row, params, params_from_iter};

use serde_json::Value as JsonValue;

use crate::error::StoreError;
use crate::store::Store;

/// Why an exclusive work start failed (the daemon maps `BotBusy` to a
/// conflict).
#[derive(Debug)]
pub enum StartWorkError {
    /// The bot already has a work in `running` — the transaction saw one.
    BotBusy(BotId),
    /// Any other store failure; the transaction rolled back.
    Other(StoreError),
}

impl fmt::Display for StartWorkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartWorkError::BotBusy(bot) => {
                write!(f, "bot \"{bot}\" already has a work running")
            }
            StartWorkError::Other(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StartWorkError {}

impl From<rusqlite::Error> for StartWorkError {
    fn from(error: rusqlite::Error) -> Self {
        StartWorkError::Other(StoreError::from(error))
    }
}

impl From<StoreError> for StartWorkError {
    fn from(error: StoreError) -> Self {
        StartWorkError::Other(error)
    }
}

/// A work row plus the transcript pointer and index fields the DB keeps
/// for it (§7: the JSONL file itself lives under the state dir).
/// `created_at_secs` is when the work started; `updated_at_secs` its last
/// transition (status change or transcript append) — the API renders the
/// pair as `started_at`/`finished_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRecord {
    pub work: Work,
    /// Relative pointer to the JSONL transcript, e.g. `works/w1.jsonl`.
    pub transcript: Option<String>,
    pub transcript_lines: u64,
    pub created_at_secs: u64,
    pub updated_at_secs: u64,
}

/// The stored status strings (the enum lives in chepi-core, so its impls
/// cannot live here).
fn status_str(status: WorkStatus) -> &'static str {
    match status {
        WorkStatus::Running => "running",
        WorkStatus::Done => "done",
        WorkStatus::Failed => "failed",
    }
}

fn status_parse(value: &str) -> Result<WorkStatus, StoreError> {
    match value {
        "running" => Ok(WorkStatus::Running),
        "done" => Ok(WorkStatus::Done),
        "failed" => Ok(WorkStatus::Failed),
        other => Err(StoreError::new(format!("unknown work status \"{other}\""))),
    }
}

impl Store {
    /// Records a work as started (`running`) and points it at its JSONL
    /// transcript under the state dir. Restarting an existing id is a no-op.
    pub fn start_work(&self, work: &Work, now_secs: u64) -> Result<(), StoreError> {
        let pointer = self.transcripts().pointer_for(&work.id)?;
        self.with_conn(|conn| start_work_on(conn, work, &pointer, now_secs))
    }

    pub fn get_work(&self, id: &WorkId) -> Result<Option<Work>, StoreError> {
        Ok(self.get_work_record(id)?.map(|record| record.work))
    }

    /// The full row, including the transcript pointer and index fields.
    pub fn get_work_record(&self, id: &WorkId) -> Result<Option<WorkRecord>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, bot, status, transcript, transcript_lines, created_at, updated_at
                 FROM works WHERE id = ?1",
            )?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(work_record_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    /// Lists full work rows, optionally for one bot, oldest first.
    pub fn list_work_records(&self, bot: Option<&BotId>) -> Result<Vec<WorkRecord>, StoreError> {
        self.with_conn(|conn| {
            let mut sql =
                "SELECT id, bot, status, transcript, transcript_lines, created_at, updated_at
                 FROM works"
                    .to_string();
            let mut filter: Vec<SqlValue> = Vec::new();
            if let Some(bot) = bot {
                sql.push_str(" WHERE bot = ?");
                filter.push(SqlValue::Text(bot.as_str().to_string()));
            }
            sql.push_str(" ORDER BY id");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(filter), |row| {
                work_record_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }

    /// Lists full work rows in one status, oldest first.
    pub fn list_work_records_by_status(
        &self,
        status: WorkStatus,
    ) -> Result<Vec<WorkRecord>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, bot, status, transcript, transcript_lines, created_at, updated_at
                 FROM works WHERE status = ?1 ORDER BY id",
            )?;
            let rows = stmt.query_map(params![status_str(status)], |row| {
                work_record_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }

    /// Lists works, optionally for one bot, oldest first.
    pub fn list_works(&self, bot: Option<&BotId>) -> Result<Vec<Work>, StoreError> {
        Ok(self
            .list_work_records(bot)?
            .into_iter()
            .map(|record| record.work)
            .collect())
    }

    pub fn list_works_by_status(&self, status: WorkStatus) -> Result<Vec<Work>, StoreError> {
        Ok(self
            .list_work_records_by_status(status)?
            .into_iter()
            .map(|record| record.work)
            .collect())
    }

    /// The works currently in progress; a bot's `running` status is
    /// derived from this list in the core (§3), never stored.
    pub fn running_works(&self) -> Result<Vec<Work>, StoreError> {
        self.list_works_by_status(WorkStatus::Running)
    }

    pub fn set_work_status(
        &self,
        id: &WorkId,
        status: WorkStatus,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        self.with_conn(|conn| set_work_status_on(conn, id, status, now_secs))
    }

    /// Appends one JSON line to the work's transcript (under the state
    /// dir) and bumps the row's line count, so the DB stays the index (§7).
    pub fn append_transcript(
        &self,
        id: &WorkId,
        value: &JsonValue,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        // The id names a transcript path, so it is validated first; then
        // the work row (which owns the pointer and the count) must exist.
        self.transcripts().pointer_for(id)?;
        if self.get_work(id)?.is_none() {
            return Err(StoreError::new(format!(
                "no work \"{id}\" to append a transcript to"
            )));
        }
        self.transcripts().append(id, value)?;
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE works SET transcript_lines = transcript_lines + 1, updated_at = ?2
                 WHERE id = ?1",
                params![id.as_str(), now_secs as i64],
            )?;
            Ok(())
        })
    }

    /// Reads back a work's transcript lines, in order.
    pub fn read_transcript(&self, id: &WorkId) -> Result<Vec<JsonValue>, StoreError> {
        self.transcripts().read(id)
    }

    /// Starts a work exclusively, atomically (package 3 S2): the
    /// running-check, the work row, the chat (upserted only when new —
    /// an existing chat keeps its turns) and the user timeline row
    /// commit together, so two concurrent starts for one bot let
    /// exactly one through and the loser leaves no partial rows.
    /// `chat_id` is `Some` for a chat origin; the returned session is
    /// the chat to use for the run (existing or new).
    pub fn start_work_exclusive(
        &self,
        work: &Work,
        chat_id: Option<&ChatSessionId>,
        message: &crate::repos::MessageRecord,
        now_secs: u64,
    ) -> Result<Option<ChatSession>, StartWorkError> {
        let pointer = self
            .transcripts()
            .pointer_for(&work.id)
            .map_err(StartWorkError::Other)?;
        self.with_tx(|tx| {
            let running: i64 = tx.query_row(
                "SELECT COUNT(*) FROM works WHERE bot = ?1 AND status = 'running'",
                rusqlite::params![work.bot.as_str()],
                |row| row.get(0),
            )?;
            if running > 0 {
                return Err(StartWorkError::BotBusy(work.bot.clone()));
            }
            crate::repos::works::start_work_on(tx, work, &pointer, now_secs)?;
            let mut chat = None;
            if let Some(chat_id) = chat_id {
                chat = match crate::repos::chats::get_chat_on(tx, chat_id)? {
                    Some(existing) => Some(existing),
                    None => {
                        let fresh = ChatSession {
                            id: chat_id.clone(),
                            bot: work.bot.clone(),
                            turns: 0,
                        };
                        crate::repos::chats::put_chat_on(tx, &fresh, now_secs)?;
                        Some(fresh)
                    }
                };
            }
            crate::repos::messages::append_message_on(tx, message)?;
            Ok(chat)
        })
    }

    /// Closes a finished run atomically (package 3 S3): the run row, the
    /// assistant timeline row, the chat turn and the work status commit
    /// together — observers never see a half-closed run.
    pub fn finish_work_run(
        &self,
        run: &crate::repos::RunRecord,
        message: &crate::repos::MessageRecord,
        chat: Option<&ChatSession>,
        now_secs: u64,
    ) -> Result<i64, StoreError> {
        self.with_tx(|tx| {
            crate::repos::runs::insert_run_on(tx, run)?;
            let message_id = crate::repos::messages::append_message_on(tx, message)?;
            if let Some(chat) = chat {
                crate::repos::chats::put_chat_on(tx, chat, now_secs)?;
            }
            crate::repos::works::set_work_status_on(
                tx,
                message
                    .work
                    .as_ref()
                    .expect("the finish message names its work"),
                WorkStatus::Done,
                now_secs,
            )?;
            Ok(message_id)
        })
    }

    /// Closes a failed run atomically (package 3 S3): the run row and the
    /// failed work status commit together.
    pub fn fail_work_run(
        &self,
        run: &crate::repos::RunRecord,
        work: &Work,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        self.with_tx(|tx| {
            crate::repos::runs::insert_run_on(tx, run)?;
            crate::repos::works::set_work_status_on(tx, &work.id, WorkStatus::Failed, now_secs)
        })
    }
}

/// The `set_work_status` statements on a caller-provided connection.
pub(crate) fn set_work_status_on(
    conn: &rusqlite::Connection,
    id: &WorkId,
    status: WorkStatus,
    now_secs: u64,
) -> Result<(), StoreError> {
    let updated = conn.execute(
        "UPDATE works SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id.as_str(), status_str(status), now_secs as i64],
    )?;
    if updated == 0 {
        return Err(StoreError::new(format!("no work \"{id}\" to update")));
    }
    Ok(())
}

/// The `start_work` statements on a caller-provided connection.
pub(crate) fn start_work_on(
    conn: &rusqlite::Connection,
    work: &Work,
    pointer: &str,
    now_secs: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO works (id, bot, status, transcript, transcript_lines, created_at, updated_at)
         VALUES (?1, ?2, 'running', ?3, 0, ?4, ?4)
         ON CONFLICT(id) DO NOTHING",
        params![
            work.id.as_str(),
            work.bot.as_str(),
            pointer,
            now_secs as i64
        ],
    )?;
    Ok(())
}

fn work_record_from_row(row: &Row<'_>) -> Result<WorkRecord, StoreError> {
    let status: String = row.get(2)?;
    Ok(WorkRecord {
        work: Work {
            id: WorkId::new(row.get::<_, String>(0)?),
            bot: BotId::new(row.get::<_, String>(1)?),
            status: status_parse(&status)?,
        },
        transcript: row.get(3)?,
        transcript_lines: row.get::<_, i64>(4)? as u64,
        created_at_secs: row.get::<_, i64>(5)? as u64,
        updated_at_secs: row.get::<_, i64>(6)? as u64,
    })
}
