//! The questions repository over the core `Question` (§6, §7): a
//! permission ask persisted with its state, open (`decision` NULL) until
//! the human answers. The daemon resumes paused loops from these rows
//! after a restart.

use chepi_core::domain::{Decision, Question};
use chepi_core::ids::{BotId, QuestionId, WorkId};

use rusqlite::params;

use crate::error::StoreError;
use crate::store::Store;

/// A question row plus the timestamps the store keeps around the core
/// `Question`: when it was created and, once answered, when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRecord {
    pub question: Question,
    pub created_at_secs: u64,
    pub answered_at_secs: Option<u64>,
}

impl Store {
    /// Persists a question in the open state (no decision yet).
    pub fn insert_question(&self, question: &Question, now_secs: u64) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO questions (id, bot, work, tool, prompt, input, decision, created_at, answered_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, NULL)",
                params![
                    question.id.as_str(),
                    question.bot.as_str(),
                    question.work.as_ref().map(WorkId::as_str),
                    question.tool,
                    question.prompt,
                    question.input,
                    now_secs as i64,
                ],
            )?;
            Ok(())
        })
    }

    /// Records the human's decision; the question stops being open. The
    /// decision type matches chepi-runtime's `Decision` (§6), so a resumed
    /// loop consumes it unchanged.
    pub fn answer_question(
        &self,
        id: &QuestionId,
        decision: Decision,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            let answered = conn.execute(
                "UPDATE questions SET decision = ?2, answered_at = ?3
                 WHERE id = ?1",
                params![id.as_str(), decision_str(decision), now_secs as i64],
            )?;
            if answered == 0 {
                return Err(StoreError::new(format!("no question \"{id}\" to answer")));
            }
            Ok(())
        })
    }

    pub fn get_question(&self, id: &QuestionId) -> Result<Option<QuestionRecord>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, bot, work, tool, prompt, input, decision, created_at, answered_at
                 FROM questions WHERE id = ?1",
            )?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(question_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    /// The still-open questions (the loops paused on them), optionally
    /// filtered by bot.
    pub fn list_open_questions(
        &self,
        bot: Option<&BotId>,
    ) -> Result<Vec<QuestionRecord>, StoreError> {
        self.with_conn(|conn| {
            let (sql, filter) = match bot {
                Some(bot) => (
                    "SELECT id, bot, work, tool, prompt, input, decision, created_at, answered_at
                     FROM questions WHERE decision IS NULL AND bot = ?1 ORDER BY id",
                    params![bot.as_str()],
                ),
                None => (
                    "SELECT id, bot, work, tool, prompt, input, decision, created_at, answered_at
                     FROM questions WHERE decision IS NULL ORDER BY id",
                    params![],
                ),
            };
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(filter, |row| {
                question_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn decision_str(decision: Decision) -> &'static str {
    match decision {
        Decision::AllowOnce => "allow_once",
        Decision::AllowAlways => "allow_always",
        Decision::Deny => "deny",
    }
}

fn question_from_row(
    row: &rusqlite::Row<'_>,
) -> Result<QuestionRecord, StoreError> {
    let decision: Option<String> = row.get(6)?;
    let decision = match decision.as_deref() {
        None => None,
        Some("allow_once") => Some(Decision::AllowOnce),
        Some("allow_always") => Some(Decision::AllowAlways),
        Some("deny") => Some(Decision::Deny),
        Some(other) => {
            return Err(StoreError::new(format!(
                "unknown question decision \"{other}\""
            )));
        }
    };
    Ok(QuestionRecord {
        question: Question {
            id: QuestionId::new(row.get::<_, String>(0)?),
            bot: BotId::new(row.get::<_, String>(1)?),
            work: row.get::<_, Option<String>>(2)?.map(WorkId::new),
            tool: row.get(3)?,
            prompt: row.get(4)?,
            input: row.get(5)?,
            decision,
        },
        created_at_secs: row.get::<_, i64>(7)? as u64,
        answered_at_secs: row.get::<_, Option<i64>>(8)?.map(|secs| secs as u64),
    })
}
