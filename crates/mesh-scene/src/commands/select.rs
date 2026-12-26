use super::{ANY_COMPONENT, Action, DocCommand, EDGES, FACES, doc, edges_of, faces_of, pick};
use crate::{
    CommandError, CommandOutcome, DocState, Needs, ParamSpec, Params, SelectMode, SelectOp, Selection, SelectionItem, Targets,
};
use mesh_core::{ComponentId, ComponentKind, EdgeId, NodeId};
use mesh_topology::{self as topo, PolyMesh, TopoError, Walk, support};
use std::collections::HashSet;

pub(super) const OPS: &[&str] = &["replace", "add", "remove", "toggle"];
const MODES: &[&str] = &["object", "vertex", "edge", "face"];
const KINDS: &[&str] = &["vertex", "edge", "face"];
const EDGES_FACES: &[ComponentKind] = &[ComponentKind::Edge, ComponentKind::Face];

pub(crate) const COMMANDS: &[DocCommand] = &[
    pick(
        doc("select.set", "Select", "Select objects or components by id or name").params(&[
            ParamSpec::json("items", "Items")
                .help("A list of {nodes, vertices, edges, faces}, as in command targets")
                .required()
                .per_call(),
            ParamSpec::choice("op", "Operation", OPS, "replace").per_call(),
        ]),
        set,
    ),
    pick(
        doc("select.mode", "Selection Mode", "Pick objects, vertices, edges or faces").params(&[ParamSpec::choice(
            "mode", "Mode", MODES, "object",
        )
        .required()
        .per_call()]),
        |s, p| {
            let mode = SelectMode::ALL[MODES.iter().position(|m| *m == p.text("mode")).unwrap_or(0)];
            s.selection.set_mode(mode);
            Ok(CommandOutcome::message(format!("{} selection", mode.label())))
        },
    ),
    pick(doc("select.toggle_mode", "Object / Component", "Switch between object and component selection"), |s, _| {
        let next = if s.selection.mode == SelectMode::Object { SelectMode::Vertex } else { SelectMode::Object };
        s.selection.set_mode(next);
        Ok(CommandOutcome::message(format!("{} selection", next.label())))
    }),
    pick(doc("select.all", "Select All", "Select everything of the current kind"), |s, _| {
        let all = everything(s);
        s.selection.apply(SelectOp::Replace, all);
        Ok(CommandOutcome::message("Select all"))
    }),
    pick(doc("select.clear", "Deselect All", "Clear the selection"), |s, _| {
        s.selection.apply(SelectOp::Replace, []);
        Ok(CommandOutcome::message("Deselect all"))
    }),
    pick(doc("select.invert", "Invert Selection", "Select what is not selected"), |s, _| {
        let rest: Vec<_> = everything(s).into_iter().filter(|i| !s.selection.contains(*i)).collect();
        s.selection.apply(SelectOp::Replace, rest);
        Ok(CommandOutcome::message("Invert selection"))
    }),
    pick(
        doc("select.hierarchy", "Select Hierarchy", "Add everything below the selected objects").needs(Needs::Objects(1)),
        |s, _| {
            let below: Vec<NodeId> = s.selection.objects().iter().flat_map(|n| s.doc.subtree(*n)).collect();
            s.selection.apply(SelectOp::Add, below.into_iter().map(SelectionItem::object));
            Ok(CommandOutcome::message("Select hierarchy"))
        },
    ),
    pick(doc("select.walk_up", "Pick Parent", "Select the parent of the active object").needs(Needs::Objects(1)), |s, _| {
        walk(s, "It has no parent", |s, n| s.doc.node(n)?.parent)
    }),
    pick(
        doc("select.walk_down", "Pick Child", "Select the first child of the active object").needs(Needs::Objects(1)),
        |s, _| walk(s, "It has no children", |s, n| s.doc.node(n)?.children.first().copied()),
    ),
    pick(
        doc("select.walk_next", "Pick Next Sibling", "Select the next object at this level").needs(Needs::Objects(1)),
        |s, _| walk(s, "It has no siblings", |s, n| sibling(s, n, 1)),
    ),
    pick(
        doc("select.walk_previous", "Pick Previous Sibling", "Select the previous object at this level").needs(Needs::Objects(1)),
        |s, _| walk(s, "It has no siblings", |s, n| sibling(s, n, -1)),
    ),
    pick(
        doc("select.grow", "Grow Selection", "Add the neighbours of the selected components")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::Grow))
            .repeatable(),
        |s, _| map_components(s, "Grow selection", topo::grow),
    ),
    pick(
        doc("select.shrink", "Shrink Selection", "Remove the outermost selected components")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::Shrink))
            .repeatable(),
        |s, _| map_components(s, "Shrink selection", topo::shrink),
    ),
    pick(
        doc("select.edge_loop", "Edge Loop", "Extend each selected edge to its loop, or a border edge to its border")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::EdgeLoop)),
        |s, _| map_components(s, "Edge loop", |m, set| each(edges_at(m, set)?, |e| topo::edge_loop(m, e))),
    ),
    pick(
        doc("select.edge_ring", "Edge Ring", "Extend each selected edge to its ring")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::EdgeRing)),
        |s, _| map_components(s, "Edge ring", |m, set| each(edges_at(m, set)?, |e| topo::edge_ring(m, e))),
    ),
    pick(
        doc("select.face_loop", "Face Loop", "Select the row of four-sided faces through two neighbouring faces")
            .needs(Needs::Components(EDGES_FACES, 1))
            .support(|| support(Walk::Row)),
        |s, _| {
            map_components(s, "Face loop", |m, set| {
                let row = topo::face_loops(m, &topo::row_seeds(m, set)?)?;
                if row.is_empty() {
                    return Err(TopoError::NoResult("There is no four-sided face here for a row to go through".into()));
                }
                Ok(row.into_iter().map(ComponentId::from).collect())
            })
        },
    ),
    pick(
        doc("select.vertex_loop", "Vertex Loop", "Select the vertices of the loop through two neighbouring vertices")
            .needs(Needs::Components(super::VERTS_EDGES, 1))
            .support(|| support(Walk::Row)),
        |s, _| {
            map_components(s, "Vertex loop", |m, set| {
                let row = topo::vertex_loops(m, &topo::row_seeds(m, set)?)?;
                Ok(row.into_iter().map(ComponentId::from).collect())
            })
        },
    ),
    pick(
        doc("select.loop_between", "Part of Loop", "Select what lies between two components on their loop, ring or row")
            .needs(Needs::Components(ANY_COMPONENT, 2))
            .support(|| support(Walk::Row)),
        |s, _| {
            map_components(s, "Part of loop", |m, set| match *set {
                [a, b] => match topo::row_between(m, a, b)? {
                    // Neighbours have nothing between them.
                    Some(span) if span.whole => Ok(vec![a, b]),
                    Some(span) => Ok(span.items),
                    None => Err(TopoError::NoResult("The two are not on a common loop, ring or row".into())),
                },
                _ => Err(TopoError::NoResult("Select exactly two components of one mesh".into())),
            })
        },
    ),
    pick(
        doc("select.grow_loop", "Grow Along Loop", "Add the next edge at both ends, or the next face or vertex of a row")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::Row))
            .repeatable(),
        |s, _| map_components(s, "Grow along loop", topo::grow_row),
    ),
    pick(
        doc("select.shrink_loop", "Shrink Along Loop", "Remove the last edge, face or vertex at both ends of a row")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .support(|| support(Walk::Row))
            .repeatable(),
        |s, _| map_components(s, "Shrink along loop", topo::shrink_row),
    ),
    pick(
        doc("select.border", "Border", "Extend each selected open edge to its whole border")
            .needs(Needs::Components(EDGES, 1))
            .support(|| support(Walk::Boundary)),
        |s, _| map_components(s, "Border", |m, set| each(edges_of(set), |e| topo::boundary_edges(m, e))),
    ),
    pick(
        doc("select.rim", "Rim", "Extend each selected edge to the rim of the hole or flat end that it lies on")
            .needs(Needs::Components(EDGES, 1))
            .support(|| support(Walk::Perimeter)),
        |s, _| map_components(s, "Rim", |m, set| each(edges_of(set), |e| topo::rim(m, e))),
    ),
    pick(
        doc("select.shell", "Shell", "Extend the selected faces to their connected shells")
            .needs(Needs::Components(FACES, 1))
            .support(|| support(Walk::Shell)),
        |s, _| map_components(s, "Shell", |m, set| each(faces_of(set), |f| topo::shell_faces(m, f))),
    ),
    pick(
        doc("select.perimeter", "Perimeter Edges", "Select the edges around the selected faces")
            .needs(Needs::Components(FACES, 1))
            .support(|| support(Walk::Perimeter)),
        |s, _| {
            map_components(s, "Perimeter edges", |m, set| {
                Ok(topo::perimeter_edges(m, &faces_of(set))?.into_iter().map(ComponentId::from).collect())
            })
        },
    ),
    pick(
        doc("select.convert", "Convert Selection", "Turn the selection into vertices, edges or faces")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .params(&[
                ParamSpec::choice("to", "To", KINDS, "vertex"),
                ParamSpec::bool("contained", "Only fully contained", false),
            ])
            .support(|| support(Walk::Convert)),
        |s, p| {
            let to = ComponentKind::ALL[KINDS.iter().position(|k| *k == p.text("to")).unwrap_or(0)];
            let rule = if p.flag("contained") { topo::Convert::Contained } else { topo::Convert::Touched };
            map_components(s, "Convert selection", |m, set| topo::convert(m, set, to, rule))
        },
    ),
    pick(
        doc("select.shortest_path", "Shortest Path", "Select the vertices between the two selected ones")
            .needs(Needs::Components(super::VERTICES, 2))
            .params(&[ParamSpec::bool("by_length", "Measure distance", true)])
            .support(|| support(Walk::ShortestPath)),
        |s, p| {
            let by_length = p.flag("by_length");
            map_components(s, "Shortest path", |m, set| match super::verts_of(set)[..] {
                [a, b] => Ok(topo::shortest_path(m, a, b, by_length)?.into_iter().map(ComponentId::from).collect()),
                _ => Err(TopoError::NoResult("Select exactly two vertices of one mesh".into())),
            })
        },
    ),
    DocCommand {
        spec: doc("select.back", "Previous Selection", "Return to the selection before this one"),
        action: Action::Engine(|e, _| e.step_selection(true)),
    },
    DocCommand {
        spec: doc("select.forward", "Next Selection", "Return to the later selection"),
        action: Action::Engine(|e, _| e.step_selection(false)),
    },
];

/// What `f` finds for every seed. A seed that an earlier one has found leads to nothing new.
fn each<A: Copy + Into<ComponentId>, B: Into<ComponentId>>(
    seeds: Vec<A>,
    f: impl Fn(A) -> Result<Vec<B>, TopoError>,
) -> Result<Vec<ComponentId>, TopoError> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for s in seeds {
        if !seen.contains(&s.into()) {
            out.extend(f(s)?.into_iter().map(Into::into).filter(|c| seen.insert(*c)));
        }
    }
    Ok(out)
}

/// The selected edges, and all edges of selected vertices and faces.
fn edges_at(m: &PolyMesh, set: &[ComponentId]) -> Result<Vec<EdgeId>, TopoError> {
    let (mut edges, others): (Vec<_>, Vec<_>) = set.iter().copied().partition(|c| c.kind() == ComponentKind::Edge);
    if !others.is_empty() {
        edges.extend(topo::convert(m, &others, ComponentKind::Edge, topo::Convert::Touched)?);
    }
    Ok(edges_of(&edges))
}

/// Replaces the selected components of every mesh by what `f` returns for them; the mode follows.
fn map_components(
    s: &mut DocState,
    what: &str,
    f: impl Fn(&PolyMesh, &[ComponentId]) -> Result<Vec<ComponentId>, TopoError>,
) -> Result<CommandOutcome, CommandError> {
    let mut items = Vec::new();
    for (node, set) in s.selection.by_node() {
        if let Some(mesh) = s.doc.mesh_of(node) {
            items.extend(f(mesh, &set)?.into_iter().map(|c| SelectionItem::component(node, c)));
        }
    }
    if let Some(kind) = items.iter().find_map(|i| i.component).map(ComponentId::kind) {
        s.selection.set_mode(SelectMode::of(kind));
    }
    s.selection.apply(SelectOp::Replace, items);
    Ok(CommandOutcome::message(what))
}

/// Everything pickable in the current mode: visible unlocked objects, or all components of the
/// meshes being edited.
fn everything(s: &DocState) -> Vec<SelectionItem> {
    match s.selection.mode.component() {
        None => {
            let nodes = s.doc.walk().into_iter().map(|(_, n)| n.id);
            nodes.filter(|n| s.doc.is_shown(*n) && !s.doc.is_locked(*n)).map(SelectionItem::object).collect()
        }
        Some(kind) => s
            .selection
            .objects()
            .iter()
            .filter_map(|n| Some((*n, s.doc.mesh_of(*n)?)))
            .flat_map(|(n, m)| m.component_ids(kind).into_iter().map(move |c| SelectionItem::component(n, c)))
            .collect(),
    }
}

/// The operation named by the `op` parameter.
pub(super) fn op(p: &Params) -> SelectOp {
    let all = [SelectOp::Replace, SelectOp::Add, SelectOp::Remove, SelectOp::Toggle];
    all[OPS.iter().position(|o| *o == p.text("op")).unwrap_or(0)]
}

fn set(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let bad = |problem: String| CommandError::BadParameter { name: "items".into(), problem };
    let v = p.get("items").cloned().unwrap_or_default();
    // A single target object is accepted as well as a list.
    let list = if v.is_array() { v } else { serde_json::Value::Array(vec![v]) };
    let targets: Vec<Targets> = serde_json::from_value(list).map_err(|e| bad(e.to_string()))?;
    let op = op(p);
    let mut items = Vec::new();
    let mut mode: Option<SelectMode> = None;
    for t in &targets {
        let part: Selection = t.resolve(&s.doc)?;
        if mode.is_some_and(|m| m != part.mode) {
            return Err(bad("mixes objects and components, or components of different kinds".into()));
        }
        mode = Some(part.mode);
        items.extend(part.items());
    }
    if let Some(m) = mode {
        s.selection.set_mode(m);
    }
    let (n, last) = (items.len(), items.last().copied());
    s.selection.apply(op, items);
    let verb = match op {
        SelectOp::Replace | SelectOp::Add => "Select",
        SelectOp::Remove => "Deselect",
        SelectOp::Toggle if n > 1 => "Toggle",
        SelectOp::Toggle if last.is_some_and(|i| s.selection.contains(i)) => "Select",
        SelectOp::Toggle => "Deselect",
    };
    Ok(CommandOutcome::message(match n {
        0 => "Nothing selected".to_owned(),
        1 => format!("{verb} 1 item"),
        n => format!("{verb} {n} items"),
    }))
}

fn walk(s: &mut DocState, none: &str, f: impl Fn(&DocState, NodeId) -> Option<NodeId>) -> Result<CommandOutcome, CommandError> {
    match s.selection.active_object().and_then(|n| f(s, n)) {
        Some(n) => {
            s.selection = Selection::of_objects([n]);
            Ok(CommandOutcome::message(format!("Select {}", s.doc.require(n)?.name)))
        }
        None => Ok(CommandOutcome::unchanged(none)),
    }
}

fn sibling(s: &DocState, n: NodeId, step: isize) -> Option<NodeId> {
    let all = s.doc.siblings(n);
    let i = all.iter().position(|x| *x == n)? as isize;
    let next = all[(i + step).rem_euclid(all.len() as isize) as usize];
    (next != n).then_some(next)
}
