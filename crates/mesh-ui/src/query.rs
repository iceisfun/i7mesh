//! State for the control protocol. Read only.

use crate::relations::{Relations, Target, kind_id};
use crate::{Shell, StatusLevel, widgets};
use egui::{Context, Pos2};
use mesh_control::*;
use mesh_core::DVec3;
use mesh_scene::{CommandCall, CommandError, Document, Node, ParamDefault, Payload, Scope};
use serde_json::{Map, Value, json};

fn not_found(what: impl std::fmt::Display) -> ControlError {
    ControlError::new("not_found", what.to_string())
}

pub fn control_error(e: &CommandError) -> ControlError {
    ControlError::new(e.code(), e.to_string())
}

impl Shell {
    /// Turns a protocol call into a command call.
    pub fn call_from(p: CommandParams) -> Result<CommandCall, ControlError> {
        let targets = p.targets.filter(|t| !t.is_null()).map(serde_json::from_value).transpose();
        let targets = targets.map_err(|e| ControlError::new("bad_params", format!("targets: {e}")))?;
        Ok(CommandCall { command: p.command, params: p.params, targets })
    }

    pub fn commands_dto(&self, prefix: &str) -> Vec<CommandDto> {
        let specs = self.registry().iter().filter(|s| s.id.starts_with(prefix));
        specs
            .map(|s| {
                let a = self.availability(s.id, &Map::new());
                CommandDto {
                    id: s.id.into(),
                    label: s.label.into(),
                    help: s.help.into(),
                    scope: if s.scope == Scope::Document { "document" } else { "shell" }.into(),
                    params: s
                        .params
                        .iter()
                        .map(|p| ParamDto {
                            name: p.name.into(),
                            label: p.label.into(),
                            help: p.help.into(),
                            kind: json!(p.kind),
                            required: p.default == ParamDefault::Required,
                            default: p.default.to_json().unwrap_or_default(),
                            min: p.min,
                            max: p.max,
                        })
                        .collect(),
                    shortcuts: self
                        .keymap()
                        .bindings()
                        .iter()
                        .filter(|b| b.command == s.id)
                        .map(|b| b.keys.to_string())
                        .collect(),
                    enabled: a.enabled,
                    reason: a.reason,
                    implemented: (s.support)().is_ready(),
                }
            })
            .collect()
    }

    pub fn session_dto(&self) -> SessionDto {
        match self.engine().session() {
            Some(s) => SessionDto {
                active: true,
                command: s.call().command.clone(),
                params: Value::Object(s.call().params.clone()),
                error: s.error().map(ToString::to_string),
                working: s.is_working(),
            },
            None => SessionDto { active: false, command: String::new(), params: Value::Null, error: None, working: false },
        }
    }

    /// Includes a running preview.
    pub fn scene_dto(&self) -> SceneDto {
        let doc = self.engine().document();
        let live = Relations::of(doc);
        SceneDto {
            document_id: doc.id.to_string(),
            display_unit: doc.display_unit.symbol().into(),
            file: self.file().map(|f| f.display().to_string()),
            dirty: self.engine().is_dirty(),
            nodes: doc.walk().into_iter().map(|(_, n)| node_dto(doc, n, &live)).collect(),
        }
    }

    pub fn mesh_dto(&self, node: &str) -> Result<MeshDto, ControlError> {
        let doc = self.engine().document();
        let id = doc.find(node).map_err(not_found)?;
        let mesh = doc.mesh_of(id).ok_or_else(|| not_found(format!("'{node}' has no mesh")))?;
        let s = mesh.stats();
        Ok(MeshDto {
            node: id.to_string(),
            vertices: mesh.vertices().iter().map(|v| MeshVertexDto { id: v.id.0, position: v.position.to_array() }).collect(),
            edges: mesh.edges().iter().map(|e| MeshEdgeDto { id: e.id.0, vertices: e.v.map(|v| v.0), hard: e.hard }).collect(),
            faces: mesh
                .faces()
                .iter()
                .map(|f| MeshFaceDto {
                    id: f.id.0,
                    vertices: f.vertices().map(|v| v.0).collect(),
                    normal: mesh.face_normal(f).to_array(),
                    center: mesh.face_center(f).to_array(),
                })
                .collect(),
            closed: s.closed,
            euler: s.euler,
            shells: s.shells,
            border_edges: s.border_edges,
            volume: s.signed_volume,
            area: s.area,
        })
    }

    pub fn selection_dto(&self) -> SelectionDto {
        let sel = self.engine().selection();
        let doc = self.engine().document();
        SelectionDto {
            mode: sel.mode.label().to_lowercase(),
            objects: sel.objects().iter().map(ToString::to_string).collect(),
            names: sel.objects().iter().filter_map(|n| Some(doc.node(*n)?.name.clone())).collect(),
            components: sel
                .components()
                .iter()
                .map(|(node, c)| {
                    let (kind, id) = match *c {
                        mesh_core::ComponentId::Vertex(v) => ("vertex", v.0),
                        mesh_core::ComponentId::Edge(e) => ("edge", e.0),
                        mesh_core::ComponentId::Face(f) => ("face", f.0),
                    };
                    ComponentDto { node: node.to_string(), kind: kind.into(), id }
                })
                .collect(),
        }
    }

    pub fn history_dto(&self) -> HistoryDto {
        let (undo, redo): (Vec<_>, Vec<_>) = self.engine().history().into_iter().partition(|h| h.applied);
        let labels = |v: Vec<mesh_scene::HistoryEntry>| v.into_iter().map(|h| h.label).collect();
        HistoryDto { undo: labels(undo), redo: labels(redo) }
    }

    pub fn ui_dto(&self, ctx: &Context) -> UiDto {
        let size = ctx.content_rect().size();
        let mut windows: Vec<String> = self.option_boxes.iter().map(|b| format!("options.{}", b.command)).collect();
        windows.extend(self.tear_offs.iter().map(|t| format!("palette.{}", t.menu)));
        for (open, id) in [
            (self.shortcuts.is_some(), "dialog.shortcuts"),
            (self.preferences.is_some(), "dialog.preferences"),
            (self.context.is_some(), "context"),
            (self.hotbox.is_some(), "hotbox"),
        ] {
            windows.extend(open.then(|| id.to_owned()));
        }
        windows.extend(self.dialog.as_ref().map(|d| d.id().to_owned()));
        UiDto {
            size: size.into(),
            pixels_per_point: ctx.pixels_per_point(),
            frame: self.frame,
            tool: self.tool.command().into(),
            active_pane: self.workspace.active.id().into(),
            maximized: self.workspace.maximized.map(|p| p.id().into()),
            panes: self
                .workspace
                .panes()
                .iter()
                .map(|p| PaneDto {
                    id: p.id.id().into(),
                    preset: json!(p.camera.preset).as_str().unwrap_or_default().into(),
                    rect: p.rect.map(widgets::rect_dto),
                    eye: p.camera.eye().to_array(),
                    focus: p.camera.focus.to_array(),
                    height: p.camera.height_at_focus(),
                    orthographic: matches!(p.camera.projection, mesh_view::Projection::Orthographic { .. }),
                    display: json!(p.display),
                })
                .collect(),
            windows,
            status: StatusDto {
                level: match self.status().level {
                    StatusLevel::Info => "info",
                    StatusLevel::Warning => "warning",
                    StatusLevel::Error => "error",
                }
                .into(),
                message: self.status().message.clone(),
                help: self.help.clone(),
            },
            text_focus: ctx.text_edit_focused(),
            work: self.engine().work().map(|w| WorkDto { label: w.label, step: w.step, of: w.of, seconds: w.seconds }),
        }
    }

    /// Resolves a place to window points, against what the last frame showed.
    pub fn locate(&self, ctx: &Context, at: &Place) -> Result<Pos2, ControlError> {
        let bad = |m: &str| ControlError::new("bad_params", m);
        let scene = at.world.is_some() || at.node.is_some();
        if [at.x.is_some() || at.y.is_some(), at.widget.is_some(), scene].iter().filter(|b| **b).count() != 1 {
            return Err(bad("a place needs exactly one of x and y, widget, world, or node"));
        }
        let pos = if let Some(id) = &at.widget {
            // A click has to land on the widget. With an offset the point next to it is meant.
            widgets::point(ctx, id, at.anchor.unwrap_or([0.5, 0.5]), at.offset.is_some())?
        } else if scene {
            let world = self.world_place(at)?;
            let pane = match &at.pane {
                Some(id) => crate::PaneId::from_id(id).ok_or_else(|| not_found(format!("there is no pane '{id}'")))?,
                None => self.workspace.active,
            };
            let pane = self.workspace.pane(pane);
            let hidden = |m: &str| ControlError::new("not_visible", m);
            let (Some(rect), Some(view)) = (pane.rect, pane.view(ctx.pixels_per_point())) else {
                return Err(hidden("the pane is not shown"));
            };
            let p = view.project(world).ok_or_else(|| hidden("the point is behind the camera"))?.pos;
            let p = rect.min + egui::vec2(p.x as f32, p.y as f32);
            if !rect.contains(p) {
                return Err(hidden("the point is outside the pane"));
            }
            p
        } else {
            Pos2::new(at.x.ok_or_else(|| bad("x is missing"))?, at.y.ok_or_else(|| bad("y is missing"))?)
        };
        let [dx, dy] = at.offset.unwrap_or_default();
        Ok(pos + egui::vec2(dx, dy))
    }

    fn world_place(&self, at: &Place) -> Result<DVec3, ControlError> {
        if let Some(w) = at.world {
            return Ok(w.into());
        }
        let doc = self.engine().document();
        let name = at.node.as_deref().unwrap_or_default();
        let id = doc.find(name).map_err(not_found)?;
        if at.vertex.is_none() && at.edge.is_none() && at.face.is_none() {
            return Ok(doc.world_pivot(id));
        }
        let mesh = doc.mesh_of(id).ok_or_else(|| not_found(format!("'{name}' has no mesh")))?;
        let position = |v| mesh.position(v).unwrap_or(DVec3::ZERO);
        let local = if let Some(v) = at.vertex {
            mesh.position(mesh_core::VertexId(v))
        } else if let Some(e) = at.edge {
            mesh.edge(mesh_core::EdgeId(e)).map(|e| position(e.v[0]).midpoint(position(e.v[1])))
        } else {
            at.face.and_then(|f| mesh.face(mesh_core::FaceId(f))).map(|f| mesh.face_center(f))
        };
        let local = local.ok_or_else(|| not_found(format!("'{name}' has no such component")))?;
        Ok(doc.world_matrix(id).transform_point3(local))
    }
}

fn boolean_dto(t: &Target) -> BooleanDto {
    BooleanDto {
        state: t.state_id().into(),
        reason: t.reason().map(str::to_owned),
        cutters: t.cutters.iter().map(|c| CutterDto { node: c.node.to_string(), kind: kind_id(c.kind).into() }).collect(),
    }
}

fn node_dto(doc: &Document, n: &Node, live: &Relations) -> NodeDto {
    let t = &n.transform;
    let bounds = doc.world_bounds(n.id);
    NodeDto {
        id: n.id.to_string(),
        name: n.name.clone(),
        path: doc.path(n.id),
        parent: n.parent.map(|p| p.to_string()),
        kind: match n.payload {
            Payload::Group => "group",
            Payload::Mesh { .. } => "mesh",
            Payload::Datum => "datum",
        }
        .into(),
        translate: t.translation.to_array(),
        rotate: t.rotation.to_array().map(f64::to_degrees),
        scale: t.scale.to_array(),
        shear: t.shear.to_array(),
        pivot: t.pivot.to_array(),
        world_matrix: mesh_core::DMat4::from(doc.world_matrix(n.id)).to_cols_array(),
        visible: n.visible,
        shown: doc.is_shown(n.id),
        locked: n.locked,
        pinned: n.pin.is_some(),
        shape: doc.shape_of(n.id).map(|s| ShapeDto {
            id: s.id.to_string(),
            label: s.label.clone(),
            users: doc.users_of(s.id).count(),
            vertices: s.mesh.vertices().len(),
            edges: s.mesh.edges().len(),
            faces: s.mesh.faces().len(),
            source: s.inputs().map_or(Value::Null, |s| json!(s)),
        }),
        boolean: live.targets.get(&n.id).map(boolean_dto),
        cuts: live.cuts.get(&n.id).into_iter().flatten().map(|c| c.node.to_string()).collect(),
        bounds: (!bounds.is_empty()).then(|| [bounds.min.to_array(), bounds.max.to_array()]),
    }
}
