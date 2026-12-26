use crate::Shell;
use crate::buttons::{Face, command_button};
use crate::widgets::Tag;
use egui::{Button, Ui};
use mesh_scene::CommandCall;
use serde_json::{Map, Value};

pub(crate) const WIDTH: f32 = 46.0;

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    // More buttons than a low window has room for.
    egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            for name in ["select", "move", "rotate", "scale", "multi_cut"] {
                let command = format!("tool.{name}");
                button(shell, ui, &command, &command, 36.0, true);
            }
            ui.separator();
            for name in ["single", "two_side", "two_stacked", "four"] {
                button(shell, ui, &format!("tool.layout.{name}"), &format!("layout.{name}"), 28.0, false);
            }
        });
    });
}

fn button(shell: &mut Shell, ui: &mut Ui, id: &str, command: &str, height: f32, options: bool) {
    let call = CommandCall::new(command);
    let r = command_button(shell, ui, id, Face::Icon(command), &call, egui::vec2(36.0, height), options);
    r.context_menu(|ui| {
        let entry = |ui: &mut Ui, id: &str, text: &str| {
            let r = ui.add(Button::new(text).min_size(egui::vec2(150.0, 0.0)));
            r.tag_with(format!("tool.context.{id}"), text, "button", None, Value::from(command)).clicked()
        };
        if options && entry(ui, "options", "Options...") {
            shell.open_options_of(command);
        }
        if entry(ui, "shortcut", "Assign Shortcut...") {
            shell.capture_shortcut(command, Map::new());
        }
    });
}
