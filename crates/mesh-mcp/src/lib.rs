//! An MCP server that drives i7mesh, for agents that test or use the program.
//!
//! It speaks JSON-RPC over standard streams, one message per line, and passes tool calls on to the
//! control protocol. Most tools are a name, a schema and one protocol method; a few ([`tools`])
//! combine several, or start and leave programs. The program `i7mesh-mcp` is built by `mesh-app`.

mod cli;
mod server;
mod tools;

pub use cli::{USAGE, main};
pub use server::{Launch, Server};
