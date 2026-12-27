//! The interface: menus, option boxes, panes, tools, editors and key handling, on egui.
//!
//! [`Shell`] owns everything. A host calls [`Shell::ui`] once per frame with an egui `Ui` and the
//! wgpu state; the windowed and the headless host differ only in where the events come from.
//! [`Shell::dispatch`] is the one entry point for commands: menus, keys, shelves, option boxes,
//! viewport gestures and the control protocol all end there.
//!
//! Widgets that a test or script may want are registered with [`widgets::Tag`]; see that module
//! for the id scheme.

mod buttons;
mod channel_box;
mod commands;
mod dialogs;
mod extend;
mod hotbox;
mod icons;
mod input;
mod keymap;
mod menu_bar;
mod menus;
mod merge;
mod option_box;
mod order;
mod outliner;
mod preferences;
mod prefs;
mod query;
mod radial;
mod recovery;
mod relations;
mod scrub;
mod settings_commands;
mod shelf;
mod shell;
mod shortcuts;
mod status_bar;
mod theme;
mod toolbox;
mod tools;
mod updates;
mod viewport;
pub mod widgets;
mod work;
mod workspace;

pub use keymap::{Binding, KeyCombo, Keymap, Slot, Trigger};
pub use merge::merge_profile;
pub use query::control_error;
pub use shelf::{Shelf, ShelfButton, Shelves};
pub use shell::{AppRequest, Shell, Status, StatusLevel};
pub use tools::Tool;
pub use workspace::{Layout, Pane, PaneId, Workspace};
