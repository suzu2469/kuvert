//! kuvert's bridge to Hermes Agent.
//!
//! - [`webhook`]: receives Hermes outbound webhooks, which tell kuvert that a session is waiting
//!   for a person or that a turn ended.
//! - [`gateway`]: speaks the gateway's `hermes-gateway-v1` WebSocket to answer those waits.
//! - [`reconcile`]: rebuilds the list of open waits from the gateway alone, for when webhooks
//!   were missed (kuvert was not running, or a delivery failed).

pub mod gateway;
pub mod reconcile;
pub mod signal;
pub mod webhook;
