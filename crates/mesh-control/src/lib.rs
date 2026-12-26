//! The control protocol: JSON lines, one request per line, one response per line, in order.
//!
//! ```text
//! -> {"id": 1, "method": "command.run", "params": {"command": "create.box", "params": {"width": "40 mm"}}}
//! <- {"id": 1, "result": {"message": "Create Box1", "changed": true, "created": ["..."]}}
//! <- {"id": 1, "error": {"code": "bad_parameter", "message": "width must be at least 0.000001"}}
//! ```
//!
//! Semantic methods run commands and read state. The `ui.*` methods feed real input events through
//! the same path as the mouse and keyboard, so a test can exercise the interface itself. This crate
//! has only the message types and a blocking client; `mesh-app` answers them.

mod client;
mod dto;
mod message;
mod version;

pub use client::{Client, ClientError};
pub use dto::*;
pub use message::*;
pub use version::{BUILD, version};

/// Raised when a message changes incompatibly.
pub const PROTOCOL_VERSION: u32 = 1;
