//! Key handling, once per frame before anything is drawn.
//!
//! An event goes to the first of these that wants it: a shortcut being recorded, a focused text field,
//! a dialog, an open menu, a drag in progress, then the workspace with its key map. Releases are
//! always seen, whoever has the keyboard, so that no held key sticks.

use crate::option_box::OptionBox;
use crate::prefs::{HELD_KEYS, Snaps};
use crate::{PaneId, Shell};
use egui::{Context, Event, Key, Modifiers, Popup};
use mesh_scene::{CommandCall, CommandOutcome, SessionKind};
use serde_json::json;

pub(crate) fn handle(shell: &mut Shell, ctx: &Context) {
    let (events, focused, time) = ctx.input(|i| (i.events.clone(), i.focused, i.time));
    if !focused {
        // The release of a key pressed before the window lost focus never arrives.
        release_all(shell);
    }
    for e in events {
        match e {
            Event::Key { key, pressed: false, .. } => released(shell, ctx, key),
            Event::Key { key, physical_key, pressed: true, repeat, modifiers } => {
                pressed(shell, ctx, key, physical_key, repeat, modifiers, time);
            }
            Event::PointerButton { pressed: true, .. } => shell.space = None,
            _ => {}
        }
    }
    // Still held: a tap has become a hold.
    if let Some(since) = shell.space {
        let left = shell.prefs.hotbox_delay - (time - since);
        if left <= 0.0 {
            shell.space = None;
            shell.open_hotbox(ctx.pointer_latest_pos(), false);
        } else {
            ctx.request_repaint_after_secs(left as f32 + 0.001);
        }
    }
}

impl Shell {
    /// An edit is running that belongs to no gesture in this window.
    fn open_edit(&self) -> bool {
        let running = self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag);
        running && self.gesture.is_none() && self.scrub.is_none()
    }
}

fn release_all(shell: &mut Shell) {
    shell.space = None;
    shell.held = Snaps::default();
    if shell.hotbox.is_some_and(|h| !h.sticky) {
        shell.hotbox = None;
    }
}

fn released(shell: &mut Shell, ctx: &Context, key: Key) {
    if let Some((_, name, _)) = HELD_KEYS.iter().find(|(k, ..)| *k == key)
        && let Some(flag) = shell.held.flag(name)
    {
        *flag = false;
    }
    if key != Key::Space {
        return;
    }
    if shell.space.take().is_some() {
        let pane: PaneId = shell.workspace.maximized.or(shell.hovered_pane).unwrap_or(shell.workspace.active);
        shell.dispatch(&CommandCall::new("layout.toggle_maximize").with("pane", json!(pane.id()))).ok();
    }
    if shell.hotbox.is_some_and(|h| !h.sticky) {
        shell.hotbox = None;
        Popup::close_all(ctx);
    }
}

fn pressed(shell: &mut Shell, ctx: &Context, key: Key, physical: Option<Key>, repeat: bool, m: Modifiers, time: f64) {
    if !repeat && shell.feed_capture(key, m) {
        return;
    }
    if key != Key::Space {
        shell.space = None;
    }
    // egui takes the focus away on Escape before this runs; the key still belonged to the field.
    if ctx.text_edit_focused() || shell.typing && key == Key::Escape {
        // In a dialog the field is part of what Escape closes; elsewhere it only leaves the field.
        if key == Key::Escape {
            shell.dialog = None;
            // So is the name that a new option box waits for.
            if shell.option_boxes.last().is_some_and(OptionBox::awaits_name)
                && let Some(b) = shell.option_boxes.pop()
            {
                b.discard(shell);
            }
        }
        return;
    }
    let menu = Popup::is_any_open(ctx) || shell.context.is_some();
    if key == Key::Escape {
        escape(shell, menu);
        return;
    }
    if shell.dialog.is_some() || menu {
        return;
    }
    // A button reached with Tab keeps the keys that work it.
    let on_widget = ctx.memory(|mem| mem.focused().is_some());
    if on_widget && matches!(key, Key::Space | Key::Enter | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight) {
        return;
    }
    let dragging = shell.gesture.is_some() || shell.scrub.is_some();
    if key == Key::Space {
        if m.is_none() && !repeat && !dragging && shell.hotbox.is_none() {
            shell.space = Some(time);
        }
        return;
    }
    if m.is_none()
        && let Some((_, name, _)) = HELD_KEYS.iter().find(|(k, ..)| *k == key)
    {
        if let Some(flag) = shell.held.flag(name) {
            *flag = true;
        }
        return;
    }
    if repeat || dragging {
        return;
    }
    if key == Key::Enter && shell.open_edit() {
        shell.end_drag();
        return;
    }
    let found = shell.keymap().find(key, m);
    // Shifted punctuation reports another key than the one printed on the cap.
    let binding = found.or_else(|| shell.keymap().find(physical?, m)).cloned();
    if let Some(b) = binding {
        // Like the tap of Space, keys for a pane mean the one under the pointer, which becomes the
        // active one: that is what its frame shows.
        if let Some(pane) = shell.hovered_pane.filter(|_| shell.works_on_active_pane(&b.command, &b.params)) {
            shell.workspace.active = pane;
        }
        let call = shell.suited(CommandCall { params: b.params, ..CommandCall::new(b.command) });
        shell.dispatch(&call).ok();
    }
}

/// One thing per press, innermost first.
fn escape(shell: &mut Shell, menu: bool) {
    if menu || shell.cancel_gesture() || shell.cancel_scrub() || shell.outliner.cancel_drag() {
        // egui closes its own menus.
    } else if shell.open_edit() {
        // One that a script began and did not end; without this it would lock the document.
        shell.engine_mut().cancel_session();
        shell.report(&Ok(CommandOutcome::unchanged("Cancelled")));
    } else if shell.shelf_drag.take().is_some() || shell.hotbox.take().is_some() {
    } else if shell.dialog.is_some() {
        shell.dialog = None;
    } else if let Some(b) = shell.option_boxes.pop() {
        b.discard(shell);
    } else {
        shell.shortcuts = None;
    }
}
