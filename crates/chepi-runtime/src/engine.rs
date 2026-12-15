//! Bot → strands `Agent` (design §6 engine.rs): the system prompt comes
//! from the persona (name + instructions), the tools are exactly the bot's
//! bound tools, and the model comes from the injected seam (`MockModel` in
//! tests, real Models from step 3).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use strands::{Agent, ToolSource};

use chepi_core::domain::{Bot, RuntimeKind, Work};
use chepi_port::computer::Computer;
use chepi_port::runtime::RuntimeError;

use crate::audit;
use crate::permissions::PermissionGate;
use crate::tools::ComputerTools;
use crate::{AuditSink, Clock, DecisionSource, EventSink, ModelSeam, QuestionSink};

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
    let mut agent = Agent::builder()
        .model(model)
        .system_prompt(system_prompt(bot))
        .name(&bot.name)
        .printer(false)
        .tools(enabled_tools(bot, &deps.computer))
        .intervention(gate)
        .build()?;
    audit::install(&mut agent, bot, deps.now_secs.clone(), deps.audit.clone());
    Ok(agent)
}

/// The bot's bound tools, in binding order, each over the bot's computer.
/// Deny-bound tools stay registered: the gate blocks them with a reason the
/// model sees (design §3: the UI shows every tool with its policy).
fn enabled_tools(bot: &Bot, computer: &Arc<dyn Computer>) -> Vec<ToolSource> {
    let tools = Arc::new(ComputerTools::new(computer.clone()));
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
        let mut agent =
            build_agent(&self.bot, &self.deps, work).map_err(|error| RuntimeError {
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
    use strands::testing::MockModel;

    use chepi_core::domain::{PermissionPolicy, ToolBinding};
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
        assert_eq!(
            prompt,
            "You are Engineer.\n\nYou write careful code."
        );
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
        let mut agent = build_agent(&bot(&[]), &deps(Arc::new(FakeComputer::new()), model.clone()), &work())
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
        let error = build_agent(&delegated, &deps(Arc::new(FakeComputer::new()), MockModel::new()), &work())
            .unwrap_err();
        assert!(error.to_string().contains("delegates to runtime connection"));
    }

    #[tokio::test]
    async fn execute_returns_the_final_result_text() {
        let runtime = StrandsRuntime::new(
            bot(&[("fs_write", PermissionPolicy::Auto)]),
            deps(Arc::new(FakeComputer::new()), MockModel::new().with_turn("the answer")),
        );
        let result = runtime.execute(&work(), "hello").await.unwrap();
        assert_eq!(result, "the answer");
    }
}
