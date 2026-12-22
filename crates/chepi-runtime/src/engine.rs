//! Bot → strands `Agent` (design §6 engine.rs): the system prompt comes
//! from the persona (name + instructions), the tools are exactly the bot's
//! bound tools, and the model comes from the injected seam (`MockModel` in
//! tests, real Models from step 3).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use strands::context_manager::ContextManagerStrategy;
use strands::{Agent, ToolSource};

use chepi_core::domain::{Bot, RuntimeKind, Work};
use chepi_port::computer::Computer;
use chepi_port::runtime::RuntimeError;

use crate::audit;
use crate::permissions::PermissionGate;
use crate::tools::{BusTools, ComputerTools};
use crate::{
    AuditSink, BusRequest, BusSink, Clock, DecisionSource, EventSink, ModelSeam, QuestionSink,
};

/// How a run's conversation persists (design §6 session.rs): a session id
/// over a storage backend, restored by the next run with the same id. The
/// daemon passes the chat's id (`chat-<bot>`) or a work's own id over a
/// chepi-store-backed storage; tests inject a [`crate::session::MapStorage`].
#[derive(Clone)]
pub struct SessionPersistence {
    /// The session id the conversation is saved under (`^[a-z0-9_-]+$`).
    pub id: String,
    /// Where the conversation snapshots live.
    pub storage: Arc<dyn strands::storage::Storage>,
}

/// Everything the bindings need besides the bot itself. The sinks are plain
/// callbacks: tests collect into `Vec`s, the daemon forwards into channels.
#[derive(Clone)]
pub struct RuntimeDeps {
    /// The computer the bot's tools execute on.
    pub computer: Arc<dyn Computer>,
    /// Progress events, in order.
    pub events: EventSink,
    /// The audit log.
    pub audit: AuditSink,
    /// Permission questions for the human.
    pub questions: QuestionSink,
    /// The human's decisions, in order.
    pub decisions: DecisionSource,
    /// Clock for audit timestamps (the core has none).
    pub now_secs: Clock,
    /// The model seam: the bot's brain as a strands Model.
    pub model: ModelSeam,
    /// The bot-to-bot bus (v2): where `send_to_bot` delivers. The default
    /// refuses — a run with no bus handler wired cannot message a peer.
    pub bus: BusSink,
    /// When set, the run's conversation persists and resumes under the
    /// session id; unset, every run starts fresh.
    pub session: Option<SessionPersistence>,
}

impl RuntimeDeps {
    /// Deps with no-op sinks and the real clock; override the fields the
    /// caller observes.
    pub fn new(computer: Arc<dyn Computer>, decisions: DecisionSource, model: ModelSeam) -> Self {
        Self {
            computer,
            events: Arc::new(|_| {}),
            audit: Arc::new(|_| {}),
            questions: Arc::new(|_| {}),
            decisions,
            now_secs: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|since| since.as_secs())
                    .unwrap_or(0)
            }),
            model,
            bus: Arc::new(|request: BusRequest| {
                Err(format!(
                    "send_to_bot is not wired on this run: no bus handler to deliver to \"{}\"",
                    request.to
                ))
            }),
            session: None,
        }
    }
}

/// The agent's system prompt: the persona (name + instructions).
pub fn system_prompt(bot: &Bot) -> String {
    if bot.instructions.is_empty() {
        format!("You are {}.", bot.name)
    } else {
        format!("You are {}.\n\n{}", bot.name, bot.instructions)
    }
}

/// Builds the strands `Agent` for one run of `work` on `bot`: persona
/// prompt, the bot's enabled tools over its computer, the permission gate,
/// the audit hook and the model from the seam.
///
/// Only `RuntimeKind::Chepi` runs here; a delegated runtime is a later
/// build step (design §10).
pub fn build_agent(bot: &Bot, deps: &RuntimeDeps, work: &Work) -> strands::Result<Agent> {
    if let RuntimeKind::Delegated(connection) = &bot.runtime {
        return Err(strands::Error::other(format!(
            "bot \"{}\" delegates to runtime connection \"{}\": a later build step",
            bot.id, connection
        )));
    }
    let model = (deps.model)(bot)?;
    let gate = PermissionGate::new(
        bot,
        Some(&work.id),
        deps.questions.clone(),
        deps.events.clone(),
        deps.decisions.clone(),
    );
    // Context compaction (design §6: conversation/context managers map to
    // compaction): the Auto preset truncates oversized tool results and
    // summarizes near the context window instead of overflowing.
    let builder = Agent::builder()
        .model(model)
        .system_prompt(system_prompt(bot))
        .name(&bot.name)
        .printer(false)
        .tools(enabled_tools(bot, deps))
        .intervention(gate)
        .context_manager(ContextManagerStrategy::Auto);
    let mut agent = match &deps.session {
        Some(session) => {
            let manager =
                crate::session::session_manager(Arc::clone(&session.storage), &session.id)?;
            builder
                .session_manager(manager)
                .storage(Arc::clone(&session.storage))
                .build()?
        }
        None => builder.build()?,
    };
    audit::install(&mut agent, bot, deps.now_secs.clone(), deps.audit.clone());
    Ok(agent)
}

/// The bot's bound tools, in binding order, each over the bot's computer
/// (the bus tools reach the injected sink instead — `send_to_bot` is a
/// Conversation tool not bound to the Computer, design §6). Deny-bound
/// tools stay registered: the gate blocks them with a reason the model
/// sees (design §3: the UI shows every tool with its policy).
fn enabled_tools(bot: &Bot, deps: &RuntimeDeps) -> Vec<ToolSource> {
    let tools = Arc::new(ComputerTools::new(deps.computer.clone()));
    let bus_tools = Arc::new(BusTools::new(deps.bus.clone()));
    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    for binding in &bot.tools {
        if !seen.insert(binding.tool.clone()) {
            continue;
        }
        let source = match binding.tool.as_str() {
            "fs_read" => ToolSource::from(tools.fs_read_tool()),
            "fs_write" => ToolSource::from(tools.fs_write_tool()),
            "fs_list" => ToolSource::from(tools.fs_list_tool()),
            "exec" => ToolSource::from(tools.exec_tool()),
            "send_to_bot" => ToolSource::from(bus_tools.send_to_bot_tool()),
            _ => continue,
        };
        sources.push(source);
    }
    sources
}

/// The chepi runtime for one bot: builds a strands `Agent` per run and maps
/// the loop onto chepi events, questions and audit entries.
///
/// This is not an impl of `chepi_port::AgentRuntime`: that port is sync,
/// while this loop is async and suspends on permission questions — see the
/// crate docs for why.
#[derive(Clone)]
pub struct StrandsRuntime {
    bot: Bot,
    deps: RuntimeDeps,
}

impl StrandsRuntime {
    pub fn new(bot: Bot, deps: RuntimeDeps) -> Self {
        Self { bot, deps }
    }

    /// Runs one agent turn for `work`, streaming progress through the deps'
    /// event sink and returning the final result text.
    pub async fn execute(&self, work: &Work, prompt: &str) -> Result<String, RuntimeError> {
        let mut agent = build_agent(&self.bot, &self.deps, work).map_err(|error| RuntimeError {
            message: error.to_string(),
        })?;
        let mut stream = agent.stream(prompt);
        while let Some(item) = futures::StreamExt::next(&mut stream).await {
            let event = item.map_err(|error| RuntimeError {
                message: error.to_string(),
            })?;
            if let Some(chepi_event) = crate::stream::map_event(&event) {
                (self.deps.events)(chepi_event);
            }
        }
        let result = stream
            .into_result()
            .ok_or_else(|| RuntimeError {
                message: "agent stream ended without a result".to_string(),
            })?
            .to_string();
        agent.shutdown().await.map_err(|error| RuntimeError {
            message: error.to_string(),
        })?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use strands::models::Model;
    use strands::testing::{MockModel, MockTurn};

    use chepi_core::domain::{Decision, PermissionPolicy, Question, ToolBinding};
    use chepi_core::ids::{BotId, ConnectionId, WorkId};
    use chepi_port::computer::Computer;
    use chepi_port::fakes::FakeComputer;

    use super::*;

    fn bot(tools: &[(&str, PermissionPolicy)]) -> Bot {
        Bot {
            id: BotId::new("b1"),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: "You write careful code.".to_string(),
            enabled: true,
            brain: None,
            runtime: RuntimeKind::Chepi,
            computer: None,
            tools: tools
                .iter()
                .map(|(tool, policy)| ToolBinding {
                    tool: tool.to_string(),
                    policy: *policy,
                })
                .collect(),
        }
    }

    fn mock_seam(model: MockModel) -> ModelSeam {
        Arc::new(move |_| Ok(Arc::new(model.clone()) as Arc<dyn Model>))
    }

    fn work() -> Work {
        Work {
            id: WorkId::new("w1"),
            bot: BotId::new("b1"),
            status: chepi_core::domain::WorkStatus::Running,
        }
    }

    fn deps(computer: Arc<dyn Computer>, model: MockModel) -> RuntimeDeps {
        let (_, decisions_rx) = tokio::sync::mpsc::unbounded_channel();
        RuntimeDeps::new(
            computer,
            Arc::new(tokio::sync::Mutex::new(decisions_rx)),
            mock_seam(model),
        )
    }

    #[test]
    fn the_system_prompt_carries_the_persona() {
        let prompt = system_prompt(&bot(&[]));
        assert_eq!(prompt, "You are Engineer.\n\nYou write careful code.");
        let mut no_instructions = bot(&[]);
        no_instructions.instructions = String::new();
        assert_eq!(system_prompt(&no_instructions), "You are Engineer.");
    }

    #[tokio::test]
    async fn the_agent_registers_only_the_bots_tools() {
        let agent = build_agent(
            &bot(&[
                ("fs_write", PermissionPolicy::Auto),
                ("exec", PermissionPolicy::Ask),
                ("not_a_chepi_tool", PermissionPolicy::Auto),
            ]),
            &deps(Arc::new(FakeComputer::new()), MockModel::new()),
            &work(),
        )
        .unwrap();
        let mut names: Vec<String> = agent
            .tools()
            .into_iter()
            .map(|tool| tool.name().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["exec".to_string(), "fs_write".to_string()]);
    }

    #[tokio::test]
    async fn the_model_and_prompt_reach_the_model_request() {
        let model = MockModel::new().with_turn("hi");
        let mut agent = build_agent(
            &bot(&[]),
            &deps(Arc::new(FakeComputer::new()), model.clone()),
            &work(),
        )
        .unwrap();
        let result = agent.invoke("hello").await.unwrap();
        assert_eq!(result.to_string(), "hi");

        let request = &model.requests()[0];
        assert_eq!(
            request.system_prompt,
            Some(strands::types::SystemPrompt::Text(
                "You are Engineer.\n\nYou write careful code.".to_string()
            ))
        );
        assert_eq!(request.messages.len(), 1);
        agent.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_delegated_runtime_is_rejected_in_this_step() {
        let mut delegated = bot(&[]);
        delegated.runtime = RuntimeKind::Delegated(ConnectionId::new("relay-x"));
        let error = build_agent(
            &delegated,
            &deps(Arc::new(FakeComputer::new()), MockModel::new()),
            &work(),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("delegates to runtime connection")
        );
    }

    /// A `send_to_bot` binding with the `ask` policy raises a Question
    /// before the bus sink is called, like any bound tool (S3).
    #[tokio::test]
    async fn a_send_to_bot_binding_with_ask_policy_raises_a_question_first() {
        use std::sync::Mutex;

        use strands::types::{ContentBlock, ToolUseBlock};

        use crate::permissions::PermissionGate;
        use crate::{BusAck, BusRequest, BusSink};

        let calls = Arc::new(Mutex::new(Vec::<BusRequest>::new()));
        let sink: BusSink = {
            let calls = Arc::clone(&calls);
            Arc::new(move |request: BusRequest| {
                calls.lock().unwrap().push(request.clone());
                Ok(BusAck {
                    delivered: true,
                    detail: format!("delivered to \"{}\"", request.to),
                })
            })
        };
        let questions = Arc::new(Mutex::new(Vec::<Question>::new()));
        let (decisions_tx, decisions_rx) = tokio::sync::mpsc::unbounded_channel::<Decision>();
        let questions_sink: crate::QuestionSink = {
            let questions = Arc::clone(&questions);
            Arc::new(move |question| questions.lock().unwrap().push(question))
        };
        let gate = PermissionGate::new(
            &bot(&[("send_to_bot", PermissionPolicy::Ask)]),
            Some(&work().id),
            questions_sink,
            Arc::new(|_| {}),
            Arc::new(tokio::sync::Mutex::new(decisions_rx)),
        );
        let bus_tools = Arc::new(BusTools::new(sink));
        let mut agent = Agent::builder()
            .model(MockModel::from_turns([
                MockTurn::content([ContentBlock::ToolUse(ToolUseBlock::new(
                    "send_to_bot",
                    "t-1",
                    serde_json::json!({"to": "reviewer", "text": "please review"}),
                ))]),
                MockTurn::text("sent it"),
            ]))
            .printer(false)
            .tools(vec![ToolSource::from(bus_tools.send_to_bot_tool())])
            .intervention(gate)
            .build()
            .unwrap();

        // The loop suspends on the question before anything is delivered.
        let task =
            tokio::spawn(async move { agent.invoke("hand it over").await.unwrap().to_string() });
        for _ in 0..2000 {
            if !questions.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        let question = questions.lock().unwrap()[0].clone();
        assert_eq!(question.tool, "send_to_bot");
        assert!(question.prompt.contains("reviewer"), "{}", question.prompt);
        assert!(
            calls.lock().unwrap().is_empty(),
            "nothing delivered before the decision"
        );

        // Allowing resumes the loop; the sink fires exactly once.
        decisions_tx.send(Decision::AllowOnce).unwrap();
        assert_eq!(task.await.unwrap(), "sent it");
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn execute_returns_the_final_result_text() {
        let runtime = StrandsRuntime::new(
            bot(&[("fs_write", PermissionPolicy::Auto)]),
            deps(
                Arc::new(FakeComputer::new()),
                MockModel::new().with_turn("the answer"),
            ),
        );
        let result = runtime.execute(&work(), "hello").await.unwrap();
        assert_eq!(result, "the answer");
    }

    // ── Session + context managers (v1.5, design §6 session.rs) ──

    use crate::session::MapStorage;
    use strands::storage::Storage;

    fn session_deps(
        computer: Arc<dyn Computer>,
        model: MockModel,
        session_id: &str,
        storage: Arc<dyn Storage>,
    ) -> RuntimeDeps {
        let mut deps = deps(computer, model);
        deps.session = Some(super::SessionPersistence {
            id: session_id.to_string(),
            storage,
        });
        deps
    }

    #[tokio::test]
    async fn the_agent_attaches_the_session_manager_the_deps_carry() {
        let storage: Arc<dyn Storage> = Arc::new(MapStorage::new());
        let agent = build_agent(
            &bot(&[]),
            &session_deps(
                Arc::new(FakeComputer::new()),
                MockModel::new(),
                "chat-b1",
                storage,
            ),
            &work(),
        )
        .unwrap();
        // The session persists: the manager carries the run's session id.
        let manager = agent.session_manager().expect("session manager attached");
        assert_eq!(manager.session_id(), "chat-b1");

        // Without a session the run is still a fresh conversation.
        let sessionless = build_agent(
            &bot(&[]),
            &deps(Arc::new(FakeComputer::new()), MockModel::new()),
            &work(),
        )
        .unwrap();
        assert!(sessionless.session_manager().is_none());
    }

    /// The Auto context manager truncates oversized tool results instead of
    /// dropping or overflowing: the second model call sees a preview with
    /// an archive reference, not the full 2,400-token output. The Auto
    /// preset's summarization needs a model call; its truncation half is
    /// deterministic and is what this pins (verified against strands 0.1.0:
    /// tool results over 1,500 tokens truncated to a 750-token preview).
    #[tokio::test]
    async fn an_oversized_tool_result_is_truncated_not_dropped() {
        let mut computer = FakeComputer::new();
        let head = "HEAD-SENTINEL ".to_string() + &"a".repeat(9_000) + "\n";
        let file = head + "TAIL-SENTINEL-kept-in-preview-but-not-verified\n";
        computer.seed_file("big.md", file.clone());
        let model = MockModel::from_turns([
            MockTurn::content([strands::types::ContentBlock::ToolUse(
                strands::types::ToolUseBlock::new(
                    "fs_read",
                    "t-1",
                    serde_json::json!({"path": "big.md"}),
                ),
            )]),
            MockTurn::text("done"),
        ]);
        let mut deps = deps(Arc::new(computer), model.clone());
        deps.session = None;
        let mut agent =
            build_agent(&bot(&[("fs_read", PermissionPolicy::Auto)]), &deps, &work()).unwrap();
        agent.invoke("read the big file").await.unwrap();

        let request = &model.requests()[1];
        let last = request.messages.last().unwrap();
        let text = last
            .content
            .iter()
            .find_map(|block| match block {
                strands::types::ContentBlock::ToolResult(result) => match &result.content[0] {
                    strands::types::ToolResultContent::Text(text) => Some(text.text.clone()),
                    other => panic!("unexpected content: {other:?}"),
                },
                _ => None,
            })
            .unwrap();
        // Compacted, not dropped: the preview keeps the head, names the
        // elision, and references the archive — far short of the file.
        assert!(text.contains("HEAD-SENTINEL"), "{text}");
        assert!(text.contains("chars elided"), "{text}");
        assert!(text.contains("[ref:"), "{text}");
        assert!(text.len() < file.len(), "{} < {}", text.len(), file.len());
        agent.shutdown().await.unwrap();
    }

    /// A chat session persists across two runs of the runtime: the second
    /// run's model call carries the first exchange (the conversation
    /// resumes instead of starting fresh).
    #[tokio::test]
    async fn a_session_restores_the_previous_conversation_across_runs() {
        let storage: Arc<dyn Storage> = Arc::new(MapStorage::new());
        let model = MockModel::new().with_turn("reply");
        let first = StrandsRuntime::new(
            bot(&[]),
            session_deps(
                Arc::new(FakeComputer::new()),
                model.clone(),
                "chat-b1",
                Arc::clone(&storage),
            ),
        );
        first.execute(&work(), "hello").await.unwrap();
        let second = StrandsRuntime::new(
            bot(&[]),
            session_deps(
                Arc::new(FakeComputer::new()),
                model.clone(),
                "chat-b1",
                storage,
            ),
        );
        second.execute(&work(), "more").await.unwrap();

        let request = &model.requests()[1];
        let texts: Vec<String> = request
            .messages
            .iter()
            .map(|message| message.text())
            .collect();
        assert_eq!(
            texts,
            vec!["hello".to_string(), "reply".to_string(), "more".to_string()]
        );
    }
}
