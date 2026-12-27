use crate::Shell;
use crate::menus::{Entry, Item, MENUS, Menu};
use crate::widgets::Tag;
use egui::{Button, Context, Id, Panel, PointerButton, Pos2, Rect, RichText, Stroke, StrokeKind, Ui, Window};
use mesh_scene::CommandCall;
use serde_json::{Map, Value};

const MENU_WIDTH: f32 = 230.0;
/// Height taken by the menu bar or a title, the grip and the margins of a menu.
const AROUND: f32 = 64.0;

/// A torn-off menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Palette {
    pub menu: &'static str,
    /// Where it was left; `None` until it has been shown.
    pub at: Option<Pos2>,
}

/// A menu item on its way to the shelf.
#[derive(Clone, Debug)]
pub(crate) struct ShelfDrag {
    pub call: CommandCall,
    pub label: String,
}

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    Panel::top("menu bar").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            for menu in MENUS {
                let r = ui.menu_button(menu.label, |ui| whole(shell, ui, menu, ""));
                r.response.tag(format!("menu.{}", menu.id), menu.label, "menu");
            }
        });
    });
}

/// The contents of an open menu: the grip and the entries.
pub(crate) fn whole(shell: &mut Shell, ui: &mut Ui, menu: &'static Menu, prefix: &str) {
    grip(shell, ui, menu, prefix);
    entries(shell, ui, menu, prefix, &Map::new());
}

/// The strip that turns a menu into a palette.
fn grip(shell: &mut Shell, ui: &mut Ui, menu: &'static Menu, prefix: &str) {
    let r = ui.add_sized([MENU_WIDTH, 9.0], Button::new("").frame_when_inactive(false));
    let color = ui.style().interact(&r).fg_stroke.color.gamma_multiply(0.6);
    let (left, right) = (r.rect.shrink2(egui::vec2(6.0, 0.0)).left_center(), r.rect.shrink2(egui::vec2(6.0, 0.0)).right_center());
    ui.painter().add(egui::Shape::dashed_line(&[left, right], Stroke::new(1.5, color), 7.0, 5.0));
    let r = r.tag(format!("{prefix}tearoff.{}", menu.id), format!("Tear Off {}", menu.label), "button");
    if r.help("Tear off: keep this menu open as a palette").clicked() && !shell.is_torn_off(menu.id) {
        shell.dispatch(&CommandCall::new("window.tear_off").with("menu", menu.id)).ok();
    }
}

pub(crate) fn show_tear_offs(shell: &mut Shell, ctx: &Context) {
    for (i, palette) in shell.tear_offs.clone().into_iter().enumerate() {
        let Some(menu) = crate::menus::find(palette.menu) else { continue };
        let mut open = true;
        let at = ctx.content_rect().left_top() + egui::vec2(290.0 + 30.0 * i as f32, 170.0 + 30.0 * i as f32);
        let r = Window::new(menu.label)
            .id(Id::unique(("tearoff", menu.id)))
            .open(&mut open)
            .collapsible(true)
            .resizable(false)
            .default_pos(palette.at.unwrap_or(at))
            .default_width(MENU_WIDTH)
            .show(ctx, |ui| {
                egui::containers::menu::menu_style(ui.style_mut());
                entries(shell, ui, menu, "palette.", &Map::new());
            });
        if let Some(r) = r {
            let rect = r.response.rect;
            crate::widgets::mark(
                ctx,
                r.response.layer_id,
                format!("palette.{}", menu.id),
                menu.label,
                "window",
                rect,
                Value::Null,
            );
            crate::widgets::mark_close(ctx, r.response.layer_id, &format!("palette.{}", menu.id), rect);
            if let Some(p) = shell.tear_offs.iter_mut().find(|p| p.menu == menu.id) {
                p.at = Some(rect.min);
            }
        }
        if !open {
            shell.dispatch(&CommandCall::new("window.tear_off").with("menu", menu.id)).ok();
        }
    }
}

/// The items of a menu, also used by palettes, pane menus, the hotbox and context lists, so that all
/// of them agree. `prefix` goes before every widget id; `extra` is added to the parameters.
///
/// A list that is higher than the window scrolls.
pub(crate) fn entries(shell: &mut Shell, ui: &mut Ui, menu: &'static Menu, prefix: &str, extra: &Map<String, Value>) {
    let room = (ui.ctx().content_rect().height() - AROUND).max(80.0);
    ui.scope(|ui| {
        // A popup starts with a limit of its own that is far below the window.
        ui.set_max_height(room);
        crate::widgets::scroll_beside(ui);
        let area = egui::ScrollArea::vertical().id_salt(("menu", menu.id)).max_height(room);
        area.show(ui, |ui| list(shell, ui, menu, prefix, extra));
    });
}

fn list(shell: &mut Shell, ui: &mut Ui, menu: &'static Menu, prefix: &str, extra: &Map<String, Value>) {
    ui.set_width(MENU_WIDTH);
    for e in menu.entries {
        match e {
            Entry::Line => {
                ui.separator();
            }
            Entry::Sub(sub) => {
                let r = ui.menu_button(sub.label, |ui| {
                    grip(shell, ui, sub, prefix);
                    entries(shell, ui, sub, prefix, extra);
                });
                r.response.tag(format!("{prefix}menu.{}", sub.id), sub.label, "menu");
            }
            Entry::RecentFiles => recent_files(shell, ui, prefix),
            Entry::SavedSets => saved_sets(shell, ui, prefix),
            Entry::Run(_) | Entry::Named(..) | Entry::With { .. } => {
                if let Some(item) = e.item(shell, extra) {
                    show_item(shell, ui, &item, prefix, extra);
                }
            }
        }
    }
}

fn recent_files(shell: &mut Shell, ui: &mut Ui, prefix: &str) {
    if shell.recent.is_empty() {
        ui.weak("No files yet");
    }
    let reason = shell.availability("file.open", &Map::new()).reason;
    for (i, path) in shell.recent.clone().into_iter().take(shell.prefs.recent_limit as usize).enumerate() {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let r = ui.add_enabled(reason.is_none(), Button::new(&name).min_size(egui::vec2(MENU_WIDTH, 0.0)));
        let r = r.tag_with(format!("{prefix}item.recent.{i}"), &name, "button", reason.as_deref(), Value::Null);
        if r.help(&path.display().to_string()).clicked() {
            shell.dispatch(&CommandCall::new("file.open").with("path", path.to_string_lossy().into_owned())).ok();
        }
    }
}

fn saved_sets(shell: &mut Shell, ui: &mut Ui, prefix: &str) {
    let names: Vec<String> = shell.engine().document().sets.keys().cloned().collect();
    if names.is_empty() {
        ui.weak("No saved sets");
    }
    for name in names {
        let r = ui.add(Button::new(&name).min_size(egui::vec2(MENU_WIDTH, 0.0)));
        let r = r.tag(format!("{prefix}item.set.{name}"), &name, "button").help("Select this; Shift adds it");
        if r.clicked() {
            let op = if ui.input(|i| i.modifiers.shift) { "add" } else { "replace" };
            shell.dispatch(&CommandCall::new("select.load_set").with("name", name).with("op", op)).ok();
        }
    }
}

fn show_item(shell: &mut Shell, ui: &mut Ui, item: &Item, prefix: &str, extra: &Map<String, Value>) {
    let reason = item.reason.as_deref();
    let command = item.call.command.as_str();
    ui.horizontal(|ui| {
        let width = ui.available_width() - if item.options { 24.0 } else { 0.0 };
        let button = Button::new(item.label.as_str()).selected(item.checked == Some(true)).min_size(egui::vec2(width, 0.0));
        let button = button.shortcut_text(RichText::new(&item.shortcut).weak());
        let value = item.checked.map_or(Value::Null, Into::into);
        let r = ui.add_enabled(reason.is_none(), button);
        let r = r.tag_with(format!("{prefix}item.{}", item.key), item.label.as_str(), "button", reason, value);
        let help = crate::keymap::with_keys(&item.help, &item.keys);
        let r = r.help(reason.unwrap_or(&help));
        let ordered = shell.help_with_order(command, &item.help);
        let r = match reason {
            Some(why) => r.on_disabled_hover_text(why),
            None if ordered != item.help => r.on_hover_text(ordered),
            None => r,
        };
        if ui.rect_contains_pointer(ui.max_rect().with_max_y(r.rect.bottom()).with_min_y(r.rect.top())) {
            shell.points_at(command);
        }
        if r.contains_pointer() && ui.input(|i| i.pointer.button_pressed(PointerButton::Middle)) {
            let mut call = item.call.clone();
            call.params.retain(|k, _| !extra.contains_key(k));
            shell.shelf_drag = Some(ShelfDrag { call, label: item.label.clone() });
        }
        if r.clicked() {
            item.run(shell);
        }
        if item.options {
            // Also of a command that cannot run now: the window says why.
            let r = ui.add(Button::new("").frame_when_inactive(false).min_size(egui::vec2(18.0, 18.0)));
            // Drawn, because the fonts have no hollow square.
            let color = ui.style().interact(&r).fg_stroke.color.gamma_multiply(0.9);
            let square = Rect::from_center_size(r.rect.center(), egui::Vec2::splat(9.0));
            ui.painter().rect_stroke(square, 1.0, Stroke::new(1.0, color), StrokeKind::Middle);
            let r = r.tag(format!("{prefix}option.{command}"), format!("{} Options", item.label), "button");
            if r.help(&format!("Options of {}", item.label)).clicked() {
                shell.open_options(command);
            }
        }
    });
}

impl Shell {
    pub(crate) fn is_torn_off(&self, menu: &str) -> bool {
        self.tear_offs.iter().any(|p| p.menu == menu)
    }
}

/// Follows a menu item that is dragged with the middle button, and drops it on the shelf.
pub(crate) fn drag_to_shelf(shell: &mut Shell, ctx: &Context) {
    let Some(drag) = &shell.shelf_drag else { return };
    let (pos, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.button_down(PointerButton::Middle)));
    let over = pos.is_some_and(|p| shell.shelf_rect.is_some_and(|r| r.contains(p)));
    if down {
        if let Some(pos) = pos {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("shelf drag")));
            let color = if over { crate::theme::of(ctx).accent } else { crate::theme::of(ctx).text };
            let font = egui::FontId::proportional(13.0);
            painter.text(pos + egui::vec2(14.0, 8.0), egui::Align2::LEFT_TOP, format!("+ {}", drag.label), font, color);
        }
        shell.help = "Drop on the shelf to add a button".into();
        return;
    }
    if let Some(drag) = shell.shelf_drag.take().filter(|_| over) {
        let call =
            CommandCall::new("shelf.add").with("command", drag.call.command).with("params", Value::Object(drag.call.params));
        shell.dispatch(&call).ok();
        egui::Popup::close_all(ctx);
    }
}
