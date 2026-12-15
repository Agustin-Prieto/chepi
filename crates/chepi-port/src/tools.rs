//! The `ToolSource` port: where the tool catalog comes from.

/// One tool the runtime can offer to a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDescriptor {
    pub name: String,
    pub description: String,
}

/// A source of tools (the pluggable tool registry).
pub trait ToolSource {
    /// List the tools available from this source.
    fn tools(&self) -> Vec<ToolDescriptor>;
}
