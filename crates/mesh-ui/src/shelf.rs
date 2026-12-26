use crate::buttons::{Face, command_button};
use crate::widgets::{self, Tag};
use crate::{Shell, theme};
use egui::{Button, ScrollArea, Ui};
use mesh_scene::{CommandCall, CommandError, CommandOutcome};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const BUTTON: egui::Vec2 = egui::vec2(50.0, 46.0);

/// One button. Commands that this version does not know stay on the shelf, disabled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShelfButton {
    pub text: String,
    pub command: String,
    /// Pinned parameters; everything else uses the current saved options.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub name: String,
    pub buttons: Vec<ShelfButton>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelves {
    pub active: usize,
    pub shelves: Vec<Shelf>,
}

impl Default for Shelves {
    fn default() -> Self {
        let shelf = |name: &str, buttons: &[(&str, &str)]| Shelf {
            name: name.into(),
            buttons: buttons
                .iter()
                .map(|(text, command)| ShelfButton { text: (*text).into(), command: (*command).into(), params: Map::new() })
                .collect(),
        };
        Shelves {
            active: 0,
            shelves: vec![
                shelf(
                    "Model",
                    &[
                        ("Box", "create.box"),
                        ("Plane", "create.plane"),
                        ("Sphere", "create.sphere"),
                        ("Cylinder", "create.cylinder"),
                        ("Cone", "create.cone"),
                        ("Torus", "create.torus"),
                        ("Pipe", "create.pipe"),
                        ("Disc", "create.disc"),
                        ("Extrude", "edit_mesh.extrude"),
                        ("Inset", "edit_mesh.inset"),
                        ("Bevel", "edit_mesh.bevel"),
                        ("Bridge", "edit_mesh.bridge"),
                        ("Loop", "edit_mesh.insert_loop"),
                        ("Connect", "edit_mesh.connect"),
                        ("Fill", "edit_mesh.fill_hole"),
                        ("Merge", "edit_mesh.merge"),
                        ("Dissolve", "edit_mesh.dissolve"),
                        ("Mirror", "mesh.mirror"),
                        ("Smooth", "mesh.smooth"),
                    ],
                ),
                shelf(
                    "Precision",
                    &[
                        ("Datum", "create.datum"),
                        ("Pivot", "modify.center_pivot"),
                        ("Match", "modify.match_transform"),
                        ("Align", "modify.align"),
                        ("Freeze", "modify.freeze"),
                        ("Union", "mesh.boolean_union"),
                        ("Differ.", "mesh.boolean_difference"),
                        ("Intersect", "mesh.boolean_intersection"),
                    ],
                ),
                shelf(
                    "Layout",
                    &[
                        ("Group", "edit.group"),
                        ("Copy", "edit.duplicate"),
                        ("Array", "edit.duplicate_special"),
                        ("Combine", "mesh.combine"),
                        ("Separate", "mesh.separate"),
                        ("Align", "modify.align"),
                    ],
                ),
                shelf(
                    "Review",
                    &[
                        ("Validate", "mesh.validate"),
                        ("Cleanup", "mesh.cleanup"),
                        ("Reverse", "mesh.reverse"),
                        ("Triang.", "mesh.triangulate"),
                    ],
                ),
                shelf("Personal", &[]),
            ],
        }
    }
}

fn no_such(what: &str) -> CommandError {
    CommandError::BadParameter { name: what.into(), problem: "does not exist".into() }
}

/// Changes to the shelves; the `shelf.*` commands call these.
impl Shelves {
    fn shelf(&mut self, at: Option<usize>) -> Result<&mut Shelf, CommandError> {
        let at = at.unwrap_or(self.active);
        self.shelves.get_mut(at).ok_or_else(|| no_such("shelf"))
    }
    pub(crate) fn button(&mut self, shelf: Option<usize>, index: usize) -> Result<&mut ShelfButton, CommandError> {
        self.shelf(shelf)?.buttons.get_mut(index).ok_or_else(|| no_such("index"))
    }
    pub(crate) fn add(&mut self, shelf: Option<usize>, button: ShelfButton) -> Result<(), CommandError> {
        self.shelf(shelf)?.buttons.push(button);
        Ok(())
    }
    pub(crate) fn remove(&mut self, shelf: Option<usize>, index: usize) -> Result<ShelfButton, CommandError> {
        self.button(shelf, index)?;
        Ok(self.shelf(shelf)?.buttons.remove(index))
    }
    /// Moves a button by some places, stopping at the ends.
    pub(crate) fn shift(&mut self, shelf: Option<usize>, index: usize, by: i64) -> Result<(), CommandError> {
        self.button(shelf, index)?;
        let list = &mut self.shelf(shelf)?.buttons;
        let to = usize::try_from(i64::try_from(index).unwrap_or(0).saturating_add(by)).unwrap_or(0).min(list.len() - 1);
        let b = list.remove(index);
        list.insert(to, b);
        Ok(())
    }
    pub(crate) fn show(&mut self, at: usize) -> Result<&str, CommandError> {
        let name = &self.shelves.get(at).ok_or_else(|| no_such("shelf"))?.name;
        self.active = at;
        Ok(name)
    }
    pub(crate) fn new_tab(&mut self, name: &str) {
        self.shelves.push(Shelf { name: name.to_owned(), buttons: Vec::new() });
        self.active = self.shelves.len() - 1;
    }
    pub(crate) fn rename_tab(&mut self, name: &str) -> Result<(), CommandError> {
        name.clone_into(&mut self.shelf(None)?.name);
        Ok(())
    }
    pub(crate) fn remove_tab(&mut self) -> Result<Shelf, CommandError> {
        if self.shelves.len() < 2 {
            return Err(CommandError::Failed("The last tab stays".into()));
        }
        self.shelf(None)?;
        let gone = self.shelves.remove(self.active);
        self.active = self.active.min(self.shelves.len() - 1);
        Ok(gone)
    }
}

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 2.0;
    widgets::scroll_beside(ui);
    let open = shell.shelves.active;
    let last = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(egui::Id::unique("open shelf"), usize::MAX), open));
    // Two rows at most; the rest scrolls, or a full shelf would leave no room for the panes.
    // Both limits, because a panel starts from the height it had before.
    let two_tabs = 2.0 * ui.spacing().interact_size.y + 2.0;
    let tabs = ScrollArea::vertical().id_salt("shelf tabs").max_height(two_tabs).min_scrolled_height(two_tabs);
    tabs.show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for i in 0..shell.shelves.shelves.len() {
                let name = shell.shelves.shelves[i].name.clone();
                let on = shell.shelves.active == i;
                let r = ui.selectable_label(on, &name).tag_with(format!("shelf.tab.{i}"), &name, "button", None, on.into());
                let r = r.help("Show this shelf; more under Window > Shelf Tabs");
                if r.clicked() {
                    shell.dispatch(&CommandCall::new("shelf.show").with("shelf", i)).ok();
                }
                if on && last != open {
                    r.scroll_to_me(None);
                }
            }
        })
    });
    let active = shell.shelves.active;
    let buttons = shell.shelves.shelves.get(active).map(|s| s.buttons.clone()).unwrap_or_default();
    let two_rows = 2.0 * BUTTON.y + 2.0;
    let area = ScrollArea::vertical().id_salt(("shelf buttons", active)).max_height(two_rows).min_scrolled_height(two_rows);
    let row = area.show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), BUTTON.y));
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, b) in buttons.iter().enumerate() {
                let call = CommandCall { params: b.params.clone(), ..CommandCall::new(&b.command) };
                let face = Face::IconAndText(&b.command, &b.text);
                let r = command_button(shell, ui, &format!("shelf.{active}.{i}"), face, &call, BUTTON);
                if !b.params.is_empty() {
                    // Pinned settings are easy to forget; the dot says so.
                    ui.painter().circle_filled(r.rect.right_top() + egui::vec2(-6.0, 6.0), 2.5, theme::ACCENT);
                }
                r.context_menu(|ui| context(shell, ui, i, b));
            }
            if buttons.is_empty() {
                ui.weak("Drag a menu item here with the middle button to add it.");
            }
        })
    });
    let rect = row.inner_rect;
    shell.shelf_rect = Some(rect);
    widgets::mark(ui.ctx(), ui.layer_id(), "shelf", "Shelf", "panel", rect, active.into());
    if shell.shelf_drag.is_some() {
        ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(1.0, theme::ACCENT), egui::StrokeKind::Inside);
    }
}

fn context(shell: &mut Shell, ui: &mut Ui, index: usize, b: &ShelfButton) {
    let spec = shell.registry().get(&b.command).copied();
    let has_options = spec.is_some_and(|s| s.has_options());
    let ready = spec.is_some_and(|s| (s.support)().is_ready());
    let pinned = spec.is_some_and(|s| s.params.iter().any(|p| p.option && b.params.contains_key(p.name)));
    let no_options = (!has_options).then_some("This command has no options");
    let entry = |ui: &mut Ui, id: &str, text: &str, reason: Option<&str>| {
        let r = ui.add_enabled(reason.is_none(), Button::new(text).min_size(egui::vec2(180.0, 0.0)));
        let r = r.tag_with(format!("shelf.context.{id}"), text, "button", reason, Value::Null);
        r.help(reason.unwrap_or(text)).clicked()
    };
    let on_this = |command: &str| CommandCall::new(command).with("index", index);
    if entry(ui, "options", "Options...", no_options.or((!ready).then_some("Not implemented yet"))) {
        shell.dispatch(&CommandCall::new("window.options").with("command", b.command.as_str())).ok();
    }
    let text = if pinned { "Use Current Defaults" } else { "Pin Current Settings" };
    if entry(ui, "pin", text, no_options) {
        shell.dispatch(&on_this("shelf.pin").with("pinned", !pinned)).ok();
    }
    if entry(ui, "shortcut", "Assign Shortcut...", spec.is_none().then_some("This command is not installed")) {
        shell.capture_shortcut(&b.command, b.params.clone(), None);
    }
    ui.separator();
    if entry(ui, "left", "Move Left", (index == 0).then_some("It is the first one")) {
        shell.dispatch(&on_this("shelf.move").with("by", -1)).ok();
    }
    let last = shell.shelves.shelves.get(shell.shelves.active).is_none_or(|s| index + 1 >= s.buttons.len());
    if entry(ui, "right", "Move Right", last.then_some("It is the last one")) {
        shell.dispatch(&on_this("shelf.move").with("by", 1)).ok();
    }
    if entry(ui, "remove", "Remove", None) {
        shell.dispatch(&on_this("shelf.remove")).ok();
    }
}

impl Shell {
    /// Keeps the current options of the command in the button, or lets it follow them again.
    pub(crate) fn pin_shelf_button(
        &mut self,
        shelf: Option<usize>,
        index: usize,
        pinned: bool,
    ) -> Result<CommandOutcome, CommandError> {
        let b = self.shelves.button(shelf, index)?.clone();
        let spec = *self.registry().get(&b.command).ok_or_else(|| CommandError::Unknown(b.command.clone()))?;
        let is_option = |k: &str| spec.params.iter().any(|p| p.option && p.name == k);
        let mut params = b.params;
        params.retain(|k, _| !is_option(k));
        if pinned {
            let now = self.engine().options.get(spec.id).cloned().unwrap_or_default();
            for p in spec.params.iter().filter(|p| p.option) {
                if let Some(v) = now.get(p.name).cloned().or_else(|| p.default.to_json()) {
                    params.insert(p.name.to_owned(), v);
                }
            }
        }
        self.shelves.button(shelf, index)?.params = params;
        let what = if pinned { "keeps the current settings" } else { "follows the current settings" };
        Ok(CommandOutcome::message(format!("{} {what}", b.text)))
    }
}

/// Every button of the default shelves has a picture.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons;

    #[test]
    fn default_buttons_are_commands_with_icons() {
        let shell = Shell::default();
        for b in Shelves::default().shelves.iter().flat_map(|s| &s.buttons) {
            assert!(shell.registry().get(&b.command).is_some(), "{}", b.command);
            assert!(icons::exists(&b.command), "{} has no icon", b.command);
        }
    }

    #[test]
    fn buttons_move_and_stop_at_the_ends() {
        let mut s = Shelves::default();
        let names = |s: &Shelves| s.shelves[3].buttons.iter().map(|b| b.text.clone()).collect::<Vec<_>>();
        s.shift(Some(3), 0, -5).unwrap();
        s.shift(Some(3), 0, 1).unwrap();
        assert_eq!(names(&s), ["Cleanup", "Validate", "Reverse", "Triang."]);
        s.shift(Some(3), 0, 99).unwrap();
        assert_eq!(names(&s)[3], "Cleanup");
        assert!(s.shift(Some(3), 9, 1).is_err() && s.remove(Some(9), 0).is_err());
        while s.shelves.len() > 1 {
            s.remove_tab().unwrap();
        }
        assert!(s.remove_tab().is_err());
    }
}
