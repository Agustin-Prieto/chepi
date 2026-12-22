//! chepi-store integration tests (design §7): migrations, repositories over
//! chepi-core domain types, JSONL work transcripts. All offline; every test
//! works in a fresh temp directory and cleans it up on teardown.

use std::fs;
use std::path::PathBuf;

use chepi_core::domain::{
    AuditOutcome, Bot, BotStatus, Brain, BrainParams, Caterva, ComputerSpec, ConnectionKind,
    Decision, PermissionPolicy, ProviderConnection, RuntimeKind, ToolBinding, Usage, Work,
    WorkStatus,
};
use chepi_core::guards;
use chepi_core::ids::{
    BotId, CatervaId, ChatSessionId, ConnectionId, QuestionId, RoutineId, WorkId,
};
use chepi_core::routine::Routine;
use chepi_store::repos::{
    AuditRecord, BusDeliveryError, BusEntry, MessageOrigin, MessageRecord, MessageRole,
    QuestionRecord, RunRecord, StartWorkError, UsageEntry, WorkRecord,
};
use chepi_store::{Store, StoreConfig};
use serde_json::json;

/// A fresh scratch directory under the system temp dir; the test removes it
/// on teardown.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("chepi-store-test-{unique}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Opens a store whose database and state dir live in the scratch dir.
fn open(scratch: &Scratch) -> Store {
    Store::open(StoreConfig {
        db_path: scratch.0.join("chepi.db"),
        state_dir: scratch.0.join("state"),
    })
    .unwrap()
}

fn engineer_bot(id: &str) -> Bot {
    Bot {
        id: BotId::new(id),
        name: "Engineer".to_string(),
        color: "#7c5cff".to_string(),
        instructions: "You ship code.".to_string(),
        enabled: true,
        brain: None,
        runtime: RuntimeKind::Chepi,
        computer: None,
        tools: Vec::new(),
    }
}

fn nan_connection() -> ProviderConnection {
    ProviderConnection {
        id: ConnectionId::new("nan"),
        kind: ConnectionKind::OpenAiCompatible {
            base_url: "https://nan.example/v1".to_string(),
        },
        label: "Nan".to_string(),
        account: "default".to_string(),
    }
}

/// Column names of a table, read from a second raw connection on the same
/// database file (schema checks must not depend on the store's own API).
fn column_names(db: &PathBuf, table: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    stmt.query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

// --- Migrations ------------------------------------------------------------

#[test]
fn migrations_are_idempotent_and_open_twice_is_a_no_op() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    assert_eq!(store.schema_version().unwrap(), 5);
    store.put_bot(&engineer_bot("b1"), 1).unwrap();
    drop(store);

    // Reopening the same database re-runs the migrations harmlessly and
    // keeps the data.
    let store = open(&scratch);
    assert_eq!(store.schema_version().unwrap(), 5);
    assert!(store.get_bot(&BotId::new("b1")).unwrap().is_some());

    // Exactly the shipped migrations were applied, exactly once.
    let conn = rusqlite::Connection::open(scratch.0.join("chepi.db")).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 5);
    let version: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(version, 5);
}

#[test]
fn the_database_runs_in_wal_mode() {
    let scratch = Scratch::new();
    let _store = open(&scratch);
    let conn = rusqlite::Connection::open(scratch.0.join("chepi.db")).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn all_eleven_tables_of_design_7_exist() {
    let scratch = Scratch::new();
    let _store = open(&scratch);
    let conn = rusqlite::Connection::open(scratch.0.join("chepi.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    for expected in [
        "bots",
        "catervas",
        "connections",
        "chats",
        "messages",
        "works",
        "runs",
        "routines",
        "questions",
        "usage",
        "audit_log",
    ] {
        assert!(
            tables.iter().any(|table| table == expected),
            "missing table \"{expected}\", have {tables:?}"
        );
    }
}

// --- Repositories ----------------------------------------------------------

#[test]
fn a_bot_with_brain_and_params_round_trips() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = Bot {
        id: BotId::new("b1"),
        name: "Engineer".to_string(),
        color: "#7c5cff".to_string(),
        instructions: "You ship code.".to_string(),
        enabled: true,
        brain: Some(Brain {
            connection: ConnectionId::new("nan"),
            model: "z-ai/glm-4.6".to_string(),
            params: BrainParams {
                temperature: Some(0.7),
                max_tokens: Some(4096),
            },
        }),
        runtime: RuntimeKind::Delegated(ConnectionId::new("gentle")),
        computer: Some(ComputerSpec::Local {
            path: "/home/me/project".into(),
        }),
        tools: vec![
            ToolBinding {
                tool: "exec".to_string(),
                policy: PermissionPolicy::Ask,
            },
            ToolBinding {
                tool: "fs".to_string(),
                policy: PermissionPolicy::Auto,
            },
        ],
    };
    store.put_bot(&bot, 10).unwrap();
    assert_eq!(store.get_bot(&BotId::new("b1")).unwrap().unwrap(), bot);
    assert_eq!(store.list_bots().unwrap(), vec![bot.clone()]);

    // A plain bot: no brain, default params, chepi runtime, no computer.
    let plain = engineer_bot("b2");
    store.put_bot(&plain, 11).unwrap();
    assert_eq!(store.get_bot(&BotId::new("b2")).unwrap().unwrap(), plain);

    // Re-putting the same id replaces the row.
    let mut updated = bot.clone();
    updated.enabled = false;
    store.put_bot(&updated, 12).unwrap();
    assert_eq!(store.get_bot(&BotId::new("b1")).unwrap().unwrap(), updated);
}

#[test]
fn connections_never_carry_key_material() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let db = scratch.0.join("chepi.db");
    store.put_connection(&nan_connection(), 1).unwrap();

    // The columns are metadata only: no key/token/secret column exists.
    let names = column_names(&db, "connections");
    assert_eq!(
        names,
        vec![
            "id".to_string(),
            "kind".to_string(),
            "base_url".to_string(),
            "unmapped".to_string(),
            "label".to_string(),
            "account".to_string(),
            "created_at".to_string(),
        ]
    );

    // And no stored value ever contains a secret-shaped string: the
    // credential lives in the keychain (or a 0600 file), never here (§8).
    let conn = rusqlite::Connection::open(&db).unwrap();
    let mut stmt = conn.prepare("SELECT * FROM connections").unwrap();
    let mut rows = stmt.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        for (column, name) in names.iter().enumerate() {
            let value: rusqlite::types::Value = row.get(column).unwrap();
            let text = format!("{value:?}");
            assert!(
                !text.contains("sk-"),
                "column {} carries secret-shaped material: {text}",
                name
            );
        }
    }

    // The connection round-trips with its metadata intact.
    let back = store
        .get_connection(&ConnectionId::new("nan"))
        .unwrap()
        .unwrap();
    assert_eq!(back, nan_connection());

    // The other connection kinds round-trip too.
    for kind in [
        ConnectionKind::OpenRouter,
        ConnectionKind::Anthropic,
        ConnectionKind::Unmapped("google".to_string()),
    ] {
        let stored = ProviderConnection {
            id: ConnectionId::new(format!("{kind:?}")),
            kind,
            label: "x".to_string(),
            account: "default".to_string(),
        };
        store.put_connection(&stored, 2).unwrap();
        assert_eq!(store.get_connection(&stored.id).unwrap().unwrap(), stored);
    }
}

#[test]
fn a_caterva_round_trips() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("b1"), 1).unwrap();
    let caterva = Caterva {
        id: CatervaId::new("ops"),
        name: "Ops".to_string(),
        bot_ids: vec![BotId::new("b1"), BotId::new("b2")],
    };
    store.put_caterva(&caterva, 2).unwrap();
    assert_eq!(
        store.get_caterva(&CatervaId::new("ops")).unwrap().unwrap(),
        caterva
    );
    assert_eq!(store.list_catervas().unwrap(), vec![caterva]);
}

#[test]
fn a_chat_session_round_trips() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let chat = chepi_core::domain::ChatSession {
        id: ChatSessionId::new("c1"),
        bot: bot.id.clone(),
        turns: 3,
    };
    store.put_chat(&chat, 2).unwrap();
    assert_eq!(
        store.get_chat(&ChatSessionId::new("c1")).unwrap().unwrap(),
        chat
    );
    assert_eq!(store.list_chats(&bot.id).unwrap(), vec![chat]);
}

#[test]
fn a_routine_round_trips() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("b1"), 1).unwrap();
    let routine = Routine {
        id: RoutineId::new("r1"),
        bot: BotId::new("b1"),
        label: "morning digest".to_string(),
        enabled: true,
        every_secs: 3600,
        last_run: Some(50),
    };
    store.put_routine(&routine).unwrap();
    assert_eq!(
        store.get_routine(&RoutineId::new("r1")).unwrap().unwrap(),
        routine
    );

    // Toggling off and re-putting persists the new state.
    let mut off = routine.clone();
    off.set_enabled(false);
    store.put_routine(&off).unwrap();
    assert_eq!(
        store.get_routine(&RoutineId::new("r1")).unwrap().unwrap(),
        off
    );
    assert_eq!(store.list_routines(&BotId::new("b1")).unwrap(), vec![off]);
}

#[test]
fn a_work_round_trips_through_its_statuses() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    store.start_work(&work, 2).unwrap();
    assert_eq!(store.get_work(&work.id).unwrap().unwrap(), work);
    assert_eq!(
        store.list_works_by_status(WorkStatus::Running).unwrap(),
        vec![work.clone()]
    );
    assert_eq!(store.running_works().unwrap(), vec![work.clone()]);

    store
        .set_work_status(&work.id, WorkStatus::Done, 3)
        .unwrap();
    assert_eq!(
        store.get_work(&work.id).unwrap().unwrap().status,
        WorkStatus::Done
    );
    assert!(store.running_works().unwrap().is_empty());
    assert_eq!(
        store.list_works_by_status(WorkStatus::Done).unwrap().len(),
        1
    );

    // The DB keeps the transcript pointer and index fields (§7).
    let record = store.get_work_record(&work.id).unwrap().unwrap();
    let expected: WorkRecord = WorkRecord {
        work: Work {
            id: WorkId::new("w1"),
            bot: bot.id.clone(),
            status: WorkStatus::Done,
        },
        transcript: Some("works/w1.jsonl".to_string()),
        transcript_lines: 0,
        // started at 2 (start_work), last touched at 3 (set_work_status).
        created_at_secs: 2,
        updated_at_secs: 3,
    };
    assert_eq!(record, expected);
}

/// `running` is derived from running works (core), never a stored column.
#[test]
fn bots_never_store_running() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let db = scratch.0.join("chepi.db");
    assert!(
        !column_names(&db, "bots")
            .iter()
            .any(|name| name == "running"),
        "bots must not store a running column"
    );

    // Derived instead: an enabled bot with a work in progress reads Running,
    // and Idle again once the work finishes.
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    store.start_work(&work, 2).unwrap();
    let works = store.running_works().unwrap();
    assert_eq!(bot.status(&works), BotStatus::Running);

    store
        .set_work_status(&work.id, WorkStatus::Done, 3)
        .unwrap();
    let works = store.running_works().unwrap();
    assert_eq!(bot.status(&works), BotStatus::Idle);
}

#[test]
fn messages_record_origin_work_pointer_and_usage() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    store
        .put_chat(
            &chepi_core::domain::ChatSession {
                id: ChatSessionId::new("c1"),
                bot: bot.id.clone(),
                turns: 1,
            },
            2,
        )
        .unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Done,
    };
    store.start_work(&work, 3).unwrap();
    store
        .set_work_status(&work.id, WorkStatus::Done, 4)
        .unwrap();

    let human = MessageRecord {
        id: None,
        bot: bot.id.clone(),
        chat: Some(ChatSessionId::new("c1")),
        origin: MessageOrigin::Chat,
        work: None,
        role: MessageRole::User,
        text: "ship it".to_string(),
        usage: Usage::default(),
        at_secs: 5,
    };
    let id = store.append_message(&human).unwrap();
    let result = MessageRecord {
        id: None,
        bot: bot.id.clone(),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(WorkId::new("w1")),
        role: MessageRole::Assistant,
        text: "shipped".to_string(),
        usage: Usage {
            input_tokens: 120,
            output_tokens: 30,
            cost_micros: 900,
        },
        at_secs: 6,
    };
    store.append_message(&result).unwrap();

    let rows = store.list_messages(None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, Some(id));
    assert_eq!(rows[0].origin, MessageOrigin::Chat);
    assert_eq!(rows[0].role, MessageRole::User);
    assert_eq!(rows[0].usage, Usage::default());
    assert_eq!(rows[1].origin, MessageOrigin::Work);
    assert_eq!(rows[1].work, Some(WorkId::new("w1")));
    assert_eq!(rows[1].usage, result.usage);
    // Filtering by bot.
    assert!(
        store
            .list_messages(Some(&BotId::new("nobody")))
            .unwrap()
            .is_empty()
    );
}

// --- Transcripts -----------------------------------------------------------

#[test]
fn transcripts_are_jsonl_one_file_per_work_under_the_state_dir() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    store.start_work(&work, 2).unwrap();

    store
        .append_transcript(&work.id, &json!({"event": "started", "at": 1}), 3)
        .unwrap();
    store
        .append_transcript(&work.id, &json!({"event": "text", "text": "hello"}), 4)
        .unwrap();
    store
        .append_transcript(&work.id, &json!({"event": "usage", "input": 100}), 5)
        .unwrap();

    // One JSONL file per work under the state dir: three lines, each a
    // standalone JSON value, in append order.
    let path = scratch.0.join("state").join("works").join("w1.jsonl");
    let contents = fs::read_to_string(path).unwrap();
    let lines: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            json!({"event": "started", "at": 1}),
            json!({"event": "text", "text": "hello"}),
            json!({"event": "usage", "input": 100}),
        ]
    );

    // The DB tracks the line count as an index field.
    assert_eq!(
        store
            .get_work_record(&work.id)
            .unwrap()
            .unwrap()
            .transcript_lines,
        3
    );

    // A second work gets its own file; the first stays untouched.
    let other = Work {
        id: WorkId::new("w2"),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    store.start_work(&other, 6).unwrap();
    store
        .append_transcript(&other.id, &json!({"event": "started"}), 7)
        .unwrap();
    let other_lines = fs::read_to_string(scratch.0.join("state").join("works").join("w2.jsonl"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(other_lines, 1);
    assert_eq!(
        store
            .get_work_record(&work.id)
            .unwrap()
            .unwrap()
            .transcript_lines,
        3
    );
}

#[test]
fn a_transcript_id_never_leaves_the_works_dir() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    for bad in ["../escape", "a/b", "..", ".", ""] {
        let error = store
            .append_transcript(&WorkId::new(bad), &json!({}), 1)
            .unwrap_err();
        assert!(
            error.message.contains("invalid work id"),
            "\"{bad}\": {}",
            error.message
        );
    }
}

// --- Questions ------------------------------------------------------------

/// A question keeps its structured tool input: what the permission card
/// renders (§9) and what the state API echoes back. Old rows (or gates
/// without input) read back as `None`.
#[test]
fn a_question_keeps_its_structured_input_and_opens_without_one() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let question = chepi_core::domain::Question {
        id: QuestionId::new("q-input"),
        bot: bot.id.clone(),
        work: None,
        tool: "exec".to_string(),
        prompt: "Approve \"exec\"?".to_string(),
        input: Some("{\"command\":[\"echo\",\"hi\"]}".to_string()),
        decision: None,
    };
    store.insert_question(&question, 3).unwrap();
    let open = store
        .get_question(&QuestionId::new("q-input"))
        .unwrap()
        .unwrap();
    assert_eq!(
        open.question.input.as_deref(),
        Some("{\"command\":[\"echo\",\"hi\"]}")
    );
    assert!(store.list_open_questions(Some(&bot.id)).unwrap().len() == 1);

    // A question without structured input round-trips as None.
    let bare = chepi_core::domain::Question {
        id: QuestionId::new("q-bare"),
        bot: bot.id.clone(),
        work: None,
        tool: "fs_read".to_string(),
        prompt: "Approve \"fs_read\"?".to_string(),
        input: None,
        decision: None,
    };
    store.insert_question(&bare, 4).unwrap();
    let open = store
        .get_question(&QuestionId::new("q-bare"))
        .unwrap()
        .unwrap();
    assert_eq!(open.question.input, None);
}

// --- Session kv (the strands Storage backend, v1.5 §6 session.rs) ---------

/// The session key-value table round-trips bytes, overwrites, deletes and
/// lists in ascending key order under a prefix — the shape the strands
/// `Storage` trait needs.
#[test]
fn the_session_kv_round_trips_bytes_and_lists_sorted() {
    let scratch = Scratch::new();
    let store = open(&scratch);

    store.kv_put("session/a/latest", b"one", 5).unwrap();
    store.kv_put("session/b/latest", b"two", 6).unwrap();
    store.kv_put("other", b"x", 7).unwrap();
    assert_eq!(
        store.kv_get("session/a/latest").unwrap(),
        Some(b"one".to_vec())
    );
    assert_eq!(store.kv_get("missing").unwrap(), None);

    // Overwrite keeps one row and advances updated_at.
    store.kv_put("session/a/latest", b"one-v2", 9).unwrap();
    assert_eq!(
        store.kv_get("session/a/latest").unwrap(),
        Some(b"one-v2".to_vec())
    );
    // Delete removes the row; deleting a missing key is a no-op.
    store.kv_delete("session/a/latest").unwrap();
    assert_eq!(store.kv_get("session/a/latest").unwrap(), None);
    store.kv_delete("session/a/latest").unwrap();

    // The list is ascending under its prefix, prefix-excluded.
    store.kv_put("session/a/latest", b"one-v3", 10).unwrap();
    assert_eq!(
        store.kv_list("session/").unwrap(),
        vec![
            "session/a/latest".to_string(),
            "session/b/latest".to_string()
        ]
    );
    assert_eq!(store.kv_list("nothing/").unwrap(), Vec::<String>::new());
}

#[test]
fn a_question_goes_from_open_to_answered() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Running,
    };
    store.start_work(&work, 2).unwrap();
    let question = chepi_core::domain::Question {
        id: QuestionId::new("q1"),
        bot: bot.id.clone(),
        work: Some(WorkId::new("w1")),
        tool: "exec".to_string(),
        prompt: "Approve \"exec\"?".to_string(),
        input: Some("{\"command\":[\"echo\",\"hi\"]}".to_string()),
        decision: None,
    };
    store.insert_question(&question, 3).unwrap();

    // Open: no decision yet, listed as open.
    let open = store.get_question(&QuestionId::new("q1")).unwrap().unwrap();
    let expected: QuestionRecord = QuestionRecord {
        question: question.clone(),
        created_at_secs: 3,
        answered_at_secs: None,
    };
    assert_eq!(open, expected);
    assert_eq!(store.list_open_questions(None).unwrap().len(), 1);

    // Answered: decision recorded, no longer open.
    store
        .answer_question(&QuestionId::new("q1"), Decision::AllowAlways, 10)
        .unwrap();
    let answered = store.get_question(&QuestionId::new("q1")).unwrap().unwrap();
    assert_eq!(answered.question.decision, Some(Decision::AllowAlways));
    assert_eq!(answered.answered_at_secs, Some(10));
    assert!(store.list_open_questions(None).unwrap().is_empty());
}

// --- Usage, runs, audit ----------------------------------------------------

#[test]
fn usage_inserts_and_totals_query() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("b1"), 1).unwrap();
    store.put_bot(&engineer_bot("b2"), 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b1"),
        status: WorkStatus::Done,
    };
    store.start_work(&work, 2).unwrap();
    store
        .set_work_status(&work.id, WorkStatus::Done, 3)
        .unwrap();

    let insert = |bot: &str, work: Option<WorkId>, usage: Usage, at: u64| {
        store
            .insert_usage(&UsageEntry {
                id: None,
                bot: BotId::new(bot),
                work,
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cost_micros: usage.cost_micros,
                at_secs: at,
            })
            .unwrap()
    };
    insert(
        "b1",
        Some(WorkId::new("w1")),
        Usage {
            input_tokens: 100,
            output_tokens: 50,
            cost_micros: 2_000,
        },
        100,
    );
    insert(
        "b1",
        None,
        Usage {
            input_tokens: 10,
            output_tokens: 5,
            cost_micros: 100,
        },
        200,
    );
    insert(
        "b2",
        None,
        Usage {
            input_tokens: 1_000,
            output_tokens: 500,
            cost_micros: 20_000,
        },
        300,
    );

    let all = store.usage_totals(None, None, None).unwrap();
    assert_eq!(
        all,
        Usage {
            input_tokens: 1_110,
            output_tokens: 555,
            cost_micros: 22_100,
        }
    );
    let b1 = store
        .usage_totals(Some(&BotId::new("b1")), None, None)
        .unwrap();
    assert_eq!(
        b1,
        Usage {
            input_tokens: 110,
            output_tokens: 55,
            cost_micros: 2_100,
        }
    );
    let window = store.usage_totals(None, Some(150), Some(250)).unwrap();
    assert_eq!(
        window,
        Usage {
            input_tokens: 10,
            output_tokens: 5,
            cost_micros: 100,
        }
    );

    let rows = store
        .list_usage(Some(&BotId::new("b1")), None, None)
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].work, Some(WorkId::new("w1")));
    assert_eq!(rows[0].at_secs, 100);
}

#[test]
fn runs_record_the_usage_of_each_run() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    let work = Work {
        id: WorkId::new("w1"),
        bot: bot.id.clone(),
        status: WorkStatus::Done,
    };
    store.start_work(&work, 2).unwrap();
    store
        .set_work_status(&work.id, WorkStatus::Done, 3)
        .unwrap();

    store
        .insert_run(&RunRecord {
            id: None,
            bot: bot.id.clone(),
            work: Some(WorkId::new("w1")),
            usage: Usage {
                input_tokens: 100,
                output_tokens: 50,
                cost_micros: 2_000,
            },
            started_at_secs: 10,
            finished_at_secs: Some(20),
            origin: Some("chat".to_string()),
            model: Some("nan/large".to_string()),
        })
        .unwrap();
    store
        .insert_run(&RunRecord {
            id: None,
            bot: bot.id.clone(),
            work: None,
            usage: Usage::default(),
            started_at_secs: 30,
            finished_at_secs: None,
            origin: Some("routine".to_string()),
            model: None,
        })
        .unwrap();

    let rows = store.list_runs(Some(&bot.id)).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, Some(1));
    assert_eq!(rows[0].work, Some(WorkId::new("w1")));
    assert_eq!(rows[0].finished_at_secs, Some(20));
    assert_eq!(rows[0].origin.as_deref(), Some("chat"));
    assert_eq!(rows[0].model.as_deref(), Some("nan/large"));
    assert_eq!(rows[1].finished_at_secs, None);
    assert_eq!(rows[1].usage, Usage::default());
    assert_eq!(rows[1].origin.as_deref(), Some("routine"));
    assert_eq!(rows[1].model, None);

    // The recent-runs listing joins the work status for the outcome
    // (newest first, capped).
    let recent = store.list_recent_runs(10).unwrap();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0].run.id, Some(2));
    assert_eq!(recent[0].work_status, None);
    assert_eq!(recent[1].run.id, Some(1));
    assert_eq!(recent[1].work_status, Some(WorkStatus::Done));
    let recent = store.list_recent_runs(1).unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].run.id, Some(2));
}

#[test]
fn audit_inserts_and_reads_back() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    let bot = engineer_bot("b1");
    store.put_bot(&bot, 1).unwrap();
    store
        .insert_audit(&AuditRecord {
            id: None,
            at_secs: 5,
            bot: bot.id.clone(),
            what: "exec echo hi".to_string(),
            computer: Some("local".to_string()),
            outcome: AuditOutcome::Ok,
        })
        .unwrap();
    store
        .insert_audit(&AuditRecord {
            id: None,
            at_secs: 6,
            bot: bot.id.clone(),
            what: "fs write /tmp/x".to_string(),
            computer: None,
            outcome: AuditOutcome::Error,
        })
        .unwrap();

    let rows = store.list_audit(None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].outcome, AuditOutcome::Ok);
    assert_eq!(rows[0].computer, Some("local".to_string()));
    assert_eq!(rows[1].outcome, AuditOutcome::Error);
    assert_eq!(rows[1].computer, None);

    // Stored exactly as the audit log needs it: "ok" / "error".
    let conn = rusqlite::Connection::open(scratch.0.join("chepi.db")).unwrap();
    let outcome: String = conn
        .query_row("SELECT outcome FROM audit_log WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(outcome, "ok");
}

// --- Caterva bus (v2 S5) ---------------------------------------------------

/// One bus message as the daemon records it.
fn bus_entry(from: &str, to: &str, thread: &str, depth: u32, at: u64) -> BusEntry {
    BusEntry {
        from_bot: BotId::new(from),
        to_bot: BotId::new(to),
        text: format!("{from} asks {to}"),
        thread: thread.to_string(),
        depth,
        at_secs: at,
    }
}

#[test]
fn bus_messages_round_trip_with_thread_depth_and_time() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("a"), 1).unwrap();
    store.put_bot(&engineer_bot("b"), 1).unwrap();

    let id = store
        .insert_bus_message(&bus_entry("a", "b", "t-1", 1, 100))
        .unwrap();
    assert!(id > 0);

    let rows = store.list_bus_messages(None).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].from_bot, BotId::new("a"));
    assert_eq!(rows[0].to_bot, BotId::new("b"));
    assert_eq!(rows[0].text, "a asks b");
    assert_eq!(rows[0].thread, "t-1");
    assert_eq!(rows[0].depth, 1);
    assert_eq!(rows[0].at_secs, 100);

    // A thread filter narrows; another thread is empty.
    assert_eq!(store.list_bus_messages(Some("t-1")).unwrap().len(), 1);
    assert_eq!(store.list_bus_messages(Some("t-2")).unwrap().len(), 0);
}

#[test]
fn bus_measurements_count_chain_depth_turns_pair_and_hourly_sends() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    for id in ["a", "b"] {
        store.put_bot(&engineer_bot(id), 1).unwrap();
    }

    // Thread t-1: a→b opens the chain at depth 1, b→a replies at depth 2
    // (its parent's depth + 1), a→b answers at depth 3.
    store
        .insert_bus_message(&bus_entry("a", "b", "t-1", 1, 3600))
        .unwrap();
    store
        .insert_bus_message(&bus_entry("b", "a", "t-1", 2, 3700))
        .unwrap();
    store
        .insert_bus_message(&bus_entry("a", "b", "t-1", 3, 3800))
        .unwrap();

    // Chain depth of a thread: the depth of its deepest message; an empty
    // thread has depth 0.
    assert_eq!(store.bus_thread_depth("t-1").unwrap(), 3);
    assert_eq!(store.bus_thread_depth("t-none").unwrap(), 0);
    // Turns in a thread: the count of its messages.
    assert_eq!(store.bus_thread_turns("t-1").unwrap(), 3);
    assert_eq!(store.bus_thread_turns("t-none").unwrap(), 0);

    // The current clock hour ends at now = 4000 (it began at 3600).
    let now = 4000;
    // Pair rate counts messages the pair exchanged, either direction
    // (§5: "messages exchanged by this pair in the current window").
    assert_eq!(
        store
            .bus_pair_messages(&BotId::new("a"), &BotId::new("b"), now)
            .unwrap(),
        3
    );
    assert_eq!(
        store
            .bus_pair_messages(&BotId::new("b"), &BotId::new("a"), now)
            .unwrap(),
        3
    );
    // The hourly cap counts what each bot sent.
    assert_eq!(
        store.bus_bot_hour_messages(&BotId::new("a"), now).unwrap(),
        2
    );
    assert_eq!(
        store.bus_bot_hour_messages(&BotId::new("b"), now).unwrap(),
        1
    );

    // Rows outside the current hour do not count: one second before the
    // hour began, and one after `now` (the clock has not reached it yet).
    store
        .insert_bus_message(&bus_entry("a", "b", "t-2", 1, 3599))
        .unwrap();
    store
        .insert_bus_message(&bus_entry("a", "b", "t-3", 1, 5000))
        .unwrap();
    assert_eq!(
        store
            .bus_pair_messages(&BotId::new("a"), &BotId::new("b"), now)
            .unwrap(),
        3
    );
    assert_eq!(
        store.bus_bot_hour_messages(&BotId::new("a"), now).unwrap(),
        2
    );
}

#[test]
fn a_busy_database_waits_for_the_write_lock_instead_of_failing_at_once() {
    let scratch = Scratch::new();
    let db = scratch.0.join("chepi.db");
    let store = Store::open(StoreConfig {
        db_path: db.clone(),
        state_dir: scratch.0.clone(),
    })
    .unwrap();
    // A second connection holds the write lock: the store's connection
    // must wait (busy_timeout) rather than error with `database is
    // locked` at once.
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.pragma_update(None, "journal_mode", "WAL").unwrap();
    holder.execute("BEGIN IMMEDIATE", []).unwrap();
    let outcome = store.ping();
    assert!(
        outcome.is_ok(),
        "the busy handler must wait for the lock: {outcome:?}"
    );
    holder.execute("ROLLBACK", []).unwrap();
}

#[test]
fn a_second_exclusive_start_for_a_running_bot_rolls_back_completely() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("b1"), 1).unwrap();

    // First start commits: work row, timeline row, chat row.
    let first = Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b1"),
        status: WorkStatus::Running,
    };
    let chat_id = ChatSessionId::new("chat-b1");
    let message = MessageRecord {
        id: None,
        bot: BotId::new("b1"),
        chat: Some(chat_id.clone()),
        origin: MessageOrigin::Chat,
        work: Some(WorkId::new("w1")),
        role: MessageRole::User,
        text: "hi".to_string(),
        usage: Default::default(),
        at_secs: 100,
    };
    let chat = store
        .start_work_exclusive(&first, Some(&chat_id), &message, 100)
        .unwrap();
    assert!(chat.is_some(), "a chat origin returns the session");
    assert_eq!(store.list_works(None).unwrap().len(), 1);
    assert_eq!(store.list_messages(None).unwrap().len(), 1);

    // Second start for the same bot while the first is Running: rejected
    // and fully rolled back — no work, no timeline row, no chat mutation.
    let second = Work {
        id: WorkId::new("w2"),
        bot: BotId::new("b1"),
        status: WorkStatus::Running,
    };
    let message_two = MessageRecord {
        id: None,
        bot: BotId::new("b1"),
        chat: Some(chat_id.clone()),
        origin: MessageOrigin::Chat,
        work: Some(WorkId::new("w2")),
        role: MessageRole::User,
        text: "again".to_string(),
        usage: Default::default(),
        at_secs: 200,
    };
    let busy = store
        .start_work_exclusive(&second, Some(&chat_id), &message_two, 200)
        .expect_err("a bot with a running work cannot start another");
    match busy {
        StartWorkError::BotBusy(bot) => assert_eq!(bot, BotId::new("b1")),
        other => panic!("expected BotBusy, got: {other}"),
    }
    assert_eq!(store.list_works(None).unwrap().len(), 1, "no second work");
    assert_eq!(
        store.list_messages(None).unwrap().len(),
        1,
        "the rejected start leaves no timeline row"
    );
    // The rejected start must not have reset the chat's turns.
    let turns = store.get_chat(&chat_id).unwrap().unwrap().turns;
    assert_eq!(turns, 0);

    // A start for ANOTHER bot still goes through.
    store.put_bot(&engineer_bot("b2"), 1).unwrap();
    let third = Work {
        id: WorkId::new("w3"),
        bot: BotId::new("b2"),
        status: WorkStatus::Running,
    };
    let message_three = MessageRecord {
        id: None,
        bot: BotId::new("b2"),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(WorkId::new("w3")),
        role: MessageRole::User,
        text: "routine".to_string(),
        usage: Default::default(),
        at_secs: 300,
    };
    store
        .start_work_exclusive(&third, None, &message_three, 300)
        .unwrap();
    assert_eq!(store.list_works(None).unwrap().len(), 2);
}

#[test]
fn a_busy_target_rolls_the_bus_row_back() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("a"), 1).unwrap();
    store.put_bot(&engineer_bot("b"), 1).unwrap();
    // The target already has a running work.
    let running = Work {
        id: WorkId::new("w-b"),
        bot: BotId::new("b"),
        status: WorkStatus::Running,
    };
    store.start_work(&running, 100).unwrap();

    let work = Work {
        id: WorkId::new("w2"),
        bot: BotId::new("b"),
        status: WorkStatus::Running,
    };
    let entry = BusEntry {
        from_bot: BotId::new("a"),
        to_bot: BotId::new("b"),
        text: "hello".to_string(),
        thread: "t1".to_string(),
        depth: 1,
        at_secs: 200,
    };
    let message = MessageRecord {
        id: None,
        bot: BotId::new("b"),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(WorkId::new("w2")),
        role: MessageRole::User,
        text: "hello".to_string(),
        usage: Default::default(),
        at_secs: 200,
    };
    let error = store
        .deliver_bus_message(
            &work,
            &entry,
            &message,
            &BotId::new("a"),
            &BotId::new("b"),
            200,
        )
        .expect_err("a busy target must refuse the delivery");
    assert!(matches!(error, BusDeliveryError::Busy), "got: {error}");
    // Rolled back completely: no bus row, no second work, no timeline row.
    assert!(store.list_bus_messages(None).unwrap().is_empty());
    assert_eq!(store.list_works(None).unwrap().len(), 1);
    assert!(store.list_messages(None).unwrap().is_empty());
}

#[test]
fn a_guard_denial_rolls_the_bus_row_back() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("a"), 1).unwrap();
    store.put_bot(&engineer_bot("b"), 1).unwrap();

    let work = Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b"),
        status: WorkStatus::Running,
    };
    // Depth 3 hits the chain-depth limit (max 3).
    let entry = BusEntry {
        from_bot: BotId::new("a"),
        to_bot: BotId::new("b"),
        text: "too deep".to_string(),
        thread: "t1".to_string(),
        depth: 3,
        at_secs: 100,
    };
    let message = MessageRecord {
        id: None,
        bot: BotId::new("b"),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(WorkId::new("w1")),
        role: MessageRole::User,
        text: "too deep".to_string(),
        usage: Default::default(),
        at_secs: 100,
    };
    let error = store
        .deliver_bus_message(
            &work,
            &entry,
            &message,
            &BotId::new("a"),
            &BotId::new("b"),
            100,
        )
        .expect_err("the chain-depth guard must refuse depth 3");
    assert!(
        matches!(
            &error,
            BusDeliveryError::Guard(guards::BusDenial::ChainDepth { depth: 3, .. })
        ),
        "got: {error}"
    );
    assert!(store.list_bus_messages(None).unwrap().is_empty());
    assert!(store.list_works(None).unwrap().is_empty());
    assert!(store.list_messages(None).unwrap().is_empty());
}

#[test]
fn an_allowed_delivery_lands_the_bus_row_and_the_target_work() {
    let scratch = Scratch::new();
    let store = open(&scratch);
    store.put_bot(&engineer_bot("a"), 1).unwrap();
    store.put_bot(&engineer_bot("b"), 1).unwrap();

    let work = Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b"),
        status: WorkStatus::Running,
    };
    let entry = BusEntry {
        from_bot: BotId::new("a"),
        to_bot: BotId::new("b"),
        text: "hello".to_string(),
        thread: "t1".to_string(),
        depth: 1,
        at_secs: 100,
    };
    let message = MessageRecord {
        id: None,
        bot: BotId::new("b"),
        chat: None,
        origin: MessageOrigin::Work,
        work: Some(WorkId::new("w1")),
        role: MessageRole::User,
        text: "hello".to_string(),
        usage: Default::default(),
        at_secs: 100,
    };
    store
        .deliver_bus_message(
            &work,
            &entry,
            &message,
            &BotId::new("a"),
            &BotId::new("b"),
            100,
        )
        .unwrap();
    assert_eq!(store.list_bus_messages(None).unwrap().len(), 1);
    assert_eq!(store.list_works(None).unwrap().len(), 1);
    assert_eq!(store.list_messages(None).unwrap().len(), 1);
    // The work's user row carries the delivered text.
    assert_eq!(
        store.first_work_message_text(&WorkId::new("w1")).unwrap(),
        Some("hello".to_string())
    );
}
