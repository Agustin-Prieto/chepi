//! The SSE hub (design §9): a broadcast channel every `/api/events`
//! connection subscribes to. Chat runs and every state change publish
//! here; slow or reconnecting clients drop events and re-read
//! `GET /api/state` (§9: after a reconnect the client re-reads state).

use tokio::sync::broadcast;

/// One wire message, pre-serialized: the SSE event name plus its JSON
/// data (the JSON carries `"type"` too, which is what the SPA parses).
#[derive(Debug, Clone)]
pub struct SseMessage {
    pub kind: String,
    pub json: String,
}

/// The broadcast hub. Cheap to clone.
#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<SseMessage>,
}

impl Hub {
    pub fn new() -> Self {
        // Enough room for a chatty stream of deltas; a lagged receiver is
        // the client's signal to re-read state, never an error here.
        let (tx, _) = broadcast::channel(1024);
        Self { tx }
    }

    /// Publishes one event to every subscriber; with no subscriber the
    /// message is dropped silently.
    pub fn send(&self, kind: &str, mut payload: serde_json::Value) {
        if let Some(object) = payload.as_object_mut() {
            object.insert("type".to_string(), serde_json::json!(kind));
        }
        let _ = self.tx.send(SseMessage {
            kind: kind.to_string(),
            json: payload.to_string(),
        });
    }

    /// A live subscription: the caller turns it into the SSE body stream.
    pub fn subscribe(&self) -> broadcast::Receiver<SseMessage> {
        self.tx.subscribe()
    }

    /// How many subscribers are connected (tests use it to synchronize).
    pub fn subscribers(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}
