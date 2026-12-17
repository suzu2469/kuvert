//! Receiver for Hermes outbound webhooks.
//!
//! Hermes signs each body with HMAC-SHA256 (`X-Hermes-Signature-256: sha256=<hex>`), retries a
//! delivery once on a connection error or 5xx, and never on a 4xx. So: a bad signature or body is
//! a 4xx (retrying will not fix it), a full queue is a 503 (let Hermes retry), and a repeated
//! `delivery_id` is accepted again without being passed on.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::sync::mpsc;

use crate::signal::{Delivery, Signal};

pub const SIGNATURE_HEADER: &str = "x-hermes-signature-256";
pub const PATH: &str = "/hermes/events";
const MAX_SKEW_SECS: i64 = 300;
const REMEMBERED_DELIVERIES: usize = 4096;

#[derive(Debug, Clone)]
pub struct Received {
    pub delivery: Delivery,
    pub signal: Signal,
}

pub fn signature_matches(secret: &[u8], body: &[u8], header: &str) -> bool {
    let Some(hex_digest) = header.strip_prefix("sha256=") else {
        return false;
    };
    let Ok(digest) = hex::decode(hex_digest) else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(body);
    mac.verify_slice(&digest).is_ok()
}

struct Seen {
    order: VecDeque<String>,
    ids: HashSet<String>,
}

impl Seen {
    /// True the first time an id is seen.
    fn insert(&mut self, id: &str) -> bool {
        if self.ids.contains(id) {
            return false;
        }
        if self.order.len() == REMEMBERED_DELIVERIES
            && let Some(old) = self.order.pop_front()
        {
            self.ids.remove(&old);
        }
        self.order.push_back(id.to_owned());
        self.ids.insert(id.to_owned());
        true
    }
}

pub struct Receiver {
    secret: Vec<u8>,
    seen: Mutex<Seen>,
    out: mpsc::Sender<Received>,
}

impl Receiver {
    pub fn new(secret: impl Into<Vec<u8>>, out: mpsc::Sender<Received>) -> Arc<Self> {
        Arc::new(Self {
            secret: secret.into(),
            seen: Mutex::new(Seen {
                order: VecDeque::new(),
                ids: HashSet::new(),
            }),
            out,
        })
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new().route(PATH, post(receive)).with_state(self)
    }

    fn accept(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<Option<Received>, StatusCode> {
        let signature = headers
            .get(SIGNATURE_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if !signature_matches(&self.secret, body, signature) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let delivery: Delivery =
            serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
        let sent = DateTime::parse_from_rfc3339(&delivery.timestamp)
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        if (now - sent.with_timezone(&Utc)).num_seconds().abs() > MAX_SKEW_SECS {
            return Err(StatusCode::BAD_REQUEST);
        }
        if !self.seen.lock().unwrap().insert(&delivery.delivery_id) {
            return Ok(None);
        }
        let signal = delivery.signal();
        Ok(Some(Received { delivery, signal }))
    }
}

async fn receive(
    State(receiver): State<Arc<Receiver>>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    match receiver.accept(&headers, &body, Utc::now()) {
        Err(status) => status,
        Ok(None) => StatusCode::NO_CONTENT,
        Ok(Some(received)) => match receiver.out.try_send(received) {
            Ok(()) => StatusCode::NO_CONTENT,
            Err(_) => StatusCode::SERVICE_UNAVAILABLE,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(secret: &[u8], body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret).unwrap();
        mac.update(body);
        format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
    }

    fn body(id: &str, at: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "hook_event_name": "on_session_end", "session_id": "s", "extra": {"completed": true},
            "delivery_id": id, "timestamp": at}))
        .unwrap()
    }

    #[test]
    fn checks_signature_skew_and_duplicates() {
        let (tx, _rx) = mpsc::channel(8);
        let r = Receiver::new(b"secret".to_vec(), tx);
        let now = DateTime::parse_from_rfc3339("2026-12-14T16:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let b = body("d1", "2026-12-14T16:00:30Z");
        let mut h = HeaderMap::new();
        h.insert(SIGNATURE_HEADER, sign(b"secret", &b).parse().unwrap());
        assert!(r.accept(&h, &b, now).unwrap().is_some());
        assert!(
            r.accept(&h, &b, now).unwrap().is_none(),
            "a repeated delivery is not passed on"
        );

        let mut wrong = HeaderMap::new();
        wrong.insert(SIGNATURE_HEADER, sign(b"other", &b).parse().unwrap());
        assert_eq!(
            r.accept(&wrong, &b, now).unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            r.accept(&HeaderMap::new(), &b, now).unwrap_err(),
            StatusCode::UNAUTHORIZED
        );

        let stale = body("d2", "2026-12-14T15:00:00Z");
        let mut hs = HeaderMap::new();
        hs.insert(SIGNATURE_HEADER, sign(b"secret", &stale).parse().unwrap());
        assert_eq!(
            r.accept(&hs, &stale, now).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }
}
