//! Copies of objects, arrays, and repeating the last step.

use super::{
    DocCommand, doc, edit, objects,
    place::{move_by, set_local},
    transform::{TINY, about, tiny},
};
use crate::document::Names;
use crate::{CommandError, CommandOutcome, DocState, LastDuplicate, Needs, Node, ParamSpec, Params, Payload, Selection, Shape};
use mesh_core::{DAffine3, DMat3, DVec3, NodeId, ShapeId, Transform};
use std::collections::HashMap;

const LINKED: ParamSpec = ParamSpec::bool("linked", "Linked instance", false).help("Share the geometry instead of copying it");

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("edit.duplicate", "Duplicate", "Copy the selected objects in place")
            .needs(Needs::Objects(1))
            .params(&[LINKED])
            .repeatable(),
        |s, p| {
            let linked = p.flag("linked");
            let mut copier = Copier::new(s, linked);
            let mut copies = Vec::new();
            for n in s.selection.top_objects(&s.doc) {
                copies.push((copier.copy(s, n)?, s.doc.world_matrix(n)));
            }
            Ok(finish(s, "Duplicate", LastDuplicate { copies, earlier: Vec::new(), linked }))
        },
    ),
    edit(
        doc("edit.duplicate_special", "Duplicate Special", "Copy with an offset, repeated")
            .needs(Needs::Objects(1))
            .params(&[
                ParamSpec::integer("copies", "Copies", 1).range(1.0, 1000.0),
                LINKED,
                ParamSpec::point("translate", "Translate", [0.0; 3]).help("From one copy to the next, along the world axes"),
                ParamSpec::angles("rotate", "Rotate", [0.0; 3]).help("About each object's own pivot"),
                ParamSpec::vector("scale", "Scale", [1.0; 3]).help("About each object's own pivot"),
            ])
            .repeatable(),
        special,
    ),
    edit(
        doc(
            "edit.repeat_duplicate",
            "Repeat Duplicate",
            "Duplicate again and apply what was done to the last copy since it was made",
        )
        .needs(Needs::Objects(1)),
        |s, _| repeat(s),
    ),
];

/// Selects what was made and remembers it for the next repeat.
fn finish(s: &mut DocState, what: &str, last: LastDuplicate) -> CommandOutcome {
    let made: Vec<NodeId> = last.earlier.iter().copied().chain(last.copies.iter().map(|c| c.0)).collect();
    s.selection = Selection::of_objects(made.iter().copied());
    s.last_duplicate = Some(last);
    CommandOutcome { created: made.clone(), ..CommandOutcome::message(format!("{what} {}", objects(made.len()))) }
}

/// Copies subtrees within one command. Occurrences that shared a shape share the copy of it too.
struct Copier {
    linked: bool,
    names: Names,
}

impl Copier {
    fn new(s: &DocState, linked: bool) -> Self {
        Copier { linked, names: Names::of(&s.doc) }
    }

    /// Puts the copy next to the original, in the same place. Copies start unlocked.
    fn copy(&mut self, s: &mut DocState, root: NodeId) -> Result<NodeId, CommandError> {
        if let Some(p) = s.doc.require(root)?.parent {
            s.doc.require_unlocked(p)?;
        }
        let mut new_of: HashMap<NodeId, NodeId> = HashMap::new();
        let mut shapes: HashMap<ShapeId, ShapeId> = HashMap::new();
        for old in s.doc.subtree(root) {
            let n = s.doc.require(old)?.clone();
            let parent = if old == root { n.parent } else { n.parent.and_then(|p| new_of.get(&p).copied()) };
            let payload = match n.payload {
                // Pinned parts stay linked to their published revision; an edit separates them anyway.
                Payload::Mesh(shape) if !self.linked && n.pin.is_none() => Payload::Mesh(match shapes.get(&shape) {
                    Some(copy) => *copy,
                    None => {
                        let x = s.doc.shape(shape).ok_or(crate::SceneError::MissingShape(shape))?;
                        let x = Shape { id: ShapeId::new(), stored: None, ..x.clone() };
                        let copy = s.doc.insert_shape(x);
                        shapes.insert(shape, copy);
                        copy
                    }
                }),
                other => other,
            };
            let name = self.names.make(&n.name);
            let copy = Node { id: NodeId::new(), name, parent, children: Vec::new(), payload, locked: false, ..n };
            new_of.insert(old, s.doc.insert_node(copy)?);
        }
        new_of.get(&root).copied().ok_or(CommandError::Scene(crate::SceneError::MissingNode(root)))
    }
}

/// Every object steps along the world axes and turns and scales in place about its own pivot.
fn special(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let (linked, copies, step) = (p.flag("linked"), p.count("copies"), p.vec3("translate"));
    let rotation = p.vec3("rotate") * std::f64::consts::PI / 180.0;
    let scale = p.vec3("scale");
    if tiny(scale) {
        return Err(super::bad("scale", TINY));
    }
    let linear = Transform { rotation, scale, ..Transform::IDENTITY }.linear();
    let mut copier = Copier::new(s, linked);
    let mut last = LastDuplicate { copies: Vec::new(), earlier: Vec::new(), linked };
    let roots = s.selection.top_objects(&s.doc);
    let mut total = DMat3::IDENTITY;
    let mut before_channels: HashMap<NodeId, Transform> = HashMap::new();
    for k in 1..=copies {
        total = linear * total;
        last.earlier.extend(last.copies.drain(..).map(|c| c.0));
        for root in &roots {
            // Each copy is placed from the original, so rounding does not add up along the array.
            let by = |k: f64, linear: DMat3| DAffine3::from_translation(step * k) * about(s.doc.world_pivot(*root), linear);
            let (now, before) = (by(f64::from(k), total), by(f64::from(k - 1), linear.inverse() * total));
            let source = if k == 1 { s.doc.world_matrix(*root) } else { before * s.doc.world_matrix(*root) };
            let copy = copier.copy(s, *root)?;
            if linear == DMat3::IDENTITY {
                move_by(&mut s.doc, copy, &now)?;
            } else {
                // Angles count on from the copy before, past half a turn too.
                let last = before_channels.get(root).copied().unwrap_or(s.doc.require(*root)?.transform);
                let local = s.doc.parent_matrix(*root).inverse() * now * s.doc.world_matrix(*root);
                set_local(&mut s.doc, copy, &local, &last)?;
                before_channels.insert(*root, s.doc.require(copy)?.transform);
            }
            last.copies.push((copy, source));
        }
    }
    Ok(finish(s, "Duplicate special", last))
}

/// How a copy sits relative to what it was copied from: where its pivot went, and how it was turned
/// and scaled about it.
struct Step {
    along: DVec3,
    linear: DMat3,
}

impl Step {
    fn between(source: &DAffine3, s: &DocState, copy: NodeId) -> Option<Step> {
        let (now, pivot) = (s.doc.world_matrix(copy), s.doc.node(copy)?.transform.pivot);
        let along = now.transform_point3(pivot) - source.transform_point3(pivot);
        let linear = now.matrix3 * source.matrix3.inverse();
        let linear = if linear.abs_diff_eq(DMat3::IDENTITY, 1e-12) { DMat3::IDENTITY } else { linear };
        Some(Step { along, linear })
    }
}

fn repeat(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    let gone = || CommandError::Failed("Duplicate something first".into());
    let last = s.last_duplicate.clone().ok_or_else(gone)?;
    let steps: HashMap<NodeId, Step> =
        last.copies.iter().filter_map(|(n, source)| Some((*n, Step::between(source, s, *n)?))).collect();
    let newest = last.copies.iter().rev().find_map(|(n, _)| steps.get(n)).ok_or_else(gone)?;
    let top = s.selection.top_objects(&s.doc);
    // After an array the whole array is selected; only its end is continued.
    let fresh: Vec<NodeId> = top.iter().copied().filter(|n| !last.earlier.contains(n)).collect();
    let sources = if fresh.is_empty() { top } else { fresh };
    let mut copier = Copier::new(s, last.linked);
    let mut copies = Vec::new();
    for n in sources {
        let step = steps.get(&n).unwrap_or(newest);
        let by = DAffine3::from_translation(step.along) * about(s.doc.world_pivot(n), step.linear);
        let source = s.doc.world_matrix(n);
        let copy = copier.copy(s, n)?;
        move_by(&mut s.doc, copy, &by)?;
        copies.push((copy, source));
    }
    Ok(finish(s, "Repeat duplicate", LastDuplicate { copies, earlier: Vec::new(), linked: last.linked }))
}
