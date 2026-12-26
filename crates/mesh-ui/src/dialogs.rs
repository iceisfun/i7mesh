//! Modal windows drawn inside the program, so they work the same without a desktop.

use crate::widgets::Tag;
use crate::{Shell, theme};
use egui::{Button, Context, Modal, ScrollArea, TextEdit, Ui};
use mesh_scene::CommandCall;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub(crate) enum Dialog {
    /// Something would throw away changes; `then` runs again once that is settled.
    Unsaved {
        then: CommandCall,
    },
    /// The file to save to is not what was opened any more.
    Changed {
        path: PathBuf,
    },
    /// Asks for the `path` of a command.
    File(FileDialog),
    /// Copies of unsaved work were found.
    Recover,
    /// Something the person has to know before going on.
    Notice {
        heading: &'static str,
        text: String,
    },
    /// The state of the updater.
    Updates,
    About,
}

pub(crate) struct FileDialog {
    call: CommandCall,
    dir: PathBuf,
    name: String,
    /// The last attempt failed.
    error: Option<String>,
    /// Shown already; the name has the keyboard from the first frame on.
    shown: bool,
}

impl Dialog {
    pub fn file(command: &str, params: Map<String, Value>, current: Option<&Path>) -> Self {
        let dir = current.and_then(Path::parent).map(Path::to_owned).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let name =
            current.filter(|_| command == "file.save_as").and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        let call = CommandCall { params, ..CommandCall::new(command) };
        Dialog::File(FileDialog { call, dir, name: name.unwrap_or_default(), error: None, shown: false })
    }
    pub fn id(&self) -> &'static str {
        match self {
            Dialog::Unsaved { .. } => "dialog.unsaved",
            Dialog::Changed { .. } => "dialog.changed",
            Dialog::File(_) => "dialog.file",
            Dialog::Recover => "dialog.recover",
            Dialog::Notice { .. } => "dialog.notice",
            Dialog::Updates => "dialog.updates",
            Dialog::About => "dialog.about",
        }
    }
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let Some(mut dialog) = shell.dialog.take() else { return };
    let id = dialog.id();
    let r = Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_max_width(520.0);
        match &mut dialog {
            Dialog::Unsaved { then } => unsaved(shell, ui, then),
            Dialog::Changed { path } => changed(shell, ui, path),
            Dialog::File(f) => file(shell, ui, f),
            Dialog::Recover => recover(shell, ui),
            Dialog::Notice { heading, text } => notice(ui, heading, text),
            Dialog::Updates => crate::updates::window(shell, ui),
            Dialog::About => about(ui),
        }
    });
    crate::widgets::mark(ctx, r.response.layer_id, id, id, "window", r.response.rect, Value::Null);
    // A command run from the dialog may have opened the next one.
    if r.inner && shell.dialog.is_none() {
        shell.dialog = Some(dialog);
    } else if matches!(dialog, Dialog::Notice { .. }) {
        // It may have been in the way at the start.
        shell.offer_recovery();
    }
}

pub(crate) fn button(ui: &mut Ui, id: &str, text: &str, reason: Option<&str>) -> bool {
    let r = ui.add_enabled(reason.is_none(), Button::new(text)).tag_with(id, text, "button", reason, Value::Null);
    r.on_disabled_hover_text(reason.unwrap_or_default()).clicked()
}

/// The body functions return whether the dialog stays open.
fn unsaved(shell: &mut Shell, ui: &mut Ui, then: &CommandCall) -> bool {
    ui.heading("Unsaved changes");
    ui.label("The scene has changes that are not saved.");
    ui.add_space(8.0);
    let save = shell.availability("file.save", &Map::new());
    ui.horizontal(|ui| {
        if button(ui, "dialog.unsaved.save", "Save", save.reason.as_deref()) {
            // Without a file name this opens the file dialog, and the first command is dropped.
            if shell.dispatch(&CommandCall::new("file.save")).is_ok() && !shell.engine().is_dirty() {
                shell.dispatch(then).ok();
            }
            return false;
        }
        if button(ui, "dialog.unsaved.discard", "Discard Changes", None) {
            shell.dispatch(&then.clone().with("discard", true)).ok();
            return false;
        }
        !button(ui, "dialog.unsaved.cancel", "Cancel", None)
    })
    .inner
}

fn changed(shell: &mut Shell, ui: &mut Ui, path: &Path) -> bool {
    ui.heading("The file has changed");
    ui.label(format!("Another program has written {} since it was opened or saved here.", path.display()));
    ui.label("Replacing it loses what the other program wrote.");
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if button(ui, "dialog.changed.as", "Save As...", None) {
            shell.dispatch(&CommandCall::new("file.save_as")).ok();
            return false;
        }
        if button(ui, "dialog.changed.replace", "Replace", None) {
            shell.dispatch(&CommandCall::new("file.save").with("overwrite", true)).ok();
            return false;
        }
        !button(ui, "dialog.changed.cancel", "Cancel", None)
    })
    .inner
}

fn file(shell: &mut Shell, ui: &mut Ui, f: &mut FileDialog) -> bool {
    let spec = shell.registry().get(&f.call.command).copied();
    let opening = matches!(f.call.command.as_str(), "file.open" | "file.import_obj" | "keys.import");
    let extension = match f.call.command.as_str() {
        "file.export_obj" | "file.import_obj" => "obj",
        "file.export_stl" => "stl",
        "file.capture_view" => "png",
        "keys.export" | "keys.import" => "json",
        _ => "i7mesh",
    };
    ui.heading(spec.map_or("File", |s| s.label));
    ui.horizontal(|ui| {
        if button(ui, "dialog.file.up", "Up", None) {
            f.dir.pop();
        }
        ui.monospace(f.dir.display().to_string());
    });
    let mut entries: Vec<(bool, String)> = std::fs::read_dir(&f.dir)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok().filter(|n| !n.starts_with('.'))?;
            Some((!e.path().is_dir(), name))
        })
        .filter(|(is_file, name)| !is_file || Path::new(name).extension().is_some_and(|x| x.eq_ignore_ascii_case(extension)))
        .collect();
    entries.sort();
    ScrollArea::vertical().max_height(240.0).auto_shrink([false, false]).show(ui, |ui| {
        for (is_file, name) in entries {
            let text = if is_file { name.clone() } else { format!("{name}/") };
            let r = ui.selectable_label(is_file && f.name == name, &text).tag(format!("dialog.file.entry.{name}"), &text, "row");
            if r.clicked() {
                if is_file {
                    f.name = name;
                } else {
                    f.dir.push(name);
                }
            }
        }
    });
    let entered = ui.horizontal(|ui| {
        ui.label("Name");
        let r = ui.add(TextEdit::singleline(&mut f.name).id_salt("file name").desired_width(360.0));
        let r = r.tag_with("dialog.file.name", "Name", "field", None, Value::from(f.name.as_str()));
        if !std::mem::replace(&mut f.shown, true) {
            r.request_focus();
        }
        if r.changed() {
            f.error = None;
        }
        r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    });
    let entered = entered.inner;
    let mut path = f.dir.join(f.name.trim());
    // A folder is gone into and never written over.
    let folder = !f.name.trim().is_empty() && path.is_dir();
    if !folder && path.extension().is_none() {
        path.set_extension(extension);
    }
    let exists = !folder && !f.name.trim().is_empty() && path.exists();
    if let Some(e) = &f.error {
        ui.colored_label(theme::of(ui.ctx()).error, e).tag("dialog.file.error", e, "label");
    } else if exists && !opening {
        ui.colored_label(theme::of(ui.ctx()).accent, "This file exists and will be replaced.");
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let reason = f.name.trim().is_empty().then_some("Enter a name");
        let text = if folder {
            "Go to Folder"
        } else if opening {
            "Open"
        } else if exists {
            "Replace"
        } else {
            "Save"
        };
        // Enter does not replace a file; that takes the button.
        let enter = entered && reason.is_none() && (opening || !exists);
        let go = button(ui, "dialog.file.ok", text, reason) || enter;
        if go && folder {
            // Without "..", so that Up leads where it should.
            f.dir = path.canonicalize().unwrap_or_else(|_| path.clone());
            f.name.clear();
            f.error = None;
            f.shown = false;
        } else if go {
            let mut call = f.call.clone().with("path", path.to_string_lossy().into_owned());
            if exists && !opening {
                call = call.with("overwrite", true);
            }
            match shell.dispatch(&call) {
                Ok(_) => return false,
                Err(e) => f.error = Some(e.to_string()),
            }
        }
        !button(ui, "dialog.file.cancel", "Cancel", None)
    })
    .inner
}

fn recover(shell: &mut Shell, ui: &mut Ui) -> bool {
    ui.heading("Recover unsaved work");
    ui.label("The program ended without closing these scenes. Copies of them were kept:");
    ui.add_space(6.0);
    let mut stay = !shell.recovered().is_empty();
    let found: Vec<_> = shell.recovered().iter().map(|f| (f.id.clone(), f.title(), f.about())).collect();
    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
        egui::Grid::new("recovered").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
            for (i, (id, title, about)) in found.iter().enumerate() {
                ui.label(title).tag(format!("dialog.recover.name.{i}"), title, "label").on_hover_text(about);
                if button(ui, &format!("dialog.recover.open.{i}"), "Recover", None) {
                    // With changes in the open scene this asks first, in another dialog.
                    let r = shell.dispatch(&CommandCall::new("file.recover").with("id", id.as_str()));
                    stay &= r.is_err();
                }
                if button(ui, &format!("dialog.recover.delete.{i}"), "Delete", None) {
                    shell.dispatch(&CommandCall::new("file.discard_recovered").with("id", id.as_str())).ok();
                    stay &= !shell.recovered().is_empty();
                }
                ui.end_row();
            }
        });
    });
    ui.add_space(8.0);
    ui.weak("What is left here can be opened later with File > Recover Unsaved Work.");
    stay & !button(ui, "dialog.recover.close", "Later", None)
}

fn notice(ui: &mut Ui, heading: &str, text: &str) -> bool {
    ui.heading(heading);
    ui.label(text).tag("dialog.notice.text", text, "label");
    ui.add_space(8.0);
    !button(ui, "dialog.notice.close", "Close", None)
}

fn about(ui: &mut Ui) -> bool {
    ui.heading("i7mesh");
    let version = format!("Version {}", mesh_control::version());
    ui.label(&version).tag("dialog.about.version", &version, "label");
    if mesh_control::BUILD.is_none() {
        ui.weak("A development build, not a release.");
    }
    ui.label("A polygon modeler.");
    ui.weak("The licenses of the libraries in it are in THIRD-PARTY.txt beside the program.");
    !button(ui, "dialog.about.close", "Close", None)
}
