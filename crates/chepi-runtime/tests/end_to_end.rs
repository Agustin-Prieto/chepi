//! T7 — end-to-end over the bindings (S1): a scripted `MockModel` asks for
//! the `exec` tool, the bot's `ask` policy raises a chepi Question, the
//! human allows it, the tool runs through the `Computer` port, and the
//! result, the audit entry and the chepi events are all asserted. No
//! network, no LLM.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use strands::models::Model;
use strands::testing::{MockModel, MockTurn};
use strands::types::{ContentBlock, ToolUseBlock};

use chepi_core::domain::{
    AuditOutcome, Bot, ComputerSpec, Decision, PermissionPolicy, RuntimeKind, ToolBinding, Work,
    WorkStatus,
};
use chepi_core::ids::{BotId, WorkId};
use chepi_port::computer::ExecOutcome;
use chepi_port::events::RuntimeEvent;
use chepi_port::fakes::FakeComputer;

use chepi_runtime::{RuntimeDeps, StrandsRuntime};

fn bot() -> Bot {
    Bot {
        id: BotId::new("b1"),
        name: "Engineer".to_string(),
        color: "#7c5cff".to_string(),
        instructions: "You run commands when asked.".to_string(),
        enabled: true,
        brain: None,
        runtime: RuntimeKind::Chepi,
        computer: Some(ComputerSpec::Local {
            path: PathBuf::from("/bots/b1"),
        }),
        tools: vec![
            ToolBinding {
                tool: "fs_write".to_string(),
                policy: PermissionPolicy::Auto,
            },
            ToolBinding {
                tool: "exec".to_string(),
                policy: PermissionPolicy::Ask,
            },
        ],
    }
}

fn scripted_model() -> MockModel {
    MockModel::from_turns([
        MockTurn::content([ContentBlock::ToolUse(ToolUseBlock::new(
            "exec",
            "t-1",
            serde_json::json!({"command": ["echo", "hello-cheypi"]}),
        ))]),
        MockTurn::text("all done"),
    ])
}

fn work() -> Work {
    Work {
        id: WorkId::new("w1"),
        bot: BotId::new("b1"),
        status: WorkStatus::Running,
    }
}

/// Waits until `predicate` holds, or fails after a bounded number of polls:
/// a loop that never suspends must fail the test, not hang it.
async fn wait_until(predicate: impl Fn() -> bool) {
    for _ in 0..2000 {
        if predicate() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    panic!("the awaited condition never held");
}

#[tokio::test]
async fn ask_allow_runs_the_tool_and_records_everything() {
    // The computer: what the tool actually runs against.
    let mut computer = FakeComputer::new();
    computer.set_exec_outcome(ExecOutcome {
        exit_code: 0,
        stdout: "hello-cheypi\n".to_string(),
        stderr: String::new(),
    });
    let computer = Arc::new(computer);

    // The human's answer channel.
    let (decisions_tx, decisions_rx) = tokio::sync::mpsc::unbounded_channel::<Decision>();

    // Sinks the test observes.
    let events = Arc::new(Mutex::new(Vec::<RuntimeEvent>::new()));
    let audit = Arc::new(Mutex::new(Vec::new()));
    let questions = Arc::new(Mutex::new(Vec::new()));

    let model = scripted_model();
    let mut deps = RuntimeDeps::new(
        computer.clone(),
        Arc::new(tokio::sync::Mutex::new(decisions_rx)),
        Arc::new(move |_| Ok(Arc::new(model.clone()) as Arc<dyn Model>)),
    );
    deps.now_secs = Arc::new(|| 42);
    {
        let events = Arc::clone(&events);
        deps.events = Arc::new(move |event| events.lock().unwrap().push(event));
    }
    {
        let audit = Arc::clone(&audit);
        deps.audit = Arc::new(move |entry| audit.lock().unwrap().push(entry));
    }
    {
        let questions = Arc::clone(&questions);
        deps.questions = Arc::new(move |question| questions.lock().unwrap().push(question));
    }

    let runtime = StrandsRuntime::new(bot(), deps);
    let runtime = Arc::new(runtime);
    let run_work = work();
    let task = tokio::spawn(async move {
        Arc::clone(&runtime)
            .execute(&run_work, "run echo for me")
            .await
    });

    // The loop suspends on the question.
    wait_until(|| !questions.lock().unwrap().is_empty()).await;
    let question = questions.lock().unwrap()[0].clone();
    assert_eq!(question.tool, "exec");
    assert_eq!(question.bot, BotId::new("b1"));
    assert_eq!(question.work, Some(WorkId::new("w1")));
    assert!(
        question.prompt.contains("Approve \"exec\""),
        "{}",
        question.prompt
    );
    assert!(
        question.prompt.contains("hello-cheypi"),
        "{}",
        question.prompt
    );
    assert_eq!(question.decision, None);
    assert!(
        computer.commands().is_empty(),
        "nothing ran before the decision"
    );
    assert!(
        audit.lock().unwrap().is_empty(),
        "nothing audited before the decision"
    );

    // The human allows; the loop resumes.
    decisions_tx.send(Decision::AllowOnce).unwrap();
    let result = task.await.unwrap().unwrap();
    assert_eq!(result, "all done");

    // The tool ran through the Computer port, exactly once.
    assert_eq!(
        computer.commands(),
        vec![vec!["echo".to_string(), "hello-cheypi".to_string()]]
    );

    // The execution is audited: what, computer, outcome.
    let audit = audit.lock().unwrap().clone();
    assert_eq!(audit.len(), 1, "audit: {audit:?}");
    let entry = &audit[0];
    assert_eq!(entry.bot, BotId::new("b1"));
    assert_eq!(entry.at_secs, 42);
    assert_eq!(entry.computer.as_deref(), Some("local:/bots/b1"));
    assert_eq!(entry.outcome, AuditOutcome::Ok);
    assert!(entry.what.starts_with("exec "), "what: {}", entry.what);

    // One question, answered by the human outside the domain object.
    let questions = questions.lock().unwrap();
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].decision, None);

    // The chepi events, in loop order: the question, the tool call, the
    // streamed reply, the finish.
    let events = events.lock().unwrap().clone();
    assert_eq!(
        events,
        vec![
            RuntimeEvent::QuestionCreated {
                id: question.id.as_str().to_string(),
                tool: "exec".to_string(),
                prompt: question.prompt.clone(),
            },
            RuntimeEvent::ToolStarted {
                name: "exec".to_string(),
                id: "t-1".to_string(),
            },
            RuntimeEvent::ToolFinished {
                name: "exec".to_string(),
                id: "t-1".to_string(),
                ok: true,
            },
            RuntimeEvent::MessageDelta {
                text: "all done".to_string(),
            },
            RuntimeEvent::WorkFinished {
                result: "all done".to_string(),
            },
        ]
    );
}
