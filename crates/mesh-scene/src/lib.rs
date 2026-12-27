//! The document, the selection and the command engine.
//!
//! [`Engine`] is the only thing that publishes document changes. The UI, the control protocol and
//! tests all call [`Engine::run`] (through `mesh_ui::Shell::dispatch`, which also handles the view
//! and file commands) or drive a [`Session`] for interactive edits.

mod budget;
pub mod command;
pub mod commands;
mod document;
mod engine;
mod live;
pub mod params;
mod selection;
mod solve;

pub use command::{Availability, CommandCall, CommandError, CommandOutcome, CommandSpec, Needs, Registry, Scope, Targets};
pub use document::{
    Document, MAX_SIZE, Material, Node, Payload, Pin, RawObject, SceneError, Shape, StoredShape, clean_name, one_line,
};
pub use engine::{DocState, Engine, HistoryEntry, JobId, LastDuplicate, Session, SessionKind, Work, WorkEvent};
pub use live::{Cut, Live, LiveReport, LiveState};
pub use params::{OptionStore, ParamDefault, ParamKind, ParamSpec, Params};
pub use selection::{SelectMode, SelectOp, Selection, SelectionItem};
pub use solve::{Inputs, Problem, Solved, Step};
