//! The document commands. Each file exports a table; adding a row makes the command available to
//! menus, hotkeys, the control protocol and tests at once.

mod create;
mod duplicate;
mod edit;
mod edit_mesh;
mod hierarchy;
pub(crate) mod live;
mod measure;
mod mesh;
mod modify;
mod place;
mod select;
mod sets;
mod similar;
mod solid;
mod transform;

use crate::document::one_line;
use crate::{
    CommandError, CommandOutcome, CommandSpec, DocState, Document, Engine, Inputs, Params, Problem, Scope, SelectMode, SelectOp,
    SelectionItem, Solved,
};
use mesh_core::{ComponentId, ComponentKind, EdgeId, FaceId, NodeId, ShapeId, VertexId};
use mesh_ops::OpResult;
use mesh_topology::PolyMesh;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) type StateFn = fn(&mut DocState, &Params) -> Result<CommandOutcome, CommandError>;
pub(crate) type PlanFn = fn(&DocState, &Params) -> Result<Inputs, CommandError>;
pub(crate) type ApplyFn = fn(&mut DocState, &Params, &Result<Solved, Problem>) -> Result<CommandOutcome, CommandError>;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Action {
    /// Changes the document; undoable, previewable.
    Edit(StateFn),
    /// Changes only the selection; recorded in the selection history, not in undo.
    Select(StateFn),
    /// Like `Edit`, for what takes long: `plan` says what has to be computed, which happens on another thread, and
    /// `apply` puts the result into the state. Meanwhile the document may change; `apply` runs only if `plan`
    /// still says the same.
    Solve { plan: PlanFn, apply: ApplyFn },
    /// Works on the engine itself (undo, repeat).
    Engine(fn(&mut Engine, &Params) -> Result<CommandOutcome, CommandError>),
}

impl Action {
    /// Whether it changes the document: undoable, previewable.
    pub fn is_edit(&self) -> bool {
        matches!(self, Action::Edit(_) | Action::Solve { .. })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DocCommand {
    pub spec: CommandSpec,
    pub action: Action,
}

const fn doc(id: &'static str, label: &'static str, help: &'static str) -> CommandSpec {
    CommandSpec::new(Scope::Document, id, label, help)
}

const fn edit(spec: CommandSpec, f: StateFn) -> DocCommand {
    DocCommand { spec, action: Action::Edit(f) }
}

const fn pick(spec: CommandSpec, f: StateFn) -> DocCommand {
    DocCommand { spec, action: Action::Select(f) }
}

pub(crate) fn all() -> impl Iterator<Item = &'static DocCommand> {
    [
        create::COMMANDS,
        edit::COMMANDS,
        duplicate::COMMANDS,
        hierarchy::COMMANDS,
        sets::COMMANDS,
        select::COMMANDS,
        similar::COMMANDS,
        transform::COMMANDS,
        modify::COMMANDS,
        place::COMMANDS,
        mesh::COMMANDS,
        solid::COMMANDS,
        live::COMMANDS,
        edit_mesh::COMMANDS,
        measure::COMMANDS,
    ]
    .into_iter()
    .flatten()
}

const VERTICES: &[ComponentKind] = &[ComponentKind::Vertex];
const EDGES: &[ComponentKind] = &[ComponentKind::Edge];
const FACES: &[ComponentKind] = &[ComponentKind::Face];
const VERTS_EDGES: &[ComponentKind] = &[ComponentKind::Vertex, ComponentKind::Edge];
const ANY_COMPONENT: &[ComponentKind] = &ComponentKind::ALL;

const AXES: &[&str] = &["x", "y", "z"];

// Shared by the mesh commands.

fn faces_of(set: &[ComponentId]) -> Vec<FaceId> {
    set.iter().filter_map(|c| if let ComponentId::Face(f) = c { Some(*f) } else { None }).collect()
}
fn edges_of(set: &[ComponentId]) -> Vec<EdgeId> {
    set.iter().filter_map(|c| if let ComponentId::Edge(e) = c { Some(*e) } else { None }).collect()
}
fn verts_of(set: &[ComponentId]) -> Vec<VertexId> {
    set.iter().filter_map(|c| if let ComponentId::Vertex(v) = c { Some(*v) } else { None }).collect()
}

fn bad(name: &str, problem: impl Into<String>) -> CommandError {
    CommandError::BadParameter { name: name.to_owned(), problem: problem.into() }
}

/// A note about whole objects, not about components.
fn note(message: impl Into<String>) -> mesh_ops::Diagnostic {
    mesh_ops::Diagnostic::note(message, Vec::new())
}

/// The wanted name on one line, numbered when another object than `own` has it. Names with `/` would
/// break paths.
fn free_name(doc: &Document, wanted: &str, own: Option<NodeId>) -> Result<String, CommandError> {
    let name = one_line(wanted);
    if name.is_empty() || name.contains('/') {
        return Err(bad("name", "must not be empty or contain '/'"));
    }
    let taken = doc.nodes().any(|n| n.name == name && Some(n.id) != own);
    Ok(if taken { doc.unique_name(&name) } else { name })
}

/// "1 object", "3 objects".
fn objects(n: usize) -> String {
    if n == 1 { "1 object".to_owned() } else { format!("{n} objects") }
}

/// The shape a geometry edit on `node` may change. Refuses when the node is locked, or when the edit
/// would show on a locked occurrence that shares the shape.
fn open_shape(doc: &mut Document, node: NodeId) -> Result<ShapeId, CommandError> {
    let name = doc.require_unlocked(node)?.name.clone();
    let shape = doc.editable_shape(node)?;
    if let Some(other) = doc.users_of(shape).find(|u| u.id != node && doc.is_locked(u.id)) {
        let problem = format!("'{}' is locked and shares the shape of '{name}'; use Make Unique first", other.name);
        return Err(CommandError::Failed(problem));
    }
    Ok(shape)
}

/// Runs a mesh operation on the selected components of every mesh, then selects what the operation
/// suggests. Occurrences that share a shape are edited once with their components merged.
fn on_components(
    s: &mut DocState,
    what: &str,
    op: impl Fn(&PolyMesh, &[ComponentId]) -> OpResult,
) -> Result<CommandOutcome, CommandError> {
    let work = s.selection.by_node();
    apply(s, what, work, op)
}

/// Runs a mesh operation on whole meshes: the selected objects. The component list is empty.
fn on_meshes(
    s: &mut DocState,
    what: &str,
    op: impl Fn(&PolyMesh, &[ComponentId]) -> OpResult,
) -> Result<CommandOutcome, CommandError> {
    let nodes = s.selection.objects().iter().filter(|n| s.doc.mesh_of(**n).is_some());
    let work = nodes.map(|n| (*n, Vec::new())).collect();
    apply(s, what, work, op)
}

/// Selected faces when in face mode, whole meshes otherwise.
fn on_faces_or_meshes(
    s: &mut DocState,
    what: &str,
    op: impl Fn(&PolyMesh, &[ComponentId]) -> OpResult,
) -> Result<CommandOutcome, CommandError> {
    if s.selection.mode == SelectMode::Face && !s.selection.is_empty() {
        on_components(s, what, op)
    } else {
        on_meshes(s, what, op)
    }
}

/// What an operation made of a mesh. Copies have shapes of their own but share the mesh until one is edited;
/// when the same is done to all of them, it is done once and they go on sharing.
struct Done {
    from: Arc<PolyMesh>,
    comps: Vec<ComponentId>,
    r: mesh_ops::OpOutput,
    to: Arc<PolyMesh>,
    changed: bool,
}

fn apply(
    s: &mut DocState,
    what: &str,
    work: Vec<(NodeId, Vec<ComponentId>)>,
    op: impl Fn(&PolyMesh, &[ComponentId]) -> OpResult,
) -> Result<CommandOutcome, CommandError> {
    let start = s.doc.clone();
    let mut groups: Vec<(ShapeId, NodeId, Vec<ComponentId>)> = Vec::new();
    let mut at: HashMap<ShapeId, usize> = HashMap::new();
    let mut seen: HashSet<(ShapeId, ComponentId)> = HashSet::new();
    for (node, comps) in work {
        let shape = open_shape(&mut s.doc, node)?;
        let i = *at.entry(shape).or_insert_with(|| {
            groups.push((shape, node, Vec::new()));
            groups.len() - 1
        });
        for c in comps {
            if seen.insert((shape, c)) {
                groups[i].2.push(c);
            }
        }
    }
    if groups.is_empty() {
        return Err(CommandError::NeedsSelection("Select a mesh".into()));
    }
    let mut out = CommandOutcome::message(what);
    let mut picked = Vec::new();
    let mut edited = false;
    let mut done: Vec<Done> = Vec::new();
    for (shape, node, comps) in groups {
        let mesh = s.doc.shape(shape).map(|x| x.mesh.clone()).ok_or(crate::SceneError::MissingShape(shape))?;
        let same = done.iter().position(|d| Arc::ptr_eq(&d.from, &mesh) && d.comps == comps);
        let i = match same {
            Some(i) => i,
            None => {
                let r = op(&mesh, &comps)?;
                let changed = r.mesh != *mesh;
                done.push(Done { to: Arc::new(r.mesh.clone()), r, changed, comps, from: mesh });
                done.len() - 1
            }
        };
        let Done { r, to, changed, .. } = &done[i];
        out.notes.extend(r.diagnostics.iter().cloned());
        if s.selection.mode != SelectMode::Object {
            picked.extend(r.select.iter().map(|c| SelectionItem::component(node, *c)));
        }
        if !changed {
            continue;
        }
        edited = true;
        let users: HashSet<NodeId> = s.doc.users_of(shape).map(|n| n.id).collect();
        let follow = |c| r.map.resolve(c, &r.mesh);
        s.selection.follow(&users, follow);
        s.doc.follow_in_sets(|n, c| {
            let now = if users.contains(&n) { follow(c) } else { vec![c] };
            now.into_iter().map(|c| SelectionItem::component(n, c)).collect()
        });
        let cut = s.doc.shape(shape).map(|x| x.cut_faces.clone()).unwrap_or_default();
        s.doc.set_mesh(shape, to.clone(), None)?;
        if !cut.is_empty() {
            let now = cut.iter().flat_map(|f| r.map.resolve((*f).into(), to)).collect::<Vec<_>>();
            s.doc.set_cut_faces(shape, faces_of(&now));
        }
    }
    if !edited {
        // Not even a pinned part separates for an edit that does nothing.
        s.doc = start;
    }
    s.selection.retain_valid(&s.doc);
    // Follow the suggestion only when it is of a kind the user is working in, or can switch to.
    if let (Some(kind), true) =
        (picked.first().and_then(|p| p.component).map(ComponentId::kind), s.selection.mode != SelectMode::Object)
    {
        s.selection.set_mode(SelectMode::of(kind));
        picked.retain(|p| p.component.is_some_and(|c| c.kind() == kind));
        s.selection.apply(SelectOp::Replace, picked);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandCall, SessionKind, Targets};
    use mesh_core::DVec3;
    use serde_json::{Map, json};

    fn boxed() -> (Engine, NodeId) {
        let mut e = Engine::default();
        let out = e.run(&CommandCall::new("create.box").with("width", "40 mm")).unwrap();
        (e, out.created[0])
    }

    fn args(v: serde_json::Value) -> Map<String, serde_json::Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn the_table_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for c in all() {
            let s = &c.spec;
            assert!(seen.insert(s.id), "{} twice", s.id);
            assert!(s.id.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()), "{}", s.id);
            assert!(!s.label.is_empty() && !s.help.is_empty(), "{} needs a label and help", s.id);
            assert_eq!(s.scope, Scope::Document);
            for p in s.params {
                if let Some(d) = p.default.to_json() {
                    p.canonical(&d, Default::default()).unwrap_or_else(|e| panic!("{}: default of {}: {e}", s.id, p.name));
                }
                assert!(!(p.option && p.default == crate::ParamDefault::Required), "{}: option {} needs a default", s.id, p.name);
            }
        }
    }

    #[test]
    fn create_undo_redo() {
        let (mut e, id) = boxed();
        assert!(e.is_dirty());
        assert!((e.document().world_bounds(id).size().x - 0.04).abs() < 1e-12);
        assert_eq!(e.selection().objects(), [id]);
        assert_eq!(e.history().len(), 1);
        e.run(&CommandCall::new("edit.undo")).unwrap();
        assert_eq!(e.document().node_count(), 0);
        assert!(!e.is_dirty());
        assert!(!e.availability("edit.undo").enabled);
        e.run(&CommandCall::new("edit.redo")).unwrap();
        assert_eq!(e.selection().objects(), [id]);
    }

    #[test]
    fn a_drag_makes_one_entry_and_cancel_restores() {
        let (mut e, id) = boxed();
        let call = CommandCall::new("transform.move").with("delta", json!([0, 0, 0]));
        e.begin_session(SessionKind::Drag, call.clone()).unwrap();
        for i in 1..=5 {
            e.update_session(args(json!({"delta": [0.01 * f64::from(i), 0, 0]}))).unwrap();
        }
        assert!(matches!(e.run(&CommandCall::new("create.box")), Err(CommandError::Busy(_))));
        assert!((e.document().node(id).unwrap().transform.translation.x - 0.05).abs() < 1e-15);
        e.commit_session().unwrap();
        assert_eq!(e.history().len(), 2);
        e.begin_session(SessionKind::Drag, call).unwrap();
        e.update_session(args(json!({"delta": [1, 0, 0]}))).unwrap();
        e.cancel_session();
        assert!((e.document().node(id).unwrap().transform.translation.x - 0.05).abs() < 1e-15);
        assert_eq!(e.history().len(), 2);
    }

    #[test]
    fn a_draft_previews_without_changing_anything_and_survives_other_commands() {
        let (mut e, _) = boxed();
        e.begin_session(SessionKind::Draft, CommandCall::new("create.box")).unwrap();
        assert_eq!((e.document().node_count(), e.committed().doc.node_count()), (2, 1));
        assert!(e.update_session(args(json!({"width": -1}))).is_err());
        assert_eq!(e.document().node_count(), 1);
        assert!(e.session().unwrap().error().is_some() && e.commit_session().is_err());
        e.update_session(args(json!({"width": 0.01}))).unwrap();
        e.run(&CommandCall::new("create.box")).unwrap();
        assert_eq!((e.document().node_count(), e.committed().doc.node_count()), (3, 2));
        e.commit_session().unwrap();
        assert_eq!((e.document().node_count(), e.history().len()), (3, 3));
    }

    #[test]
    fn components_move_by_target_and_repeat_on_the_new_selection() {
        let (mut e, id) = boxed();
        let top = |e: &Engine| {
            let m = e.document().mesh_of(id).unwrap().clone();
            m.faces().iter().find(|f| m.face_normal(f).y > 0.9).unwrap().id
        };
        let face = top(&e);
        let before = e.document().world_bounds(id).max.y;
        let call = CommandCall::new("transform.move").with("delta", json!(["0 mm", "10 mm", "0 mm"]));
        e.run(&call.on(Targets::components(id, [face.into()]))).unwrap();
        assert!((e.document().world_bounds(id).max.y - before - 0.01).abs() < 1e-12);
        assert_eq!((e.selection().mode, e.selection().objects()), (SelectMode::Object, &[id][..]), "still the user's");
        assert!(e.document().shape_of(id).unwrap().source.is_none());
        let items = json!({"nodes": [id], "faces": [face]});
        e.run(&CommandCall::new("select.set").with("items", items)).unwrap();
        e.run(&CommandCall::new("edit.repeat_last")).unwrap();
        assert!((e.document().world_bounds(id).max.y - before - 0.02).abs() < 1e-12);
    }

    #[test]
    fn errors_change_nothing_and_name_the_reason() {
        let (mut e, id) = boxed();
        let r = e.revision();
        let code = |x: Result<CommandOutcome, CommandError>| x.unwrap_err().code();
        assert_eq!(code(e.run(&CommandCall::new("no.such"))), "unknown_command");
        assert_eq!(code(e.run(&CommandCall::new("create.box").with("widht", 1))), "bad_parameter");
        assert_eq!(e.revision(), r);
        assert_eq!(code(e.run(&CommandCall::new("mesh.boolean_union"))), "needs_selection");
        e.run(&CommandCall::new("select.clear")).unwrap();
        assert_eq!(code(e.run(&CommandCall::new("edit.delete"))), "needs_selection");
        assert_eq!(e.availability("edit.delete").reason.as_deref(), Some("Select something first"));
        e.run(&CommandCall::new("select.back")).unwrap();
        assert_eq!(e.selection().objects(), [id]);
    }

    #[test]
    fn creation_inputs_stay_editable_until_the_mesh_is() {
        let (mut e, id) = boxed();
        e.run(&CommandCall::new("shape.set_param").with("param", "height").with("value", "100 mm")).unwrap();
        assert!((e.document().world_bounds(id).size() - DVec3::new(0.04, 0.1, 0.02)).length() < 1e-12);
        e.run(&CommandCall::new("mesh.reverse")).unwrap();
        assert!(e.run(&CommandCall::new("shape.set_param").with("param", "height").with("value", 1)).is_err());
    }

    #[test]
    fn deleting_every_face_removes_the_object() {
        let (mut e, id) = boxed();
        e.run(&CommandCall::new("select.mode").with("mode", "face")).unwrap();
        e.run(&CommandCall::new("select.all")).unwrap();
        assert_eq!(e.selection().components().len(), 6);
        e.run(&CommandCall::new("edit.delete")).unwrap();
        assert!(e.document().node(id).is_none());
        e.undo().unwrap();
        assert_eq!(e.selection().components().len(), 6);
    }

    #[test]
    fn channel_entry_is_relative_per_object() {
        let mut e = Engine::default();
        let mut make = |x: f64| e.run(&CommandCall::new("create.box").with("position", json!([x, 0, 0]))).unwrap().created[0];
        let (a, b) = (make(0.01), make(0.02));
        let set = |e: &mut Engine, c: &str, v: &str| {
            e.run(&CommandCall::new("transform.edit_channel").with("channel", c).with("value", v).on(Targets::nodes([a, b])))
        };
        set(&mut e, "tx", "+=5 mm").unwrap();
        let x = |e: &Engine, n| e.document().node(n).unwrap().transform.translation.x;
        assert!((x(&e, a) - 0.015).abs() < 1e-15 && (x(&e, b) - 0.025).abs() < 1e-15);
        set(&mut e, "ry", "45").unwrap();
        assert!((e.document().node(a).unwrap().transform.rotation.y.to_degrees() - 45.0).abs() < 1e-12);
        assert_eq!(e.selection().objects(), [b], "targets do not replace the selection");
        e.run(&CommandCall::new("edit.delete").on(Targets::nodes([a]))).unwrap();
        assert_eq!((e.document().node_count(), e.selection().objects()), (1, &[b][..]));
        e.undo().unwrap();
        assert!(set(&mut e, "sx", "0").is_err() && set(&mut e, "tx", "5 deg").is_err());
    }

    #[test]
    fn rotate_and_scale_about_the_pivot() {
        let (mut e, id) = boxed();
        e.run(&CommandCall::new("transform.set").with("translate", json!(["1 m", 0, 0]))).unwrap();
        e.run(&CommandCall::new("transform.rotate").with("axis", json!([0, 1, 0])).with("angle", 90)).unwrap();
        let t = e.document().node(id).unwrap().transform;
        assert!((t.translation - DVec3::X).length() < 1e-12);
        assert!((t.rotation.y.to_degrees() - 90.0).abs() < 1e-9);
        e.run(&CommandCall::new("transform.scale").with("factor", json!([2, 1, 1]))).unwrap();
        let size = e.document().world_bounds(id).size();
        assert!((size - DVec3::new(0.02, 0.02, 0.08)).length() < 1e-12, "{size}");
        assert!(e.run(&CommandCall::new("transform.scale").with("factor", json!([0, 1, 1]))).is_err());
    }
}
