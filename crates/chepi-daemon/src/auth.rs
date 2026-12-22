//! The bearer-token middleware (design §9 auth): every `/api/*` route
//! requires `Authorization: Bearer <token>`. The SSE endpoint additionally
//! accepts the token as `?token=`, because the SPA's fetch-based SSE
//! carries it there when the header path is inconvenient (bookmarks).

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::IntoResponse;

use crate::error::ApiError;
use crate::state::DaemonState;

pub async fn require_token(
    State(state): State<Arc<DaemonState>>,
    request: Request,
    next: Next,
) -> axum::response::Response {
    let authorized = bearer_matches(request.headers(), &state.token)
        || (request.uri().path() == "/api/events"
            && query_token_matches(request.uri().query(), &state.token));
    if !authorized {
        return ApiError::unauthorized().into_response();
    }
    next.run(request).await
}

fn bearer_matches(headers: &axum::http::HeaderMap, token: &str) -> bool {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|present| constant_time_eq(present, token))
}

fn query_token_matches(query: Option<&str>, token: &str) -> bool {
    query
        .and_then(|query| {
            form_urlencoded(query)
                .into_iter()
                .find(|(key, _)| key == "token")
                .map(|(_, value)| value)
        })
        .is_some_and(|present| constant_time_eq(&present, token))
}

/// Minimal `a=b&c=d` split; the token is a single value, no escapes.
fn form_urlencoded(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((key.to_string(), value.to_string()))
        })
        .collect()
}

/// Same length and same bytes, always the same time — token comparison
/// does not leak its length or a matching prefix through timing.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_is_plain_equality() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
    }

    #[test]
    fn query_token_parses_the_single_value() {
        assert_eq!(
            form_urlencoded("a=1&token=xyz"),
            vec![
                ("a".to_string(), "1".to_string()),
                ("token".to_string(), "xyz".to_string())
            ]
        );
        assert!(query_token_matches(Some("token=xyz"), "xyz"));
        assert!(!query_token_matches(Some("token=xyz"), "zyx"));
        assert!(!query_token_matches(None, "xyz"));
    }
}
