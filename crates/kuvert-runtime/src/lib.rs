//! kuvert's runtime: the SQLite store and the work that moves pending decisions in and answers out.
//! The window (kuvert-app) sends commands to a [`runtime::Runtime`] and reads back the queue; it
//! never touches SQLite, HTTP or tokio itself.
//!
//! - `store`: state, outbox and processed webhook delivery ids, saved in one transaction
//! - `runtime`: the runtime thread (Linear poller, Hermes webhook + reconcile, Claude proposals,
//!   the outbox runner with B8's one automatic resend)
//! - `claude`, `linear`, `hermes`: the anti-corruption layers between the adapters and the domain
//! - `config`, `secrets`: where data lives; keys only in the credential store

pub mod claude;
pub mod config;
pub mod hermes;
pub mod linear;
pub mod runtime;
pub mod secrets;
pub mod slack;
pub mod store;
