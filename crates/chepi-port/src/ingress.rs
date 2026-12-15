//! The `Ingress` port: external hooks entering the pipeline.

/// A validated webhook, ready to become a core `Trigger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookEvent {
    pub source: String,
    pub payload: String,
}

/// Why an ingress delivery was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngressError {
    pub message: String,
}

/// External hooks (webhooks with per-source tokens; services in v3). The
/// port exists from v1; the HTTP implementation lands with v3.
pub trait Ingress {
    /// Validate and accept one delivery from `source` authenticated with
    /// `token`; returns the event for the core pipeline.
    fn receive(
        &self,
        source: &str,
        token: &str,
        payload: &[u8],
    ) -> Result<WebhookEvent, IngressError>;
}
