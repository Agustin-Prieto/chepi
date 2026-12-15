//! Typed identifiers for the domain.

use std::fmt;

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

define_id!(
    /// A bot in the workspace.
    BotId
);
define_id!(
    /// A group of bots sharing workspace, library and default peer graph.
    CatervaId
);
define_id!(
    /// A connection a bot may use: provider, runtime, computer, service.
    ConnectionId
);
define_id!(
    /// The bot's persistent conversation with the human («its mind»).
    ChatSessionId
);
define_id!(
    /// A scheduled job on a bot.
    RoutineId
);
define_id!(
    /// A job with its own session (routine, bot message, webhook…).
    WorkId
);
define_id!(
    /// A permission ask waiting for the human.
    QuestionId
);
