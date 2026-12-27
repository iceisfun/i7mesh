use crate::buttons::{Face, command_button};
use crate::widgets::Tag;
use crate::{Shell, StatusLevel, Tool, icons, theme};
use egui::{Align, Label, Layout, Panel, RichText, Ui};
use mesh_scene::{CommandCall, SelectMode, SessionKind};
use serde_json::json;

const BUTTON: egui::Vec2 = egui::vec2(26.0, 24.0);

/// Selection modes and snapping, under the menu bar.
pub(crate) fn show_top(shell: &mut Shell, ui: &mut Ui) {
    Panel::top("status line").show(ui, |ui| {
        ui.horizontal(|ui| {
            for mode in ["object", "vertex", "edge", "face"] {
                let call = CommandCall::new("select.mode").with("mode", mode);
                command_button(
                    shell,
                    ui,
                    &format!("status.mode.{mode}"),
                    Face::Icon(&format!("mode.{mode}")),
                    &call,
                    BUTTON,
                    false,
                );
            }
            ui.separator();
            for what in ["grid", "edge", "vertex", "step"] {
                let command = format!("snap.{what}");
                command_button(
                    shell,
                    ui,
                    &format!("status.{command}"),
                    Face::Icon(&command),
                    &CommandCall::new(&command),
                    BUTTON,
                    false,
                );
            }
            for (id, command) in [("status.pivot", "tool.pivot_mode"), ("status.soft_select", "tool.soft_select")] {
                command_button(shell, ui, id, Face::Icon(command), &CommandCall::new(command), BUTTON, false);
            }
            ui.separator();
            // An option box works on what was picked, even while its preview replaces it.
            let draft = shell.engine().session().is_some_and(|s| s.kind() == SessionKind::Draft);
            let sel = if draft { &shell.engine().committed().selection } else { shell.engine().selection() };
            let text = match sel.mode.component() {
                _ if sel.objects().is_empty() => "Nothing selected".to_owned(),
                None if sel.objects().len() == 1 => "1 object".to_owned(),
                None => format!("{} objects", sel.objects().len()),
                Some(kind) => kind.count_label(sel.components().len()),
            };
            ui.label(&text).tag("status.selection", &text, "label");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let unit = shell.engine().document().display_unit.symbol();
                let r = ui.menu_button(unit, |ui| {
                    for u in mesh_core::LengthUnit::ALL {
                        let call = CommandCall::new("document.set_unit").with("unit", u.symbol());
                        let id = format!("status.unit.{}", u.symbol());
                        command_button(shell, ui, &id, Face::Text(u.symbol()), &call, egui::vec2(60.0, 20.0), false);
                    }
                });
                r.response.tag("status.unit", unit, "menu").help("Unit of lengths on screen; sizes do not change");
                if let Some(text) = shell.update_badge() {
                    let r = ui.button(RichText::new(&text).color(theme::of(ui.ctx()).accent));
                    if r.tag("status.update", &text, "button").help("A new version of i7mesh").clicked() {
                        shell.dispatch(&CommandCall::new("help.check_updates")).ok();
                    }
                }
                ui.separator();
                let name = shell.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned());
                let dirty = shell.engine().is_dirty();
                let text = format!("{}{}", name.as_deref().unwrap_or("Untitled"), if dirty { " (unsaved)" } else { "" });
                let place = shell.file.as_ref().map_or("Not saved to a file yet".to_owned(), |f| f.display().to_string());
                let rich = if dirty { RichText::new(&text) } else { RichText::new(&text).weak() };
                ui.label(rich).tag_with("status.document", &text, "label", None, json!(dirty)).help(&place);
            });
        });
    });
}

/// The active tool, the result of the last command and the help line.
pub(crate) fn show_bottom(shell: &mut Shell, ui: &mut Ui) {
    Panel::bottom("help line").show(ui, |ui| {
        ui.horizontal(|ui| {
            let tool = tool_label(shell);
            let (icon, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
            icons::paint(ui.painter(), icon, shell.tool.command(), theme::of(ui.ctx()).accent);
            ui.label(RichText::new(&tool).color(theme::of(ui.ctx()).accent)).tag_with(
                "status.tool",
                &tool,
                "label",
                None,
                json!(shell.tool.command()),
            );
            ui.separator();
            let status = shell.status().clone();
            let text = RichText::new(&status.message);
            let text = match status.level {
                StatusLevel::Info => text,
                StatusLevel::Warning => text.color(theme::of(ui.ctx()).accent),
                StatusLevel::Error => text.color(theme::of(ui.ctx()).error),
            };
            let level = format!("{:?}", status.level).to_lowercase();
            // The result was asked for, the help was not: it gets what is left. What does not fit is
            // shown when the pointer rests on it.
            let most = ui.available_width() * if shell.is_working() { 0.5 } else { 0.75 };
            ui.scope(|ui| {
                ui.set_max_width(most);
                ui.add(Label::new(text).truncate()).tag_with("status.message", &status.message, "label", None, json!(level));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                crate::work::show(shell, ui);
                let help = if shell.help.is_empty() { hint(shell) } else { shell.help.clone() };
                ui.add(Label::new(RichText::new(&help).weak()).truncate()).tag("status.help", &help, "label");
            });
        });
    });
}

/// The tool with what changes how it works right now.
fn tool_label(shell: &Shell) -> String {
    let mut text = shell.registry().get(shell.tool.command()).map_or("", |s| s.label).to_owned();
    let on = shell.snapping_on();
    if on.pivot {
        "Edit Pivot".clone_into(&mut text);
    }
    for (on, what) in [(on.grid, "grid"), (on.edge, "edges"), (on.vertex, "vertices"), (on.step, "steps")] {
        if on {
            text.push_str(", snap to ");
            text.push_str(what);
        }
    }
    text
}

/// What the pointer does when it is not over a control.
fn hint(shell: &Shell) -> String {
    if shell.hovered_pane.is_none() {
        return String::new();
    }
    let camera = shell.prefs.camera_hint();
    let keys = |command: &str| shell.keymap().shortcuts(command, &serde_json::Map::new());
    // The keys as they are now; what has none is not mentioned.
    let list = |commands: &[&str], what: &str| {
        let first: Vec<_> = commands.iter().filter_map(|c| keys(c).into_iter().next()).collect();
        if first.is_empty() {
            String::new()
        } else {
            format!("; {} {what}", first.join(", ").replace(", Hold ", ", ").replacen("Hold", "hold", 1))
        }
    };
    let steps = list(&["snap.step"], "for steps");
    let sel = shell.engine().selection();
    let pick = match sel.mode {
        SelectMode::Object => "Click an object",
        SelectMode::Vertex => "Click a vertex, double click for all connected, Shift + double click a second one for their row",
        SelectMode::Edge => {
            "Click an edge, double click for its loop, Shift + double click a second one for the part or ring between"
        }
        SelectMode::Face => "Click a face, double click for its shell, Shift + double click a second one for their row",
    };
    // Without the parts about double clicks when those are off.
    let pick = if shell.prefs.double_click_extends { pick } else { pick.split(',').next().unwrap_or(pick) };
    match shell.tool {
        Tool::Select => format!("{pick}; Shift toggles, Ctrl removes. Hold right: pick mode. {camera}"),
        _ if sel.is_empty() => format!("{pick} to get handles. {camera}"),
        Tool::Move => {
            let snap = list(&["snap.grid", "snap.edge", "snap.vertex", "snap.step"], "to snap");
            let pivot = list(&["tool.pivot_mode"], "for the pivot");
            format!("Drag an arrow, a square or the center{snap}{pivot}. {camera}")
        }
        Tool::Rotate => format!("Drag a ring{steps}. {camera}"),
        Tool::Scale => format!("Drag a handle or the center{steps}. {camera}"),
    }
}
