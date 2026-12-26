//! The i7mesh program: one [`mesh_ui::Shell`] behind either a window or an offscreen renderer.
//!
//! [`Headless`] and [`WindowApp`] both answer the control protocol through [`Driver`], which turns
//! a request into frames of ordinary egui input. The interface cannot tell the difference between
//! a script and a hand.

mod cli;
mod driver;
mod gpu;
mod headless;
mod image_out;
mod server;
mod settings;
pub mod watch;
mod window;

pub use cli::{Args, ControlAddress, USAGE};
pub use driver::{Driver, InputFrame, Step};
pub use gpu::{Adapter, GpuError, headless_state, window_setup};
pub use headless::Headless;
pub use server::{ClientId, Incoming, serve};
pub use settings::{Settings, WindowPlace};
pub use window::{End, WindowApp, run_window};
