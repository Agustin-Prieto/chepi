//! chepi per-tool permission policies (`auto|ask|deny`) → a strands
//! intervention handler (design §6 permissions.rs). `auto` runs, `deny`
//! blocks with a reason the model sees, `ask` enqueues a chepi Question —
//! carrying the tool's serialized input — and suspends until the human's
//! Decision arrives on the answer channel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value as JsonValue;
use strands::hooks::BeforeToolCallEvent;
use strands::interventions::{InterventionAction, InterventionHandler, InterventionResult};

use chepi_core::domain::{Bot, Decision, PermissionPolicy, Question};
use chepi_core::ids::{BotId, QuestionId, WorkId};
use chepi_port::events::RuntimeEvent;

use crate::{DecisionSource, EventSink, QuestionSink};

/// The permission gate of one bot: every tool call passes through its
/// per-tool policy.
pub struct PermissionGate {
    bot: BotId,
    work: Option<WorkId>,
    policies: HashMap<String, PermissionPolicy>,
    questions: QuestionSink,
    events: EventSink,
    decisions: DecisionSource,
    next_question: AtomicU64,
}

impl PermissionGate {
    pub fn new(
        bot: &Bot,
        work: Option<&WorkId>,
        questions: QuestionSink,
        events: EventSink,
        decisions: DecisionSource,
    ) -> Self {
        let policies = bot
            .tools
            .iter()
            .map(|binding| (binding.tool.clone(), binding.policy))
            .collect();
        Self {
            bot: bot.id.clone(),
            work: work.cloned(),
            policies,
            questions,
            events,
            decisions,
            next_question: AtomicU64::new(0),
        }
    }

    /// Enqueues the Question and suspends until a Decision arrives; a
    /// closed channel (the loop was dropped, or the human walked away)
    /// fails closed.
    async fn ask(&self, tool: &str, input: &JsonValue) -> InterventionResult<BeforeToolCallEvent> {
        let input = serde_json::to_string(input)?;
        let prompt = format!("Approve \"{tool}\"?\n  Input: {input}");
        let id = QuestionId::new(format!(
            "q-{}",
            self.next_question.fetch_add(1, Ordering::SeqCst)
        ));
        (self.questions)(Question {
            id: id.clone(),
            bot: self.bot.clone(),
            work: self.work.clone(),
            tool: tool.to_string(),
            prompt: prompt.clone(),
            input: Some(input.clone()),
            decision: None,
        });
        (self.events)(RuntimeEvent::QuestionCreated {
            id: id.as_str().to_string(),
            tool: tool.to_string(),
            prompt,
        });
        let decision = self.decisions.lock().await.recv().await;
        match decision {
            Some(Decision::AllowOnce | Decision::AllowAlways) => Ok(InterventionAction::proceed()),
            Some(Decision::Deny) => Ok(InterventionAction::deny(format!(
                "tool \"{tool}\" denied: the human rejected the request"
            ))),
            None => Ok(InterventionAction::deny(format!(
                "tool \"{tool}\" denied: no answer arrived"
            ))),
        }
    }
}

#[strands::async_trait]
impl InterventionHandler for PermissionGate {
    fn name(&self) -> &str {
        "chepi:permissions"
    }

    async fn before_tool_call(
        &self,
        event: &mut BeforeToolCallEvent,
    ) -> InterventionResult<BeforeToolCallEvent> {
        let tool = event.tool_use().name.clone();
        // A tool with no binding is not offered to the bot; reaching the gate
        // with no policy is a bug, so fail closed.
        let policy = self
            .policies
            .get(&tool)
            .copied()
            .unwrap_or(PermissionPolicy::Deny);
        match policy {
            PermissionPolicy::Auto => Ok(InterventionAction::proceed()),
            PermissionPolicy::Deny => Ok(InterventionAction::deny(format!(
                "tool \"{tool}\" is denied by this bot's permission policy"
            ))),
            PermissionPolicy::Ask => self.ask(&tool, &event.tool_use().input).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use strands::Agent;
    use strands::testing::{MockModel, MockTurn};
    use strands::types::ContentBlock;

    use chepi_core::domain::{PermissionPolicy, ToolBinding};
    use chepi_core::ids::{BotId, WorkId};
    use chepi_port::fakes::FakeComputer;

    use super::*;

    /// Waits until `predicate` holds, or fails the test after a bounded
    /// number of polls: a loop that never suspends must fail, not hang.
    async fn wait_until(predicate: impl Fn() -> bool) {
        for _ in 0..2000 {
            if predicate() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        panic!("the awaited condition never held");
    }

    fn bot_with(policy: PermissionPolicy) -> Bot {
        Bot {
            id: BotId::new("b1"),
            name: "Engineer".to_string(),
            color: "#7c5cff".to_string(),
            instructions: "You run commands.".to_string(),
            enabled: true,
            brain: None,
            runtime: chepi_core::domain::RuntimeKind::Chepi,
            computer: None,
            tools: vec![ToolBinding {
                tool: "exec".to_string(),
                policy,
            }],
        }
    }

    fn exec_turn(id: &str) -> MockTurn {
        MockTurn::content([ContentBlock::ToolUse(strands::types::ToolUseBlock::new(
            "exec",
            id,
            serde_json::json!({"command": ["echo", "hi"]}),
        ))])
    }

    /// Builds an agent with the gate installed, plus the shared state to
    /// observe questions and feed decisions.
    struct Gated {
        agent: Agent,
        questions: Arc<Mutex<Vec<Question>>>,
        decisions_tx: tokio::sync::mpsc::UnboundedSender<Decision>,
        computer: Arc<FakeComputer>,
    }

    fn gated_agent(policy: PermissionPolicy, model: MockModel) -> Gated {
        let questions = Arc::new(Mutex::new(Vec::new()));
        let (decisions_tx, decisions_rx) = tokio::sync::mpsc::unbounded_channel();
        let computer = Arc::new(FakeComputer::new());
        let gate = PermissionGate::new(
            &bot_with(policy),
            Some(&WorkId::new("w1")),
            {
                let questions = Arc::clone(&questions);
                Arc::new(move |question| questions.lock().unwrap().push(question))
            },
            Arc::new(|_| {}),
            Arc::new(tokio::sync::Mutex::new(decisions_rx)),
        );
        let agent = Agent::builder()
            .model(model)
            .printer(false)
            .tools(vec![strands::ToolSource::from(
                Arc::new(crate::tools::ComputerTools::new(computer.clone())).exec_tool(),
            )])
            .intervention(gate)
            .build()
            .unwrap();
        Gated {
            agent,
            questions,
            decisions_tx,
            computer,
        }
    }

    #[tokio::test]
    async fn auto_runs_without_a_question() {
        let mut gated = gated_agent(
            PermissionPolicy::Auto,
            MockModel::from_turns([exec_turn("t-1"), MockTurn::text("done")]),
        );
        let result = gated.agent.invoke("run it").await.unwrap();
        assert_eq!(result.to_string(), "done");
        assert!(gated.questions.lock().unwrap().is_empty());
        assert_eq!(gated.computer.commands().len(), 1);
    }

    #[tokio::test]
    async fn ask_enqueues_a_question_and_suspends_until_the_decision() {
        let mut gated = gated_agent(
            PermissionPolicy::Ask,
            MockModel::from_turns([exec_turn("t-1"), MockTurn::text("done")]),
        );
        let task =
            tokio::spawn(async move { gated.agent.invoke("run it").await.unwrap().to_string() });
        // The loop is suspended on the question now.
        wait_until(|| !gated.questions.lock().unwrap().is_empty()).await;
        let question = gated.questions.lock().unwrap()[0].clone();
        assert_eq!(question.tool, "exec");
        assert_eq!(question.bot, BotId::new("b1"));
        assert_eq!(question.work, Some(WorkId::new("w1")));
        assert!(
            question.prompt.contains("Approve \"exec\""),
            "{}",
            question.prompt
        );
        assert!(question.prompt.contains("echo"), "{}", question.prompt);
        assert_eq!(question.decision, None);
        assert!(
            gated.computer.commands().is_empty(),
            "no execution before the decision"
        );
        gated.decisions_tx.send(Decision::AllowOnce).unwrap();
        assert_eq!(task.await.unwrap(), "done");
        assert_eq!(gated.computer.commands().len(), 1);
    }

    #[tokio::test]
    async fn question_ids_are_unique() {
        let mut gated = gated_agent(
            PermissionPolicy::Ask,
            MockModel::from_turns([exec_turn("t-1"), exec_turn("t-2"), MockTurn::text("done")]),
        );
        let task = tokio::spawn(async move {
            gated
                .agent
                .invoke("run it twice")
                .await
                .unwrap()
                .to_string()
        });
        for expected in 0..2 {
            // Wait for the (expected+1)th question, then answer it.
            wait_until(|| gated.questions.lock().unwrap().len() > expected).await;
            gated.decisions_tx.send(Decision::AllowOnce).unwrap();
        }
        task.await.unwrap();
        let questions = gated.questions.lock().unwrap();
        assert_eq!(questions.len(), 2);
        assert_ne!(questions[0].id, questions[1].id);
    }

    #[tokio::test]
    async fn deny_blocks_with_a_reason_the_model_sees() {
        let model = MockModel::from_turns([
            exec_turn("t-1"),
            MockTurn::text("understood, not running it"),
        ]);
        let mut gated = gated_agent(PermissionPolicy::Ask, model.clone());
        let task =
            tokio::spawn(async move { gated.agent.invoke("run it").await.unwrap().to_string() });
        wait_until(|| !gated.questions.lock().unwrap().is_empty()).await;
        gated.decisions_tx.send(Decision::Deny).unwrap();
        assert_eq!(task.await.unwrap(), "understood, not running it");
        assert!(
            gated.computer.commands().is_empty(),
            "a denied call never executes"
        );

        // The model saw the denial: its second call carries the tool result.
        let request = &model.requests()[1];
        let last = request.messages.last().unwrap();
        let text = last.content.iter().find_map(|block| match block {
            ContentBlock::ToolResult(result) => Some(match &result.content[0] {
                strands::types::ToolResultContent::Text(text) => text.text.clone(),
                other => panic!("unexpected content: {other:?}"),
            }),
            _ => None,
        });
        let text = text.unwrap();
        assert!(text.contains("DENIED"), "tool result: {text}");
        assert!(
            text.contains("the human rejected the request"),
            "tool result: {text}"
        );
    }

    #[tokio::test]
    async fn deny_policy_blocks_unconditionally() {
        let model = MockModel::from_turns([exec_turn("t-1"), MockTurn::text("understood")]);
        let mut gated = gated_agent(PermissionPolicy::Deny, model.clone());
        let result =
            tokio::spawn(async move { gated.agent.invoke("run it").await.unwrap().to_string() })
                .await
                .unwrap();
        assert_eq!(result, "understood");
        let request = &model.requests()[1];
        let last = request.messages.last().unwrap();
        let text = last.content.iter().find_map(|block| match block {
            ContentBlock::ToolResult(result) => Some(match &result.content[0] {
                strands::types::ToolResultContent::Text(text) => text.text.clone(),
                other => panic!("unexpected content: {other:?}"),
            }),
            _ => None,
        });
        let text = text.unwrap();
        assert!(
            text.contains("denied by this bot's permission policy"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_decision_after_the_loop_is_dropped_is_just_a_dead_letter() {
        let mut gated = gated_agent(
            PermissionPolicy::Ask,
            MockModel::from_turns([exec_turn("t-1"), MockTurn::text("done")]),
        );
        // Move the agent into a task; the questions sink and the decision
        // sender stay observable in the test.
        let handle = tokio::spawn(async move {
            let _ = gated.agent.invoke("run it").await;
        });
        // Wait until the loop is suspended on its question.
        wait_until(|| !gated.questions.lock().unwrap().is_empty()).await;
        // Dropping the loop drops the gate and with it the decision receiver.
        handle.abort();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        // The decision is a dead letter, not a panic.
        let sent = gated.decisions_tx.send(Decision::Deny);
        assert!(sent.is_err(), "the receiver was dropped with the loop");
    }
}
