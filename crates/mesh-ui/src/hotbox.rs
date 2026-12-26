//! All menus around the pointer while Space is held.
//!
//! Space alone is routed by `input.rs`: a tap maximizes the pane, a hold opens this. Opened from a
//! menu it has no key to wait for, so it stays until something is chosen or a click lands outside.

use crate::menus::{MENUS, Menu};
use crate::widgets::{self, Tag};
use crate::{PaneId, Shell, menu_bar, theme};
use egui::{Align2, Area, Button, Context, Frame, Id, Margin, Order, Pos2, RichText, Sense, Stroke, Ui};
use mesh_scene::CommandCall;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Hotbox {
    pub at: Pos2,
    /// Receives the camera buttons.
    pub pane: PaneId,
    /// Not tied to the Space key.
    pub sticky: bool,
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let Some(hotbox) = shell.hotbox else { return };
    // Covers everything, so that a stray click neither selects nor draws.
    let screen = ctx.content_rect();
    let back = Area::new(Id::unique("hotbox back")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        ui.painter().rect_filled(screen, 0.0, egui::Color32::from_black_alpha(70));
        ui.allocate_response(screen.size(), Sense::click())
    });
    let before = shell.ran;
    let area = Area::new(Id::unique("hotbox"))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(hotbox.at)
        .constrain(true)
        .show(ctx, |ui| rows(shell, ui, hotbox));
    widgets::mark(ctx, area.response.layer_id, "hotbox", "Hotbox", "window", area.response.rect, Value::Null);
    if hotbox.sticky && (back.inner.clicked() || shell.ran != before) {
        shell.hotbox = None;
    }
}

fn rows(shell: &mut Shell, ui: &mut Ui, hotbox: Hotbox) {
    let half = MENUS.len() / 2;
    ui.spacing_mut().item_spacing.y = 6.0;
    // Rows are centred with the widths from the frame before.
    let store = Id::unique("hotbox widths");
    let old: [f32; 3] = ui.data(|d| d.get_temp(store)).unwrap_or_default();
    let widest = old.into_iter().fold(0.0, f32::max);
    let mut new = old;
    let mut row = |ui: &mut Ui, i: usize, contents: &mut dyn FnMut(&mut Ui)| {
        let line = Stroke::new(1.0, egui::Color32::from_gray(86));
        let frame = Frame::new().fill(theme::BAR).stroke(line).corner_radius(6.0).inner_margin(Margin::symmetric(8, 5));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space((widest - old[i]) * 0.5);
            let r = frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.horizontal(|ui| contents(ui));
            });
            new[i] = r.response.rect.width();
        });
    };
    row(ui, 0, &mut |ui| MENUS[..half].iter().for_each(|m| menu(shell, ui, m)));
    row(ui, 1, &mut |ui| {
        recent(shell, ui);
        ui.separator();
        for (preset, text) in [("perspective", "Persp"), ("top", "Top"), ("front", "Front"), ("side", "Side")] {
            let call = CommandCall::new("view.preset").with("preset", preset).with("pane", hotbox.pane.id());
            button(shell, ui, &format!("hotbox.view.{preset}"), text, &call);
        }
        ui.separator();
        for (layout, text) in [("single", "1 Pane"), ("two_side", "2 Panes"), ("four", "4 Panes")] {
            button(shell, ui, &format!("hotbox.layout.{layout}"), text, &CommandCall::new(format!("layout.{layout}")));
        }
    });
    row(ui, 2, &mut |ui| MENUS[half..].iter().for_each(|m| menu(shell, ui, m)));
    if new != old {
        ui.data_mut(|d| d.insert_temp(store, new));
        ui.ctx().request_repaint();
    }
}

fn menu(shell: &mut Shell, ui: &mut Ui, menu: &'static Menu) {
    let r = ui.menu_button(menu.label, |ui| menu_bar::whole(shell, ui, menu, "hotbox."));
    r.response.tag(format!("hotbox.menu.{}", menu.id), menu.label, "menu");
}

/// The commands used last, newest first, with the parameters they were given.
fn recent(shell: &mut Shell, ui: &mut Ui) {
    let calls: Vec<CommandCall> = shell.used.iter().cloned().collect();
    let r = ui.menu_button("Recent", |ui| {
        if calls.is_empty() {
            ui.weak("Nothing yet");
        }
        for (i, call) in calls.iter().enumerate() {
            let label = shell.registry().get(&call.command).map_or("", |s| s.label);
            let reason = shell.availability(&call.command, &call.params).reason;
            let r = ui.add_enabled(reason.is_none(), Button::new(label).min_size(egui::vec2(150.0, 0.0)));
            let r = r.tag_with(format!("hotbox.recent.{i}"), label, "button", reason.as_deref(), json!(call.command));
            if r.clicked() {
                shell.dispatch(call).ok();
            }
        }
    });
    r.response.tag("hotbox.menu.recent", "Recent", "menu");
}

fn button(shell: &mut Shell, ui: &mut Ui, id: &str, text: &str, call: &CommandCall) {
    let r = ui.add(Button::new(RichText::new(text)).selected(shell.is_checked(call) == Some(true)));
    if r.tag(id, text, "button").clicked() {
        shell.dispatch(call).ok();
    }
}

impl Shell {
    /// `at` defaults to the middle of the active pane.
    pub(crate) fn open_hotbox(&mut self, at: Option<Pos2>, sticky: bool) {
        let pane = self.workspace.maximized.or(self.hovered_pane).unwrap_or(self.workspace.active);
        let centre = || self.workspace.pane(pane).rect.map_or(Pos2::new(400.0, 300.0), |r| r.center());
        self.hotbox = Some(Hotbox { at: at.unwrap_or_else(centre), pane, sticky });
    }

    /// Puts a command first in the list of recent ones.
    pub(crate) fn note_use(&mut self, call: &CommandCall) {
        let call = CommandCall { targets: None, ..call.clone() };
        self.used.retain(|c| c.command != call.command);
        self.used.push_front(call);
        self.used.truncate(10);
    }
}
