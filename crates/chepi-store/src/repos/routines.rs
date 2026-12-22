//! The routines repository over the core `Routine` (§7): a scheduled job
//! on a bot with its own on/off toggle.

use chepi_core::ids::{BotId, RoutineId};
use chepi_core::routine::Routine;

use rusqlite::{Row, params};

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Upserts a routine.
    pub fn put_routine(&self, routine: &Routine) -> Result<(), StoreError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO routines (id, bot, label, enabled, every_secs, last_run)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     bot = excluded.bot, label = excluded.label, enabled = excluded.enabled,
                     every_secs = excluded.every_secs, last_run = excluded.last_run",
                params![
                    routine.id.as_str(),
                    routine.bot.as_str(),
                    routine.label,
                    routine.enabled as i64,
                    routine.every_secs as i64,
                    routine.last_run.map(|secs| secs as i64),
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_routine(&self, id: &RoutineId) -> Result<Option<Routine>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, bot, label, enabled, every_secs, last_run
                 FROM routines WHERE id = ?1",
            )?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(routine_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    pub fn list_routines(&self, bot: &BotId) -> Result<Vec<Routine>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, bot, label, enabled, every_secs, last_run
                 FROM routines WHERE bot = ?1 ORDER BY id",
            )?;
            let rows = stmt.query_map(params![bot.as_str()], |row| {
                routine_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn routine_from_row(row: &Row<'_>) -> Result<Routine, StoreError> {
    Ok(Routine {
        id: RoutineId::new(row.get::<_, String>(0)?),
        bot: BotId::new(row.get::<_, String>(1)?),
        label: row.get(2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        every_secs: row.get::<_, i64>(4)? as u64,
        last_run: row.get::<_, Option<i64>>(5)?.map(|secs| secs as u64),
    })
}
