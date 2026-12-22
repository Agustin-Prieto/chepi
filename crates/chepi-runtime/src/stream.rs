//! strands `AgentStreamEvent` → chepi `RuntimeEvent` (design §6 stream.rs,
//! §9 SSE). The mapping is testable without SSE: it returns plain
//! `RuntimeEvent` values a `Vec` sink can collect.
//!
//! `question.created` has no stream source in this step: an `ask` policy
//! suspends the loop inside the permission handler, so
//! [`crate::permissions::PermissionGate`] emits the
//! `RuntimeEvent::QuestionCreated` itself, exactly when the Question is
//! enqueued.

use strands::hooks::AgentStreamEvent;
use strands::models::streaming::ModelStreamEvent;
use strands::types::ToolResultStatus;

use chepi_port::events::RuntimeEvent;

/// Maps one stream record onto the chepi event it carries, or `None` for
/// records with no chepi meaning (lifecycle noise, tool progress, …).
pub fn map_event(event: &AgentStreamEvent) -> Option<RuntimeEvent> {
    match event {
        AgentStreamEvent::ModelStreamUpdate(data) => match &data.event {
            // Usage arrives once per model call, in the metadata event
            // (§8: tokens from the strands `Usage`).
            ModelStreamEvent::Metadata(metadata) => {
                metadata.usage.as_ref().map(|usage| RuntimeEvent::Usage {
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                })
            }
            _ => data.text_delta().map(|text| RuntimeEvent::MessageDelta {
                text: text.to_string(),
            }),
        },
        AgentStreamEvent::BeforeToolCall(data) => Some(RuntimeEvent::ToolStarted {
            name: data.tool_use.name.clone(),
            id: data.tool_use.tool_use_id.clone(),
        }),
        AgentStreamEvent::AfterToolCall(data) => Some(RuntimeEvent::ToolFinished {
            name: data.tool_use.name.clone(),
            id: data.tool_use.tool_use_id.clone(),
            ok: data.result.status == ToolResultStatus::Success,
        }),
        AgentStreamEvent::AgentResult(result) => Some(RuntimeEvent::WorkFinished {
            result: result.to_string(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use strands::AgentResult;
    use strands::hooks::{
        AfterToolCallEventData, BeforeToolCallEventData, ModelStreamUpdateEventData,
    };
    use strands::models::streaming::{
        ContentBlockDelta, ModelContentBlockDeltaEvent, ModelMessageStartEvent, ModelMetadataEvent,
        ModelStreamEvent, TextDelta,
    };
    use strands::types::{Message, Role, StopReason, ToolResultBlock, ToolResultContent, ToolUse};

    use chepi_port::events::RuntimeEvent;

    use super::*;

    fn text_delta_event(text: &str) -> AgentStreamEvent {
        AgentStreamEvent::ModelStreamUpdate(ModelStreamUpdateEventData::new(
            ModelContentBlockDeltaEvent::new(ContentBlockDelta::Text(TextDelta::new(text))).into(),
        ))
    }

    #[test]
    fn a_text_delta_becomes_message_delta() {
        let mapped = map_event(&text_delta_event("hello ")).unwrap();
        assert_eq!(
            mapped,
            RuntimeEvent::MessageDelta {
                text: "hello ".to_string()
            }
        );
        assert_eq!(mapped.sse_kind(), "message.delta");
    }

    #[test]
    fn a_non_text_delta_maps_to_nothing() {
        let event = AgentStreamEvent::ModelStreamUpdate(ModelStreamUpdateEventData::new(
            ModelMessageStartEvent::new(Role::Assistant).into(),
        ));
        assert_eq!(map_event(&event), None);
    }

    #[test]
    fn a_tool_call_start_becomes_tool_started() {
        let event = AgentStreamEvent::BeforeToolCall(BeforeToolCallEventData::new(ToolUse::new(
            "exec",
            "t-1",
            json!({"command": ["echo", "hi"]}),
        )));
        let mapped = map_event(&event).unwrap();
        assert_eq!(
            mapped,
            RuntimeEvent::ToolStarted {
                name: "exec".to_string(),
                id: "t-1".to_string()
            }
        );
        assert_eq!(mapped.sse_kind(), "tool.started");
    }

    #[test]
    fn a_tool_result_becomes_tool_finished_with_its_outcome() {
        let tool_use = ToolUse::new("exec", "t-1", json!({}));
        let ok = AgentStreamEvent::AfterToolCall(AfterToolCallEventData::new(
            tool_use.clone(),
            ToolResultBlock::success("t-1", vec![ToolResultContent::text("hi")]),
        ));
        assert_eq!(
            map_event(&ok).unwrap(),
            RuntimeEvent::ToolFinished {
                name: "exec".to_string(),
                id: "t-1".to_string(),
                ok: true
            }
        );

        let failed = AgentStreamEvent::AfterToolCall(AfterToolCallEventData::new(
            tool_use,
            ToolResultBlock::error("t-1", vec![ToolResultContent::text("no")]),
        ));
        assert_eq!(
            map_event(&failed).unwrap(),
            RuntimeEvent::ToolFinished {
                name: "exec".to_string(),
                id: "t-1".to_string(),
                ok: false
            }
        );
    }

    #[test]
    fn the_agent_result_becomes_work_finished() {
        let event = AgentStreamEvent::AgentResult(AgentResult::new(
            StopReason::EndTurn,
            Message::assistant("all done"),
        ));
        let mapped = map_event(&event).unwrap();
        assert_eq!(
            mapped,
            RuntimeEvent::WorkFinished {
                result: "all done".to_string()
            }
        );
        assert_eq!(mapped.sse_kind(), "work.finished");
    }

    #[test]
    fn the_metadata_usage_becomes_a_usage_event() {
        let event = AgentStreamEvent::ModelStreamUpdate(ModelStreamUpdateEventData::new(
            ModelStreamEvent::Metadata(
                ModelMetadataEvent::new()
                    .with_usage(strands::models::streaming::Usage::new(120, 30, 150)),
            )
            .into(),
        ));
        let mapped = map_event(&event).unwrap();
        assert_eq!(
            mapped,
            RuntimeEvent::Usage {
                input_tokens: 120,
                output_tokens: 30,
            }
        );
        assert_eq!(mapped.sse_kind(), "usage.updated");
    }

    #[test]
    fn metadata_without_usage_maps_to_nothing() {
        let event = AgentStreamEvent::ModelStreamUpdate(ModelStreamUpdateEventData::new(
            ModelStreamEvent::Metadata(ModelMetadataEvent::new()).into(),
        ));
        assert_eq!(map_event(&event), None);
    }

    #[test]
    fn lifecycle_records_map_to_nothing() {
        assert_eq!(
            map_event(&AgentStreamEvent::BeforeInvocation(
                strands::hooks::BeforeInvocationEventData::new()
            )),
            None
        );
    }
}
