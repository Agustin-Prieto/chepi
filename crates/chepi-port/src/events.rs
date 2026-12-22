//! Runtime progress events: the bridge between the agent loop and the SSE
//! stream (design §9). A `Vec<RuntimeEvent>` sink is enough to test the
//! mapping without SSE; the daemon maps the same values onto the wire.

/// One progress event of an agent run. Names align with the SSE events of
/// design §9: `message.delta`, `tool.started`, `tool.finished`,
/// `question.created`, `work.finished`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuntimeEvent {
    /// A piece of streamed assistant text (`message.delta`).
    MessageDelta { text: String },
    /// A tool call started (`tool.started`).
    ToolStarted { name: String, id: String },
    /// A tool call finished (`tool.finished`).
    ToolFinished { name: String, id: String, ok: bool },
    /// A permission question was created; the loop is paused until the human
    /// answers (`question.created`).
    QuestionCreated {
        id: String,
        tool: String,
        prompt: String,
    },
    /// The run finished with its final result (`work.finished`).
    WorkFinished { result: String },
    /// The model reported its token usage for one model call
    /// (`usage.updated`). The daemon accumulates these into the run's
    /// ledger totals (§8: tokens from the strands `Usage`).
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
}

impl RuntimeEvent {
    /// The SSE event kind this event maps to (design §9).
    pub fn sse_kind(&self) -> &'static str {
        match self {
            Self::MessageDelta { .. } => "message.delta",
            Self::ToolStarted { .. } => "tool.started",
            Self::ToolFinished { .. } => "tool.finished",
            Self::QuestionCreated { .. } => "question.created",
            Self::WorkFinished { .. } => "work.finished",
            Self::Usage { .. } => "usage.updated",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_kinds_align_with_design_9() {
        let cases = [
            (
                RuntimeEvent::MessageDelta { text: "hi".into() },
                "message.delta",
            ),
            (
                RuntimeEvent::ToolStarted {
                    name: "exec".into(),
                    id: "t-1".into(),
                },
                "tool.started",
            ),
            (
                RuntimeEvent::ToolFinished {
                    name: "exec".into(),
                    id: "t-1".into(),
                    ok: true,
                },
                "tool.finished",
            ),
            (
                RuntimeEvent::QuestionCreated {
                    id: "q-0".into(),
                    tool: "exec".into(),
                    prompt: "Approve \"exec\"?".into(),
                },
                "question.created",
            ),
            (
                RuntimeEvent::WorkFinished {
                    result: "done".into(),
                },
                "work.finished",
            ),
            (
                RuntimeEvent::Usage {
                    input_tokens: 120,
                    output_tokens: 30,
                },
                "usage.updated",
            ),
        ];
        for (event, kind) in cases {
            assert_eq!(event.sse_kind(), kind);
        }
    }
}
