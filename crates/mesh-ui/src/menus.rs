//! The menu tree. Entries name commands; labels, help, availability and shortcuts come from the
//! command table, so a menu can never disagree with it.

use crate::Shell;
use mesh_scene::{CommandCall, ParamDefault, ParamKind};
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub(crate) struct Menu {
    /// Used in widget ids and for tear-offs.
    pub id: &'static str,
    pub label: &'static str,
    pub entries: &'static [Entry],
}

#[derive(Debug)]
pub(crate) enum Entry {
    /// Runs with the saved options; shows an option square when the command has options.
    Run(&'static str),
    /// The same under another name.
    Named(&'static str, &'static str),
    /// Runs with one fixed parameter.
    With {
        command: &'static str,
        label: &'static str,
        param: &'static str,
        value: &'static str,
    },
    Sub(&'static Menu),
    /// The files opened lately.
    RecentFiles,
    /// The saved selection sets of the document.
    SavedSets,
    Line,
}

use Entry::{Line, Named, RecentFiles, Run, SavedSets, Sub};

/// An entry as it can be shown and run right now.
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub call: CommandCall,
    /// `create.box`, or `select.mode:face` with a fixed parameter. Widget ids are made from it.
    pub key: String,
    pub label: String,
    pub help: String,
    pub reason: Option<String>,
    /// For entries that show a state.
    pub checked: Option<bool>,
    /// Cannot run without values: opens the option box.
    pub asks: bool,
    /// Shows an option square.
    pub options: bool,
    /// The first of the keys.
    pub shortcut: String,
    pub keys: Vec<String>,
}

impl Entry {
    /// `extra` is added to the parameters. `None` for lines and submenus.
    pub fn item(&self, shell: &Shell, extra: &Map<String, Value>) -> Option<Item> {
        let (command, fixed) = match self {
            Run(command) | Named(command, _) => (*command, None),
            Entry::With { command, label, param, value } => (*command, Some((label, param, value))),
            Sub(_) | RecentFiles | SavedSets | Line => return None,
        };
        let spec = shell.registry().get(command)?;
        let mut call = CommandCall { params: extra.clone(), ..CommandCall::new(command) };
        let mut shown = Map::new();
        let (mut key, mut label) = (command.to_owned(), spec.label.to_owned());
        if let Named(_, text) = self {
            label = (*text).to_owned();
        }
        if let Some((text, param, value)) = fixed {
            let kind = spec.params.iter().find(|p| p.name == *param).map(|p| p.kind);
            let v = if kind == Some(ParamKind::Bool) { json!(*value == "true") } else { json!(value) };
            shown.insert((*param).to_owned(), v.clone());
            call = call.with(param, v);
            key = format!("{command}:{value}");
            label = (*text).to_owned();
        }
        let asks = spec.params.iter().any(|p| p.default == ParamDefault::Required && !call.params.contains_key(p.name));
        if asks {
            label.push_str("...");
        }
        // What a switched-on option does is the point of an entry for it.
        let on = fixed.and_then(|(_, param, value)| spec.params.iter().find(|p| p.name == *param && *value == "true"));
        let help = match on.map_or("", |p| p.help) {
            "" => spec.help.to_owned(),
            more => format!("{}. {more}", spec.help),
        };
        let keys = shell.keymap().shortcuts(command, &shown);
        Some(Item {
            reason: shell.availability(command, &call.params).reason,
            checked: shell.is_checked(&call),
            shortcut: keys.first().cloned().unwrap_or_default(),
            keys,
            help,
            options: fixed.is_none() && spec.has_options(),
            call,
            key,
            label,
            asks,
        })
    }
}

impl Item {
    pub fn run(&self, shell: &mut Shell) {
        if self.asks {
            shell.open_options(&self.call.command);
        } else {
            shell.dispatch(&self.call).ok();
        }
    }
}

const fn with(command: &'static str, label: &'static str, param: &'static str, value: &'static str) -> Entry {
    Entry::With { command, label, param, value }
}

pub(crate) static MENUS: &[&Menu] =
    &[&FILE, &PROJECT, &EDIT, &CREATE, &SELECT, &MODIFY, &MESH, &EDIT_MESH, &UV, &DISPLAY, &WINDOW, &HELP];

static FILE: Menu = Menu {
    id: "file",
    label: "File",
    entries: &[
        Run("file.new"),
        Run("file.open"),
        Sub(&Menu { id: "recent", label: "Open Recent", entries: &[RecentFiles, Line, Run("file.clear_recent")] }),
        Line,
        Run("file.save"),
        Run("file.save_as"),
        Run("file.recover"),
        Line,
        Sub(&Menu { id: "import", label: "Import", entries: &[Run("file.import_obj"), Run("file.import_stl")] }),
        Sub(&Menu {
            id: "export",
            label: "Export",
            entries: &[Run("file.export_obj"), Run("file.export_stl"), Run("file.export_3mf"), Run("file.export_glb")],
        }),
        Run("file.capture_view"),
        Line,
        Run("file.quit"),
    ],
};

static PROJECT: Menu = Menu {
    id: "project",
    label: "Project",
    entries: &[Run("project.connect"), Run("project.browse"), Line, Run("project.save_to_server"), Run("project.promote")],
};

static EDIT: Menu = Menu {
    id: "edit",
    label: "Edit",
    entries: &[
        Run("edit.undo"),
        Run("edit.redo"),
        Run("edit.repeat_last"),
        Run("edit.cancel_work"),
        Line,
        Run("edit.delete"),
        Run("edit.duplicate"),
        Run("edit.duplicate_special"),
        Run("edit.repeat_duplicate"),
        Line,
        Run("edit.group"),
        Run("edit.ungroup"),
        Run("edit.parent"),
        Run("edit.unparent"),
        Run("edit.rename"),
        with("edit.set_locked", "Lock", "locked", "true"),
        with("edit.set_locked", "Unlock", "locked", "false"),
        Line,
        Sub(&Menu {
            id: "unit",
            label: "Display Unit",
            entries: &[
                with("document.set_unit", "Millimetres", "unit", "mm"),
                with("document.set_unit", "Centimetres", "unit", "cm"),
                with("document.set_unit", "Metres", "unit", "m"),
                with("document.set_unit", "Inches", "unit", "in"),
                with("document.set_unit", "Feet", "unit", "ft"),
            ],
        }),
        Line,
        Run("window.shortcuts"),
        Run("window.preferences"),
    ],
};

static CREATE: Menu = Menu {
    id: "create",
    label: "Create",
    entries: &[
        Run("create.box"),
        Run("create.plane"),
        Run("create.sphere"),
        Run("create.icosphere"),
        Run("create.cylinder"),
        Run("create.cone"),
        Run("create.torus"),
        Run("create.pipe"),
        Run("create.disc"),
        Line,
        Run("create.datum"),
    ],
};

static MODIFY: Menu = Menu {
    id: "modify",
    label: "Modify",
    entries: &[
        Sub(&Menu {
            id: "tools",
            label: "Transform Tools",
            entries: &[
                Run("tool.select"),
                Run("tool.move"),
                Run("tool.rotate"),
                Run("tool.scale"),
                Run("tool.last"),
                Line,
                Run("tool.pivot_mode"),
                Run("tool.soft_select"),
            ],
        }),
        Sub(&Menu {
            id: "snap",
            label: "Snapping",
            entries: &[Run("snap.grid"), Run("snap.edge"), Run("snap.vertex"), Run("snap.step")],
        }),
        Line,
        Run("modify.freeze"),
        Run("modify.reset"),
        Run("modify.bake_in_place"),
        Line,
        Run("modify.center_pivot"),
        Run("modify.match_transform"),
        Run("modify.align"),
        Line,
        Run("modify.make_unique"),
        Run("modify.delete_history"),
    ],
};

static SELECT: Menu = Menu {
    id: "select",
    label: "Select",
    entries: &[
        Run("select.all"),
        Run("select.clear"),
        Run("select.invert"),
        Run("select.hierarchy"),
        Run("select.back"),
        Run("select.forward"),
        Line,
        with("select.mode", "Object Mode", "mode", "object"),
        with("select.mode", "Vertex Mode", "mode", "vertex"),
        with("select.mode", "Edge Mode", "mode", "edge"),
        with("select.mode", "Face Mode", "mode", "face"),
        Run("select.uv_mode"),
        Run("select.toggle_mode"),
        Line,
        Run("select.grow"),
        Run("select.shrink"),
        Run("select.grow_loop"),
        Run("select.shrink_loop"),
        Run("select.edge_loop"),
        Run("select.edge_ring"),
        Run("select.face_loop"),
        Run("select.vertex_loop"),
        Run("select.loop_between"),
        Run("select.border"),
        Run("select.rim"),
        Run("select.cut_faces"),
        Run("select.shell"),
        Run("select.perimeter"),
        Run("select.shortest_path"),
        Run("select.similar"),
        Sub(&Menu {
            id: "convert",
            label: "Convert Selection",
            entries: &[
                with("select.convert", "To Vertices", "to", "vertex"),
                with("select.convert", "To Edges", "to", "edge"),
                with("select.convert", "To Faces", "to", "face"),
            ],
        }),
        Run("select.instances"),
        Run("select.boolean_partner"),
        Sub(&Menu {
            id: "walk",
            label: "Walk Hierarchy",
            entries: &[Run("select.walk_up"), Run("select.walk_down"), Run("select.walk_previous"), Run("select.walk_next")],
        }),
        Line,
        Sub(&Menu {
            id: "sets",
            label: "Selection Sets",
            entries: &[SavedSets, Line, Run("select.save_set"), Run("select.delete_set")],
        }),
    ],
};

static MESH: Menu = Menu {
    id: "mesh",
    label: "Mesh",
    entries: &[
        Run("mesh.combine"),
        Run("mesh.separate"),
        Sub(&Menu {
            id: "boolean",
            label: "Boolean",
            entries: &[
                Run("mesh.boolean_union"),
                Run("mesh.boolean_difference"),
                Run("mesh.boolean_intersection"),
                Line,
                with("mesh.boolean_union", "Live Union", "live", "true"),
                with("mesh.boolean_difference", "Live Difference", "live", "true"),
                with("mesh.boolean_intersection", "Live Intersection", "live", "true"),
                Line,
                Sub(&Menu {
                    id: "boolean_kind",
                    label: "Change Kind",
                    entries: &[
                        with("mesh.boolean_kind", "To Union", "kind", "union"),
                        with("mesh.boolean_kind", "To Difference", "kind", "difference"),
                        with("mesh.boolean_kind", "To Intersection", "kind", "intersection"),
                    ],
                }),
                Run("mesh.boolean_swap"),
                Run("mesh.boolean_release"),
                Run("mesh.boolean_update"),
                Run("mesh.boolean_bake"),
                Line,
                Run("select.cut_faces"),
                Run("select.boolean_partner"),
            ],
        }),
        Line,
        Run("mesh.mirror"),
        Run("mesh.smooth"),
        Run("mesh.triangulate"),
        Run("mesh.quadrangulate"),
        Run("mesh.reverse"),
        Run("mesh.fill_holes"),
        Line,
        Run("mesh.cleanup"),
        Run("mesh.validate"),
    ],
};

static EDIT_MESH: Menu = Menu {
    id: "edit_mesh",
    label: "Edit Mesh",
    entries: &[
        Run("edit_mesh.extrude"),
        Run("edit_mesh.extrude_edges"),
        Run("edit_mesh.inset"),
        Run("edit_mesh.bevel"),
        Run("edit_mesh.bridge"),
        Run("edit_mesh.fill_hole"),
        Line,
        Run("edit_mesh.insert_loop"),
        Run("edit_mesh.split_edge"),
        Run("edit_mesh.connect"),
        Run("edit_mesh.slide_edge"),
        Run("tool.multi_cut"),
        Line,
        Run("edit_mesh.poke"),
        Run("edit_mesh.detach"),
        Run("edit_mesh.extract"),
        Line,
        Run("edit_mesh.merge"),
        Run("edit_mesh.merge_to"),
        Run("edit_mesh.collapse"),
        Run("edit_mesh.dissolve"),
        Line,
        Run("edit_mesh.harden"),
        Run("edit_mesh.soften"),
    ],
};

static UV: Menu =
    Menu { id: "uv", label: "UV", entries: &[Run("uv.project"), Run("uv.unfold"), Run("uv.pack"), Line, Run("uv.editor")] };

static DISPLAY: Menu = Menu {
    id: "display",
    label: "Display",
    entries: &[
        Run("display.grid_toggle"),
        Run("display.grid"),
        Line,
        Run("edit.hide"),
        Run("edit.show"),
        Run("edit.show_last_hidden"),
        Run("edit.show_all"),
        Run("view.isolate"),
        Line,
        with("view.shading", "Wireframe", "mode", "wireframe"),
        with("view.shading", "Solid", "mode", "solid"),
        with("view.shading", "Textured", "mode", "textured"),
        with("view.smooth_preview", "Cage Only", "level", "off"),
        with("view.smooth_preview", "Cage and Smooth", "level", "cage_and_smooth"),
        with("view.smooth_preview", "Smooth Only", "level", "smooth"),
        Line,
        with("view.toggle", "Wire on Shaded", "what", "wire_overlay"),
        with("view.toggle", "X-Ray", "what", "xray"),
        with("view.toggle", "Hide Back Faces", "what", "backface_cull"),
        with("view.toggle", "Statistics", "what", "statistics"),
        Line,
        Run("view.frame_selection"),
        Run("view.frame_all"),
        Line,
        Run("measure.selection"),
    ],
};

static WINDOW: Menu = Menu {
    id: "window",
    label: "Window",
    entries: &[
        Run("layout.single"),
        Run("layout.two_side"),
        Run("layout.two_stacked"),
        Run("layout.four"),
        Run("layout.toggle_maximize"),
        Line,
        with("panel.toggle", "Outliner", "panel", "outliner"),
        with("panel.toggle", "Channel Box", "panel", "channels"),
        with("panel.toggle", "Shelf", "panel", "shelf"),
        with("panel.toggle", "Toolbox", "panel", "toolbox"),
        Sub(&Menu {
            id: "shelf",
            label: "Shelf Tabs",
            entries: &[Run("shelf.new_tab"), Run("shelf.rename_tab"), Run("shelf.remove_tab"), Line, Run("shelf.reset")],
        }),
        Line,
        Run("window.hotbox"),
        Run("window.marking_menu"),
        Line,
        Run("window.shortcuts"),
        Run("window.preferences"),
        Sub(&Menu {
            id: "ui_scale",
            label: "Interface Scale",
            entries: &[
                with("window.ui_scale", "Larger", "step", "larger"),
                with("window.ui_scale", "Smaller", "step", "smaller"),
                with("window.ui_scale", "100 %", "step", "normal"),
            ],
        }),
    ],
};

static HELP: Menu = Menu {
    id: "help",
    label: "Help",
    entries: &[
        Run("help.documentation"),
        Named("window.shortcuts", "Keyboard Shortcuts"),
        Run("help.report_issue"),
        Line,
        Run("help.check_updates"),
        Run("window.about"),
    ],
};

/// The labeled list of a short right click in a pane.
pub(crate) static CONTEXT_OBJECT: Menu = Menu {
    id: "context",
    label: "Object",
    entries: &[
        with("select.mode", "Object Mode", "mode", "object"),
        with("select.mode", "Vertex Mode", "mode", "vertex"),
        with("select.mode", "Edge Mode", "mode", "edge"),
        with("select.mode", "Face Mode", "mode", "face"),
        Line,
        Run("view.frame_selection"),
        Run("edit.duplicate"),
        Run("edit.group"),
        Run("modify.center_pivot"),
        Run("modify.freeze"),
        Run("mesh.mirror"),
        Run("mesh.combine"),
        Line,
        Run("select.cut_faces"),
        Run("select.boolean_partner"),
        Run("mesh.boolean_bake"),
        Line,
        Run("edit.hide"),
        Run("edit.delete"),
    ],
};
pub(crate) static CONTEXT_COMPONENT: Menu = Menu {
    id: "context",
    label: "Components",
    entries: &[
        with("select.mode", "Object Mode", "mode", "object"),
        with("select.mode", "Vertex Mode", "mode", "vertex"),
        with("select.mode", "Edge Mode", "mode", "edge"),
        with("select.mode", "Face Mode", "mode", "face"),
        Line,
        Run("edit_mesh.extrude"),
        Run("edit_mesh.extrude_edges"),
        Run("edit_mesh.inset"),
        Run("edit_mesh.bevel"),
        Run("edit_mesh.bridge"),
        Run("edit_mesh.insert_loop"),
        Run("edit_mesh.connect"),
        Run("edit_mesh.merge"),
        Line,
        Run("select.grow"),
        Run("select.shrink"),
        Run("view.frame_selection"),
        Line,
        Run("edit_mesh.dissolve"),
        Run("edit.delete"),
    ],
};

pub(crate) static OUTLINER_CONTEXT: Menu = Menu {
    id: "outliner",
    label: "Outliner",
    entries: &[
        Run("outliner.rename"),
        Run("select.hierarchy"),
        Run("select.boolean_partner"),
        Run("view.frame_selection"),
        Line,
        Run("mesh.boolean_release"),
        Run("mesh.boolean_bake"),
        Line,
        Run("edit.duplicate"),
        Run("edit.group"),
        Run("edit.ungroup"),
        Run("edit.unparent"),
        Line,
        Run("edit.hide"),
        Run("edit.show"),
        with("edit.set_locked", "Lock", "locked", "true"),
        with("edit.set_locked", "Unlock", "locked", "false"),
        Line,
        with("outliner.expand", "Expand All", "open", "true"),
        with("outliner.expand", "Collapse All", "open", "false"),
        Line,
        Run("edit.delete"),
    ],
};

/// The menus in the header of each pane.
pub(crate) static PANE_MENUS: &[&Menu] = &[
    &Menu {
        id: "view",
        label: "View",
        entries: &[
            with("view.preset", "Perspective", "preset", "perspective"),
            with("view.preset", "Top", "preset", "top"),
            with("view.preset", "Front", "preset", "front"),
            with("view.preset", "Side", "preset", "side"),
            Line,
            Run("view.frame_selection"),
            Run("view.frame_all"),
            Run("view.previous_camera"),
            Run("view.next_camera"),
            with("view.toggle", "Lock Rotation", "what", "lock_rotation"),
            Line,
            Run("layout.toggle_maximize"),
        ],
    },
    &Menu {
        id: "shading",
        label: "Shading",
        entries: &[
            with("view.shading", "Wireframe", "mode", "wireframe"),
            with("view.shading", "Solid", "mode", "solid"),
            with("view.shading", "Textured", "mode", "textured"),
            Line,
            with("view.toggle", "Wire on Shaded", "what", "wire_overlay"),
            with("view.toggle", "X-Ray", "what", "xray"),
            with("view.toggle", "Hide Back Faces", "what", "backface_cull"),
        ],
    },
    &Menu {
        id: "show",
        label: "Show",
        entries: &[
            with("view.toggle", "Grid Lines", "what", "grid"),
            with("view.toggle", "Origin Axis Lines", "what", "axis_lines"),
            with("view.toggle", "Origin Mark", "what", "origin"),
            with("view.toggle", "View Axes", "what", "view_axes"),
            with("view.toggle", "Statistics", "what", "statistics"),
        ],
    },
];

/// `cage_and_smooth` as `Cage and smooth`, for buttons made from a parameter value.
pub(crate) fn title_case(word: &str) -> String {
    let mut c = word.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect::<String>().replace('_', " "))
}

/// A menu or submenu by id.
pub(crate) fn find(id: &str) -> Option<&'static Menu> {
    fn search(menu: &'static Menu, id: &str) -> Option<&'static Menu> {
        if menu.id == id {
            return Some(menu);
        }
        menu.entries.iter().find_map(|e| if let Sub(m) = e { search(m, id) } else { None })
    }
    MENUS.iter().find_map(|m| search(m, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Commands that are found elsewhere, not in a menu.
    const ELSEWHERE: &[&str] = &[
        // Dragging and typing: panes, channel box, outliner.
        "transform.",
        "select.set",
        "shape.set_param",
        "edit.reorder",
        "edit.place",
        "edit.set_visible",
        "modify.set_pivot",
        "edit_mesh.cut",
        "select.load_set",
        // Shelf, toolbox, hotkey and preferences windows, the recovery dialog, or only of use with parameters.
        "shelf.",
        "keys.",
        "tool.handle_size",
        "view.camera",
        "window.options",
        "window.tear_off",
        "preferences.",
        "options.",
        "file.discard_recovered",
        // In the window of help.check_updates.
        "help.install_update",
        "help.cancel_update",
        "help.restart",
    ];

    #[test]
    fn every_command_can_be_found() {
        fn visit(m: &'static Menu, seen: &mut Vec<&'static str>) {
            for e in m.entries {
                match e {
                    Run(c) | Named(c, _) | Entry::With { command: c, .. } => seen.push(c),
                    Sub(s) => visit(s, seen),
                    RecentFiles | SavedSets | Line => {}
                }
            }
        }
        let shell = Shell::default();
        let mut seen = Vec::new();
        MENUS.iter().chain(PANE_MENUS).chain([&&OUTLINER_CONTEXT]).for_each(|m| visit(m, &mut seen));
        let lost: Vec<_> = shell.registry().iter().map(|s| s.id).filter(|id| !seen.contains(id)).collect();
        let lost: Vec<_> = lost.into_iter().filter(|id| !ELSEWHERE.iter().any(|e| id.starts_with(e))).collect();
        assert!(lost.is_empty(), "in no menu: {lost:?}");
    }

    #[test]
    fn every_entry_names_a_command_and_ids_are_unique() {
        fn visit(shell: &Shell, m: &'static Menu, seen: &mut Vec<&'static str>) {
            assert!(!seen.contains(&m.id), "menu id {} twice", m.id);
            seen.push(m.id);
            for e in m.entries {
                match e {
                    Run(c) | Named(c, _) => assert!(shell.registry().get(c).is_some(), "{c}"),
                    Entry::With { command, param, value, .. } => {
                        let spec = shell.registry().get(command).unwrap_or_else(|| panic!("{command}"));
                        let p = spec.params.iter().find(|p| p.name == *param).unwrap_or_else(|| panic!("{command} {param}"));
                        assert!(e.item(shell, &Map::new()).unwrap().call.params.contains_key(*param));
                        if p.kind != ParamKind::Bool {
                            p.canonical(&(*value).into(), Default::default()).unwrap();
                        }
                    }
                    Sub(s) => visit(shell, s, seen),
                    RecentFiles | SavedSets | Line => {}
                }
            }
        }
        let shell = Shell::default();
        let mut seen = Vec::new();
        MENUS.iter().for_each(|m| visit(&shell, m, &mut seen));
        PANE_MENUS.iter().for_each(|m| visit(&shell, m, &mut Vec::new()));
        for m in [&CONTEXT_OBJECT, &CONTEXT_COMPONENT, &OUTLINER_CONTEXT] {
            visit(&shell, m, &mut Vec::new());
        }
        assert!(find("boolean").is_some() && find("nope").is_none());
        for b in shell.keymap().bindings() {
            assert!(shell.registry().get(&b.command).is_some(), "key {} runs unknown {}", b.keys, b.command);
        }
    }
}
