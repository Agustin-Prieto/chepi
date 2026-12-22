//! The bus repository (§5, v2): bot-to-bot messages. A plain record like
//! `RunRecord` — the daemon maps it to API JSON later. The measurement
//! queries here are what the bus guards count: the chain depth of a
//! thread, its turns, the messages a pair exchanged in the current hour,
//! and what one bot sent in the current hour.

use chepi_core::guards::{self, BusDenial as GuardDenial, BusMeasurements, Limits};
use chepi_core::ids::BotId;

use std::fmt;

use rusqlite::{Row, params};

use crate::error::StoreError;
use crate::store::Store;

/// Why an atomic bus delivery failed (the daemon maps each case to the
/// reason the model sees).
#[derive(Debug)]
pub enum BusDeliveryError {
    /// The target bot already has a work running.
    Busy,
    /// A guard limit was hit; carries the denial that names it.
    Guard(GuardDenial),
    /// Any other store failure; the transaction rolled back.
    Store(StoreError),
}

impl fmt::Display for BusDeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BusDeliveryError::Busy => f.write_str("the target bot already has a work running"),
            BusDeliveryError::Guard(denial) => write!(f, "bus guard: {denial:?}"),
            BusDeliveryError::Store(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for BusDeliveryError {}

impl From<rusqlite::Error> for BusDeliveryError {
    fn from(error: rusqlite::Error) -> Self {
        BusDeliveryError::Store(StoreError::from(error))
    }
}

impl From<StoreError> for BusDeliveryError {
    fn from(error: StoreError) -> Self {
        BusDeliveryError::Store(error)
    }
}

/// One bot-to-bot bus message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusEntry {
    pub from_bot: BotId,
    pub to_bot: BotId,
    pub text: String,
    /// The thread the message belongs to; a message with no parent opens
    /// its thread at depth 1.
    pub thread: String,
    /// The depth of the message in its bot→bot chain (§5): the depth the
    /// message it replies to had + 1; 1 for a message with no parent.
    pub depth: u32,
    pub at_secs: u64,
}

/// The start of the current clock hour: the guards' "current window" is
/// the wall-clock hour `[hour_start(now), now]`.
fn hour_start(now_secs: u64) -> u64 {
    now_secs - now_secs % 3600
}

impl Store {
    /// Records a bus message and returns its row id.
    pub fn insert_bus_message(&self, entry: &BusEntry) -> Result<i64, StoreError> {
        self.with_conn(|conn| insert_bus_message_on(conn, entry))
    }

    /// The chain depth of a thread: the depth of its deepest message (the
    /// chain the next reply would extend). An empty thread has depth 0.
    pub fn bus_thread_depth(&self, thread: &str) -> Result<u32, StoreError> {
        self.with_conn(|conn| bus_thread_depth_on(conn, thread))
    }

    /// The turns in a thread: the count of its messages.
    pub fn bus_thread_turns(&self, thread: &str) -> Result<u32, StoreError> {
        self.with_conn(|conn| bus_thread_turns_on(conn, thread))
    }

    /// The messages the pair exchanged in the current hour ending at
    /// `now`, either direction — the design counts "messages exchanged by
    /// this pair in the current window" (§5), so A→B and B→A both count.
    pub fn bus_pair_messages(
        &self,
        a: &BotId,
        b: &BotId,
        now_secs: u64,
    ) -> Result<u32, StoreError> {
        self.with_conn(|conn| bus_pair_messages_on(conn, a, b, now_secs))
    }

    /// The messages the bot sent in the current hour ending at `now`.
    pub fn bus_bot_hour_messages(&self, bot: &BotId, now_secs: u64) -> Result<u32, StoreError> {
        self.with_conn(|conn| bus_bot_hour_messages_on(conn, bot, now_secs))
    }

    /// Lists bus messages, oldest first, optionally for one thread (tests
    /// and future Activity views).
    pub fn list_bus_messages(&self, thread: Option<&str>) -> Result<Vec<BusEntry>, StoreError> {
        self.with_conn(|conn| {
            let mut sql = "SELECT id, from_bot, to_bot, text, thread, depth, at
                     FROM bus_messages"
                .to_string();
            let mut filter: Vec<rusqlite::types::Value> = Vec::new();
            if let Some(thread) = thread {
                sql.push_str(" WHERE thread = ?");
                filter.push(rusqlite::types::Value::Text(thread.to_string()));
            }
            sql.push_str(" ORDER BY id");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(filter), |row| {
                bus_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn bus_from_row(row: &Row<'_>) -> Result<BusEntry, StoreError> {
    Ok(BusEntry {
        from_bot: BotId::new(row.get::<_, String>(1)?),
        to_bot: BotId::new(row.get::<_, String>(2)?),
        text: row.get(3)?,
        thread: row.get(4)?,
        depth: row.get::<_, i64>(5)? as u32,
        at_secs: row.get::<_, i64>(6)? as u64,
    })
}

/// The `bus_thread_depth` query on a caller-provided connection.
pub(crate) fn bus_thread_depth_on(
    conn: &rusqlite::Connection,
    thread: &str,
) -> Result<u32, StoreError> {
    let depth: i64 = conn.query_row(
        "SELECT COALESCE(MAX(depth), 0) FROM bus_messages WHERE thread = ?1",
        params![thread],
        |row| row.get(0),
    )?;
    Ok(depth as u32)
}

/// The `bus_thread_turns` query on a caller-provided connection.
pub(crate) fn bus_thread_turns_on(
    conn: &rusqlite::Connection,
    thread: &str,
) -> Result<u32, StoreError> {
    let turns: i64 = conn.query_row(
        "SELECT COUNT(*) FROM bus_messages WHERE thread = ?1",
        params![thread],
        |row| row.get(0),
    )?;
    Ok(turns as u32)
}

/// The `bus_pair_messages` query on a caller-provided connection.
pub(crate) fn bus_pair_messages_on(
    conn: &rusqlite::Connection,
    a: &BotId,
    b: &BotId,
    now_secs: u64,
) -> Result<u32, StoreError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM bus_messages
         WHERE at >= ?1 AND at <= ?6
           AND ((from_bot = ?2 AND to_bot = ?3) OR (from_bot = ?4 AND to_bot = ?5))",
        params![
            hour_start(now_secs) as i64,
            a.as_str(),
            b.as_str(),
            b.as_str(),
            a.as_str(),
            now_secs as i64,
        ],
        |row| row.get(0),
    )?;
    Ok(count as u32)
}

/// The `bus_bot_hour_messages` query on a caller-provided connection.
pub(crate) fn bus_bot_hour_messages_on(
    conn: &rusqlite::Connection,
    bot: &BotId,
    now_secs: u64,
) -> Result<u32, StoreError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM bus_messages WHERE from_bot = ?1 AND at >= ?2 AND at <= ?3",
        params![bot.as_str(), hour_start(now_secs) as i64, now_secs as i64],
        |row| row.get(0),
    )?;
    Ok(count as u32)
}

impl Store {
    /// Delivers a bus message atomically (package 3 S4): the busy check,
    /// the guard measurements, the bus row, the target work and its user
    /// timeline row commit together — either all land or none does.
    pub fn deliver_bus_message(
        &self,
        work: &chepi_core::domain::Work,
        entry: &BusEntry,
        message: &crate::repos::MessageRecord,
        sender: &BotId,
        target: &BotId,
        now_secs: u64,
    ) -> Result<(), BusDeliveryError> {
        self.with_tx(|tx| {
            let running: i64 = tx.query_row(
                "SELECT COUNT(*) FROM works WHERE bot = ?1 AND status = 'running'",
                rusqlite::params![entry.to_bot.as_str()],
                |row| row.get(0),
            )?;
            if running > 0 {
                return Err(BusDeliveryError::Busy);
            }
            let measurements = BusMeasurements {
                chain_depth: entry.depth,
                thread_turns: bus_thread_turns_on(tx, &entry.thread)?,
                pair_messages: bus_pair_messages_on(tx, sender, target, now_secs)?,
                bot_hour_messages: bus_bot_hour_messages_on(tx, sender, now_secs)?,
            };
            if let guards::BusVerdict::Deny(denial) =
                guards::check(&measurements, &Limits::default())
            {
                return Err(BusDeliveryError::Guard(denial));
            }
            insert_bus_message_on(tx, entry)?;
            crate::repos::works::start_work_on(
                tx,
                work,
                &self.transcripts().pointer_for(&work.id)?,
                now_secs,
            )?;
            crate::repos::messages::append_message_on(tx, message)?;
            Ok(())
        })
    }
}

/// The `insert_bus_message` statements on a caller-provided connection.
pub(crate) fn insert_bus_message_on(
    conn: &rusqlite::Connection,
    entry: &BusEntry,
) -> Result<i64, StoreError> {
    conn.execute(
        "INSERT INTO bus_messages (from_bot, to_bot, text, thread, depth, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            entry.from_bot.as_str(),
            entry.to_bot.as_str(),
            entry.text,
            entry.thread,
            entry.depth,
            entry.at_secs as i64,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
