//! Offline daemon tests (S2, S3, S6): every external dependency is a
//! fake — `strands::testing::MockModel` for the brain, `FakeComputer`,
//! `FakeKeySource`, a fake connection tester — and the store lives in a
//! temp state dir. No network, no real LLM. Requests go through axum's
//! `oneshot`; the SSE stream is read from the wire on `/api/events`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use strands::models::Model;
use strands::models::streaming::Usage as ModelUsage;
use strands::testing::{MockModel, MockTurn};
use strands::types::{ContentBlock, ToolUseBlock};
use tower::ServiceExt;

use chepi_core::domain::{Work, WorkStatus};
use chepi_core::ids::{BotId, RoutineId, WorkId};
use chepi_daemon::ModelSeam;
use chepi_daemon::config::DaemonConfig;
use chepi_daemon::hub::Hub;
use chepi_daemon::routes::router;
use chepi_daemon::state::{ConnectionTestOutcome, DaemonState};
use chepi_port::computer::Computer;
use chepi_port::fakes::{FakeComputer, FakeKeySource};
use chepi_runtime::Clock;
use chepi_store::{Store, StoreConfig};

const TOKEN: &str = "test-token";

/// A temp state dir under the system temp dir, removed on teardown.
struct Scratch(PathBuf);

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

impl Scratch {
    fn new() -> Self {
        let n = SCRATCH_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("chepi-daemon-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type TestComputer = Arc<FakeComputer>;
type TestedConnections = Arc<std::sync::Mutex<Vec<String>>>;

/// The harness: a daemon state with every fake injected and the real
/// router over it. `ui_dist` points outside the worktree so static
/// serving is never exercised here.
struct Harness {
    app: Router,
    state: Arc<DaemonState>,
    computer: TestComputer,
    keys: Arc<FakeKeySource>,
    tested: TestedConnections,
    /// The pinned clock: every test controls `now` deterministically.
    now: Arc<AtomicU64>,
    _scratch: Scratch,
}

impl Harness {
    fn new(models: ModelSeam) -> Self {
        Self::with_computer(models, Arc::new(FakeComputer::new()))
    }

    /// A harness whose computer was built (and seeded) by the test.
    fn with_computer(models: ModelSeam, computer: TestComputer) -> Self {
        let scratch = Scratch::new();
        let now = Arc::new(AtomicU64::new(1_000_000));
        let store = Store::open(StoreConfig {
            db_path: scratch.0.join("chepi.db"),
            state_dir: scratch.0.clone(),
        })
        .unwrap();
        let keys = Arc::new(FakeKeySource::new());
        let tested: TestedConnections = Arc::new(std::sync::Mutex::new(Vec::new()));
        let state = DaemonState::builder(Arc::new(store), TOKEN)
            .keys(Arc::clone(&keys) as Arc<dyn chepi_port::keys::KeySource>)
            .models(models)
            .clock({
                let now = Arc::clone(&now);
                Arc::new(move || now.load(Ordering::SeqCst)) as Clock
            })
            .computers({
                let computer = Arc::clone(&computer);
                Arc::new(move |_| Ok(Arc::clone(&computer) as Arc<dyn Computer>))
            })
            .connection_test({
                let tested = Arc::clone(&tested);
                Arc::new(move |id: &str, _model: Option<String>| {
                    let tested = Arc::clone(&tested);
                    let id = id.to_string();
                    Box::pin(async move {
                        tested.lock().unwrap().push(id.clone());
                        ConnectionTestOutcome {
                            ok: true,
                            provider: Some("openai_compatible".to_string()),
                            error: None,
                        }
                    })
                })
            })
            .build();
        let state = Arc::new(state);
        let app = router(Arc::clone(&state), Path::new("/nonexistent-ui"));
        Self {
            app,
            state,
            computer,
            keys,
            tested,
            now,
            _scratch: scratch,
        }
    }

    /// Moves the fake clock forward by `secs` seconds.
    fn advance_secs(&self, secs: u64) {
        self.now.fetch_add(secs, Ordering::SeqCst);
    }
}

fn seam(model: MockModel) -> ModelSeam {
    Arc::new(move |_| Ok(Arc::new(model.clone()) as Arc<dyn Model>))
}

/// A plain chat bot: brain only, no tools.
fn simple_model() -> ModelSeam {
    seam(MockModel::new().with_turn("hello from the fake model"))
}

// ── Request helpers ─────────────────────────────────────────

async fn send(app: &Router, req: Request<Body>) -> axum::response::Response {
    app.clone().oneshot(req).await.unwrap()
}

fn request(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn send_json(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = send(app, request(method, uri, Some(TOKEN), body)).await;
    let status = response.status();
    (status, json_body(response).await)
}

// ── SSE reader ──────────────────────────────────────────────

/// Connects to `/api/events` with the token as a query parameter and
/// collects `(kind, payload)` pairs from the wire until `stop` holds or
/// the deadline passes.
/// A predicate over an SSE event, shared with the reader task.
type Stop = Arc<dyn Fn(&(String, Value)) -> bool + Send + Sync>;
/// One SSE event: its kind and JSON payload.
type SseEvent = (String, Value);

fn spawn_sse_reader(app: Router, stop: Stop) -> tokio::task::JoinHandle<Vec<SseEvent>> {
    tokio::spawn(async move {
        let req = request("GET", "/api/events?token=test-token", None, None);
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            content_type.starts_with("text/event-stream"),
            "{content_type}"
        );

        let mut stream = response.into_body().into_data_stream();
        let mut buffer = String::new();
        let mut events: Vec<(String, Value)> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout(Duration::from_millis(200), stream.next()).await {
                Ok(Some(Ok(bytes))) => buffer.push_str(&String::from_utf8_lossy(&bytes)),
                Ok(Some(Err(_))) | Ok(None) => break,
                Err(_) => continue,
            }
            while let Some(sep) = buffer.find("\n\n") {
                let block: String = buffer.drain(..sep + 2).collect();
                let Some(data) = block
                    .lines()
                    .find_map(|line| line.strip_prefix("data: "))
                    .map(str::to_string)
                else {
                    continue;
                };
                let Ok(payload) = serde_json::from_str::<Value>(&data) else {
                    continue;
                };
                let kind = payload["type"].as_str().unwrap_or_default().to_string();
                events.push((kind, payload));
                if stop(&events[events.len() - 1]) {
                    return events;
                }
            }
        }
        events
    })
}

async fn wait_for_subscribers(hub: &Hub) {
    for _ in 0..2000 {
        if hub.subscribers() > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("no SSE subscriber connected");
}

/// Creates a bot with a brain through the API and returns its id.
async fn create_bot(h: &Harness, name: &str, tools: Value) -> String {
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({
            "name": name,
            "caterva_id": "home",
            "provider": "conn-1",
            "model": "nan/large",
            "tools": tools,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["bot"]["id"].as_str().unwrap().to_string()
}

// ── Auth (S2) ───────────────────────────────────────────────

#[tokio::test]
async fn missing_or_wrong_token_is_401_and_a_valid_token_passes() {
    let h = Harness::new(simple_model());

    let no_token = send(&h.app, request("GET", "/api/state", None, None)).await;
    assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);

    let wrong = send(&h.app, request("GET", "/api/state", Some("nope"), None)).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let ok = send(&h.app, request("GET", "/api/state", Some(TOKEN), None)).await;
    assert_eq!(ok.status(), StatusCode::OK);
    let body = json_body(ok).await;
    assert!(body["bots"].is_array(), "{body}");
    assert!(body["catervas"].is_array(), "{body}");
    assert!(body["running_works"].is_array(), "{body}");
    assert!(body["usage_today"].is_object(), "{body}");

    // Every /api route is behind the token, not just /api/state.
    let works = send(&h.app, request("GET", "/api/works", None, None)).await;
    assert_eq!(works.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn sse_accepts_the_token_as_a_query_parameter() {
    let h = Harness::new(simple_model());

    // The SPA sends the token via ?token=; wrong or missing must fail.
    let wrong = send(&h.app, request("GET", "/api/events?token=nope", None, None)).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let missing = send(&h.app, request("GET", "/api/events", None, None)).await;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let ok = send(
        &h.app,
        request("GET", "/api/events?token=test-token", None, None),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    let header_ok = send(&h.app, request("GET", "/api/events", Some(TOKEN), None)).await;
    assert_eq!(header_ok.status(), StatusCode::OK);
}

// ── Bots (S2) ───────────────────────────────────────────────

#[tokio::test]
async fn bots_round_trip_through_the_store() {
    let h = Harness::new(simple_model());

    // Create.
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({"name": "Engineer", "caterva_id": "home", "model": "nan/large", "provider": "conn-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["bot"]["id"].as_str().unwrap().to_string();
    assert_eq!(body["bot"]["name"], "Engineer");
    assert_eq!(body["bot"]["caterva_id"], "home");

    // State derives caterva membership and status.
    let (_, state) = send_json(&h.app, "GET", "/api/state", None).await;
    let bot = &state["bots"][0];
    assert_eq!(bot["id"], id.as_str());
    assert_eq!(bot["caterva_id"], "home");
    assert_eq!(bot["status"], "idle");
    assert_eq!(bot["enabled"], true);
    assert_eq!(bot["model"], "nan/large");
    assert_eq!(bot["provider"], "conn-1");
    assert_eq!(state["catervas"][0]["id"], "home");

    // PATCH toggles the bot off; status is derived, never stored.
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{id}"),
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bot"]["status"], "off");
    assert_eq!(body["bot"]["enabled"], false);

    // PATCH back on, plus a rename.
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{id}"),
        Some(json!({"enabled": true, "name": "Engineer2"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bot"]["name"], "Engineer2");
    assert_eq!(body["bot"]["status"], "idle");

    // Unknown bot is 404.
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        "/api/bots/no-such-bot",
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Chat + SSE (S3) ────────────────────────────────────────

#[tokio::test]
async fn chat_streams_sse_in_order_and_persists_rows_and_transcript() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;

    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            // Stop on the trailing bot.status that closes the run, so
            // everything the run emits (usage.updated included) is seen.
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "work.finished" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "hi there"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bot_id"], bot_id.as_str());
    let work_id = body["work_id"].as_str().unwrap().to_string();
    assert_eq!(body["message"]["content"], "hello from the fake model");
    assert_eq!(body["message"]["role"], "assistant");

    let events = reader.await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    // Relative order of the run's events on the wire. `bot.status` is
    // emitted at the start (running) and the end (idle), so the ordering
    // assertion reads its last occurrence.
    let index_of = |name: &str| {
        kinds
            .iter()
            .position(|k| *k == name)
            .unwrap_or_else(|| panic!("missing {name} in {kinds:?}"))
    };
    let last_index_of = |name: &str| {
        kinds
            .iter()
            .rposition(|k| *k == name)
            .unwrap_or_else(|| panic!("missing {name} in {kinds:?}"))
    };
    assert!(index_of("work.started") < index_of("message.delta"));
    assert!(index_of("message.delta") < index_of("message.done"));
    assert!(index_of("message.done") < index_of("work.finished"));
    assert!(index_of("work.finished") < index_of("usage.updated"));
    assert!(index_of("usage.updated") < last_index_of("bot.status"));
    // Deltas really streamed: they add up to the final message.
    let delta_total: String = events
        .iter()
        .filter(|(k, _)| k == "message.delta")
        .map(|(_, v)| v["delta"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(delta_total, "hello from the fake model");
    let done = &events.iter().find(|(k, _)| k == "message.done").unwrap().1;
    assert_eq!(done["bot_id"], bot_id.as_str());
    assert_eq!(done["message"]["content"], "hello from the fake model");
    assert_eq!(done["message"]["role"], "assistant");

    // Timeline rows persisted: the user turn and the assistant reply.
    let messages = h
        .state
        .store
        .list_messages(Some(&BotId::new(&bot_id)))
        .unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role.as_str(), "user");
    assert_eq!(messages[0].text, "hi there");
    assert_eq!(messages[1].role.as_str(), "assistant");
    assert_eq!(messages[1].text, "hello from the fake model");

    // Transcript JSONL under the state dir; the work row finished.
    let work_id = WorkId::new(&work_id);
    let transcript = h.state.store.read_transcript(&work_id).unwrap();
    assert!(!transcript.is_empty(), "transcript was written");
    let work = h.state.store.get_work(&work_id).unwrap().unwrap();
    assert_eq!(work.status, WorkStatus::Done);

    // No longer running; the work endpoint reports the finished state.
    let (_, running) = send_json(&h.app, "GET", "/api/works?status=running", None).await;
    assert_eq!(running.as_array().unwrap().len(), 0, "{running}");
    let (status, body) = send_json(&h.app, "GET", &format!("/api/works/{}", work.id), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "done");
    assert!(
        body["transcript"]
            .as_array()
            .map(|t| !t.is_empty())
            .unwrap_or(false),
        "{body}"
    );

    // A chat run is recorded as one run today.
    let (_, usage) = send_json(&h.app, "GET", "/api/usage?period=today", None).await;
    assert_eq!(usage["runs"], 1, "{usage}");

    // Unknown work is 404.
    let (status, _) = send_json(&h.app, "GET", "/api/works/w-none", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Usage ledger (S1, S6): real tokens from the model calls ──

/// A chat whose mock turn reports usage: the tokens reach the run row,
/// the per-call usage table, the assistant message, the transcript, the
/// work.finished payload — and the usage/runs APIs read them back.
#[tokio::test]
async fn chat_records_real_token_usage_in_the_ledger_apis_and_wire() {
    let h = Harness::new(seam(MockModel::new().with_turn(
        MockTurn::text("hello from the fake model").with_usage(ModelUsage::new(120, 30, 150)),
    )));
    let bot_id = create_bot(&h, "Engineer", json!([])).await;

    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "work.finished" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "hi there"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let work_id = body["work_id"].as_str().unwrap().to_string();

    // The wire carried the totals on work.finished (S2).
    let events = reader.await.unwrap();
    let finished = &events.iter().find(|(k, _)| k == "work.finished").unwrap().1;
    assert_eq!(finished["result"]["status"], "done", "{finished}");
    assert_eq!(finished["result"]["usage"]["tokens_in"], 120, "{finished}");
    assert_eq!(finished["result"]["usage"]["tokens_out"], 30, "{finished}");
    assert_eq!(finished["result"]["usage"]["cost"], 0.0, "{finished}");

    // GET /api/usage?period=today: the tokens and one agent run.
    let (_, usage) = send_json(&h.app, "GET", "/api/usage?period=today", None).await;
    assert_eq!(usage["tokens_in"], 120, "{usage}");
    assert_eq!(usage["tokens_out"], 30, "{usage}");
    assert_eq!(usage["cost"], 0.0, "{usage}");
    assert_eq!(usage["runs"], 1, "{usage}");
    assert_eq!(
        usage["per_bot"][bot_id.as_str()]["tokens_in"],
        120,
        "{usage}"
    );
    assert_eq!(usage["per_bot"][bot_id.as_str()]["runs"], 1, "{usage}");

    // GET /api/runs: the run row with origin, model, tokens and outcome.
    let (_, runs) = send_json(&h.app, "GET", "/api/runs", None).await;
    let rows = runs.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{runs}");
    let run = &rows[0];
    assert_eq!(run["bot_id"], bot_id.as_str(), "{run}");
    assert_eq!(run["work_id"], work_id.as_str(), "{run}");
    assert_eq!(run["origin"], "chat", "{run}");
    assert_eq!(run["model"], "nan/large", "{run}");
    assert_eq!(run["tokens_in"], 120, "{run}");
    assert_eq!(run["tokens_out"], 30, "{run}");
    assert_eq!(run["cost"], 0.0, "{run}");
    assert_eq!(run["outcome"], "ok", "{run}");
    assert!(run["id"].is_number(), "{run}");
    assert!(run["started_at"].is_string(), "{run}");
    assert!(run["finished_at"].is_string(), "{run}");

    // GET /api/works/:id: the timestamps are filled and the usage is the
    // run's total.
    let (status, work) = send_json(&h.app, "GET", &format!("/api/works/{work_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{work}");
    assert!(work["started_at"].as_str().unwrap().len() >= 10, "{work}");
    assert!(work["finished_at"].is_string(), "{work}");
    assert_eq!(work["usage"]["tokens_in"], 120, "{work}");
    assert_eq!(work["usage"]["tokens_out"], 30, "{work}");
    assert_eq!(work["usage"]["cost"], 0.0, "{work}");
    // The transcript keeps the raw per-call usage row.
    let transcript_str = serde_json::to_string(&work["transcript"]).unwrap();
    assert!(
        transcript_str.contains("\"type\":\"usage\""),
        "transcript: {transcript_str}"
    );

    // The store rows: one usage-table entry per model call, the run row
    // and the assistant message all carry the tokens.
    let entries = h.state.store.list_usage(None, None, None).unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].input_tokens, 120);
    assert_eq!(entries[0].output_tokens, 30);
    assert_eq!(entries[0].cost_micros, 0);
    assert_eq!(entries[0].work, Some(WorkId::new(&work_id)));
    let run_row = h.state.store.list_runs(None).unwrap();
    assert_eq!(run_row.len(), 1);
    assert_eq!(run_row[0].usage.input_tokens, 120);
    assert_eq!(run_row[0].usage.output_tokens, 30);
    assert_eq!(run_row[0].origin.as_deref(), Some("chat"));
    assert_eq!(run_row[0].model.as_deref(), Some("nan/large"));
    let messages = h
        .state
        .store
        .list_messages(Some(&BotId::new(&bot_id)))
        .unwrap();
    assert_eq!(messages[1].role.as_str(), "assistant");
    assert_eq!(messages[1].usage.input_tokens, 120);
    assert_eq!(messages[1].usage.output_tokens, 30);
}

/// A routine fire records its run with the routine origin; the runs API
/// derives the outcome from the work's status.
#[tokio::test]
async fn a_routine_run_records_origin_routine_in_the_runs_api() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let (status, _) = create_routine(&h, &bot_id, "Morning briefing", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED);

    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;

    let (_, runs) = send_json(&h.app, "GET", "/api/runs", None).await;
    let rows = runs.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{runs}");
    assert_eq!(rows[0]["origin"], "routine", "{runs}");
    assert_eq!(rows[0]["outcome"], "ok", "{runs}");
    assert_eq!(rows[0]["bot_id"], bot_id.as_str(), "{runs}");
    assert!(rows[0]["work_id"].is_string(), "{runs}");
}

// ── Questions (S3 + runtime permission gate) ───────────────

fn exec_turn(id: &str) -> MockTurn {
    MockTurn::content([strands::types::ContentBlock::ToolUse(
        strands::types::ToolUseBlock::new("exec", id, json!({"command": ["echo", "hi"]})),
    )])
}

// ── Conversation memory (v1.5 S3, design §6 session.rs) ────

/// A chat remembers its previous turns: the second turn's model call
/// carries the first exchange, restored from the session snapshot the
/// daemon persisted in the store.
#[tokio::test]
async fn a_second_chat_remembers_the_first_exchange() {
    // Clones share the script and the recorded requests.
    let model = MockModel::new().with_turn("hello from the fake model");
    let h = Harness::new(seam(model.clone()));
    let bot_id = create_bot(&h, "Engineer", json!([])).await;

    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "first message"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "second message"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let requests = model.requests();
    assert!(requests.len() >= 2, "{} calls", requests.len());
    // First call: the fresh conversation is just the user turn.
    let first: Vec<String> = requests[0].messages.iter().map(|m| m.text()).collect();
    assert_eq!(first, vec!["first message".to_string()]);
    // Second call: the first exchange was restored from the session.
    let second: Vec<String> = requests[1].messages.iter().map(|m| m.text()).collect();
    assert_eq!(
        second,
        vec![
            "first message".to_string(),
            "hello from the fake model".to_string(),
            "second message".to_string(),
        ]
    );
    // And the snapshot really lives in the store, under the chat's session.
    let keys = h.state.store.kv_list("").unwrap();
    assert!(
        keys.iter().any(|key| key.contains("chat-engineer")),
        "session keys: {keys:?}"
    );
}

/// A routine work gets its own session (the work's), not the chat's: both
/// sessions persist in the store, under distinct session ids.
#[tokio::test]
async fn a_routine_work_runs_in_its_own_session() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let (status, _) = create_routine(&h, &bot_id, "Morning briefing", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;

    // The work's session exists and is not the chat session.
    let work_id = h.state.store.list_works(None).unwrap()[0]
        .id
        .as_str()
        .to_string();
    let keys = h.state.store.kv_list("").unwrap();
    assert!(
        keys.iter().any(|key| key.contains(&work_id)),
        "the work has its own session keys: {keys:?}"
    );
    assert!(
        keys.iter().all(|key| !key.contains("chat-engineer")),
        "the routine must not pollute the chat session: {keys:?}"
    );

    // A chat afterwards uses the chat session, distinct from the work's.
    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let keys = h.state.store.kv_list("").unwrap();
    assert!(
        keys.iter().any(|key| key.contains("chat-engineer")),
        "{keys:?}"
    );
}

// ── "Always allow for this bot" persists trust (v1.5 S2) ───

/// Answering a question with `always` makes the bot trust that tool: the
/// binding's policy becomes `auto` in the store, while the paused loop
/// still proceeds.
#[tokio::test]
async fn answering_always_persists_the_tool_policy_auto() {
    let h = Harness::new(seam(MockModel::from_turns([
        exec_turn("t-1"),
        MockTurn::text("done"),
    ])));
    let bot_id = create_bot(&h, "Runner", json!([{"tool": "exec", "policy": "ask"}])).await;

    let chat_app = h.app.clone();
    let chat_bot_id = bot_id.clone();
    let chat = tokio::spawn(async move {
        send_json(
            &chat_app,
            "POST",
            &format!("/api/bots/{chat_bot_id}/chat"),
            Some(json!({"content": "run it"})),
        )
        .await
    });
    let question_id = wait_for_open_question(&h).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/questions/{question_id}/answer"),
        Some(json!({"decision": "always"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The paused loop still resumed and finished.
    let (chat_status, chat_body) = chat.await.unwrap();
    assert_eq!(chat_status, StatusCode::OK, "{chat_body}");
    assert_eq!(chat_body["message"]["content"], "done");
    assert_eq!(h.computer.commands().len(), 1);

    // The bot now trusts the tool: the binding policy is auto.
    let bot = h
        .state
        .store
        .get_bot(&BotId::new(&bot_id))
        .unwrap()
        .unwrap();
    assert_eq!(
        bot.tools.iter().find(|b| b.tool == "exec").unwrap().policy,
        chepi_core::domain::PermissionPolicy::Auto,
        "{bot:?}"
    );
}

/// `allow_once` answers the question without touching the bot's policy.
#[tokio::test]
async fn answering_allow_once_leaves_the_policy_untouched() {
    let h = Harness::new(seam(MockModel::from_turns([
        exec_turn("t-1"),
        MockTurn::text("done"),
    ])));
    let bot_id = create_bot(&h, "Runner", json!([{"tool": "exec", "policy": "ask"}])).await;

    let chat_app = h.app.clone();
    let chat_bot_id = bot_id.clone();
    let chat = tokio::spawn(async move {
        send_json(
            &chat_app,
            "POST",
            &format!("/api/bots/{chat_bot_id}/chat"),
            Some(json!({"content": "run it"})),
        )
        .await
    });
    let question_id = wait_for_open_question(&h).await;

    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/questions/{question_id}/answer"),
        Some(json!({"decision": "allow_once"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (chat_status, chat_body) = chat.await.unwrap();
    assert_eq!(chat_status, StatusCode::OK, "{chat_body}");

    // The policy is still ask.
    let bot = h
        .state
        .store
        .get_bot(&BotId::new(&bot_id))
        .unwrap()
        .unwrap();
    assert_eq!(
        bot.tools.iter().find(|b| b.tool == "exec").unwrap().policy,
        chepi_core::domain::PermissionPolicy::Ask,
        "{bot:?}"
    );
}

/// Waits for the run to pause on its open question and returns its id.
async fn wait_for_open_question(h: &Harness) -> String {
    for _ in 0..5000 {
        if let Some(record) = h.state.store.list_open_questions(None).unwrap().first() {
            return record.question.id.as_str().to_string();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("the loop never asked");
}

/// Open questions survive a reload: `GET /api/state` carries them with the
/// tool input, shaped like the `question.created` payload, so the SPA
/// re-renders the paused card (v1.5 S1).
#[tokio::test]
async fn the_state_api_carries_open_questions_with_their_input() {
    let h = Harness::new(seam(MockModel::from_turns([
        exec_turn("t-1"),
        MockTurn::text("done"),
    ])));
    let bot_id = create_bot(&h, "Runner", json!([{"tool": "exec", "policy": "ask"}])).await;

    // The reader connects before the run starts so it sees question.created.
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "work.finished" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    let chat_app = h.app.clone();
    let chat_bot_id = bot_id.clone();
    let chat = tokio::spawn(async move {
        send_json(
            &chat_app,
            "POST",
            &format!("/api/bots/{chat_bot_id}/chat"),
            Some(json!({"content": "run it"})),
        )
        .await
    });
    let question_id = wait_for_open_question(&h).await;

    // The state carries the open question, shaped like question.created.
    let (_, state) = send_json(&h.app, "GET", "/api/state", None).await;
    let questions = state["questions"].as_array().expect("questions array");
    assert_eq!(questions.len(), 1, "{state}");
    let question = &questions[0];
    assert_eq!(question["id"], question_id.as_str());
    assert_eq!(question["bot_id"], bot_id.as_str());
    assert_eq!(question["kind"], "exec");
    assert!(
        question["title"].as_str().unwrap().contains("Approve"),
        "{question}"
    );
    // The structured input the card renders.
    assert_eq!(
        serde_json::from_str::<Value>(question["command"].as_str().unwrap()).unwrap(),
        json!({"command": ["echo", "hi"]}),
        "{question}"
    );

    // The live question.created event carries the same command.
    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/questions/{question_id}/answer"),
        Some(json!({"decision": "allow_once"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (chat_status, chat_body) = chat.await.unwrap();
    assert_eq!(chat_status, StatusCode::OK, "{chat_body}");
    let events = reader.await.unwrap();
    let created = &events
        .iter()
        .find(|(k, _)| k == "question.created")
        .expect("question.created on the wire")
        .1;
    assert_eq!(created["question"]["id"], question_id.as_str(), "{created}");
    assert_eq!(created["question"]["kind"], "exec");
    assert!(
        created["question"]["title"]
            .as_str()
            .unwrap()
            .contains("Approve")
    );
    assert_eq!(
        serde_json::from_str::<Value>(created["question"]["command"].as_str().unwrap()).unwrap(),
        json!({"command": ["echo", "hi"]}),
        "{created}"
    );

    // Answered: the state's question list is empty again.
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    let (_, state) = send_json(&h.app, "GET", "/api/state", None).await;
    assert_eq!(state["questions"].as_array().unwrap().len(), 0, "{state}");
}

#[tokio::test]
async fn a_permission_question_pauses_the_loop_until_answered() {
    let h = Harness::new(seam(MockModel::from_turns([
        exec_turn("t-1"),
        MockTurn::text("done"),
    ])));
    let bot_id = create_bot(&h, "Runner", json!([{"tool": "exec", "policy": "ask"}])).await;

    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            // Stop on the trailing bot.status that closes the run, so
            // everything the run emits (usage.updated included) is seen.
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "work.finished" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    // The chat runs in the background; it must pause on the question.
    let chat_app = h.app.clone();
    let chat_bot_id = bot_id.clone();
    let chat = tokio::spawn(async move {
        let (status, body) = send_json(
            &chat_app,
            "POST",
            &format!("/api/bots/{chat_bot_id}/chat"),
            Some(json!({"content": "run it"})),
        )
        .await;
        (status, body)
    });

    // Wait until the loop asks; the question row is open meanwhile.
    let question_id = {
        let mut found = None;
        for _ in 0..5000 {
            if let Some(q) = h.state.store.list_open_questions(None).unwrap().first() {
                found = Some(q.question.id.as_str().to_string());
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        found.unwrap_or_else(|| panic!("the loop never asked"))
    };

    // The loop is paused: nothing executed yet, the work runs.
    assert!(
        h.computer.commands().is_empty(),
        "no execution before the decision"
    );
    let (_, running) = send_json(&h.app, "GET", "/api/works?status=running", None).await;
    assert_eq!(running.as_array().unwrap().len(), 1, "{running}");
    assert_eq!(running[0]["status"], "running");

    // Answering resumes the loop.
    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/questions/{question_id}/answer"),
        Some(json!({"decision": "allow_once"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["answered"], true);

    let (chat_status, chat_body) = chat.await.unwrap();
    assert_eq!(chat_status, StatusCode::OK, "{chat_body}");
    assert_eq!(chat_body["message"]["content"], "done");

    // The approved command ran exactly once.
    assert_eq!(h.computer.commands().len(), 1);

    // The question is closed, and the wire saw both ends.
    let open = h.state.store.list_open_questions(None).unwrap();
    assert!(open.is_empty());
    let events = reader.await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    assert!(kinds.contains(&"question.created"), "{kinds:?}");
    assert!(kinds.contains(&"question.answered"), "{kinds:?}");
    let created = &events
        .iter()
        .find(|(k, _)| k == "question.created")
        .unwrap()
        .1;
    assert_eq!(created["question"]["id"], question_id.as_str());
    assert_eq!(created["bot_id"], bot_id.as_str());
    assert_eq!(created["question"]["kind"], "exec");
    let finished = &events.iter().find(|(k, _)| k == "work.finished").unwrap().1;
    assert_eq!(finished["result"]["text"], "done");
}

// ── Connections (S2) ───────────────────────────────────────

#[tokio::test]
async fn connections_round_trip_and_never_return_key_material() {
    let h = Harness::new(simple_model());

    // POST stores the key through the KeySource port, never in the row.
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/connections",
        Some(json!({
            "id": "nan",
            "kind": "openai_compatible",
            "base_url": "http://127.0.0.1:9/v1",
            "label": "Nan",
            "key": "sk-nan-very-secret",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["id"], "nan");
    assert_eq!(body["provider"], "openai_compatible");
    let rendered = body.to_string();
    assert!(!rendered.contains("sk-nan-very-secret"), "{rendered}");
    // The key went to the key source, not to the database.
    // The account defaults to "default" when the payload does not say.
    assert_eq!(
        h.keys.stored("openai-compatible", "default").as_deref(),
        Some("sk-nan-very-secret")
    );

    // GET never carries key material either.
    let (status, list) = send_json(&h.app, "GET", "/api/connections", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let rendered = list.to_string();
    assert!(!rendered.contains("sk-"), "{rendered}");
    assert_eq!(list[0]["name"], "Nan");
    assert_eq!(list[0]["kind"], "llm");

    // Test builds the model and pings it; the response stays clean.
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/connections/nan/test",
        Some(json!({"model": "nan/large"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    let rendered = body.to_string();
    assert!(!rendered.contains("sk-"), "{rendered}");
    assert_eq!(h.tested.lock().unwrap().as_slice(), ["nan"]);

    // Unknown connection: 404, and the fake tester was not called.
    let (status, _) = send_json(
        &h.app,
        "POST",
        "/api/connections/no-such/test",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_model_picker_lists_the_models_bots_use_per_connection() {
    let h = Harness::new(simple_model());
    let (status, _) = send_json(
        &h.app,
        "POST",
        "/api/connections",
        Some(json!({"id": "conn-1", "kind": "openai_compatible", "base_url": "http://x/v1", "label": "Nan"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    create_bot(&h, "Engineer", json!([])).await;
    let (_, list) = send_json(&h.app, "GET", "/api/connections", None).await;
    assert_eq!(list[0]["models"][0], "nan/large", "{list}");
}

// ── Usage + audit (S2) ─────────────────────────────────────

#[tokio::test]
async fn usage_period_is_validated_and_today_aggregates() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, usage) = send_json(&h.app, "GET", "/api/usage?period=today", None).await;
    assert_eq!(usage["runs"], 1, "{usage}");
    assert!(usage["tokens_in"].is_number(), "{usage}");
    assert!(usage["cost"].is_number(), "{usage}");
    assert_eq!(usage["per_bot"][bot_id.as_str()]["runs"], 1, "{usage}");

    let (status, _) = send_json(&h.app, "GET", "/api/usage?period=century", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn tool_executions_land_in_the_audit_log() {
    let mut fake = FakeComputer::new();
    fake.seed_file("notes.md", "# notes");
    let computer: TestComputer = Arc::new(fake);
    let h = Harness::with_computer(
        seam(MockModel::from_turns([
            MockTurn::content([strands::types::ContentBlock::ToolUse(
                strands::types::ToolUseBlock::new("fs_read", "t-1", json!({"path": "notes.md"})),
            )]),
            MockTurn::text("read it"),
        ])),
        computer,
    );
    let bot_id = create_bot(&h, "Reader", json!([{"tool": "fs_read", "policy": "auto"}])).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "read the notes"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, audit) = send_json(&h.app, "GET", "/api/audit", None).await;
    let rows = audit.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{audit}");
    assert_eq!(rows[0]["bot"], bot_id.as_str());
    assert!(rows[0]["what"].as_str().unwrap().starts_with("fs_read "));
    assert_eq!(rows[0]["outcome"], "ok");
}

// ── Guards ─────────────────────────────────────────────────

#[tokio::test]
async fn chat_guards_reject_disabled_bots_and_unknown_bots() {
    let h = Harness::new(simple_model());

    let (status, _) = send_json(
        &h.app,
        "POST",
        "/api/bots/no-such-bot/chat",
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let bot_id = create_bot(&h, "Sleeper", json!([])).await;
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{bot_id}"),
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // A bot without a brain cannot run either.
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({"name": "Brainless", "caterva_id": "home"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["bot"]["id"].as_str().unwrap().to_string();
    let (status, _) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{id}/chat"),
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

// ── Computer spec (the security boundary, design §4) ────────

#[tokio::test]
async fn patching_only_the_workdir_rejects_and_keeps_the_existing_computer() {
    let h = Harness::new(simple_model());
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({
            "name": "Builder",
            "caterva_id": "home",
            "provider": "conn-1",
            "model": "nan/large",
            "computer": "local",
            "workdir": "/tmp/first",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["bot"]["id"].as_str().unwrap().to_string();

    // A workdir without "computer" must not silently wipe or
    // re-interpret the existing spec: it is rejected, the bot keeps its
    // local computer on the original workdir.
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{id}"),
        Some(json!({"workdir": "/tmp/second"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (_, state) = send_json(&h.app, "GET", "/api/state", None).await;
    let bot = state["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["id"] == id.as_str())
        .unwrap();
    assert_eq!(bot["computer"], "local", "{bot}");
    assert_eq!(bot["workdir"], "/tmp/first", "{bot}");
}

// ── Startup sweep (a restart must not wedge bots on stale works) ──

#[tokio::test]
async fn the_startup_sweep_fails_works_left_running_by_a_previous_daemon() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let now = (h.state.clock)();
    let stale = Work {
        id: WorkId::new("w-stale-1"),
        bot: BotId::new(&bot_id),
        status: WorkStatus::Running,
    };
    h.state.store.start_work(&stale, now).unwrap();
    assert_eq!(h.state.store.running_works().unwrap().len(), 1);

    let swept = chepi_daemon::sweep::sweep_stale_running_works(&h.state).unwrap();
    assert_eq!(swept, 1);
    assert!(h.state.store.running_works().unwrap().is_empty());
    let record = h.state.store.get_work(&stale.id).unwrap().unwrap();
    assert_eq!(record.status, WorkStatus::Failed);
    let audit = h.state.store.list_audit(None).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.what.contains("startup sweep") && row.bot == stale.bot),
        "{audit:?}"
    );

    // A second run on an already-clean store is a no-op.
    let swept = chepi_daemon::sweep::sweep_stale_running_works(&h.state).unwrap();
    assert_eq!(swept, 0);
}

// ── Scheduler + routines (step 5, S1–S4) ───────────────────

/// Polls until `condition` holds or a deadline passes; the spawned run
/// tasks only make progress while the test task awaits.
async fn wait_until(condition: impl Fn() -> bool) {
    for _ in 0..5000 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("condition never became true");
}

async fn create_routine(
    h: &Harness,
    bot_id: &str,
    label: &str,
    every_secs: u64,
    enabled: Value,
) -> (StatusCode, Value) {
    let mut body = json!({"bot_id": bot_id, "label": label, "every_secs": every_secs});
    if !enabled.is_null() {
        body["enabled"] = enabled;
    }
    send_json(&h.app, "POST", "/api/routines", Some(body)).await
}

fn routine_last_run(h: &Harness, id: &str) -> Option<u64> {
    h.state
        .store
        .get_routine(&RoutineId::new(id.to_string()))
        .unwrap()
        .unwrap()
        .last_run
}

/// A due routine fires: an unattended run with the routine origin on the
/// wire, the timeline rows, the work transcript — and `last_run` advanced.
#[tokio::test]
async fn a_due_routine_fires_and_persists_origin_routine_rows() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;

    let (status, body) = create_routine(&h, &bot_id, "Morning briefing", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // The routine wire shape the SPA parses defensively: every key present.
    assert!(body["id"].is_string(), "{body}");
    assert_eq!(body["bot_id"], bot_id.as_str());
    assert_eq!(body["label"], "Morning briefing");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["every_secs"], 60);
    assert_eq!(body["last_run"], Value::Null, "{body}");
    let routine_id = body["id"].as_str().unwrap().to_string();

    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "usage.updated" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    let fired = chepi_daemon::scheduler::tick(&h.state).unwrap();
    assert_eq!(fired, 1);

    // The fire is unattended: wait for the spawned run to finish it.
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;

    // The work row is done and carries its transcript.
    let works = h.state.store.list_works(None).unwrap();
    assert_eq!(works.len(), 1, "{works:?}");
    assert_eq!(works[0].status, WorkStatus::Done);
    let transcript = h.state.store.read_transcript(&works[0].id).unwrap();
    assert!(!transcript.is_empty(), "transcript was written");

    // Timeline rows: the label as the user instruction, the reply — both
    // with the routine origin (design §7).
    let messages = h
        .state
        .store
        .list_messages(Some(&BotId::new(&bot_id)))
        .unwrap();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert_eq!(messages[0].origin.as_str(), "routine");
    assert_eq!(messages[0].role.as_str(), "user");
    assert_eq!(messages[0].text, "Morning briefing");
    assert_eq!(messages[1].origin.as_str(), "routine");
    assert_eq!(messages[1].role.as_str(), "assistant");
    assert_eq!(messages[1].text, "hello from the fake model");

    // last_run advanced to the tick's now.
    assert_eq!(routine_last_run(&h, &routine_id), Some((h.state.clock)()));

    // The wire saw the same event flow a chat run emits, with the routine
    // origin on work.finished.
    let events = reader.await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    for kind in [
        "work.started",
        "message.delta",
        "message.done",
        "usage.updated",
    ] {
        assert!(kinds.contains(&kind), "missing {kind} in {kinds:?}");
    }
    let finished = &events.iter().find(|(k, _)| k == "work.finished").unwrap().1;
    assert_eq!(finished["origin"], "routine", "{finished}");
    assert_eq!(finished["result"]["text"], "hello from the fake model");
}

/// A disabled routine never fires; a not-yet-due one neither; toggling the
/// routine flips due-ness end to end.
#[tokio::test]
async fn a_disabled_routine_and_a_not_yet_due_routine_never_fire() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let (status, body) = create_routine(&h, &bot_id, "Digest", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let routine_id = body["id"].as_str().unwrap().to_string();

    // Toggle off through the API: never due again.
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/routines/{routine_id}"),
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 0);
    assert!(h.state.store.running_works().unwrap().is_empty());
    assert_eq!(routine_last_run(&h, &routine_id), None);

    // Toggling back on revives it: it never ran, so it is due now.
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/routines/{routine_id}"),
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], true);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    let fired_at = (h.state.clock)();

    // One second before the cadence elapses: not due, nothing changes.
    h.advance_secs(59);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 0);
    assert_eq!(routine_last_run(&h, &routine_id), Some(fired_at));

    // At exactly the interval boundary it is due again and fires.
    h.advance_secs(1);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    assert_eq!(routine_last_run(&h, &routine_id), Some(fired_at + 60));
}

/// A routine on a disabled bot or a brainless bot skips without changing
/// last_run; enabling the bot makes it fire.
#[tokio::test]
async fn a_routine_skips_a_disabled_or_brainless_bot_without_advancing_last_run() {
    let h = Harness::new(simple_model());

    // A bot without a brain.
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({"name": "Brainless", "caterva_id": "home"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let brainless = body["bot"]["id"].as_str().unwrap().to_string();
    let (status, body) = create_routine(&h, &brainless, "Sweep", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let brainless_routine = body["id"].as_str().unwrap().to_string();

    // A brainy bot that is disabled.
    let engineer = create_bot(&h, "Engineer", json!([])).await;
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{engineer}"),
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = create_routine(&h, &engineer, "Digest", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let engineer_routine = body["id"].as_str().unwrap().to_string();

    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 0);
    assert!(h.state.store.running_works().unwrap().is_empty());
    assert_eq!(routine_last_run(&h, &brainless_routine), None);
    assert_eq!(routine_last_run(&h, &engineer_routine), None);

    // Enabling the brainy bot makes only its routine fire.
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/bots/{engineer}"),
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    assert_eq!(
        routine_last_run(&h, &engineer_routine),
        Some((h.state.clock)())
    );
    assert_eq!(routine_last_run(&h, &brainless_routine), None);
}

/// A bot already running a work is not started again by the scheduler:
/// the tick skips the routine without advancing last_run, so it fires on
/// a later tick.
#[tokio::test]
async fn the_scheduler_does_not_start_a_second_run_for_a_busy_bot() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let (status, body) = create_routine(&h, &bot_id, "Digest", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let routine_id = body["id"].as_str().unwrap().to_string();

    // The bot is busy (e.g. paused on a permission question).
    let busy = Work {
        id: WorkId::new("w-busy"),
        bot: BotId::new(&bot_id),
        status: WorkStatus::Running,
    };
    h.state.store.start_work(&busy, (h.state.clock)()).unwrap();

    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 0);
    assert_eq!(routine_last_run(&h, &routine_id), None);
    assert_eq!(h.state.store.running_works().unwrap().len(), 1);

    // Once the work is over the routine fires on the next tick.
    h.state
        .store
        .set_work_status(&busy.id, WorkStatus::Done, (h.state.clock)())
        .unwrap();
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    assert_eq!(routine_last_run(&h, &routine_id), Some((h.state.clock)()));
}

/// The REST surface: POST/GET/PATCH round-trip and validation.
#[tokio::test]
async fn routines_rest_round_trip_and_validation() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let other = create_bot(&h, "Second", json!([])).await;

    // Unknown bot: 404. Empty label and zero cadence: 400.
    let (status, body) = create_routine(&h, "no-such-bot", "x", 60, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = create_routine(&h, &bot_id, "   ", 60, Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = create_routine(&h, &bot_id, "x", 0, Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Create with the toggle off from the start.
    let (status, body) = create_routine(&h, &bot_id, "Morning briefing", 300, json!(false)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body["id"].is_string(), "{body}");
    assert_eq!(body["bot_id"], bot_id.as_str());
    assert_eq!(body["label"], "Morning briefing");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["every_secs"], 300);
    assert_eq!(body["last_run"], Value::Null);
    let routine_id = body["id"].as_str().unwrap().to_string();

    // GET lists; the bot filter narrows.
    let (_, list) = send_json(&h.app, "GET", "/api/routines", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["id"], routine_id.as_str());
    let (_, list) = send_json(&h.app, "GET", &format!("/api/routines?bot={other}"), None).await;
    assert_eq!(list.as_array().unwrap().len(), 0, "{list}");
    let (_, list) = send_json(&h.app, "GET", &format!("/api/routines?bot={bot_id}"), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");

    // PATCH edits label and cadence; a zero cadence is rejected and the
    // routine is untouched.
    let path = format!("/api/routines/{routine_id}");
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &path,
        Some(json!({"label": "Evening digest", "every_secs": 0})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = send_json(
        &h.app,
        "PATCH",
        &path,
        Some(json!({"label": "Evening digest", "every_secs": 120})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["label"], "Evening digest");
    assert_eq!(body["every_secs"], 120);
    assert_eq!(body["enabled"], false, "the untouched toggle stays off");

    // A non-boolean enabled and a non-number cadence are 400s.
    let (status, _) = send_json(&h.app, "PATCH", &path, Some(json!({"enabled": "yes"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(&h.app, "PATCH", &path, Some(json!({"every_secs": "soon"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Unknown routine: 404.
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        "/api/routines/r-none",
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The toggles drive the scheduler end to end through the REST surface:
/// disable a due routine and the tick skips it; enable it and it fires.
#[tokio::test]
async fn toggling_enabled_flips_due_ness_through_the_rest_surface() {
    let h = Harness::new(simple_model());
    let bot_id = create_bot(&h, "Engineer", json!([])).await;
    let (status, body) = create_routine(&h, &bot_id, "Digest", 60, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let routine_id = body["id"].as_str().unwrap().to_string();
    let path = format!("/api/routines/{routine_id}");

    // Created enabled and never run: the very first tick fires it.
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;

    // Disabled after the run: not due, even with the cadence elapsed.
    h.advance_secs(600);
    let (status, body) = send_json(&h.app, "PATCH", &path, Some(json!({"enabled": false}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 0);
    assert_eq!(routine_last_run(&h, &routine_id), Some(1_000_000));

    // Enabled again: due once more (last_run is 600s behind the clock).
    let (status, _) = send_json(&h.app, "PATCH", &path, Some(json!({"enabled": true}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chepi_daemon::scheduler::tick(&h.state).unwrap(), 1);
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    assert_eq!(routine_last_run(&h, &routine_id), Some(1_000_600));
}

// ── Config ─────────────────────────────────────────────────

#[test]
fn config_requires_a_token_and_honors_env_overrides() {
    let scratch = Scratch::new();
    let state_dir = scratch.0.to_str().unwrap().to_string();
    // Edition 2024: env mutation is unsafe, and this test is the crate's
    // only env user, so no parallel test races it.
    unsafe {
        std::env::set_var("CHEPI_STATE_DIR", &state_dir);
        std::env::set_var("CHEPI_DB", format!("{state_dir}/chepi.db"));
        std::env::set_var("CHEPI_UI_DIST", "/tmp/chepi-ui-dist");
        std::env::set_var("CHEPI_ADDR", "127.0.0.1:9999");
        std::env::remove_var("CHEPI_TOKEN");

        let error = DaemonConfig::from_env().unwrap_err();
        assert!(error.contains("CHEPI_TOKEN"), "{error}");

        std::env::set_var("CHEPI_TOKEN", "a-long-dev-token");
        let config = DaemonConfig::from_env().unwrap();
        assert_eq!(config.token, "a-long-dev-token");
        assert_eq!(
            config.db_path.to_str(),
            Some(format!("{state_dir}/chepi.db").as_str())
        );
        assert_eq!(config.ui_dist.to_str(), Some("/tmp/chepi-ui-dist"));
        assert_eq!(config.addr, "127.0.0.1:9999");

        // An empty token is as good as none.
        std::env::set_var("CHEPI_TOKEN", "");
        assert!(DaemonConfig::from_env().is_err());

        std::env::remove_var("CHEPI_STATE_DIR");
        std::env::remove_var("CHEPI_DB");
        std::env::remove_var("CHEPI_UI_DIST");
        std::env::remove_var("CHEPI_ADDR");
        std::env::remove_var("CHEPI_TOKEN");
    }
}

// ── End to end (S6): API → core → runtime → computer → SSE ─

/// The full step-4 loop with every dependency faked: a tool-carrying bot
/// whose scripted model first calls `exec` (auto policy, so the tool runs
/// through the Computer port without a question), then answers. The run
/// is driven entirely through the API; every observable lands on the
/// wire, in the store, in the transcript and in the audit log.
#[tokio::test]
async fn a_tool_run_flows_end_to_end_from_api_to_sse_transcript_and_works() {
    // The scripted brain: one tool call, then the final reply.
    let model = MockModel::from_turns([
        MockTurn::content([ContentBlock::ToolUse(ToolUseBlock::new(
            "exec",
            "t-1",
            serde_json::json!({"command": ["echo", "hello-cheypi"]}),
        ))]),
        MockTurn::text("all done"),
    ]);
    let h = Harness::new(seam(model));
    let bot_id = create_bot(&h, "Engineer", json!([{"tool": "exec", "policy": "auto"}])).await;

    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop: Stop = {
        let flag = Arc::clone(&stop_flag);
        Arc::new(move |(kind, _): &(String, Value)| {
            if kind == "bot.status" && flag.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            if kind == "usage.updated" {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            false
        })
    };
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    // Drive the run through the API.
    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{bot_id}/chat"),
        Some(json!({"content": "run the echo"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["message"]["content"], "all done");
    let work_id = body["work_id"].as_str().unwrap().to_string();

    // The wire: the tool ran between the work's start and its reply.
    let events = reader.await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    let index_of = |name: &str| {
        kinds
            .iter()
            .position(|k| *k == name)
            .unwrap_or_else(|| panic!("missing {name} in {kinds:?}"))
    };
    let last_index_of = |name: &str| {
        kinds
            .iter()
            .rposition(|k| *k == name)
            .unwrap_or_else(|| panic!("missing {name} in {kinds:?}"))
    };
    assert!(index_of("work.started") < index_of("tool.started"));
    assert!(index_of("tool.started") < index_of("tool.finished"));
    assert!(index_of("tool.finished") < index_of("message.delta"));
    assert!(index_of("message.delta") < index_of("message.done"));
    assert!(index_of("message.done") < index_of("work.finished"));
    assert!(index_of("work.finished") < index_of("usage.updated"));
    assert!(index_of("usage.updated") < last_index_of("bot.status"));
    // Both tool events name the tool and the run finished it clean.
    for name in ["tool.started", "tool.finished"] {
        let payload = &events.iter().find(|(k, _)| k == name).unwrap().1;
        assert!(
            serde_json::to_string(payload).unwrap().contains("exec"),
            "{name} payload does not name the tool: {payload}"
        );
    }
    let finished = &events.iter().find(|(k, _)| k == "tool.finished").unwrap().1;
    assert_eq!(finished["tool"]["status"], "ok", "{finished}");

    // The tool executed through the Computer port.
    let execs = h.computer.commands();
    assert_eq!(
        execs,
        &[vec!["echo".to_string(), "hello-cheypi".to_string()]]
    );

    // The work endpoints: nothing running, the run recorded with its
    // transcript, both through the API.
    let (status, running) = send_json(&h.app, "GET", "/api/works?status=running", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(running.as_array().unwrap().len(), 0, "{running}");
    let (status, work) = send_json(&h.app, "GET", &format!("/api/works/{work_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{work}");
    assert_eq!(work["status"], "done");
    let transcript = work["transcript"].as_array().unwrap();
    assert!(transcript.len() >= 3, "transcript: {transcript:?}");
    let transcript_str = serde_json::to_string(transcript).unwrap();
    assert!(
        transcript_str.contains("exec"),
        "transcript: {transcript_str}"
    );
    assert!(
        transcript_str.contains("all done"),
        "transcript: {transcript_str}"
    );

    // The audit log carries the tool execution for this run.
    let (status, audit) = send_json(&h.app, "GET", "/api/audit", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        serde_json::to_string(&audit).unwrap().contains("exec"),
        "audit: {audit}"
    );

    // And the bot is back to idle in the state the shell reads.
    let (status, state) = send_json(&h.app, "GET", "/api/state", None).await;
    assert_eq!(status, StatusCode::OK);
    let bot = state["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == bot_id.as_str())
        .unwrap();
    assert_eq!(bot["status"], "idle");
}

// ── Caterva bus (v2, S1–S6) ────────────────────────────────

use chepi_core::domain::{Bot, Brain, BrainParams, Caterva, RuntimeKind};
use chepi_core::ids::{CatervaId, ConnectionId};
use chepi_runtime::BusRequest;
use chepi_store::repos::BusEntry;

use chepi_daemon::bus;
use chepi_daemon::chat::RunOrigin;

/// A scripted `send_to_bot` tool call.
fn send_to_bot_turn(id: &str, to: &str, text: &str) -> MockTurn {
    MockTurn::content([ContentBlock::ToolUse(ToolUseBlock::new(
        "send_to_bot",
        id,
        json!({"to": to, "text": text}),
    ))])
}

/// A seam that gives each named bot its own scripted model (bus tests: the
/// sender and the target run different scripts). Unnamed bots replay a
/// plain acknowledgement.
fn seam_per_bot(models: Vec<(&str, MockModel)>) -> ModelSeam {
    let models: std::collections::HashMap<String, MockModel> = models
        .into_iter()
        .map(|(id, model)| (id.to_string(), model))
        .collect();
    Arc::new(move |bot: &Bot| {
        let model = models
            .get(bot.id.as_str())
            .cloned()
            .unwrap_or_else(|| MockModel::new().with_turn("ack"));
        Ok(Arc::new(model) as Arc<dyn Model>)
    })
}

/// Creates a bot in the given caterva through the API.
async fn create_bot_in(h: &Harness, name: &str, caterva: &str, tools: Value) -> String {
    let (status, body) = send_json(
        &h.app,
        "POST",
        "/api/bots",
        Some(json!({
            "name": name,
            "caterva_id": caterva,
            "provider": "conn-1",
            "model": "nan/large",
            "tools": tools,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["bot"]["id"].as_str().unwrap().to_string()
}

/// A store-level bot with a brain, for the direct bus handler tests.
fn brainy_bot(id: &str, enabled: bool) -> Bot {
    Bot {
        id: BotId::new(id),
        name: id.to_string(),
        color: "#7c5cff".to_string(),
        instructions: String::new(),
        enabled,
        brain: Some(Brain {
            connection: ConnectionId::new("conn-1"),
            model: "nan/large".to_string(),
            params: BrainParams::default(),
        }),
        runtime: RuntimeKind::Chepi,
        computer: None,
        tools: Vec::new(),
    }
}

/// Puts a caterva row whose members are `bots`.
fn put_caterva(h: &Harness, id: &str, bots: &[&str]) {
    h.state
        .store
        .put_caterva(
            &Caterva {
                id: CatervaId::new(id),
                name: id.to_string(),
                bot_ids: bots.iter().map(|bot| BotId::new(*bot)).collect(),
            },
            (h.state.clock)(),
        )
        .unwrap();
}

fn bus_request(to: &str, text: &str) -> BusRequest {
    BusRequest {
        to: to.to_string(),
        text: text.to_string(),
    }
}

/// Asserts the delivery was refused with `needle` in the reason, and that
/// the refusal left the store untouched: no bus row, no work on the
/// target. Returns the reason for further assertions.
fn assert_denied(
    h: &Harness,
    result: Result<chepi_runtime::BusAck, String>,
    needle: &str,
    target: &str,
) -> String {
    let error = result.unwrap_err();
    assert!(error.contains(needle), "reason: {error}");
    assert!(h.state.store.list_bus_messages(None).unwrap().is_empty());
    assert!(
        h.state
            .store
            .list_works(Some(&BotId::new(target)))
            .unwrap()
            .is_empty()
    );
    error
}

/// The first tool result the request carries (the denial or the delivery
/// the model saw after its `send_to_bot` call).
fn tool_result_text(request: &strands::models::ModelRequest) -> Option<String> {
    request.messages.iter().rev().find_map(|message| {
        message.content.iter().find_map(|block| match block {
            ContentBlock::ToolResult(result) => match &result.content[0] {
                strands::types::ToolResultContent::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
    })
}

/// The bus handler delivers to a peer: the row is recorded and the
/// target's work starts detached (the handler returns at once).
#[tokio::test]
async fn the_bus_handler_delivers_to_a_peer_and_fires_its_work() {
    let h = Harness::new(simple_model());
    h.state
        .store
        .put_bot(&brainy_bot("a", true), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("b", true), (h.state.clock)())
        .unwrap();
    put_caterva(&h, "home", &["a", "b"]);

    let ack = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("b", "please review notes.md"),
        &RunOrigin::Chat,
    )
    .unwrap();
    assert!(ack.delivered, "{ack:?}");
    assert!(ack.detail.contains("delivered"), "{:?}", ack.detail);

    // The row: a→b, depth 1 (a root run's message), a fresh thread id.
    let rows = h.state.store.list_bus_messages(None).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].from_bot, BotId::new("a"));
    assert_eq!(rows[0].to_bot, BotId::new("b"));
    assert_eq!(rows[0].text, "please review notes.md");
    assert_eq!(rows[0].depth, 1);
    assert_eq!(rows[0].at_secs, 1_000_000);
    assert!(rows[0].thread.starts_with("t-"), "{}", rows[0].thread);

    // The target's work started detached and runs to its end.
    wait_until(|| !h.state.store.running_works().unwrap().is_empty()).await;
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    let works = h.state.store.list_works(Some(&BotId::new("b"))).unwrap();
    assert_eq!(works.len(), 1, "{works:?}");
    assert_eq!(works[0].status, WorkStatus::Done);
}

/// Peer check (S1): a target in another caterva — or with no caterva at
/// all — is not a peer.
#[tokio::test]
async fn the_bus_handler_denies_a_target_outside_the_senders_caterva() {
    let h = Harness::new(simple_model());
    h.state
        .store
        .put_bot(&brainy_bot("a", true), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("b", true), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("c", true), (h.state.clock)())
        .unwrap();
    // a's caterva has only a; b sits in another caterva; c in none.
    put_caterva(&h, "home", &["a"]);
    put_caterva(&h, "away", &["b"]);

    let origin = RunOrigin::Chat;
    let result = bus::deliver(&h.state, &BotId::new("a"), bus_request("b", "hi"), &origin);
    assert_denied(&h, result, "not a peer", "b");
    let result = bus::deliver(&h.state, &BotId::new("a"), bus_request("c", "hi"), &origin);
    assert_denied(&h, result, "not a peer", "c");
}

/// A disabled target, a target without a brain and a busy target are all
/// refused before anything is recorded.
#[tokio::test]
async fn the_bus_handler_denies_a_disabled_brainless_or_busy_target() {
    let h = Harness::new(simple_model());
    h.state
        .store
        .put_bot(&brainy_bot("a", true), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("off", false), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("brainless-off-b", true), (h.state.clock)())
        .unwrap();
    let mut brainless = brainy_bot("brainless", true);
    brainless.brain = None;
    h.state
        .store
        .put_bot(&brainless, (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("busy", true), (h.state.clock)())
        .unwrap();
    put_caterva(&h, "home", &["a", "off", "brainless", "busy"]);

    h.state
        .store
        .start_work(
            &Work {
                id: WorkId::new("w-busy"),
                bot: BotId::new("busy"),
                status: WorkStatus::Running,
            },
            (h.state.clock)(),
        )
        .unwrap();

    let origin = RunOrigin::Chat;
    let result = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("off", "hi"),
        &origin,
    );
    assert_denied(&h, result, "is disabled", "off");
    let result = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("brainless", "hi"),
        &origin,
    );
    assert_denied(&h, result, "has no brain", "brainless");
    let result = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("busy", "hi"),
        &origin,
    );
    // The busy target already carries its running work, so only the
    // no-record invariant applies here.
    let error = result.unwrap_err();
    assert!(error.contains("already has a work running"), "{error}");
    assert!(h.state.store.list_bus_messages(None).unwrap().is_empty());
}

/// Chain depth (S4): a reply that would be depth 3 — the default limit —
/// is denied with the limit named.
#[tokio::test]
async fn the_bus_handler_denies_at_the_chain_depth_limit() {
    let h = Harness::new(simple_model());
    h.state
        .store
        .put_bot(&brainy_bot("a", true), (h.state.clock)())
        .unwrap();
    h.state
        .store
        .put_bot(&brainy_bot("b", true), (h.state.clock)())
        .unwrap();
    put_caterva(&h, "home", &["a", "b"]);

    // The sender's run was triggered by a bus message at depth 2, so its
    // reply would be depth 3: the default chain-depth limit.
    let origin = RunOrigin::Bot {
        from: BotId::new("a"),
        thread: "t-chain".to_string(),
        depth: 2,
    };
    let result = bus::deliver(&h.state, &BotId::new("a"), bus_request("b", "hi"), &origin);
    let error = assert_denied(&h, result, "chain depth", "b");
    assert!(error.contains("3 of 3"), "{error}");

    // One below the limit: a reply at depth 2 goes through.
    let origin = RunOrigin::Bot {
        from: BotId::new("a"),
        thread: "t-chain".to_string(),
        depth: 1,
    };
    let ack = bus::deliver(&h.state, &BotId::new("a"), bus_request("b", "hi"), &origin).unwrap();
    assert!(ack.delivered);
    let rows = h.state.store.list_bus_messages(None).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].depth, 2);
    assert_eq!(rows[0].thread, "t-chain");
}

/// Thread turns (S4): a thread at the default 40-turn limit denies the
/// next message naming the limit (the pair is uninvolved, so the denial
/// is unambiguous).
#[tokio::test]
async fn the_bus_handler_denies_at_the_thread_turns_limit() {
    let h = Harness::new(simple_model());
    for id in ["a", "b", "c", "d"] {
        h.state
            .store
            .put_bot(&brainy_bot(id, true), (h.state.clock)())
            .unwrap();
    }
    put_caterva(&h, "home", &["a", "b", "c", "d"]);
    let now = (h.state.clock)();
    for i in 0..40 {
        h.state
            .store
            .insert_bus_message(&BusEntry {
                from_bot: BotId::new("c"),
                to_bot: BotId::new("d"),
                text: format!("turn {i}"),
                thread: "t-full".to_string(),
                depth: 1,
                at_secs: now,
            })
            .unwrap();
    }

    // The sender's run was triggered by a message in the full thread.
    let origin = RunOrigin::Bot {
        from: BotId::new("a"),
        thread: "t-full".to_string(),
        depth: 1,
    };
    let result = bus::deliver(&h.state, &BotId::new("a"), bus_request("b", "hi"), &origin);
    let error = result.unwrap_err();
    assert!(error.contains("turns per thread"), "{error}");
    assert!(error.contains("40 of 40"), "{error}");
    assert!(
        h.state
            .store
            .list_bus_messages(Some("t-full"))
            .unwrap()
            .len()
            == 40
    );
    assert!(
        h.state
            .store
            .list_works(Some(&BotId::new("b")))
            .unwrap()
            .is_empty()
    );
}

/// Pair rate (S4): ten messages exchanged by the pair in the current hour
/// deny the next one; a message that arrived before the hour does not
/// count toward the limit.
#[tokio::test]
async fn the_bus_handler_denies_at_the_pair_rate_limit_and_honors_the_window() {
    let h = Harness::new(simple_model());
    for id in ["a", "b", "c"] {
        h.state
            .store
            .put_bot(&brainy_bot(id, true), (h.state.clock)())
            .unwrap();
    }
    put_caterva(&h, "home", &["a", "b", "c"]);
    let now = (h.state.clock)();
    for i in 0..10 {
        h.state
            .store
            .insert_bus_message(&BusEntry {
                from_bot: BotId::new("a"),
                to_bot: BotId::new("b"),
                text: format!("ping {i}"),
                thread: format!("t-pair-{i}"),
                depth: 1,
                at_secs: now,
            })
            .unwrap();
    }

    let result = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("b", "hi"),
        &RunOrigin::Chat,
    );
    let error = result.unwrap_err();
    assert!(error.contains("rate per pair"), "{error}");
    assert!(error.contains("10 of 10"), "{error}");
    assert!(
        h.state
            .store
            .list_works(Some(&BotId::new("b")))
            .unwrap()
            .is_empty()
    );

    // The window: one message the pair exchanged before the current hour
    // began does not count — nine recent ones stay under the limit.
    let hour_start = now - now % 3600;
    for i in 0..9 {
        h.state
            .store
            .insert_bus_message(&BusEntry {
                from_bot: BotId::new("a"),
                to_bot: BotId::new("c"),
                text: format!("ping {i}"),
                thread: format!("t-window-{i}"),
                depth: 1,
                at_secs: now,
            })
            .unwrap();
    }
    h.state
        .store
        .insert_bus_message(&BusEntry {
            from_bot: BotId::new("a"),
            to_bot: BotId::new("c"),
            text: "old".to_string(),
            thread: "t-window-old".to_string(),
            depth: 1,
            at_secs: hour_start - 1,
        })
        .unwrap();
    let ack = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("c", "still allowed"),
        &RunOrigin::Chat,
    )
    .unwrap();
    assert!(ack.delivered, "{ack:?}");
}

/// Hourly cap (S4): thirty messages the sender sent in the current hour
/// deny the next one naming the limit (the pair is uninvolved).
#[tokio::test]
async fn the_bus_handler_denies_at_the_senders_hourly_cap() {
    let h = Harness::new(simple_model());
    for id in ["a", "b", "c"] {
        h.state
            .store
            .put_bot(&brainy_bot(id, true), (h.state.clock)())
            .unwrap();
    }
    put_caterva(&h, "home", &["a", "b", "c"]);
    let now = (h.state.clock)();
    for i in 0..30 {
        h.state
            .store
            .insert_bus_message(&BusEntry {
                from_bot: BotId::new("a"),
                to_bot: BotId::new("c"),
                text: format!("blast {i}"),
                thread: format!("t-hour-{i}"),
                depth: 1,
                at_secs: now,
            })
            .unwrap();
    }

    let result = bus::deliver(
        &h.state,
        &BotId::new("a"),
        bus_request("b", "hi"),
        &RunOrigin::Chat,
    );
    let error = result.unwrap_err();
    assert!(error.contains("hourly cap"), "{error}");
    assert!(error.contains("30 of 30"), "{error}");
    assert!(
        h.state
            .store
            .list_works(Some(&BotId::new("b")))
            .unwrap()
            .is_empty()
    );
}

/// End to end (S6): A's scripted run calls `send_to_bot`; the target's
/// work starts detached, its reply lands on its timeline, the run is
/// recorded with the `bot` origin and the wire carries the sender.
#[tokio::test]
async fn a_send_to_bot_delivery_fires_the_peers_work_with_the_bot_origin() {
    let model_a = MockModel::from_turns([
        send_to_bot_turn("t-1", "reviewer", "please review notes.md"),
        MockTurn::text("handed over"),
    ]);
    let model_b = MockModel::new().with_turn("reviewed, looks good");
    let h = Harness::new(seam_per_bot(vec![
        ("engineer", model_a.clone()),
        ("reviewer", model_b),
    ]));
    let a_id = create_bot(
        &h,
        "Engineer",
        json!([{"tool": "send_to_bot", "policy": "auto"}]),
    )
    .await;
    let b_id = create_bot(&h, "Reviewer", json!([])).await;

    let stop: Stop = Arc::new(|(kind, payload): &(String, Value)| {
        kind == "work.finished" && payload["origin"] == "bot"
    });
    let reader = spawn_sse_reader(h.app.clone(), stop);
    wait_for_subscribers(&h.state.hub).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{a_id}/chat"),
        Some(json!({"content": "hand this to the reviewer"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The bus row: a→b, depth 1, a fresh thread.
    wait_until(|| !h.state.store.list_bus_messages(None).unwrap().is_empty()).await;
    let rows = h.state.store.list_bus_messages(None).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].from_bot, BotId::new(&a_id));
    assert_eq!(rows[0].to_bot, BotId::new(&b_id));
    assert_eq!(rows[0].text, "please review notes.md");
    assert_eq!(rows[0].depth, 1);
    assert_eq!(rows[0].at_secs, 1_000_000);
    let thread = rows[0].thread.clone();
    assert!(thread.starts_with("t-"), "{thread}");

    // The target's reply lands on its timeline; the incoming message and
    // the reply both carry the work origin (the messages table CHECK is
    // chat|routine|work — the runs carry "bot").
    wait_until(|| {
        let messages = h
            .state
            .store
            .list_messages(Some(&BotId::new(&b_id)))
            .unwrap();
        messages.len() == 2 && messages[1].text == "reviewed, looks good"
    })
    .await;
    let messages = h
        .state
        .store
        .list_messages(Some(&BotId::new(&b_id)))
        .unwrap();
    assert_eq!(messages[0].origin.as_str(), "work");
    assert_eq!(messages[0].role.as_str(), "user");
    assert_eq!(messages[0].text, "please review notes.md");
    assert_eq!(messages[1].origin.as_str(), "work");
    assert_eq!(messages[1].role.as_str(), "assistant");

    // One run recorded with the bot origin (the target's); the sender's
    // own run stays a chat run.
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;
    let runs = h.state.store.list_runs(None).unwrap();
    assert_eq!(
        runs.iter()
            .filter(|run| run.origin.as_deref() == Some("bot"))
            .count(),
        1,
        "{runs:?}"
    );
    assert_eq!(
        runs.iter()
            .filter(|run| run.origin.as_deref() == Some("chat"))
            .count(),
        1,
        "{runs:?}"
    );
    assert_eq!(
        runs.iter()
            .find(|run| run.origin.as_deref() == Some("bot"))
            .unwrap()
            .bot,
        BotId::new(&b_id)
    );

    // The sender's model saw the delivered string, naming the thread.
    let request = &model_a.requests()[1];
    let tool_text = tool_result_text(request).expect("tool result");
    assert!(tool_text.contains("delivered"), "{tool_text}");
    assert!(tool_text.contains(&thread), "{tool_text}");

    // The wire: the target's work events carry the bot origin and the
    // sender, so the SPA badge can show it.
    let events = reader.await.unwrap();
    let started = &events
        .iter()
        .find(|(k, v)| k == "work.started" && v["origin"] == "bot")
        .expect("bot work.started")
        .1;
    assert_eq!(started["bot_id"], b_id.as_str(), "{started}");
    assert_eq!(started["from_bot"], a_id.as_str(), "{started}");
    let finished = &events
        .iter()
        .find(|(k, v)| k == "work.finished" && v["origin"] == "bot")
        .expect("bot work.finished")
        .1;
    assert_eq!(finished["bot_id"], b_id.as_str(), "{finished}");
    assert_eq!(finished["from_bot"], a_id.as_str(), "{finished}");
    assert_eq!(finished["result"]["status"], "done", "{finished}");
    assert_eq!(
        finished["result"]["text"], "reviewed, looks good",
        "{finished}"
    );
}

/// End to end: a target in another caterva is denied by the bus handler
/// and the denial reaches the sender's model as the tool result.
#[tokio::test]
async fn a_send_to_bot_to_an_outside_caterva_is_denied_to_the_model() {
    let model_a = MockModel::from_turns([
        send_to_bot_turn("t-1", "outsider", "hello over there"),
        MockTurn::text("they are not one of us"),
    ]);
    let h = Harness::new(seam_per_bot(vec![("engineer", model_a.clone())]));
    let a_id = create_bot(
        &h,
        "Engineer",
        json!([{"tool": "send_to_bot", "policy": "auto"}]),
    )
    .await;
    let b_id = create_bot_in(&h, "Outsider", "away", json!([])).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{a_id}/chat"),
        Some(json!({"content": "greet the outsider"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_until(|| h.state.store.running_works().unwrap().is_empty()).await;

    // Nothing was recorded, nothing fired on the target.
    assert!(h.state.store.list_bus_messages(None).unwrap().is_empty());
    assert!(
        h.state
            .store
            .list_works(Some(&BotId::new(&b_id)))
            .unwrap()
            .is_empty()
    );

    // The denial reached the sender's model: the tool result names the
    // peer check.
    let request = &model_a.requests()[1];
    let tool_text = tool_result_text(request).expect("tool result");
    assert!(tool_text.contains("not a peer"), "{tool_text}");
    assert!(tool_text.contains("no shared caterva"), "{tool_text}");
}

/// Thread/depth plumbing (S5): a bot-triggered run continues the same
/// thread at depth + 1.
#[tokio::test]
async fn a_bus_reply_continues_the_same_thread_at_depth_plus_one() {
    let model_a = MockModel::from_turns([
        send_to_bot_turn("t-1", "reviewer", "start the thread"),
        MockTurn::text("started"),
    ]);
    let model_b = MockModel::from_turns([
        send_to_bot_turn("t-2", "fixer", "continuing the thread"),
        MockTurn::text("passed it on"),
    ]);
    let h = Harness::new(seam_per_bot(vec![
        ("engineer", model_a),
        ("reviewer", model_b),
        ("fixer", MockModel::new().with_turn("on it")),
    ]));
    let _a = create_bot(
        &h,
        "Engineer",
        json!([{"tool": "send_to_bot", "policy": "auto"}]),
    )
    .await;
    let _b = create_bot(
        &h,
        "Reviewer",
        json!([{"tool": "send_to_bot", "policy": "auto"}]),
    )
    .await;
    let c_id = create_bot(&h, "Fixer", json!([])).await;

    let (status, _) = send_json(
        &h.app,
        "POST",
        "/api/bots/engineer/chat",
        Some(json!({"content": "start the chain"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Two hops on one thread: A→B at depth 1, B→C at depth 2.
    wait_until(|| h.state.store.list_bus_messages(None).unwrap().len() == 2).await;
    let rows = h.state.store.list_bus_messages(None).unwrap();
    assert_eq!(rows[0].depth, 1, "{rows:?}");
    assert_eq!(rows[1].depth, 2, "{rows:?}");
    assert_eq!(rows[1].thread, rows[0].thread, "{rows:?}");
    assert_eq!(rows[1].from_bot, BotId::new("reviewer"));
    assert_eq!(rows[1].to_bot, BotId::new(&c_id));

    // C received the continuation on its timeline.
    wait_until(|| {
        let messages = h
            .state
            .store
            .list_messages(Some(&BotId::new(&c_id)))
            .unwrap();
        !messages.is_empty() && messages[0].text == "continuing the thread"
    })
    .await;
}

// ── /api/health (unauthenticated liveness) ──────────────────

#[tokio::test]
async fn health_answers_without_a_token_and_reports_the_store() {
    let h = Harness::new(simple_model());
    // No authorization header at all: liveness must not require the token.
    let response = send(&h.app, request("GET", "/api/health", None, None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["db"], "ok");
    assert!(
        body["version"].is_string(),
        "the version comes from the package: {body}"
    );
}

#[tokio::test]
async fn the_rest_of_the_api_still_requires_the_token() {
    let h = Harness::new(simple_model());
    // The same request without the token on a real API route is still
    // unauthorized: the health route is the only unauthenticated one.
    let response = send(&h.app, request("GET", "/api/state", None, None)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

// ── Panic isolation in the run task (package 3 S5) ──────────

#[tokio::test]
async fn a_panicking_model_fails_the_work_instead_of_wedging_the_bot() {
    // A model seam whose stream panics mid-run: the spawned task must
    // surface it as a failed run (work.finished failed + Failed status
    // in the store), leaving the bot able to start a new run.
    let panicking: ModelSeam = std::sync::Arc::new(|_bot| {
        struct PanicModel;
        impl strands::models::Model for PanicModel {
            fn stream(
                &self,
                _request: strands::models::ModelRequest,
            ) -> BoxStream<'static, strands::Result<strands::models::streaming::ModelStreamEvent>>
            {
                panic!("the model impl blew up");
            }

            fn get_config(&self) -> strands::models::BaseModelConfig {
                Default::default()
            }

            fn update_config(
                &self,
                _config: strands::models::BaseModelConfig,
            ) -> strands::Result<()> {
                Ok(())
            }
        }
        Ok(std::sync::Arc::new(PanicModel) as std::sync::Arc<dyn strands::models::Model>)
    });
    let h = Harness::new(panicking);
    let id = create_bot(&h, "b1", json!({})).await;

    let (status, body) = send_json(
        &h.app,
        "POST",
        &format!("/api/bots/{id}/chat"),
        Some(json!({"content": "hi"})),
    )
    .await;
    // The HTTP response may be the panic-as-500 or an error result; the
    // invariant that matters is the work's final state, checked below.
    assert!(
        status == StatusCode::INTERNAL_SERVER_ERROR
            || status == StatusCode::OK
            || status == StatusCode::CONFLICT,
        "unexpected status {status}: {body}"
    );

    // The work must end Failed (not stuck Running): GET /api/works lists
    // works with their status.
    let eventually_failed = async {
        loop {
            let (_, works_json) = send_json(&h.app, "GET", "/api/works", None).await;
            let works = works_json.as_array().cloned().unwrap_or_default();
            if let Some(work) = works.first() {
                let status = work["status"].as_str().unwrap_or_default().to_string();
                if status == "failed" || status == "done" {
                    break status;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let final_status = tokio::time::timeout(std::time::Duration::from_secs(5), eventually_failed)
        .await
        .expect("the work must reach a terminal status promptly");
    assert_eq!(
        final_status, "failed",
        "a panicking model must fail the work, not leave it running"
    );
}
