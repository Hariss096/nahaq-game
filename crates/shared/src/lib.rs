//! Code shared by the Rigged server (native) and the browser client (WASM).
//!
//! Everything that both sides must agree on lives here: arena constants,
//! the hidden advantages, the WebSocket protocol and the REST payloads.
//! Because both binaries compile this crate, a protocol change that breaks
//! one side fails to compile instead of failing at runtime.

pub mod api;
pub mod protocol;
pub mod rules;

pub use rules::{Advantage, Attribution};
