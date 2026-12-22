//! The catervas repository over the core `Caterva` (§7).

use rusqlite::{Row, params};

use chepi_core::domain::Caterva;
use chepi_core::ids::{BotId, CatervaId};

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Upserts a caterva; `created_at` keeps its original value when the
    /// caterva already exists.
    pub fn put_caterva(&self, caterva: &Caterva, now_secs: u64) -> Result<(), StoreError> {
        let bot_ids: Vec<&str> = caterva.bot_ids.iter().map(BotId::as_str).collect();
        let bot_ids_json = serde_json::to_string(&bot_ids)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO catervas (id, name, bot_ids, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, bot_ids = excluded.bot_ids",
                params![
                    caterva.id.as_str(),
                    caterva.name,
                    bot_ids_json,
                    now_secs as i64
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_caterva(&self, id: &CatervaId) -> Result<Option<Caterva>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT id, name, bot_ids FROM catervas WHERE id = ?1")?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(caterva_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    pub fn list_catervas(&self) -> Result<Vec<Caterva>, StoreError> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT id, name, bot_ids FROM catervas ORDER BY id")?;
            let rows = stmt.query_map([], |row| {
                caterva_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

fn caterva_from_row(row: &Row<'_>) -> Result<Caterva, StoreError> {
    let bot_ids_json: String = row.get(2)?;
    let bot_ids: Vec<String> = serde_json::from_str(&bot_ids_json)?;
    Ok(Caterva {
        id: CatervaId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        bot_ids: bot_ids.into_iter().map(BotId::new).collect(),
    })
}
