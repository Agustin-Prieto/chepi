//! The API surface (design §9) behind the bearer token, plus the static
//! SPA at `/`. Connections never return key material; routines are
//! listed, created and toggled through `/api/routines` (step 5).

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response, Sse};
use axum::routing::{get, patch, post};
use axum::{Router, middleware};
use futures::stream::Stream;
use serde_json::{Value, json};
use tower_http::services::{ServeDir, ServeFile};

use crate::chat;
use crate::dto;
use crate::error::ApiError;
use crate::state::{ConnectionTestOutcome, DaemonState};
use chepi_core::domain::{
    Bot, Brain, BrainParams, Caterva, ConnectionKind, Decision, ProviderConnection, WorkStatus,
};
use chepi_core::ids::{BotId, CatervaId, ConnectionId, WorkId};

pub fn router(state: Arc<DaemonState>, ui_dist: &std::path::Path) -> Router {
    // Unauthenticated liveness: systemd or a monitor asks whether the
    // daemon and its store answer (no token so it leaks nothing but
    // version and reachability).
    let health = Router::new()
        .route("/api/health", get(get_health))
        .with_state(state.clone());
    let api = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/bots", post(post_bot))
        .route("/api/bots/{id}", patch(patch_bot))
        .route("/api/bots/{id}/chat", post(post_chat))
        .route("/api/questions/{id}/answer", post(post_answer))
        .route(
            "/api/connections",
            get(get_connections).post(post_connection),
        )
        .route("/api/connections/{id}/test", post(post_connection_test))
        .route("/api/works", get(get_works))
        .route("/api/works/{id}", get(get_work))
        .route("/api/runs", get(get_runs))
        .route("/api/usage", get(get_usage))
        .route("/api/audit", get(get_audit))
        .route("/api/events", get(get_events))
        .route("/api/routines", get(get_routines).post(post_routine))
        .route("/api/routines/{id}", patch(patch_routine))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            crate::auth::require_token,
        ))
        .with_state(state);
    // The SPA: the static dir, falling back to index.html so the shell
    // owns every non-API path.
    let static_files = ServeDir::new(ui_dist).fallback(ServeFile::new(ui_dist.join("index.html")));
    Router::new()
        .merge(health)
        .merge(api)
        .fallback_service(axum::routing::get_service(static_files))
}

// ── GET /api/health ─────────────────────────────────────────

/// Liveness + store reachability, unauthenticated (monitoring only).
async fn get_health(State(state): State<Arc<DaemonState>>) -> Response {
    let db_ok = state.store.ping().is_ok();
    let status = if db_ok { "ok" } else { "degraded" };
    let code = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        code,
        Json(json!({
            "status": status,
            "version": env!("CARGO_PKG_VERSION"),
            "db": if db_ok { "ok" } else { "error" },
        })),
    )
        .into_response()
}

// ── GET /api/state ──────────────────────────────────────────

async fn get_state(State(state): State<Arc<DaemonState>>) -> Result<Response, ApiError> {
    let bots = state.store.list_bots()?;
    let catervas = state.store.list_catervas()?;
    let running = state.store.running_works()?;
    let now = (state.clock)();
    let (from, to) = dto::today_window(now);
    let totals = state.store.usage_totals(None, Some(from), Some(to))?;
    let entries = state.store.list_usage(None, Some(from), Some(to))?;
    let run_counts = state.store.run_counts(None, Some(from), Some(to))?;
    let questions: Vec<Value> = state
        .store
        .list_open_questions(None)?
        .iter()
        .map(dto::question_json)
        .collect();

    let membership = dto::caterva_membership(&catervas);
    let bots_json: Vec<Value> = bots
        .iter()
        .map(|bot| {
            let status = bot.status(&running);
            dto::bot_json(
                bot,
                membership.get(&bot.id).map(String::as_str).unwrap_or(""),
                status,
            )
        })
        .collect();
    let catervas_json: Vec<Value> = catervas.iter().map(dto::caterva_json).collect();
    let running_json: Vec<Value> = state
        .store
        .list_work_records_by_status(WorkStatus::Running)?
        .iter()
        .map(|record| {
            json!({
                "id": record.work.id.as_str(),
                "bot_id": record.work.bot.as_str(),
                "title": Value::Null,
                "started_at": dto::iso_utc(record.created_at_secs),
            })
        })
        .collect();
    Ok((
        StatusCode::OK,
        Json(json!({
            "bots": bots_json,
            "catervas": catervas_json,
            "running_works": running_json,
            "questions": questions,
            "usage_today": dto::usage_today_json(&totals, &entries, &run_counts, true),
        })),
    )
        .into_response())
}

// ── Bots ────────────────────────────────────────────────────

async fn post_bot(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("a bot needs a \"name\""));
    }
    let now = (state.clock)();
    let bot = Bot {
        id: fresh_bot_id(&state, &name)?,
        name,
        color: body
            .get("color")
            .and_then(Value::as_str)
            .unwrap_or("#7c5cff")
            .to_string(),
        instructions: body
            .get("instructions")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        enabled: true,
        brain: brain_from(&body),
        runtime: chepi_core::domain::RuntimeKind::Chepi,
        computer: computer_from(&body),
        tools: tools_from(&body),
    };
    store_bot(&state, &bot, now)?;
    let caterva_id = join_caterva(&state, &body, &bot.id, now)?;
    chat::send_bot_status(&state, &bot, now);
    Ok((
        StatusCode::CREATED,
        Json(json!({"bot": dto::bot_json(
            &bot,
            &caterva_id,
            chepi_core::domain::BotStatus::Idle
        )})),
    )
        .into_response())
}

async fn patch_bot(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut bot = require_bot(&state, &id)?;
    if let Some(name) = body.get("name").and_then(Value::as_str)
        && !name.trim().is_empty()
    {
        bot.name = name.trim().to_string();
    }
    if let Some(color) = body.get("color").and_then(Value::as_str) {
        bot.color = color.to_string();
    }
    if let Some(instructions) = body.get("instructions").and_then(Value::as_str) {
        bot.instructions = instructions.to_string();
    }
    if let Some(enabled) = body.get("enabled").and_then(Value::as_bool) {
        bot.enabled = enabled;
    }
    // The brain is replaced as a whole: provider + model together.
    if let Some(brain) = brain_from(&body) {
        bot.brain = Some(brain);
    } else if body.get("provider").is_some() || body.get("model").is_some() {
        bot.brain = None;
    }
    // The computer is replaced as a whole via "computer"; a "workdir"
    // alone is rejected instead of silently wiping (or re-interpreting)
    // the existing spec.
    if body.get("computer").is_some() {
        bot.computer = computer_from(&body);
    } else if body.get("workdir").is_some() {
        return Err(ApiError::bad_request("\"workdir\" requires \"computer\""));
    }
    if let Some(tools) = body.get("tools") {
        bot.tools = tools_from(&json!({ "tools": tools }));
    }
    let now = (state.clock)();
    state.store.put_bot(&bot, now)?;
    let membership = dto::caterva_membership(&state.store.list_catervas()?);
    let status = bot.status(&state.store.running_works()?);
    chat::send_bot_status(&state, &bot, now);
    Ok((
        StatusCode::OK,
        Json(json!({"bot": dto::bot_json(
            &bot,
            membership.get(&bot.id).map(String::as_str).unwrap_or(""),
            status
        )})),
    )
        .into_response())
}

fn require_bot(state: &Arc<DaemonState>, id: &str) -> Result<Bot, ApiError> {
    state
        .store
        .get_bot(&BotId::new(id))?
        .ok_or_else(|| ApiError::not_found(format!("no bot \"{id}\"")))
}

/// The brain from a bot payload: both provider and model, or none.
fn brain_from(body: &Value) -> Option<Brain> {
    let provider = body.get("provider").and_then(Value::as_str)?;
    let model = body.get("model").and_then(Value::as_str)?;
    Some(Brain {
        connection: ConnectionId::new(provider),
        model: model.to_string(),
        params: BrainParams::default(),
    })
}

/// The computer from a bot payload: `local` uses `workdir`, `container`
/// and `devbox` accept the same field for their image/host.
fn computer_from(body: &Value) -> Option<chepi_core::domain::ComputerSpec> {
    use chepi_core::domain::ComputerSpec;
    let workdir = body.get("workdir").and_then(Value::as_str);
    match body.get("computer").and_then(Value::as_str) {
        Some("local") => Some(ComputerSpec::Local {
            path: workdir
                .map(std::path::PathBuf::from)
                .unwrap_or_else(default_bot_workdir),
        }),
        Some("container") => Some(ComputerSpec::Container {
            image: workdir.unwrap_or("default").to_string(),
        }),
        Some("devbox") => Some(ComputerSpec::Devbox {
            host: workdir.unwrap_or_default().to_string(),
        }),
        _ => None,
    }
}

fn default_bot_workdir() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".local/state/chepi/bots")
}

fn tools_from(body: &Value) -> Vec<chepi_core::domain::ToolBinding> {
    use chepi_core::domain::{PermissionPolicy, ToolBinding};
    body.get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| {
                    let name = tool.get("tool").and_then(Value::as_str)?;
                    let policy = match tool.get("policy").and_then(Value::as_str) {
                        Some("ask") => PermissionPolicy::Ask,
                        Some("deny") => PermissionPolicy::Deny,
                        _ => PermissionPolicy::Auto,
                    };
                    Some(ToolBinding {
                        tool: name.to_string(),
                        policy,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A unique bot id from the name: `engineer`, `engineer-2`, …
fn fresh_bot_id(state: &Arc<DaemonState>, name: &str) -> Result<BotId, ApiError> {
    let base = dto::slug(name);
    let mut candidate = base.clone();
    let mut n = 1;
    while state.store.get_bot(&BotId::new(&candidate))?.is_some() {
        n += 1;
        candidate = format!("{base}-{n}");
    }
    Ok(BotId::new(candidate))
}

fn store_bot(state: &Arc<DaemonState>, bot: &Bot, now: u64) -> Result<(), ApiError> {
    state.store.put_bot(bot, now)?;
    Ok(())
}

/// Puts the bot into its caterva, creating the caterva when new.
fn join_caterva(
    state: &Arc<DaemonState>,
    body: &Value,
    bot_id: &BotId,
    now: u64,
) -> Result<String, ApiError> {
    let caterva_id = body
        .get("caterva_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("default");
    let id = CatervaId::new(caterva_id);
    let mut caterva = state.store.get_caterva(&id)?.unwrap_or_else(|| Caterva {
        id: id.clone(),
        name: caterva_id.to_string(),
        bot_ids: Vec::new(),
    });
    if !caterva.bot_ids.iter().any(|bot| bot == bot_id) {
        caterva.bot_ids.push(bot_id.clone());
        state.store.put_caterva(&caterva, now)?;
    }
    Ok(caterva_id.to_string())
}

// ── Chat + questions ───────────────────────────────────────

async fn post_chat(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let content = body
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if content.trim().is_empty() {
        return Err(ApiError::bad_request("chat needs a non-empty \"content\""));
    }
    let bot = require_bot(&state, &id)?;
    let start = chat::start_work_run(&state, bot, content, chat::RunOrigin::Chat)?;
    let bot_id = start.bot_id.clone();
    let work_id = start.work_id.clone();
    match start.result.await {
        Ok(Ok(text)) => Ok((
            StatusCode::OK,
            Json(json!({
                "bot_id": bot_id.as_str(),
                "work_id": work_id.as_str(),
                "message": {"id": work_id.as_str(), "content": text, "role": "assistant"},
            })),
        )
            .into_response()),
        Ok(Err(reason)) => Err(ApiError::internal(reason)),
        Err(_) => Err(ApiError::internal("the chat run ended without a result")),
    }
}

async fn post_answer(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let decision = match body.get("decision").and_then(Value::as_str) {
        Some("allow_once") => Decision::AllowOnce,
        Some("always" | "allow_always") => Decision::AllowAlways,
        Some("deny") => Decision::Deny,
        other => {
            return Err(ApiError::bad_request(format!(
                "\"decision\" must be allow_once, always or deny, got {other:?}"
            )));
        }
    };
    let resumed = chat::answer_question(&state, &id, decision)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "id": id,
            "decision": body.get("decision").cloned().unwrap_or(Value::Null),
            "answered": true,
            "resumed": resumed,
        })),
    )
        .into_response())
}

// ── Routines (step 5) ──────────────────────────────────────

/// The store only lists a bot's routines, so the collection walks the
/// bots (the same pass the scheduler uses) and sorts by id. A `?bot=`
/// filter narrows to that bot's routines; an unknown bot filters to an
/// empty list.
async fn get_routines(
    State(state): State<Arc<DaemonState>>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let filter = params.get("bot").filter(|bot| !bot.is_empty());
    let mut routines = Vec::new();
    for bot in state.store.list_bots()? {
        if let Some(bot_id) = filter
            && bot.id.as_str() != bot_id
        {
            continue;
        }
        routines.extend(state.store.list_routines(&bot.id)?);
    }
    routines.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let list: Vec<Value> = routines.iter().map(dto::routine_json).collect();
    Ok((StatusCode::OK, Json(Value::Array(list))).into_response())
}

async fn post_routine(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let bot_id = body
        .get("bot_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if bot_id.is_empty() {
        return Err(ApiError::bad_request("a routine needs a \"bot_id\""));
    }
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if label.is_empty() {
        return Err(ApiError::bad_request(
            "a routine needs a non-empty \"label\"",
        ));
    }
    let every_secs = body.get("every_secs").and_then(Value::as_u64).unwrap_or(0);
    if every_secs == 0 {
        return Err(ApiError::bad_request(
            "\"every_secs\" must be a number of seconds greater than zero",
        ));
    }
    let bot = require_bot(&state, &bot_id)?;
    let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let routine = chepi_core::routine::Routine {
        id: chepi_core::ids::RoutineId::new(state.next_routine_id()),
        bot: bot.id.clone(),
        label,
        enabled,
        every_secs,
        last_run: None,
    };
    state.store.put_routine(&routine)?;
    Ok((StatusCode::CREATED, Json(dto::routine_json(&routine))).into_response())
}

/// The toggle and the cadence/label edit (S4): `enabled` flips the
/// routine's own on/off switch — independent of the bot's; `label` and
/// `every_secs` are optional edits. A zero cadence is a 400 and the
/// routine is left untouched.
async fn patch_routine(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut routine = require_routine(&state, &id)?;
    if let Some(value) = body.get("enabled") {
        let enabled = value
            .as_bool()
            .ok_or_else(|| ApiError::bad_request("\"enabled\" must be a boolean"))?;
        routine.enabled = enabled;
    }
    if let Some(value) = body.get("label") {
        let label = value
            .as_str()
            .ok_or_else(|| ApiError::bad_request("\"label\" must be a string"))?
            .trim();
        if label.is_empty() {
            return Err(ApiError::bad_request(
                "a routine needs a non-empty \"label\"",
            ));
        }
        routine.label = label.to_string();
    }
    if let Some(value) = body.get("every_secs") {
        let secs = value.as_u64().ok_or_else(|| {
            ApiError::bad_request("\"every_secs\" must be a number of seconds greater than zero")
        })?;
        if secs == 0 {
            return Err(ApiError::bad_request(
                "\"every_secs\" must be greater than zero",
            ));
        }
        routine.every_secs = secs;
    }
    state.store.put_routine(&routine)?;
    Ok((StatusCode::OK, Json(dto::routine_json(&routine))).into_response())
}

fn require_routine(
    state: &Arc<DaemonState>,
    id: &str,
) -> Result<chepi_core::routine::Routine, ApiError> {
    state
        .store
        .get_routine(&chepi_core::ids::RoutineId::new(id))?
        .ok_or_else(|| ApiError::not_found(format!("no routine \"{id}\"")))
}

// ── Connections ────────────────────────────────────────────

/// The models the registered bots pin on each connection (the model
/// picker lists these, grouped by provider, custom id last).
fn models_per_connection(
    state: &Arc<DaemonState>,
) -> Result<std::collections::HashMap<ConnectionId, Vec<String>>, ApiError> {
    let mut models: std::collections::HashMap<ConnectionId, Vec<String>> =
        std::collections::HashMap::new();
    for bot in state.store.list_bots()? {
        if let Some(brain) = bot.brain {
            let slot = models.entry(brain.connection).or_default();
            if !slot.contains(&brain.model) {
                slot.push(brain.model);
            }
        }
    }
    Ok(models)
}

async fn get_connections(State(state): State<Arc<DaemonState>>) -> Result<Response, ApiError> {
    let models = models_per_connection(&state)?;
    let connections: Vec<Value> = state
        .store
        .list_connections()?
        .iter()
        .map(|connection| {
            dto::connection_json(
                connection,
                models.get(&connection.id).map(Vec::as_slice).unwrap_or(&[]),
            )
        })
        .collect();
    Ok((StatusCode::OK, Json(Value::Array(connections))).into_response())
}

async fn post_connection(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let kind_value = body
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or(&kind_value)
        .to_string();
    let id = match body
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        Some(id) => id.to_string(),
        None => dto::slug(&label),
    };
    if id.is_empty() {
        return Err(ApiError::bad_request("a connection needs an \"id\""));
    }
    let account = body
        .get("account")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let kind = match kind_value.as_str() {
        "openrouter" => ConnectionKind::OpenRouter,
        "openai_compatible" => {
            let base_url = body
                .get("base_url")
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty())
                .ok_or_else(|| {
                    ApiError::bad_request("an openai_compatible connection needs a \"base_url\"")
                })?;
            ConnectionKind::OpenAiCompatible {
                base_url: base_url.to_string(),
            }
        }
        "anthropic" => ConnectionKind::Anthropic,
        "unmapped" => ConnectionKind::Unmapped(
            body.get("provider")
                .and_then(Value::as_str)
                .unwrap_or(&kind_value)
                .to_string(),
        ),
        other => {
            return Err(ApiError::bad_request(format!(
                "\"kind\" must be openrouter, openai_compatible, anthropic or unmapped, got {other:?}"
            )));
        }
    };
    let connection = ProviderConnection {
        id: ConnectionId::new(id.clone()),
        kind,
        label,
        account: account.clone(),
    };
    // The key, when the payload carries one, goes straight to the key
    // source — never into the database, never into a response (§8).
    if let Some(key) = body
        .get("key")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
    {
        let service = key_service(&connection.kind);
        state
            .keys
            .set(service, &account, key)
            .map_err(|error| ApiError::internal(error.to_string()))?;
    }
    let now = (state.clock)();
    state.store.put_connection(&connection, now)?;
    Ok((
        StatusCode::CREATED,
        Json(dto::connection_json(&connection, &[])),
    )
        .into_response())
}

fn key_service(kind: &ConnectionKind) -> &'static str {
    match kind {
        ConnectionKind::OpenRouter => chepi_provider::provider::key_services::OPENROUTER,
        ConnectionKind::OpenAiCompatible { .. } => {
            chepi_provider::provider::key_services::OPENAI_COMPATIBLE
        }
        ConnectionKind::Anthropic => chepi_provider::provider::key_services::ANTHROPIC,
        ConnectionKind::Unmapped(_) => "unmapped",
    }
}

async fn post_connection_test(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    // An unknown connection is 404 before any tester runs.
    state
        .store
        .get_connection(&ConnectionId::new(id.clone()))?
        .ok_or_else(|| ApiError::not_found(format!("no connection \"{id}\"")))?;
    let model = (!body.is_empty())
        .then(|| serde_json::from_slice::<Value>(&body).ok())
        .flatten()
        .and_then(|body| {
            body.get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let outcome = (state.connection_test)(&id, model).await;
    Ok((StatusCode::OK, Json(test_json(outcome))).into_response())
}

fn test_json(outcome: ConnectionTestOutcome) -> Value {
    json!({
        "ok": outcome.ok,
        "provider": outcome.provider,
        "error": outcome.error,
    })
}

// ── Works ──────────────────────────────────────────────────

async fn get_works(
    State(state): State<Arc<DaemonState>>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let works = match params.get("status").map(String::as_str) {
        None | Some("") => state.store.list_work_records(None)?,
        Some("running") => state
            .store
            .list_work_records_by_status(WorkStatus::Running)?,
        Some("done") => state.store.list_work_records_by_status(WorkStatus::Done)?,
        Some("failed") => state
            .store
            .list_work_records_by_status(WorkStatus::Failed)?,
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "\"status\" must be running, done or failed, got {other:?}"
            )));
        }
    };
    let list: Vec<Value> = works
        .iter()
        .map(|record| {
            json!({
                "id": record.work.id.as_str(),
                "bot_id": record.work.bot.as_str(),
                "status": dto::work_status_str(record.work.status),
                "title": Value::Null,
                "started_at": dto::iso_utc(record.created_at_secs),
                "finished_at": match record.work.status {
                    WorkStatus::Running => Value::Null,
                    _ => json!(dto::iso_utc(record.updated_at_secs)),
                },
            })
        })
        .collect();
    Ok((StatusCode::OK, Json(Value::Array(list))).into_response())
}

async fn get_work(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let record = state
        .store
        .get_work_record(&WorkId::new(&id))?
        .ok_or_else(|| ApiError::not_found(format!("no work \"{id}\"")))?;
    let transcript = state.store.read_transcript(&WorkId::new(&id))?;
    let mut body = dto::work_record_json(&record);
    let object = body.as_object_mut().unwrap();
    object.insert("transcript".to_string(), Value::Array(transcript));
    // The work's usage: the sum of its per-call ledger entries (§7).
    let usage = state.store.usage_for_work(&WorkId::new(&id))?;
    object.insert("usage".to_string(), dto::usage_json(&usage));
    Ok((StatusCode::OK, Json(body)).into_response())
}

// ── Runs (S6) ──────────────────────────────────────────

/// The recent runs, newest first (§9 S6): the ledger row of each run
/// joined with its work's status for the outcome.
async fn get_runs(State(state): State<Arc<DaemonState>>) -> Result<Response, ApiError> {
    let rows: Vec<Value> = state
        .store
        .list_recent_runs(100)?
        .iter()
        .map(dto::run_json)
        .collect();
    Ok((StatusCode::OK, Json(Value::Array(rows))).into_response())
}

// ── Usage + audit ──────────────────────────────────────────

async fn get_usage(
    State(state): State<Arc<DaemonState>>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Response, ApiError> {
    match params.get("period").map(String::as_str) {
        None | Some("") | Some("all") => {
            let totals = state.store.usage_totals(None, None, None)?;
            let entries = state.store.list_usage(None, None, None)?;
            let run_counts = state.store.run_counts(None, None, None)?;
            Ok((
                StatusCode::OK,
                Json(dto::usage_today_json(&totals, &entries, &run_counts, true)),
            )
                .into_response())
        }
        Some("today") => {
            let now = (state.clock)();
            let (from, to) = dto::today_window(now);
            let totals = state.store.usage_totals(None, Some(from), Some(to))?;
            let entries = state.store.list_usage(None, Some(from), Some(to))?;
            let run_counts = state.store.run_counts(None, Some(from), Some(to))?;
            Ok((
                StatusCode::OK,
                Json(dto::usage_today_json(&totals, &entries, &run_counts, true)),
            )
                .into_response())
        }
        Some(other) => Err(ApiError::bad_request(format!(
            "\"period\" must be today (or omitted), got {other:?}"
        ))),
    }
}

async fn get_audit(State(state): State<Arc<DaemonState>>) -> Result<Response, ApiError> {
    let rows: Vec<Value> = state
        .store
        .list_audit(None)?
        .iter()
        .map(dto::audit_json)
        .collect();
    Ok((StatusCode::OK, Json(Value::Array(rows))).into_response())
}

// ── SSE ────────────────────────────────────────────────────

async fn get_events(
    State(state): State<Arc<DaemonState>>,
) -> Sse<impl Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>> {
    use axum::response::sse::KeepAlive;
    let receiver = state.hub.subscribe();
    let stream = event_stream(receiver);
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// The broadcast receiver as an SSE body: each hub message becomes one
/// `event: <kind>` + `data: <json>` pair; a lagged subscriber skips what
/// it missed and the SPA re-reads state after a reconnect.
fn event_stream(
    receiver: tokio::sync::broadcast::Receiver<crate::hub::SseMessage>,
) -> impl Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> {
    use axum::response::sse::Event;
    use tokio::sync::broadcast::error::RecvError;
    futures::stream::unfold(receiver, |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok(message) => {
                    let event = Event::default().event(message.kind).data(message.json);
                    return Some((Ok::<_, std::convert::Infallible>(event), receiver));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    })
}
