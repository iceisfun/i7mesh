use crate::Shell;
use crate::buttons::{Face, command_button};
use egui::Ui;
use mesh_scene::CommandCall;

pub(crate) const WIDTH: f32 = 46.0;

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.vertical_centered(|ui| {
        for name in ["select", "move", "rotate", "scale", "multi_cut"] {
            let command = format!("tool.{name}");
            let r =
                command_button(shell, ui, &command, Face::Icon(&command), &CommandCall::new(&command), egui::vec2(36.0, 36.0));
            if r.double_clicked() {
                shell.dispatch(&CommandCall::new("window.preferences")).ok();
            }
        }
        ui.separator();
        for name in ["single", "two_side", "two_stacked", "four"] {
            let command = format!("layout.{name}");
            let id = format!("tool.layout.{name}");
            command_button(shell, ui, &id, Face::Icon(&command), &CommandCall::new(&command), egui::vec2(36.0, 28.0));
        }
    });
}
