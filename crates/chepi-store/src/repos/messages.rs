//! The messages repository (§7): timeline rows. Every row records its
//! origin (`chat` | `routine` | `work`), the work transcript pointer when
//! it came from a work, and the usage of the run that produced it.

use chepi_core::domain::Usage;
use chepi_core::ids::{BotId, ChatSessionId, WorkId};

use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;

use crate::error::StoreError;
use crate::store::Store;

/// Where a timeline row came from (§7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageOrigin {
    Chat,
    Routine,
    Work,
}

impl MessageOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            MessageOrigin::Chat => "chat",
            MessageOrigin::Routine => "routine",
            MessageOrigin::Work => "work",
        }
    }

    pub fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "chat" => Ok(MessageOrigin::Chat),
            "routine" => Ok(MessageOrigin::Routine),
            "work" => Ok(MessageOrigin::Work),
            other => Err(StoreError::new(format!(
                "unknown message origin \"{other}\""
            ))),
        }
    }
}

/// Who the message is from: the human or the bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
}

impl MessageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
        }
    }

    pub fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "user" => Ok(MessageRole::User),
            "assistant" => Ok(MessageRole::Assistant),
            other => Err(StoreError::new(format!("unknown message role \"{other}\""))),
        }
    }
}

/// One timeline row. `id` is `None` until `append_message` assigns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRecord {
    pub id: Option<i64>,
    pub bot: BotId,
    pub chat: Option<ChatSessionId>,
    pub origin: MessageOrigin,
    /// The work transcript pointer (§7) when the origin is a work.
    pub work: Option<WorkId>,
    pub role: MessageRole,
    pub text: String,
    /// The usage of the run that produced this row.
    pub usage: Usage,
    pub at_secs: u64,
}

impl Store {
    /// Appends a timeline row and returns its row id.
    pub fn append_message(&self, message: &MessageRecord) -> Result<i64, StoreError> {
        self.with_conn(|conn| append_message_on(conn, message))
    }

    /// The text of the work's user row (the bus delivery's instruction).
    pub fn first_work_message_text(&self, work: &WorkId) -> Result<Option<String>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT text FROM messages WHERE work = ?1 AND role = 'user' ORDER BY id LIMIT 1",
            )?;
            let mut rows = stmt.query(params_from_iter([SqlValue::Text(
                work.as_str().to_string(),
            )]))?;
            match rows.next()? {
                Some(row) => Ok(Some(row.get(0)?)),
                None => Ok(None),
            }
        })
    }

    /// Lists timeline rows, oldest first, optionally for one bot.
    pub fn list_messages(&self, bot: Option<&BotId>) -> Result<Vec<MessageRecord>, StoreError> {
        self.with_conn(|conn| {
            let mut sql = "SELECT id, bot, chat, origin, work, role, text, \
                           usage_input, usage_output, usage_cost_micros, at \
                           FROM messages"
                .to_string();
            let mut filter: Vec<SqlValue> = Vec::new();
            if let Some(bot) = bot {
                sql.push_str(" WHERE bot = ?");
                filter.push(SqlValue::Text(bot.as_str().to_string()));
            }
            sql.push_str(" ORDER BY id");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(filter), |row| {
                message_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn message_from_row(row: &rusqlite::Row<'_>) -> Result<MessageRecord, StoreError> {
    let bot: String = row.get(1)?;
    let chat: Option<String> = row.get(2)?;
    let origin: String = row.get(3)?;
    let work: Option<String> = row.get(4)?;
    let role: String = row.get(5)?;
    Ok(MessageRecord {
        id: Some(row.get(0)?),
        bot: BotId::new(bot),
        chat: chat.map(ChatSessionId::new),
        origin: MessageOrigin::parse(&origin)?,
        work: work.map(WorkId::new),
        role: MessageRole::parse(&role)?,
        text: row.get(6)?,
        usage: Usage {
            input_tokens: row.get::<_, i64>(7)? as u64,
            output_tokens: row.get::<_, i64>(8)? as u64,
            cost_micros: row.get::<_, i64>(9)? as u64,
        },
        at_secs: row.get::<_, i64>(10)? as u64,
    })
}

/// The `append_message` statements on a caller-provided connection.
pub(crate) fn append_message_on(
    conn: &rusqlite::Connection,
    message: &MessageRecord,
) -> Result<i64, StoreError> {
    conn.execute(
        "INSERT INTO messages (bot, chat, origin, work, role, text, \
                               usage_input, usage_output, usage_cost_micros, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            message.bot.as_str(),
            message.chat.as_ref().map(ChatSessionId::as_str),
            message.origin.as_str(),
            message.work.as_ref().map(WorkId::as_str),
            message.role.as_str(),
            message.text,
            message.usage.input_tokens as i64,
            message.usage.output_tokens as i64,
            message.usage.cost_micros as i64,
            message.at_secs as i64,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
