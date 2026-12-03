//! # rezka-ipc
//!
//! IPC-протокол Rezka (JSON Lines) и сервер поверх Unix Domain Socket.
//!
//! См. `docs/specs/003-ipc-protocol.md`.

#![forbid(unsafe_code)]

pub mod protocol;
#[cfg(unix)]
pub mod server;

pub use protocol::*;
#[cfg(unix)]
pub use server::{Handler, Server, ServerError};
