//! Commands the shell runs itself: files, cameras, panes, tools and windows.

use crate::dialogs::Dialog;
use crate::menu_bar::Palette;
use crate::prefs::{self, Prefs};
use crate::workspace::Layout;
use crate::{AppRequest, Binding, KeyCombo, Keymap, PaneId, ShelfButton, Shell, Shelves, Tool, menus};
use mesh_core::{DQuat, LengthUnit, Support};
use mesh_scene::{CommandCall, CommandError, CommandOutcome, CommandSpec, Needs, ParamSpec, Params, Scope};
use mesh_store::{ExportScope, ObjOptions, StlOptions, StoreError};
use mesh_view::{Camera, Feature, Projection, Shading, SmoothPreview, ViewPreset, support};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

type Outcome = Result<CommandOutcome, CommandError>;

pub(crate) struct ShellCommand {
    pub spec: CommandSpec,
    pub run: fn(&mut Shell, &Params) -> Outcome,
}

const fn cmd(spec: CommandSpec, run: fn(&mut Shell, &Params) -> Outcome) -> ShellCommand {
    ShellCommand { spec, run }
}

const fn shell(id: &'static str, label: &'static str, help: &'static str) -> CommandSpec {
    CommandSpec::new(Scope::Shell, id, label, help)
}

/// Listed and visible, not runnable. The reason comes from the support function.
const fn planned(id: &'static str, label: &'static str, help: &'static str, why: fn() -> Support) -> ShellCommand {
    // `Shell::execute` refuses before this can run.
    cmd(shell(id, label, help).support(why), |_, _| Err(CommandError::Unavailable("This is not implemented yet".into())))
}

const PRESETS: &[&str] = &["perspective", "top", "front", "side"];
const SHADINGS: &[&str] = &["wireframe", "solid", "textured"];
const TOGGLES: &[&str] = &["wire_overlay", "xray", "backface_cull", "grid", "statistics", "lock_rotation", "origin", "view_axes"];
/// The same as in the menus.
const TOGGLE_LABELS: &[&str] =
    &["Wire on Shaded", "X-Ray", "Hide Back Faces", "Grid", "Statistics", "Lock Rotation", "Origin", "View Axes"];
const SMOOTH: &[&str] = &["off", "cage_and_smooth", "smooth"];
const PANES: &[&str] = &["top", "persp", "front", "side"];
const PANELS: &[&str] = &["outliner", "channels", "shelf", "toolbox"];
const UNITS: &[&str] = &["mm", "cm", "m", "in", "ft"];

const PANE: ParamSpec =
    ParamSpec::choice("pane", "Pane", PANES, "persp").help("The active pane when left out").optional().per_call();
const PATH: ParamSpec = ParamSpec::text("path", "File").help("Asks when left out").per_call();
const DISCARD: ParamSpec = ParamSpec::bool("discard", "Discard unsaved changes", false).per_call();
const OVERWRITE: ParamSpec = ParamSpec::bool("overwrite", "Replace an existing file", false).per_call();
const OVERWRITE_CHANGED: ParamSpec =
    ParamSpec::bool("overwrite", "Replace the file even if another program has changed it", false).per_call();
const EXPORT_UNIT: ParamSpec = ParamSpec::choice("unit", "Unit", UNITS, "mm").help("What one unit in the file means");
const SELECTED_ONLY: ParamSpec = ParamSpec::bool("selected_only", "Selected objects only", false);

const SHELF: ParamSpec =
    ParamSpec::integer("shelf", "Shelf", 0).min(0.0).help("The tab, from 0; the open one when left out").optional();
const INDEX: ParamSpec = ParamSpec::integer("index", "Button", 0).min(0.0).help("From 0").required();

const SNAPPING: fn() -> Support = || support(Feature::Snapping);

const SERVER: fn() -> Support = || Support::Planned("The project server is not part of this version");
const UV: fn() -> Support = || Support::Planned("UV editing is not implemented yet");

pub(crate) const SHELL_COMMANDS: &[ShellCommand] = &[
    cmd(shell("file.new", "New Scene", "Start with an empty document").params(&[DISCARD]), |s, p| {
        if !guard(s, p, "file.new", Map::new()) {
            return Ok(ask());
        }
        s.engine_mut().load_document(Default::default(), false);
        s.file = None;
        s.on_disk = None;
        Ok(CommandOutcome::message("New scene"))
    }),
    cmd(
        shell("file.open", "Open", "Open a local .i7mesh file")
            .params(&[PATH, DISCARD])
            .support(|| mesh_store::support(mesh_store::Feature::LoadSnapshot)),
        |s, p| {
            let Some(path) = p.opt_text("path").map(PathBuf::from) else {
                return Ok(file_dialog(s, "file.open", Map::new()));
            };
            if !guard(s, p, "file.open", Map::from_iter([("path".to_owned(), json!(path))])) {
                return Ok(ask());
            }
            let r = mesh_store::load(&path).map_err(io)?;
            s.engine_mut().load_document(r.document, true);
            opened(s, &path);
            Ok(CommandOutcome {
                data: json!({"warnings": r.warnings}),
                ..CommandOutcome::message(noting(format!("Opened {}", path.display()), &r.warnings))
            })
        },
    ),
    cmd(
        shell("file.save", "Save", "Save to the local file")
            .params(&[OVERWRITE_CHANGED])
            .support(|| mesh_store::support(mesh_store::Feature::SaveSnapshot)),
        |s, p| match s.file.clone() {
            Some(path) if !p.flag("overwrite") && changed_on_disk(s) => Ok(ask_changed(s, &path)),
            Some(path) => save(s, &path),
            None => Ok(file_dialog(s, "file.save_as", Map::new())),
        },
    ),
    cmd(
        shell("file.save_as", "Save As", "Save to another local file")
            .params(&[PATH, OVERWRITE])
            .support(|| mesh_store::support(mesh_store::Feature::SaveSnapshot)),
        |s, p| {
            let Some(path) = p.opt_text("path").map(PathBuf::from) else {
                return Ok(file_dialog(s, "file.save_as", Map::new()));
            };
            let current = s.file.as_deref() == Some(&path);
            if current && !p.flag("overwrite") && changed_on_disk(s) {
                return Ok(ask_changed(s, &path));
            }
            allow_write(&path, current || p.flag("overwrite"))?;
            save(s, &path)
        },
    ),
    cmd(
        shell("file.export_obj", "OBJ", "Write polygons as Wavefront OBJ")
            .params(&[PATH, OVERWRITE, EXPORT_UNIT, SELECTED_ONLY])
            .support(|| mesh_store::support(mesh_store::Feature::ExportObj)),
        |s, p| {
            export(s, p, "file.export_obj", |doc, scope, path, unit, _| {
                mesh_store::export_obj(doc, scope, path, &ObjOptions { unit })
            })
        },
    ),
    cmd(
        shell("file.export_stl", "STL", "Write triangles as STL for printing")
            .params(&[PATH, OVERWRITE, EXPORT_UNIT, SELECTED_ONLY, ParamSpec::bool("ascii", "Text format", false)])
            .support(|| mesh_store::support(mesh_store::Feature::ExportStl)),
        |s, p| {
            export(s, p, "file.export_stl", |doc, scope, path, unit, p| {
                mesh_store::export_stl(doc, scope, path, &StlOptions { unit, ascii: p.flag("ascii") })
            })
        },
    ),
    planned("file.export_3mf", "3MF", "Write a 3MF print package", || mesh_store::support(mesh_store::Feature::Export3mf)),
    planned("file.export_glb", "GLB", "Write a binary glTF for games", || mesh_store::support(mesh_store::Feature::ExportGlb)),
    cmd(
        shell("file.import_obj", "OBJ", "Add the objects of an OBJ file")
            .params(&[PATH, EXPORT_UNIT])
            .support(|| mesh_store::support(mesh_store::Feature::ImportObj)),
        |s, p| {
            let Some(path) = p.opt_text("path").map(PathBuf::from) else {
                return Ok(file_dialog(s, "file.import_obj", p.0.clone()));
            };
            let unit = LengthUnit::from_symbol(p.text("unit")).unwrap_or_default();
            let r = mesh_store::import_obj(&path, &mesh_store::ObjImportOptions { unit }).map_err(io)?;
            let data = json!({"objects": r.objects.len(), "warnings": r.warnings});
            let warnings = r.warnings.clone();
            let label = format!("Import {}", path.file_name().unwrap_or_default().to_string_lossy());
            let done = s.engine_mut().import(label, |doc| r.insert_into(doc).map_err(io))?;
            Ok(CommandOutcome { data, message: noting(done.message, &warnings), ..done })
        },
    ),
    planned("file.import_stl", "STL", "Add the triangles of an STL file", || mesh_store::support(mesh_store::Feature::ImportStl)),
    cmd(
        shell("file.capture_view", "Capture View", "Save a pane as a PNG image, without highlights").params(&[
            PATH,
            OVERWRITE,
            ParamSpec::integer("scale", "Size factor", 2).range(1.0, 8.0).help("Pixels of the image per pixel of the pane"),
            ParamSpec::bool("grid", "With the grid", false),
            PANE,
        ]),
        capture_view,
    ),
    cmd(shell("file.clear_recent", "Clear Recent Files", "Forget the files opened lately"), |s, _| {
        s.recent.clear();
        Ok(CommandOutcome::message("Clear recent files"))
    }),
    cmd(shell("file.quit", "Quit", "Close the program").params(&[DISCARD]), |s, p| {
        if !guard(s, p, "file.quit", Map::new()) {
            return Ok(ask());
        }
        s.request(AppRequest::Quit);
        Ok(CommandOutcome::unchanged("Quit"))
    }),
    planned("project.connect", "Connect to Server", "Sign in to a project server", SERVER),
    planned("project.browse", "Project Library", "Browse shared components", SERVER),
    planned("project.save_to_server", "Save to Server", "Store a revision on the server", SERVER),
    planned("project.promote", "Promote Revision", "Move a channel to this revision", SERVER),
    planned("select.uv_mode", "UV Mode", "Pick texture coordinates", UV),
    planned("uv.project", "Project UVs", "Create UVs by projection", UV),
    planned("uv.unfold", "Unfold", "Flatten UV shells", UV),
    planned("uv.pack", "Pack", "Arrange UV shells in the unit square", UV),
    planned("uv.editor", "UV Editor", "Show the UV pane", UV),
    cmd(
        shell("view.frame_selection", "Frame Selection", "Fit the selection in the pane")
            .params(&[ParamSpec::bool("all_panes", "All panes", false).per_call(), PANE]),
        |s, p| {
            let mut b = s.engine().selection().world_bounds(s.engine().document());
            if b.is_empty() {
                b = s.engine().document().scene_bounds();
            }
            frame(s, p, b, "Frame selection")
        },
    ),
    cmd(
        shell("view.frame_all", "Frame All", "Fit everything visible in the pane")
            .params(&[ParamSpec::bool("all_panes", "All panes", false).per_call(), PANE]),
        |s, p| {
            let b = s.engine().document().scene_bounds();
            frame(s, p, b, "Frame all")
        },
    ),
    cmd(
        shell("view.preset", "Camera", "Look from a standard direction")
            .params(&[ParamSpec::choice("preset", "View", PRESETS, "perspective").required().per_call(), PANE]),
        |s, p| {
            let preset = ViewPreset::ALL[index(PRESETS, p.text("preset"))];
            set_camera(s, p, |c| {
                let focus = c.focus;
                *c = Camera { focus, ..Camera::new(preset) };
            });
            Ok(CommandOutcome::message(format!("{} view", preset.label())))
        },
    ),
    cmd(
        shell("view.camera", "Set Camera", "Place the camera by numbers").params(&[
            ParamSpec::point("focus", "Focus", [0.0; 3]).optional().per_call(),
            ParamSpec::angle("yaw", "Yaw", 0.0).help("Turn about Y; 0 looks along -Z").optional().per_call(),
            ParamSpec::angle("pitch", "Pitch", 0.0).help("Positive looks up").range(-90.0, 90.0).optional().per_call(),
            ParamSpec::length("height", "Visible height", 0.2).help("At the focus").range(1e-5, 1e6).optional().per_call(),
            PANE,
        ]),
        |s, p| {
            set_camera(s, p, |c| {
                c.focus = p.opt_vec3("focus").unwrap_or(c.focus);
                if p.opt_num("yaw").is_some() || p.opt_num("pitch").is_some() {
                    let angle = |n| p.opt_num(n).unwrap_or(0.0).to_radians();
                    c.rotation = DQuat::from_rotation_y(angle("yaw")) * DQuat::from_rotation_x(angle("pitch"));
                }
                if let Some(h) = p.opt_num("height") {
                    match &mut c.projection {
                        Projection::Perspective { fov_y } => c.distance = h * 0.5 / (*fov_y * 0.5).tan(),
                        Projection::Orthographic { height } => *height = h,
                    }
                }
            });
            Ok(CommandOutcome::message("Set camera"))
        },
    ),
    cmd(shell("view.previous_camera", "Previous Camera", "Step back in the camera history").params(&[PANE]), |s, p| {
        let id = pane(s, p);
        let done = s.workspace.pane_mut(id).step_camera(true);
        if done { Ok(CommandOutcome::message("Previous camera")) } else { Ok(CommandOutcome::unchanged("No earlier camera")) }
    }),
    cmd(shell("view.next_camera", "Next Camera", "Step forward in the camera history").params(&[PANE]), |s, p| {
        let id = pane(s, p);
        let done = s.workspace.pane_mut(id).step_camera(false);
        if done { Ok(CommandOutcome::message("Next camera")) } else { Ok(CommandOutcome::unchanged("No later camera")) }
    }),
    cmd(
        shell("view.shading", "Shading", "Choose how surfaces are drawn")
            .params(&[ParamSpec::choice("mode", "Mode", SHADINGS, "solid").required().per_call(), PANE]),
        |s, p| {
            let id = pane(s, p);
            let mode = p.text("mode");
            s.workspace.pane_mut(id).display.shading =
                [Shading::Wireframe, Shading::Solid, Shading::Textured][index(SHADINGS, mode)];
            Ok(CommandOutcome::message(format!("Shading {mode}")))
        },
    ),
    cmd(
        shell("view.toggle", "Toggle Display", "Switch one display option of the pane")
            .params(&[ParamSpec::choice("what", "Option", TOGGLES, "wire_overlay").required().per_call(), PANE]),
        |s, p| {
            let id = pane(s, p);
            let what = p.text("what");
            let Some(flag) = display_flag(s, id, what) else {
                return Err(CommandError::BadParameter { name: "what".into(), problem: "is unknown".into() });
            };
            *flag = !*flag;
            let state = if *flag { "on" } else { "off" };
            Ok(CommandOutcome::message(format!("{} {state}", TOGGLE_LABELS[index(TOGGLES, what)])))
        },
    ),
    cmd(
        shell("view.smooth_preview", "Smooth Preview", "Show the subdivided surface without changing the mesh")
            .params(&[ParamSpec::choice("level", "Show", SMOOTH, "off").required().per_call(), PANE]),
        |s, p| {
            let id = pane(s, p);
            let level = p.text("level");
            s.workspace.pane_mut(id).display.smooth_preview =
                [SmoothPreview::Off, SmoothPreview::CageAndSmooth, SmoothPreview::Smooth][index(SMOOTH, level)];
            let shown = ["Show the mesh as it is", "Show the cage and its smooth preview", "Show only the smooth preview"];
            Ok(CommandOutcome::message(shown[index(SMOOTH, level)]))
        },
    ),
    cmd(shell("display.grid_toggle", "Grid", "Show or hide the grid in all panes"), |s, _| {
        s.grid.visible = !s.grid.visible;
        Ok(CommandOutcome::message(if s.grid.visible { "Grid on" } else { "Grid off" }))
    }),
    cmd(
        shell("display.grid", "Grid Settings", "Set the size and spacing of the grid").params(&[
            ParamSpec::length("extent", "Half width", 0.12).range(1e-6, 1e5),
            ParamSpec::length("major_every", "Major lines every", 0.01).range(1e-7, 1e4),
            ParamSpec::integer("subdivisions", "Subdivisions", 5).range(1.0, 100.0),
            ParamSpec::bool("show_axes", "Axes", true),
            ParamSpec::bool("show_minor", "Minor lines", true),
            ParamSpec::bool("show_labels", "Distance labels", false),
        ]),
        |s, p| {
            s.grid = mesh_view::GridSettings {
                visible: true,
                extent: p.num("extent"),
                major_every: p.num("major_every"),
                subdivisions: p.count("subdivisions"),
                show_axes: p.flag("show_axes"),
                show_minor: p.flag("show_minor"),
                show_labels: p.flag("show_labels"),
            };
            // The options always describe the grid on screen.
            if let Some(spec) = s.registry().get("display.grid").copied() {
                s.engine_mut().options.save(spec.id, spec.params, p);
            }
            Ok(CommandOutcome::message("Grid settings"))
        },
    ),
    cmd(shell("layout.single", "Single Pane", "Show only the active pane"), |s, _| layout(s, Layout::Single)),
    cmd(shell("layout.two_side", "Two Panes", "Top and perspective side by side"), |s, _| layout(s, Layout::TwoSide)),
    cmd(shell("layout.two_stacked", "Two Panes, Stacked", "Perspective above front"), |s, _| layout(s, Layout::TwoStacked)),
    cmd(shell("layout.four", "Four Panes", "Top, perspective, front and side"), |s, _| layout(s, Layout::Four)),
    cmd(
        shell("layout.toggle_maximize", "Maximize / Restore Pane", "Fill the window with one pane, or go back (tap Space)")
            .params(&[PANE]),
        |s, p| {
            let id = pane(s, p);
            s.workspace.toggle_maximize(id);
            Ok(CommandOutcome::message(if s.workspace.maximized.is_some() { "Maximize pane" } else { "Restore panes" }))
        },
    ),
    cmd(
        shell("panel.toggle", "Toggle Panel", "Show or hide a side panel").params(&[ParamSpec::choice(
            "panel", "Panel", PANELS, "outliner",
        )
        .required()
        .per_call()]),
        |s, p| {
            let name = p.text("panel");
            let Some(on) = panel_flag(s, name) else {
                return Err(CommandError::BadParameter { name: "panel".into(), problem: "is unknown".into() });
            };
            *on = !*on;
            let label = ["Outliner", "Channel Box", "Shelf", "Toolbox"][index(PANELS, name)];
            Ok(CommandOutcome::message(format!("{} {label}", if *on { "Show" } else { "Hide" })))
        },
    ),
    cmd(shell("tool.select", "Select", "Pick objects or components"), |s, _| set_tool(s, Tool::Select)),
    cmd(shell("tool.move", "Move", "Move with the manipulator").support(|| Tool::Move.support()), |s, _| set_tool(s, Tool::Move)),
    cmd(shell("tool.rotate", "Rotate", "Turn with the manipulator").support(|| Tool::Rotate.support()), |s, _| {
        set_tool(s, Tool::Rotate)
    }),
    cmd(shell("tool.scale", "Scale", "Scale with the manipulator").support(|| Tool::Scale.support()), |s, _| {
        set_tool(s, Tool::Scale)
    }),
    cmd(shell("tool.last", "Last Tool", "Go back to the tool used before"), |s, _| set_tool(s, s.last_tool)),
    cmd(
        shell("tool.handle_size", "Manipulator Size", "Make the handles larger or smaller").params(&[ParamSpec::number(
            "factor", "Factor", 1.2,
        )
        .range(0.1, 10.0)
        .per_call()]),
        |s, p| {
            let handle_size = (s.prefs.handle_size * p.num("factor")).clamp(30.0, 400.0);
            s.set_prefs(Prefs { handle_size, ..s.prefs });
            Ok(CommandOutcome::message(format!("Manipulator size {handle_size:.0}")))
        },
    ),
    planned("tool.multi_cut", "Multi-Cut", "Cut across faces by clicking points", || {
        Support::Planned("The Multi-Cut tool is not implemented yet")
    }),
    planned("tool.soft_select", "Soft Selection", "Let edits fall off around the selection", || {
        Support::Planned("Soft selection is not implemented yet")
    }),
    planned("view.isolate", "Isolate Selection", "Show only the selection in this pane", || {
        Support::Planned("Isolating in one pane is not implemented yet; hide the rest instead")
    }),
    cmd(
        shell("tool.pivot_mode", "Edit Pivot", "Drag the pivot instead of the object; or hold D")
            .support(|| Tool::Move.support()),
        |s, _| latch(s, "pivot", "Edit pivot"),
    ),
    cmd(shell("snap.grid", "Snap to Grid", "Moves land on the grid; or hold X").support(SNAPPING), |s, _| {
        latch(s, "grid", "Snap to grid")
    }),
    cmd(shell("snap.edge", "Snap to Edges", "Moves land on edges; or hold C").support(SNAPPING), |s, _| {
        latch(s, "edge", "Snap to edges")
    }),
    cmd(shell("snap.vertex", "Snap to Vertices", "Moves land on vertices and pivots; or hold V").support(SNAPPING), |s, _| {
        latch(s, "vertex", "Snap to vertices")
    }),
    cmd(shell("snap.step", "Snap in Steps", "Move, rotate and scale by fixed amounts; or hold J").support(SNAPPING), |s, _| {
        latch(s, "step", "Snap in steps")
    }),
    cmd(
        shell("window.options", "Command Options", "Open the option box of a command").params(&[ParamSpec::text(
            "command", "Command",
        )
        .required()
        .per_call()]),
        |s, p| {
            let spec = *s.registry().get(p.text("command")).ok_or_else(|| CommandError::Unknown(p.text("command").to_owned()))?;
            if let Some(why) = (spec.support)().reason() {
                return Err(CommandError::Unavailable(why.to_owned()));
            }
            s.open_options(spec.id);
            Ok(CommandOutcome::message(format!("{} options", spec.label)))
        },
    ),
    cmd(
        shell("window.tear_off", "Tear Off Menu", "Keep a menu open as a palette, or close it").params(&[ParamSpec::text(
            "menu", "Menu",
        )
        .required()
        .per_call()]),
        |s, p| {
            let menu = menus::find(p.text("menu"))
                .ok_or_else(|| CommandError::BadParameter { name: "menu".into(), problem: "is not a menu".into() })?;
            let open = s.is_torn_off(menu.id);
            if open {
                s.tear_offs.retain(|p| p.menu != menu.id);
            } else {
                s.tear_offs.push(Palette { menu: menu.id, at: None });
            }
            Ok(CommandOutcome::message(format!("{} {} palette", if open { "Close" } else { "Open" }, menu.label)))
        },
    ),
    cmd(shell("window.shortcuts", "Keyboard Shortcuts", "Look up and change keys"), |s, _| {
        s.open_shortcuts();
        Ok(CommandOutcome::message("Keyboard shortcuts"))
    }),
    cmd(shell("window.about", "About i7mesh", "Version and credits"), |s, _| {
        s.dialog = Some(Dialog::About);
        Ok(CommandOutcome::message("About i7mesh"))
    }),
    cmd(shell("window.preferences", "Preferences", "Snapping steps, handles, delays and camera buttons"), |s, _| {
        s.open_options(prefs::COMMAND);
        Ok(CommandOutcome::message("Preferences"))
    }),
    cmd(shell(prefs::COMMAND, "Preferences", "Applies at once and is kept for the next start").params(prefs::PARAMS), |s, p| {
        s.set_prefs(Prefs::from(p));
        Ok(CommandOutcome::message("Set preferences"))
    }),
    cmd(shell("window.hotbox", "Hotbox", "All menus in one place; or hold Space"), |s, _| {
        s.open_hotbox(None, true);
        Ok(CommandOutcome::message("Hotbox"))
    }),
    cmd(shell("window.marking_menu", "Pick Menu", "List of pick modes and actions; or click the right button"), |s, _| {
        let pane = s.workspace.maximized.unwrap_or(s.workspace.active);
        let Some(rect) = s.workspace.pane(pane).rect else {
            return Err(CommandError::Failed("The pane is not shown yet".into()));
        };
        s.context = Some(crate::radial::ContextList { at: rect.center(), pane });
        Ok(CommandOutcome::message("Pick menu"))
    }),
    cmd(shell("outliner.rename", "Rename in Outliner", "Type a new name into the row").needs(Needs::Objects(1)), |s, _| {
        let doc = s.engine().document().clone();
        if let Some(n) = s.engine().selection().active_object() {
            s.panels.outliner = true;
            s.outliner.rename(&doc, n);
        }
        Ok(CommandOutcome::unchanged("Type a name"))
    }),
    cmd(
        shell("outliner.expand", "Expand Outliner", "Open or close all rows")
            .params(&[ParamSpec::bool("open", "Open", true).required().per_call()]),
        |s, p| {
            let doc = s.engine().document().clone();
            s.outliner.expand_all(&doc, p.flag("open"));
            Ok(CommandOutcome::message(if p.flag("open") { "Expand all" } else { "Collapse all" }))
        },
    ),
    cmd(
        shell("shelf.show", "Show Shelf", "Switch to a shelf tab")
            .params(&[ParamSpec::integer("shelf", "Shelf", 0).min(0.0).required().per_call()]),
        |s, p| Ok(CommandOutcome::message(format!("{} shelf", s.shelves.show(p.count("shelf") as usize)?))),
    ),
    cmd(
        shell("shelf.add", "Add Shelf Button", "Put a command on a shelf").params(&[
            ParamSpec::text("command", "Command").required().per_call(),
            ParamSpec::json("params", "Pinned parameters").per_call(),
            ParamSpec::text("text", "Text").help("The label of the command when left out").per_call(),
            SHELF.per_call(),
        ]),
        |s, p| {
            let id = p.text("command");
            let spec = *s.registry().get(id).ok_or_else(|| CommandError::Unknown(id.to_owned()))?;
            let params = object(p, "params")?;
            // Checked now rather than at the first click.
            for (name, v) in &params {
                let known = spec.params.iter().find(|x| x.name == name).ok_or_else(|| CommandError::BadParameter {
                    name: name.clone(),
                    problem: format!("is not a parameter of {id}"),
                })?;
                known.canonical(v, s.engine().document().display_unit)?;
            }
            let fixed = params.values().filter_map(Value::as_str).map(menus::title_case).next();
            let text = p.opt_text("text").map(str::to_owned).or(fixed).unwrap_or_else(|| spec.label.to_owned());
            let message = format!("Add {text} to the shelf");
            s.shelves.add(shelf(p), ShelfButton { text, command: id.to_owned(), params })?;
            Ok(CommandOutcome::message(message))
        },
    ),
    cmd(
        shell("shelf.remove", "Remove Shelf Button", "Take a button off the shelf").params(&[INDEX.per_call(), SHELF.per_call()]),
        |s, p| {
            let b = s.shelves.remove(shelf(p), p.count("index") as usize)?;
            Ok(CommandOutcome::message(format!("Remove {} from the shelf", b.text)))
        },
    ),
    cmd(
        shell("shelf.move", "Move Shelf Button", "Move a button left or right").params(&[
            INDEX.per_call(),
            ParamSpec::integer("by", "Places", 1).help("Negative is left").per_call(),
            SHELF.per_call(),
        ]),
        |s, p| {
            s.shelves.shift(shelf(p), p.count("index") as usize, p.int("by"))?;
            Ok(CommandOutcome::message("Move button"))
        },
    ),
    cmd(
        shell("shelf.pin", "Pin Shelf Button", "Let a button keep the current settings of its command, or follow them")
            .params(&[INDEX.per_call(), ParamSpec::bool("pinned", "Pinned", true).per_call(), SHELF.per_call()]),
        |s, p| s.pin_shelf_button(shelf(p), p.count("index") as usize, p.flag("pinned")),
    ),
    cmd(shell("shelf.new_tab", "New Shelf", "Add an empty shelf tab").params(&[SHELF_NAME]), |s, p| {
        let name = shelf_name(p)?;
        s.shelves.new_tab(&name);
        Ok(CommandOutcome::message(format!("New shelf {name}")))
    }),
    cmd(shell("shelf.rename_tab", "Rename Shelf", "Rename the open shelf tab").params(&[SHELF_NAME]), |s, p| {
        let name = shelf_name(p)?;
        s.shelves.rename_tab(&name)?;
        Ok(CommandOutcome::message(format!("Rename shelf to {name}")))
    }),
    cmd(shell("shelf.remove_tab", "Remove Shelf", "Remove the open shelf tab and its buttons"), |s, _| {
        Ok(CommandOutcome::message(format!("Remove shelf {}", s.shelves.remove_tab()?.name)))
    }),
    cmd(shell("shelf.reset", "Reset Shelves", "Bring back the shelves the program came with"), |s, _| {
        s.shelves = Shelves::default();
        Ok(CommandOutcome::message("Reset shelves"))
    }),
    cmd(
        shell("keys.bind", "Bind Key", "Give a command a key").params(&[
            KEYS,
            ParamSpec::text("command", "Command").required().per_call(),
            ParamSpec::json("params", "Parameters").per_call(),
            ParamSpec::text("instead_of", "Instead of").help("A key of the command that is given up").per_call(),
            ParamSpec::bool("replace", "Take the key from another command", false).per_call(),
        ]),
        |s, p| {
            let id = p.text("command").to_owned();
            let spec = *s.registry().get(&id).ok_or_else(|| CommandError::Unknown(id.clone()))?;
            let keys = combo("keys", p.text("keys"))?;
            let old = p.opt_text("instead_of").map(|t| combo("instead_of", t)).transpose()?;
            let new = Binding { keys, command: id, params: object(p, "params")? };
            s.keymap_mut().bind(new, old, p.flag("replace")).map_err(CommandError::Failed)?;
            Ok(CommandOutcome::message(format!("{keys} runs {}", spec.label)))
        },
    ),
    cmd(shell("keys.unbind", "Unbind Key", "Take a key away from its command").params(&[KEYS]), |s, p| {
        let keys = combo("keys", p.text("keys"))?;
        match s.keymap_mut().unbind(&keys) {
            Some(_) => Ok(CommandOutcome::message(format!("{keys} is free"))),
            None => Ok(CommandOutcome::unchanged(format!("{keys} was not used"))),
        }
    }),
    cmd(shell("keys.reset", "Reset Keys", "Bring back the keys of the Classic Modeling profile"), |s, _| {
        *s.keymap_mut() = Keymap::default();
        Ok(CommandOutcome::message("Reset keys"))
    }),
];

const KEYS: ParamSpec = ParamSpec::text("keys", "Keys").help("Like Ctrl+Shift+D").required().per_call();
const SHELF_NAME: ParamSpec = ParamSpec::text("name", "Name").required().per_call();

fn shelf(p: &Params) -> Option<usize> {
    p.opt_num("shelf").map(|v| v as usize)
}

fn shelf_name(p: &Params) -> Result<String, CommandError> {
    let name = mesh_scene::one_line(p.text("name"));
    if name.is_empty() {
        return Err(CommandError::BadParameter { name: "name".into(), problem: "must not be empty".into() });
    }
    Ok(name)
}

fn combo(name: &str, text: &str) -> Result<KeyCombo, CommandError> {
    let bad = || CommandError::BadParameter { name: name.into(), problem: format!("'{text}' is not a key combination") };
    KeyCombo::parse(text).ok_or_else(bad)
}

/// A JSON object parameter; empty when left out.
fn object(p: &Params, name: &str) -> Result<Map<String, Value>, CommandError> {
    match p.get(name) {
        None => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(_) => Err(CommandError::BadParameter { name: name.into(), problem: "must be an object".into() }),
    }
}

/// Switches a kind of snapping, or pivot editing.
fn latch(s: &mut Shell, name: &str, label: &str) -> Outcome {
    let on = s.latched.flag(name).is_some_and(|f| {
        *f = !*f;
        *f
    });
    Ok(CommandOutcome::message(format!("{label} {}", if on { "on" } else { "off" })))
}

fn capture_view(s: &mut Shell, p: &Params) -> Outcome {
    let Some(path) = p.opt_text("path").map(PathBuf::from) else {
        let mut params = p.0.clone();
        params.remove("overwrite");
        return Ok(file_dialog(s, "file.capture_view", params));
    };
    allow_write(&path, p.flag("overwrite"))?;
    let id = pane(s, p);
    let image = s.capture(id, p.count("scale"), p.flag("grid")).map_err(CommandError::Failed)?;
    image.save_with_format(&path, image::ImageFormat::Png).map_err(|e| CommandError::Io(format!("{}: {e}", path.display())))?;
    let data = json!({"width": image.width(), "height": image.height()});
    Ok(CommandOutcome { data, ..CommandOutcome::unchanged(format!("Saved the view to {}", path.display())) })
}

fn index(words: &[&str], word: &str) -> usize {
    words.iter().position(|w| *w == word).unwrap_or(0)
}

fn pane(s: &Shell, p: &Params) -> PaneId {
    p.opt_text("pane").and_then(PaneId::from_id).unwrap_or(s.workspace.active)
}

fn set_tool(s: &mut Shell, tool: Tool) -> Outcome {
    if s.tool != tool {
        s.last_tool = std::mem::replace(&mut s.tool, tool);
    }
    Ok(CommandOutcome::message(format!("{tool:?} tool")))
}

fn layout(s: &mut Shell, l: Layout) -> Outcome {
    s.workspace.set_layout(l);
    Ok(CommandOutcome::message("Change layout"))
}

fn set_camera(s: &mut Shell, p: &Params, f: impl FnOnce(&mut Camera)) {
    let id = pane(s, p);
    let pane = s.workspace.pane_mut(id);
    let before = pane.camera;
    f(&mut pane.camera);
    pane.remember(before);
}

fn frame(s: &mut Shell, p: &Params, bounds: mesh_core::Aabb, message: &str) -> Outcome {
    if bounds.is_empty() {
        return Ok(CommandOutcome::unchanged("There is nothing to frame"));
    }
    let one = pane(s, p);
    let all = p.flag("all_panes");
    for pane in s.workspace.panes_mut().iter_mut().filter(|p| all || p.id == one) {
        let before = pane.camera;
        let aspect = pane.rect.map_or(1.0, |r| f64::from(r.width() / r.height().max(1.0)));
        pane.camera.frame(&bounds, aspect);
        pane.remember(before);
    }
    Ok(CommandOutcome::message(message))
}

fn display_flag<'a>(s: &'a mut Shell, id: PaneId, what: &str) -> Option<&'a mut bool> {
    let pane = s.workspace.pane_mut(id);
    let d = &mut pane.display;
    Some(match what {
        "wire_overlay" => &mut d.wire_overlay,
        "xray" => &mut d.xray,
        "backface_cull" => &mut d.backface_cull,
        "grid" => &mut d.show_grid,
        "statistics" => &mut d.show_statistics,
        "origin" => &mut d.show_origin,
        "view_axes" => &mut d.show_view_axes,
        "lock_rotation" => &mut pane.camera.lock_rotation,
        _ => return None,
    })
}

fn panel_flag<'a>(s: &'a mut Shell, name: &str) -> Option<&'a mut bool> {
    let p = &mut s.panels;
    Some(match name {
        "outliner" => &mut p.outliner,
        "channels" => &mut p.channels,
        "shelf" => &mut p.shelf,
        "toolbox" => &mut p.toolbox,
        _ => return None,
    })
}

// Files.

fn io(e: StoreError) -> CommandError {
    match e {
        StoreError::NotImplemented(_) => CommandError::Unavailable(e.to_string()),
        e => CommandError::Io(e.to_string()),
    }
}

/// The message with the first warning, for the status line. All of them are in the data.
fn noting(message: String, warnings: &[String]) -> String {
    match warnings {
        [] => message,
        [only] => format!("{message}. Note: {only}"),
        [first, rest @ ..] => format!("{message}. Note: {first} (and {} more)", rest.len()),
    }
}

/// True when the document may be replaced. Otherwise a dialog is open that repeats the command.
fn guard(s: &mut Shell, p: &Params, command: &str, params: Map<String, Value>) -> bool {
    let go = p.flag("discard") || !s.engine().is_dirty();
    if !go {
        s.dialog = Some(Dialog::Unsaved { then: CommandCall { params, ..CommandCall::new(command) } });
    }
    go
}

fn ask() -> CommandOutcome {
    CommandOutcome { data: json!({"dialog": "unsaved"}), ..CommandOutcome::unchanged("There are unsaved changes") }
}

/// What tells one state of a file from another without reading it.
pub(crate) type Stamp = (std::time::SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Somebody else has written the file since it was opened or saved here. A file that is gone, or that
/// cannot be judged, does not count: saving loses nothing then.
fn changed_on_disk(s: &Shell) -> bool {
    let now = s.file.as_deref().and_then(stamp);
    now.is_some() && s.on_disk.is_some() && now != s.on_disk
}

fn ask_changed(s: &mut Shell, path: &Path) -> CommandOutcome {
    s.dialog = Some(Dialog::Changed { path: path.to_owned() });
    CommandOutcome { data: json!({"dialog": "changed"}), ..CommandOutcome::unchanged("The file was changed by another program") }
}

fn file_dialog(s: &mut Shell, command: &str, params: Map<String, Value>) -> CommandOutcome {
    s.dialog = Some(Dialog::file(command, params, s.file.as_deref()));
    CommandOutcome { data: json!({"dialog": "file"}), ..CommandOutcome::unchanged("Choose a file") }
}

fn allow_write(path: &Path, overwrite: bool) -> Result<(), CommandError> {
    if path.is_dir() {
        return Err(CommandError::Io(format!("{} is a folder", path.display())));
    }
    if path.exists() && !overwrite { Err(CommandError::Io(format!("{} already exists", path.display()))) } else { Ok(()) }
}

fn opened(s: &mut Shell, path: &Path) {
    s.file = Some(path.to_owned());
    s.on_disk = stamp(path);
    s.recent.retain(|r| r != path);
    s.recent.insert(0, path.to_owned());
    s.recent.truncate(12);
}

fn save(s: &mut Shell, path: &Path) -> Outcome {
    // A preview is not part of the document.
    let r = mesh_store::save(&s.engine().committed().doc, path).map_err(io)?;
    s.engine_mut().mark_saved();
    opened(s, path);
    let data = json!({"root": r.root, "warnings": r.warnings});
    Ok(CommandOutcome { data, ..CommandOutcome::message(noting(format!("Saved {}", path.display()), &r.warnings)) })
}

type Exporter =
    fn(&mesh_scene::Document, &ExportScope, &Path, LengthUnit, &Params) -> Result<mesh_store::ExportReport, StoreError>;

fn export(s: &mut Shell, p: &Params, command: &str, write: Exporter) -> Outcome {
    let Some(path) = p.opt_text("path").map(PathBuf::from) else {
        let mut params = p.0.clone();
        params.remove("overwrite");
        return Ok(file_dialog(s, command, params));
    };
    allow_write(&path, p.flag("overwrite"))?;
    let state = s.engine().committed();
    let scope = if p.flag("selected_only") { ExportScope::Nodes(state.selection.objects().to_vec()) } else { ExportScope::Scene };
    let r = write(&state.doc, &scope, &path, LengthUnit::from_symbol(p.text("unit")).unwrap_or_default(), p).map_err(io)?;
    let data = json!({"objects": r.objects, "vertices": r.vertices, "faces": r.faces, "bytes": r.bytes, "warnings": r.warnings});
    Ok(CommandOutcome { data, ..CommandOutcome::unchanged(noting(format!("Exported {}", path.display()), &r.warnings)) })
}

impl Shell {
    /// Values of a parameter that are not implemented although the command is.
    pub(crate) fn value_support(&self, command: &str, params: &Map<String, Value>) -> Support {
        let word = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default();
        match (command, word("mode"), word("what"), word("level")) {
            ("view.shading", "textured", ..) => support(Feature::Textures),
            ("view.toggle", _, "xray", _) => support(Feature::Xray),
            ("view.toggle", _, "backface_cull", _) => support(Feature::BackfaceCull),
            ("view.smooth_preview", _, _, "cage_and_smooth" | "smooth") => support(Feature::SmoothPreview),
            _ => Support::Ready,
        }
    }

    /// Whether the command would go to the active pane, because no other is named.
    pub(crate) fn works_on_active_pane(&self, command: &str, params: &Map<String, Value>) -> bool {
        let everywhere = params.get("all_panes") == Some(&Value::Bool(true));
        let takes_one = self.registry().get(command).is_some_and(|s| s.params.iter().any(|p| p.name == PANE.name));
        matches!(command, "layout.single" | "window.marking_menu") || takes_one && !everywhere && !params.contains_key(PANE.name)
    }

    /// For entries that show a state: whether it is on. `None` for plain actions.
    pub(crate) fn is_checked(&self, call: &CommandCall) -> Option<bool> {
        let word = |name: &str| call.params.get(name).and_then(Value::as_str).unwrap_or_default();
        let pane = PaneId::from_id(word("pane")).unwrap_or(self.workspace.active);
        let pane = self.workspace.pane(pane);
        let d = &pane.display;
        let is = |v: Value, name: &str| v.as_str() == Some(word(name));
        Some(match call.command.as_str() {
            "tool.select" => self.tool == Tool::Select,
            "tool.move" => self.tool == Tool::Move,
            "tool.rotate" => self.tool == Tool::Rotate,
            "tool.scale" => self.tool == Tool::Scale,
            "select.mode" => is(json!(self.engine().selection().mode), "mode"),
            "document.set_unit" => LengthUnit::from_symbol(word("unit")) == Some(self.engine().document().display_unit),
            "view.shading" => is(json!(d.shading), "mode"),
            "view.smooth_preview" => is(json!(d.smooth_preview), "level"),
            "view.preset" => is(json!(pane.camera.preset), "preset"),
            "display.grid_toggle" => self.grid.visible,
            // A held key lights the button as well.
            "tool.pivot_mode" => self.snapping_on().pivot,
            c if c.starts_with("snap.") => *self.snapping_on().flag(&c["snap.".len()..])?,
            "layout.single" => self.workspace.layout == Layout::Single,
            "layout.two_side" => self.workspace.layout == Layout::TwoSide,
            "layout.two_stacked" => self.workspace.layout == Layout::TwoStacked,
            "layout.four" => self.workspace.layout == Layout::Four,
            "view.toggle" => match word("what") {
                "wire_overlay" => d.wire_overlay,
                "xray" => d.xray,
                "backface_cull" => d.backface_cull,
                "grid" => d.show_grid,
                "statistics" => d.show_statistics,
                "origin" => d.show_origin,
                "view_axes" => d.show_view_axes,
                "lock_rotation" => pane.camera.lock_rotation,
                _ => return None,
            },
            "panel.toggle" => match word("panel") {
                "outliner" => self.panels.outliner,
                "channels" => self.panels.channels,
                "shelf" => self.panels.shelf,
                "toolbox" => self.panels.toolbox,
                _ => return None,
            },
            _ => return None,
        })
    }
}
