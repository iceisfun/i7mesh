//! Selecting what resembles the current selection.

use super::{ANY_COMPONENT, DocCommand, bad, doc, objects, pick};
use crate::{CommandError, CommandOutcome, DocState, Needs, ParamSpec, Params, SelectOp, SelectionItem};
use mesh_core::{ComponentId, ComponentKind, DVec3, NodeId};
use mesh_topology::PolyMesh;
use std::collections::HashSet;

const BY: &[&str] = &["auto", "normal", "area", "sides", "material", "length", "direction", "fold", "edges"];

pub(super) const COMMANDS: &[DocCommand] = &[
    pick(
        doc("select.similar", "Select Similar", "Select components of the same mesh that are like the selected ones")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .params(&[
                ParamSpec::choice("by", "Compare", BY, "auto").help(
                    "Faces: normal, area, sides, material. Edges: length, direction, fold. Vertices: edges. \
                     Auto takes normal, length or edges",
                ),
                ParamSpec::angle("angle", "Angle tolerance", 5.0).range(0.0, 180.0).help("For normal, direction and fold"),
                ParamSpec::number("tolerance", "Size tolerance", 0.01).range(0.0, 1.0).help("For area and length, as a fraction"),
            ]),
        similar,
    ),
    pick(
        doc("select.instances", "Select Instances", "Select every object that shares its shape with a selected one")
            .needs(Needs::Meshes(1)),
        |s, _| {
            let shapes: HashSet<_> = s.selection.objects().iter().filter_map(|n| s.doc.node(*n)?.shape()).collect();
            let kept = s.selection.objects().to_vec();
            let all: Vec<NodeId> = s
                .doc
                .walk()
                .into_iter()
                .map(|(_, n)| n)
                .filter(|n| n.shape().is_some_and(|x| shapes.contains(&x)) && !kept.contains(&n.id))
                .map(|n| n.id)
                .collect();
            s.selection.set_mode(crate::SelectMode::Object);
            // The picked ones stay last, so the active object stays active.
            s.selection.apply(SelectOp::Replace, all.into_iter().chain(kept).map(SelectionItem::object));
            Ok(CommandOutcome::message(format!("Select {}", objects(s.selection.objects().len()))))
        },
    ),
];

/// What two components are compared by.
#[derive(Clone, Copy)]
enum Trait {
    Direction(DVec3),
    /// Sign does not matter: edges run both ways.
    Line(DVec3),
    Size(f64),
    /// Degrees.
    Angle(f64),
    Count(usize),
}

impl Trait {
    fn like(self, other: Trait, angle: f64, tolerance: f64) -> bool {
        let slack = 1e-9;
        let turn = |a: DVec3, b: DVec3| a.cross(b).length().atan2(a.dot(b)).to_degrees();
        match (self, other) {
            (Trait::Direction(a), Trait::Direction(b)) => turn(a, b) <= angle + slack,
            (Trait::Line(a), Trait::Line(b)) => turn(a, b).min(turn(a, -b)) <= angle + slack,
            (Trait::Size(a), Trait::Size(b)) => (a - b).abs() <= (tolerance + slack) * a.abs().max(b.abs()),
            (Trait::Angle(a), Trait::Angle(b)) => (a - b).abs() <= angle + slack,
            (Trait::Count(a), Trait::Count(b)) => a == b,
            _ => false,
        }
    }
}

/// `None` when the component does not have the trait, like the fold of a border edge.
fn trait_of(mesh: &PolyMesh, c: ComponentId, by: &str) -> Option<Trait> {
    let adj = mesh.adjacency();
    match c {
        ComponentId::Vertex(v) => Some(Trait::Count(adj.vertex_edges(v).len())),
        ComponentId::Edge(e) => {
            let edge = mesh.edge(e)?;
            let along = mesh.position(edge.v[1])? - mesh.position(edge.v[0])?;
            match by {
                "length" => Some(Trait::Size(along.length())),
                "direction" => (along != DVec3::ZERO).then_some(Trait::Line(along)),
                _ => match adj.edge_uses(e) {
                    [a, b] => {
                        let (f, g) = (mesh.face(a.face)?, mesh.face(b.face)?);
                        let (m, n) = (mesh.face_normal(f), mesh.face_normal(g));
                        // Positive for ridges, negative for valleys.
                        let fold = m.cross(n).length().atan2(m.dot(n)).to_degrees();
                        let ridge = (mesh.face_center(g) - mesh.face_center(f)).dot(m) <= 0.0;
                        Some(Trait::Angle(if ridge { fold } else { -fold }))
                    }
                    _ => None,
                },
            }
        }
        ComponentId::Face(f) => {
            let face = mesh.face(f)?;
            match by {
                "area" => Some(Trait::Size(mesh.face_area_vector(face).length())),
                "sides" => Some(Trait::Count(face.corners().count())),
                "material" => Some(Trait::Count(face.material as usize)),
                _ => Some(mesh.face_normal(face)).filter(|n| *n != DVec3::ZERO).map(Trait::Direction),
            }
        }
    }
}

fn similar(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let Some(kind) = s.selection.mode.component() else {
        return Err(CommandError::NeedsSelection("Select components".into()));
    };
    let fits: &[&str] = match kind {
        ComponentKind::Vertex => &["edges"],
        ComponentKind::Edge => &["length", "direction", "fold"],
        ComponentKind::Face => &["normal", "area", "sides", "material"],
    };
    let by = match p.text("by") {
        "auto" => fits[0],
        by if fits.contains(&by) => by,
        by => return Err(bad("by", format!("'{by}' does not fit; use {}", fits.join(", ")))),
    };
    let (angle, tolerance) = (p.num("angle"), p.num("tolerance"));
    let mut items = Vec::new();
    for (n, set) in s.selection.by_node() {
        let Some(mesh) = s.doc.mesh_of(n) else { continue };
        // Sizes and angles as they are seen, under the scale of the object.
        let mut mesh = (**mesh).clone();
        mesh.transform(&s.doc.world_matrix(n));
        let mut seeds: Vec<Trait> = Vec::new();
        for t in set.iter().filter_map(|c| trait_of(&mesh, *c, by)) {
            // Seeds that are alike to the last digit add nothing.
            if !seeds.iter().any(|x| x.like(t, 0.0, 0.0)) {
                seeds.push(t);
            }
        }
        let chosen: HashSet<ComponentId> = set.iter().copied().collect();
        let like = |c: &ComponentId| {
            !chosen.contains(c) && trait_of(&mesh, *c, by).is_some_and(|t| seeds.iter().any(|x| x.like(t, angle, tolerance)))
        };
        // The picked ones stay last, so the active component stays active.
        let more = mesh.component_ids(kind).into_iter().filter(like);
        items.extend(more.chain(set.iter().copied()).map(|c| SelectionItem::component(n, c)));
    }
    let n = items.len();
    s.selection.apply(SelectOp::Replace, items);
    Ok(CommandOutcome::message(format!("Select {} by {by}", kind.count_label(n))))
}
