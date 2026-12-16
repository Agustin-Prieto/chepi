//! The bots repository: whole-row upserts of the core `Bot`. `running` is
//! never stored — it is derived in the core from running works (§3, §7).

use std::path::PathBuf;

use rusqlite::{Row, params};

use chepi_core::domain::{
    Bot, Brain, BrainParams, ComputerSpec, PermissionPolicy, RuntimeKind, ToolBinding,
};
use chepi_core::ids::{BotId, ConnectionId};

use crate::error::StoreError;
use crate::store::Store;

const BOT_COLUMNS: &str = "id, name, color, instructions, enabled, brain_connection, \
                           brain_model, brain_params, runtime, computer, tools";

impl Store {
    /// Upserts a bot. The whole row is replaced; `created_at` keeps its
    /// original value when the bot already exists.
    pub fn put_bot(&self, bot: &Bot, now_secs: u64) -> Result<(), StoreError> {
        let (brain_connection, brain_model, brain_params) = brain_columns(&bot.brain);
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (id, name, color, instructions, enabled, brain_connection, \
                                   brain_model, brain_params, runtime, computer, tools, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name, color = excluded.color,
                     instructions = excluded.instructions, enabled = excluded.enabled,
                     brain_connection = excluded.brain_connection,
                     brain_model = excluded.brain_model,
                     brain_params = excluded.brain_params, runtime = excluded.runtime,
                     computer = excluded.computer, tools = excluded.tools",
                params![
                    bot.id.as_str(),
                    bot.name,
                    bot.color,
                    bot.instructions,
                    bot.enabled as i64,
                    brain_connection,
                    brain_model,
                    brain_params,
                    runtime_json(&bot.runtime)?,
                    computer_json(&bot.computer),
                    tools_json(&bot.tools)?,
                    now_secs as i64,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_bot(&self, id: &BotId) -> Result<Option<Bot>, StoreError> {
        self.with_conn(|conn| {
            let sql = format!("SELECT {BOT_COLUMNS} FROM bots WHERE id = ?1");
            let mut stmt = conn.prepare_cached(&sql)?;
            let mut rows = stmt.query(params![id.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(bot_from_row(row)?)),
                None => Ok(None),
            }
        })
    }

    pub fn list_bots(&self) -> Result<Vec<Bot>, StoreError> {
        self.with_conn(|conn| {
            let sql = format!("SELECT {BOT_COLUMNS} FROM bots ORDER BY id");
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map([], |row| {
                bot_from_row(row).map_err(StoreError::into_sqlite)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StoreError::from)
        })
    }
}

/// Reads one bot row, in `BOT_COLUMNS` order.
fn bot_from_row(row: &Row<'_>) -> Result<Bot, StoreError> {
    let id: String = row.get(0)?;
    let brain = match (
        row.get::<_, Option<String>>(5)?,
        row.get::<_, Option<String>>(6)?,
        row.get::<_, Option<String>>(7)?,
    ) {
        (Some(connection), Some(model), params_json) => {
            let params = match params_json {
                Some(json) => params_from_json(&json)?,
                None => BrainParams::default(),
            };
            Some(Brain {
                connection: ConnectionId::new(connection),
                model,
                params,
            })
        }
        (None, None, None) => None,
        _ => {
            return Err(StoreError::new(format!(
                "bot \"{id}\" has a partially stored brain"
            )));
        }
    };
    let runtime_json: String = row.get(8)?;
    let computer_json: Option<String> = row.get(9)?;
    let tools_json: String = row.get(10)?;
    Ok(Bot {
        id: BotId::new(&id),
        name: row.get(1)?,
        color: row.get(2)?,
        instructions: row.get(3)?,
        enabled: row.get::<_, i64>(4)? != 0,
        brain,
        runtime: runtime_from_json(&runtime_json)?,
        computer: match computer_json {
            Some(json) => Some(computer_from_json(&json)?),
            None => None,
        },
        tools: tools_from_json(&tools_json)?,
    })
}

/// The brain's three columns; NULL together or not at all.
fn brain_columns(brain: &Option<Brain>) -> (Option<String>, Option<String>, Option<String>) {
    match brain {
        Some(brain) => (
            Some(brain.connection.as_str().to_string()),
            Some(brain.model.clone()),
            Some(params_json(&brain.params)),
        ),
        None => (None, None, None),
    }
}

/// BrainParams as JSON (§7: the domain has no normalized shape for it).
fn params_json(params: &BrainParams) -> String {
    serde_json::json!({
        "temperature": params.temperature,
        "max_tokens": params.max_tokens,
    })
    .to_string()
}

fn params_from_json(json: &str) -> Result<BrainParams, StoreError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    Ok(BrainParams {
        temperature: value.get("temperature").and_then(serde_json::Value::as_f64),
        max_tokens: value.get("max_tokens").and_then(serde_json::Value::as_u64),
    })
}

fn runtime_json(runtime: &RuntimeKind) -> Result<String, StoreError> {
    Ok(match runtime {
        RuntimeKind::Chepi => serde_json::json!("chepi").to_string(),
        RuntimeKind::Delegated(connection) => serde_json::json!({
            "delegated": connection.as_str()
        })
        .to_string(),
    })
}

fn runtime_from_json(json: &str) -> Result<RuntimeKind, StoreError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    if value == serde_json::json!("chepi") {
        return Ok(RuntimeKind::Chepi);
    }
    value
        .get("delegated")
        .and_then(serde_json::Value::as_str)
        .map(|connection| RuntimeKind::Delegated(ConnectionId::new(connection)))
        .ok_or_else(|| StoreError::new(format!("invalid runtime JSON: {json}")))
}

fn computer_json(computer: &Option<ComputerSpec>) -> Option<String> {
    computer.as_ref().map(|spec| match spec {
        ComputerSpec::Local { path } => serde_json::json!({
            "local": { "path": path.display().to_string() }
        })
        .to_string(),
        ComputerSpec::Container { image } => serde_json::json!({
            "container": { "image": image }
        })
        .to_string(),
        ComputerSpec::Devbox { host } => serde_json::json!({
            "devbox": { "host": host }
        })
        .to_string(),
    })
}

fn computer_from_json(json: &str) -> Result<ComputerSpec, StoreError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let object = value
        .as_object()
        .ok_or_else(|| StoreError::new(format!("invalid computer JSON: {json}")))?;
    for (key, field) in [("local", "path"), ("container", "image"), ("devbox", "host")] {
        if let Some(inner) = object.get(key) {
            let value = inner
                .get(field)
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| StoreError::new(format!("invalid computer JSON: {json}")))?;
            return Ok(match key {
                "local" => ComputerSpec::Local {
                    path: PathBuf::from(value),
                },
                "container" => ComputerSpec::Container {
                    image: value.to_string(),
                },
                _ => ComputerSpec::Devbox {
                    host: value.to_string(),
                },
            });
        }
    }
    Err(StoreError::new(format!("invalid computer JSON: {json}")))
}

fn tools_json(tools: &[ToolBinding]) -> Result<String, StoreError> {
    let bindings: Vec<serde_json::Value> = tools
        .iter()
        .map(|binding| {
            serde_json::json!({
                "tool": binding.tool,
                "policy": match binding.policy {
                    PermissionPolicy::Auto => "auto",
                    PermissionPolicy::Ask => "ask",
                    PermissionPolicy::Deny => "deny",
                },
            })
        })
        .collect();
    Ok(serde_json::Value::Array(bindings).to_string())
}

fn tools_from_json(json: &str) -> Result<Vec<ToolBinding>, StoreError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let array = value
        .as_array()
        .ok_or_else(|| StoreError::new(format!("invalid tools JSON: {json}")))?;
    array
        .iter()
        .map(|binding| {
            let tool = binding
                .get("tool")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| StoreError::new(format!("invalid tools JSON: {json}")))?
                .to_string();
            let policy = match binding.get("policy").and_then(serde_json::Value::as_str) {
                Some("auto") => PermissionPolicy::Auto,
                Some("ask") => PermissionPolicy::Ask,
                Some("deny") => PermissionPolicy::Deny,
                _ => {
                    return Err(StoreError::new(format!(
                        "invalid tools JSON: {json}"
                    )));
                }
            };
            Ok(ToolBinding { tool, policy })
        })
        .collect()
}
