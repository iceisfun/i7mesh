//! Key handling, once per frame before anything is drawn.
//!
//! An event goes to the first of these that wants it: a shortcut being recorded, a focused text field,
//! a dialog, an open menu, a drag in progress, then the workspace with its key map. Releases are
//! always seen, whoever has the keyboard, so that no held key sticks.

use crate::keymap::Trigger;
use crate::option_box::OptionBox;
use crate::prefs::Snaps;
use crate::{Binding, Shell, Tool};
use egui::{Context, Event, Key, Modifiers, Popup};
use mesh_scene::{CommandCall, CommandOutcome, SessionKind};

/// A key that is down and has a meaning when tapped or held.
#[derive(Clone, Debug)]
pub(crate) struct Down {
    key: Key,
    since: f64,
    /// Runs at the release, unless something else happened or it took too long.
    tap: Option<Binding>,
    hold: Option<Held>,
}

/// What a held key does until it goes up.
#[derive(Clone, Debug)]
enum Held {
    /// A kind of snapping, or pivot editing.
    Snap(&'static str),
    /// A tool, with the one to go back to.
    Tool { tool: Tool, before: Tool },
    /// Opens after a while.
    Hotbox { open: bool },
}

impl Held {
    fn of(shell: &Shell, b: &Binding) -> Option<Held> {
        let tool = |tool| Held::Tool { tool, before: shell.tool };
        Some(match b.command.as_str() {
            "snap.grid" => Held::Snap("grid"),
            "snap.edge" => Held::Snap("edge"),
            "snap.vertex" => Held::Snap("vertex"),
            "snap.step" => Held::Snap("step"),
            "tool.pivot_mode" => Held::Snap("pivot"),
            "tool.select" => tool(Tool::Select),
            "tool.move" => tool(Tool::Move),
            "tool.rotate" => tool(Tool::Rotate),
            "tool.scale" => tool(Tool::Scale),
            "window.hotbox" => Held::Hotbox { open: false },
            _ => return None,
        })
    }
}

pub(crate) fn handle(shell: &mut Shell, ctx: &Context) {
    let (events, focused, time) = ctx.input(|i| (i.events.clone(), i.focused, i.time));
    if !focused {
        // The release of a key pressed before the window lost focus never arrives.
        release_all(shell);
    }
    if shell.is_capturing() && ctx.text_edit_focused() {
        // Whoever goes to a field wants to type into it.
        shell.end_capture();
    }
    for e in events {
        match e {
            Event::Key { key, pressed: false, .. } => released(shell, ctx, key, time),
            Event::Key { key, physical_key, pressed: true, repeat, modifiers } => {
                pressed(shell, ctx, key, physical_key, repeat, modifiers, time);
            }
            // The window system sends these instead of the keys.
            Event::Copy => pressed(shell, ctx, Key::C, None, false, Modifiers::CTRL, time),
            Event::Cut => pressed(shell, ctx, Key::X, None, false, Modifiers::CTRL, time),
            Event::Paste(_) if shell.is_capturing() => pressed(shell, ctx, Key::V, None, false, Modifiers::CTRL, time),
            Event::PointerButton { pressed: true, .. } => shell.no_tap(),
            _ => {}
        }
    }
    // Still held: what waits for that opens now.
    let delay = shell.prefs.hotbox_delay;
    let mut open = false;
    for d in &mut shell.down {
        let Some(Held::Hotbox { open: shown }) = &mut d.hold else { continue };
        let left = delay - (time - d.since);
        if *shown {
        } else if left <= 0.0 {
            (*shown, d.tap, open) = (true, None, true);
        } else {
            ctx.request_repaint_after_secs(left as f32 + 0.001);
        }
    }
    if open {
        shell.open_hotbox(ctx.pointer_latest_pos(), false);
    }
}

impl Shell {
    /// An edit is running that belongs to no gesture in this window.
    fn open_edit(&self) -> bool {
        let running = self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag);
        running && self.gesture.is_none() && self.scrub.is_none()
    }

    /// Something else is done with the hand, so keys that are down were not meant as taps, and those
    /// that wait to open something will not.
    pub(crate) fn no_tap(&mut self) {
        self.down.iter_mut().for_each(|d| d.tap = None);
        self.down.retain(|d| !matches!(d.hold, Some(Held::Hotbox { open: false })));
    }

    /// Works out the held kinds of snapping from the keys that are down.
    fn update_held(&mut self) {
        self.held = Snaps::default();
        for d in &self.down {
            if let Some(Held::Snap(name)) = d.hold
                && let Some(flag) = self.held.flag(name)
            {
                *flag = true;
            }
        }
    }
}

fn release_all(shell: &mut Shell) {
    while let Some(d) = shell.down.pop() {
        let_go(shell, &d);
    }
    shell.update_held();
}

/// Ends what a held key did.
fn let_go(shell: &mut Shell, d: &Down) {
    match d.hold {
        Some(Held::Tool { tool, before }) if shell.tool == tool => shell.tool = before,
        Some(Held::Hotbox { .. }) if shell.hotbox.is_some_and(|h| !h.sticky) => shell.hotbox = None,
        _ => {}
    }
}

fn released(shell: &mut Shell, ctx: &Context, key: Key, time: f64) {
    let Some(i) = shell.down.iter().position(|d| d.key == key) else { return };
    let d = shell.down.remove(i);
    if matches!(d.hold, Some(Held::Hotbox { open: true })) {
        Popup::close_all(ctx);
    }
    let_go(shell, &d);
    shell.update_held();
    if let Some(b) = d.tap.filter(|_| time - d.since < shell.prefs.hotbox_delay) {
        run(shell, b);
    }
}

fn run(shell: &mut Shell, b: Binding) {
    // Keys for a pane mean the one under the pointer, which becomes the active one: that is what its
    // frame shows.
    if let Some(pane) = shell.hovered_pane.filter(|_| shell.works_on_active_pane(&b.command, &b.params)) {
        shell.workspace.active = pane;
    }
    let call = shell.suited(CommandCall { params: b.params, ..CommandCall::new(b.command) });
    shell.run_or_ask(&call);
}

fn pressed(shell: &mut Shell, ctx: &Context, key: Key, physical: Option<Key>, repeat: bool, m: Modifiers, time: f64) {
    // On a Mac that key is the command modifier.
    let with_super = !m.command && ctx.input(|i| i.key_down(Key::SuperLeft) || i.key_down(Key::SuperRight));
    if !repeat && shell.feed_capture(key, m, with_super) {
        return;
    }
    if !shell.down.iter().any(|d| d.key == key) {
        shell.no_tap();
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
    // Shifted punctuation reports another key than the one printed on the cap.
    let find = |on| {
        let keys = shell.keymap();
        keys.find(key, m, on).or_else(|| keys.find(physical?, m, on)).cloned()
    };
    // Snapping can be held in the middle of a drag, and after a menu that was open at the press.
    let press = find(Trigger::Press);
    let tap = find(Trigger::Tap).filter(|_| !repeat && !dragging && shell.hotbox.is_none());
    let hold = find(Trigger::Hold).and_then(|b| Held::of(shell, &b));
    let hold = hold.filter(|h| match h {
        Held::Snap(_) => true,
        Held::Tool { .. } => !repeat && !dragging,
        Held::Hotbox { .. } => !repeat && !dragging && shell.hotbox.is_none(),
    });
    if hold.is_some() || tap.is_some() {
        if !shell.down.iter().any(|d| d.key == key) {
            if let Some(Held::Tool { tool, .. }) = hold {
                // Not a change of tool in the sense of "last tool": it goes back by itself.
                shell.tool = tool;
            }
            shell.down.push(Down { key, since: time, tap, hold });
            shell.update_held();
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
    if let Some(b) = press {
        run(shell, b);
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
    } else if shell.drop_question() {
        // Of the Hotkey Editor, which stays.
    } else if shell.is_working() {
        shell.dispatch(&CommandCall::new("edit.cancel_work")).ok();
    } else if let Some(b) = shell.option_boxes.pop() {
        b.discard(shell);
    } else if shell.shortcuts.take().is_none() {
        shell.preferences = None;
    }
}
