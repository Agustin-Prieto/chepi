//! The chats repository over the core `ChatSession` (§7): the bot's
//! persistent conversation with the human.

use chepi_core::domain::ChatSession;
use chepi_core::ids::{BotId, ChatSessionId};

use rusqlite::{Row, params};

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Upserts a chat session (its `turns` count included).
    pub fn put_chat(&self, chat: &ChatSession, now_secs: u64) -> Result<(), StoreError> {
        self.with_conn(|conn| put_chat_on(conn, chat, now_secs))
    }

    /// Connection-taking twin of [`Self::put_chat`], for `with_tx` closures.
    pub(crate) fn put_chat_on(
        &self,
        conn: &rusqlite::Connection,
        chat: &ChatSession,
        now_secs: u64,
    ) -> Result<(), StoreError> {
        put_chat_on(conn, chat, now_secs)
    }

    pub fn get_chat(&self, id: &ChatSessionId) -> Result<Option<ChatSession>, StoreError> {
        self.with_conn(|conn| get_chat_on(conn, id))
    }

    /// Connection-taking twin of [`Self::get_chat`], for `with_tx` closures.
    pub(crate) fn get_chat_on(
        &self,
        conn: &rusqlite::Connection,
        id: &ChatSessionId,
    ) -> Result<Option<ChatSession>, StoreError> {
        get_chat_on(conn, id)
    }

    pub fn list_chats(&self, bot: &BotId) -> Result<Vec<ChatSession>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT id, bot, turns FROM chats WHERE bot = ?1 ORDER BY id")?;
            let rows = stmt.query_map(params![bot.as_str()], |row| {
                chat_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn chat_from_row(row: &Row<'_>) -> Result<ChatSession, StoreError> {
    Ok(ChatSession {
        id: ChatSessionId::new(row.get::<_, String>(0)?),
        bot: BotId::new(row.get::<_, String>(1)?),
        turns: row.get::<_, i64>(2)? as u32,
    })
}

/// The `put_chat` statements on a caller-provided connection.
pub(crate) fn put_chat_on(
    conn: &rusqlite::Connection,
    chat: &ChatSession,
    now_secs: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO chats (id, bot, turns, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET bot = excluded.bot, turns = excluded.turns",
        params![
            chat.id.as_str(),
            chat.bot.as_str(),
            chat.turns as i64,
            now_secs as i64
        ],
    )?;
    Ok(())
}

/// The `get_chat` statements on a caller-provided connection.
pub(crate) fn get_chat_on(
    conn: &rusqlite::Connection,
    id: &ChatSessionId,
) -> Result<Option<ChatSession>, StoreError> {
    let mut stmt = conn.prepare_cached("SELECT id, bot, turns FROM chats WHERE id = ?1")?;
    let mut rows = stmt.query(params![id.as_str()])?;
    match rows.next()? {
        Some(row) => Ok(Some(chat_from_row(row)?)),
        None => Ok(None),
    }
}
