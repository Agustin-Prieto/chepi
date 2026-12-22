//! The full provider path, without network (design §10 test strategy, S1/
//! S4/S5): a scripted local responder stands in for the OpenAI-compatible
//! endpoint — the one integration test S4 allows — and the recorded JSON
//! fixture pins the Chat Completions wire contract (URL path, auth header,
//! body). Everything runs over 127.0.0.1.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use chepi_core::domain::{
    Bot, Brain, BrainParams, ConnectionKind, ProviderConnection, RuntimeKind, Work, WorkStatus,
};
use chepi_core::ids::{BotId, ConnectionId, WorkId};
use chepi_port::computer::Computer;
use chepi_port::events::RuntimeEvent;
use chepi_port::fakes::{FakeComputer, FakeKeySource};
use chepi_provider::provider::{OPENROUTER_BASE_URL, ProviderModels, key_services};
use chepi_runtime::{RuntimeDeps, StrandsRuntime};

const KEY: &str = "sk-or-integration-test";

fn brain() -> Brain {
    Brain {
        connection: ConnectionId::new("openrouter"),
        model: "openai/gpt-oss-120b".to_string(),
        params: BrainParams {
            temperature: Some(0.7),
            max_tokens: Some(512),
        },
    }
}

/// The recorded Chat Completions request contract: the stable fields the
/// OpenAI Chat Completions schema carries for this brain.
fn fixture() -> Value {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/chat_completions_request.json"),
    )
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// One recorded request: the path, the auth header and the parsed body.
#[derive(Debug, Clone)]
struct Recorded {
    path: String,
    authorization: Option<String>,
    body: Value,
}

/// A scripted responder: answers one POST with an SSE stream of `chunks`
/// and records the request it received.
fn start_responder(chunks: Vec<Value>) -> (String, Arc<Mutex<Option<Recorded>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().unwrap().port()
    );
    let recorded = Arc::new(Mutex::new(None));
    let recorder = Arc::clone(&recorded);
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (head, body) = read_request(&mut stream);
        let recorded = Recorded {
            path: request_path(&head),
            authorization: header(&head, "authorization"),
            body: serde_json::from_str(&body).unwrap(),
        };
        *recorder.lock().unwrap_or_else(PoisonError::into_inner) = Some(recorded);

        let mut response = String::from(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        );
        for chunk in chunks {
            response.push_str(&format!("data: {chunk}\n\n"));
        }
        response.push_str("data: [DONE]\n\n");
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    });
    (base_url, recorded)
}

fn read_request(stream: &mut TcpStream) -> (String, String) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = find(&buffer, b"\r\n\r\n") {
            break position;
        }
        let read = stream.read(&mut chunk).unwrap();
        if read == 0 {
            panic!("responder: client closed before sending a full request");
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8(buffer[..header_end].to_vec()).unwrap();
    let content_length: usize = header(&head, "content-length")
        .unwrap_or_else(|| panic!("responder: expected a content-length header"))
        .parse()
        .unwrap();
    let body_start = header_end + 4;
    while buffer.len() - body_start < content_length {
        let read = stream.read(&mut chunk).unwrap();
        if read == 0 {
            panic!("responder: client closed before sending the full body");
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    (
        head,
        String::from_utf8(buffer[body_start..body_start + content_length].to_vec()).unwrap(),
    )
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn request_path(head: &str) -> String {
    head.split_whitespace()
        .nth(1)
        .unwrap_or_else(|| panic!("responder: no request line in {head:?}"))
        .to_string()
}

fn header(head: &str, name: &str) -> Option<String> {
    let prefix = format!("{name}:");
    head.lines()
        .filter_map(|line| {
            let lower = line.to_ascii_lowercase();
            lower
                .starts_with(&prefix)
                .then(|| line[prefix.len()..].trim().to_string())
        })
        .next()
}

/// A bot whose brain is the given OpenAI-compatible connection, wired to
/// the runtime with the provider seam.
fn runtime(base_url: String) -> (StrandsRuntime, Work, Arc<Mutex<Vec<RuntimeEvent>>>) {
    let connection = ProviderConnection {
        id: ConnectionId::new("openrouter"),
        kind: ConnectionKind::OpenAiCompatible { base_url },
        label: "OpenRouter".to_string(),
        account: "default".to_string(),
    };
    let keys = FakeKeySource::new().with_key(key_services::OPENAI_COMPATIBLE, "default", KEY);
    let seam = ProviderModels::new(Arc::new(keys))
        .with_connection(connection)
        .seam();

    let bot = Bot {
        id: BotId::new("b1"),
        name: "Engineer".to_string(),
        color: "#7c5cff".to_string(),
        instructions: "You keep replies short.".to_string(),
        enabled: true,
        brain: Some(brain()),
        runtime: RuntimeKind::Chepi,
        computer: None,
        tools: Vec::new(),
    };
    let events: Arc<Mutex<Vec<RuntimeEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let (_, decisions_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut deps = RuntimeDeps::new(
        Arc::new(FakeComputer::new()) as Arc<dyn Computer>,
        Arc::new(tokio::sync::Mutex::new(decisions_rx)),
        seam,
    );
    deps.events = Arc::new(move |event| {
        sink.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    });

    let work = Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b1"),
        status: WorkStatus::Running,
    };
    (StrandsRuntime::new(bot, deps), work, events)
}

/// The chunks a Chat Completions stream carries: role, two text deltas,
/// then the stop.
fn hello_chunks() -> Vec<Value> {
    vec![
        json!({"choices": [{"index": 0, "delta": {"role": "assistant"}}]}),
        json!({"choices": [{"index": 0, "delta": {"content": "Hel"}}]}),
        json!({"choices": [{"index": 0, "delta": {"content": "lo"}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
    ]
}

#[tokio::test]
async fn the_full_path_streams_real_deltas_into_chepi_events() {
    let (base_url, _recorded) = start_responder(hello_chunks());
    let (runtime, work, events) = runtime(base_url);

    let result = runtime.execute(&work, "Say hello.").await.unwrap();
    assert_eq!(result, "Hello");

    // S5: the streamed deltas are chepi events, in order, with the final
    // result (the agent may interleave lifecycle records we do not map).
    let events = events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let deltas: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            RuntimeEvent::MessageDelta { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, vec!["Hel".to_string(), "lo".to_string()]);
    for event in events.iter().filter_map(|event| match event {
        RuntimeEvent::MessageDelta { .. } => Some(event),
        _ => None,
    }) {
        assert_eq!(event.sse_kind(), "message.delta");
    }
    assert!(events.contains(&RuntimeEvent::WorkFinished {
        result: "Hello".to_string()
    }));
}

#[tokio::test]
async fn the_request_matches_the_recorded_fixture() {
    let (base_url, recorded) = start_responder(hello_chunks());
    let (runtime, work, _) = runtime(base_url);
    runtime.execute(&work, "Say hello.").await.unwrap();

    let recorded = recorded
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .expect("responder recorded the request");

    // S4: URL path and auth header, recorded, no network.
    assert_eq!(recorded.path, "/v1/chat/completions");
    assert_eq!(
        recorded.authorization.as_deref(),
        Some(format!("Bearer {KEY}").as_str())
    );

    // S4: the body matches the recorded fixture field for field; extra
    // fields the SDK adds are tolerated, the contract is the fixture.
    let fixture = fixture();
    let fields = fixture.as_object().unwrap();
    for (field, expected) in fields {
        let actual = recorded
            .body
            .get(field)
            .unwrap_or_else(|| panic!("request body is missing the recorded field {field:?}"));
        assert_eq!(
            actual, expected,
            "field {field:?} diverged from the fixture"
        );
    }
}

#[test]
fn the_openrouter_base_url_is_the_recorded_one() {
    assert_eq!(OPENROUTER_BASE_URL, "https://openrouter.ai/api/v1");
}
