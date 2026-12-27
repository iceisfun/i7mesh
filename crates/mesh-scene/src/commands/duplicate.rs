//! Copies of objects, arrays, and repeating the last step.

use super::{
    DocCommand, doc, edit, note, objects,
    place::{move_by, set_local},
    transform::{TINY, about, tiny},
};
use crate::document::Names;
use crate::live::list;
use crate::{
    CommandError, CommandOutcome, Cut, DocState, LastDuplicate, Live, Needs, Node, ParamSpec, Params, Payload, Selection, Shape,
};
use mesh_core::{DAffine3, DMat3, DVec3, NodeId, ShapeId, Transform};
use mesh_ops::Diagnostic;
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
            copier.end_pass(s)?;
            Ok(finish(s, "Duplicate", LastDuplicate { copies, earlier: Vec::new(), linked }, copier))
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
fn finish(s: &mut DocState, what: &str, last: LastDuplicate, copier: Copier) -> CommandOutcome {
    let made: Vec<NodeId> = last.earlier.iter().copied().chain(last.copies.iter().map(|c| c.0)).collect();
    s.selection = Selection::of_objects(made.iter().copied());
    s.last_duplicate = Some(last);
    let notes = copier.notes(s);
    CommandOutcome { created: made.clone(), notes, ..CommandOutcome::message(format!("{what} {}", objects(made.len()))) }
}

/// Copies subtrees within one command. Occurrences that shared a shape share the copy of it too.
///
/// What is copied together is one pass. A live boolean whose cutters are all copied with it becomes another one,
/// between the copies. A cutter that is copied without the target cuts it as well.
struct Copier {
    linked: bool,
    names: Names,
    /// The copies of the present pass.
    new_of: HashMap<NodeId, NodeId>,
    /// The newest copy of a cutter, after which the next one goes.
    last_cutter: HashMap<(NodeId, NodeId), NodeId>,
    /// Targets with the copies that cut them now.
    more: Vec<(NodeId, Vec<NodeId>)>,
    /// Copies that have a result without its cutters.
    plain: Vec<NodeId>,
}

impl Copier {
    fn new(s: &DocState, linked: bool) -> Self {
        Copier {
            linked,
            names: Names::of(&s.doc),
            new_of: HashMap::new(),
            last_cutter: HashMap::new(),
            more: Vec::new(),
            plain: Vec::new(),
        }
    }

    /// Puts the copy next to the original, in the same place. Copies start unlocked.
    fn copy(&mut self, s: &mut DocState, root: NodeId) -> Result<NodeId, CommandError> {
        if let Some(p) = s.doc.require(root)?.parent {
            s.doc.require_unlocked(p)?;
        }
        let mut shapes: HashMap<ShapeId, ShapeId> = HashMap::new();
        for old in s.doc.subtree(root) {
            let n = s.doc.require(old)?.clone();
            let parent = if old == root { n.parent } else { n.parent.and_then(|p| self.new_of.get(&p).copied()) };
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
            self.new_of.insert(old, s.doc.insert_node(copy)?);
        }
        self.new_of.get(&root).copied().ok_or(CommandError::Scene(crate::SceneError::MissingNode(root)))
    }

    /// Settles which copies cut which. To be called after everything of a pass is copied.
    fn end_pass(&mut self, s: &mut DocState) -> Result<(), CommandError> {
        let new_of = std::mem::take(&mut self.new_of);
        // Copied shapes still name the old target.
        let own = |x: &&Shape| x.live.as_ref().is_some_and(|l| s.doc.node(l.target).and_then(Node::shape) == Some(x.id));
        let live: Vec<Live> = s.doc.shapes().filter(own).filter_map(|x| x.live.as_deref().cloned()).collect();
        for l in live {
            let Some(copy) = new_of.get(&l.target).copied() else {
                self.cut_more(s, &l, &new_of);
                continue;
            };
            let missing = || crate::SceneError::MissingNode(copy);
            let steps: Option<Vec<Cut>> =
                l.steps.iter().map(|c| Some(Cut { node: new_of.get(&c.node).copied()?, ..*c })).collect();
            let mut shape = s.doc.node(copy).and_then(|n| n.shape()).ok_or_else(missing)?;
            match steps {
                Some(steps) => {
                    if s.doc.node(l.target).and_then(|n| n.shape()) == Some(shape) {
                        shape = s.doc.make_unique(copy)?;
                    }
                    s.doc.set_live(shape, Some(Live { target: copy, steps, ..l }));
                }
                None if !self.linked => {
                    s.doc.require_current(l.target)?;
                    self.plain.push(copy);
                }
                None => {}
            }
        }
        // Copies of the result alone, also of other occurrences of it.
        for n in new_of.into_values() {
            let Some(x) = s.doc.shape_of(n) else { continue };
            let (id, target) = (x.id, x.live.as_ref().map(|l| l.target));
            if target.is_some_and(|t| s.doc.node(t).and_then(|n| n.shape()) != Some(id)) {
                s.doc.set_live(id, None);
            }
        }
        Ok(())
    }

    /// Lets copies of cutters cut the same target, each after the one it was copied from.
    fn cut_more(&mut self, s: &mut DocState, l: &Live, new_of: &HashMap<NodeId, NodeId>) {
        let mut l = l.clone();
        let mut made = Vec::new();
        for c in l.steps.clone() {
            let Some(copy) = new_of.get(&c.node).copied() else { continue };
            let before = self.last_cutter.insert((l.target, c.node), copy).unwrap_or(c.node);
            let at = l.steps.iter().position(|x| x.node == before).map_or(l.steps.len(), |i| i + 1);
            l.steps.insert(at, Cut { node: copy, ..c });
            made.push(copy);
        }
        if made.is_empty() {
            return;
        }
        match self.more.iter_mut().find(|m| m.0 == l.target) {
            Some(m) => m.1.extend(made),
            None => self.more.push((l.target, made)),
        }
        if let Some(shape) = s.doc.node(l.target).and_then(|n| n.shape()) {
            s.doc.set_live(shape, Some(l));
        }
    }

    fn notes(self, s: &DocState) -> Vec<Diagnostic> {
        let names = |of: &[NodeId]| list(&of.iter().map(|n| s.doc.name_of(*n)).collect::<Vec<_>>());
        let mut out: Vec<Diagnostic> = Vec::new();
        for (target, copies) in &self.more {
            let word = if copies.len() == 1 { "cuts" } else { "cut" };
            out.push(note(format!("{} {word} '{}' as well", names(copies), s.doc.name_of(*target))));
        }
        if !self.plain.is_empty() {
            let word = if self.plain.len() == 1 { "is an ordinary mesh" } else { "are ordinary meshes" };
            out.push(note(format!("{} {word}: not all of the cutters were copied", names(&self.plain))));
        }
        out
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
        copier.end_pass(s)?;
    }
    Ok(finish(s, "Duplicate special", last, copier))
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
    copier.end_pass(s)?;
    Ok(finish(s, "Repeat duplicate", LastDuplicate { copies, earlier: Vec::new(), linked: last.linked }, copier))
}
