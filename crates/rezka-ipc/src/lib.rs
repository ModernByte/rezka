//! # rezka-ipc
//!
//! IPC-протокол Rezka (JSON Lines) и сервер поверх Unix Domain Socket.
//!
//! См. `docs/specs/003-ipc-protocol.md`.

#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod client;
pub mod protocol;
#[cfg(unix)]
pub mod server;

#[cfg(unix)]
pub use client::{Client, ClientError, Subscription};
pub use protocol::*;
#[cfg(unix)]
pub use server::{Handler, Server, ServerError};
