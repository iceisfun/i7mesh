//! Commands that turn several objects into one or one into several. The geometry comes from
//! `mesh-ops`; here is which node survives, where it sits and what happens to the hierarchy.
//!
//! The first selected mesh survives with its name, place and pivot. The others are taken in and
//! removed; what hung below them moves under the survivor and stays where it was.

use super::{Action, ApplyFn, DocCommand, FACES, PlanFn, doc, edit, faces_of, live, note, objects};
use crate::live::{retire, with_names};
use crate::{
    CommandError, CommandOutcome, CommandSpec, DocState, Document, Inputs, Needs, Node, ParamSpec, Params, Payload, Problem,
    Selection, SelectionItem, Shape, Solved, Step,
};
use mesh_core::{DAffine3, NodeId};
use mesh_ops::{self as ops, BooleanKind, Op, support};
use mesh_topology::PolyMesh;
use std::sync::Arc;

const fn solve(spec: CommandSpec, plan: PlanFn, apply: ApplyFn) -> DocCommand {
    DocCommand { spec, action: Action::Solve { plan, apply } }
}

const KEEP: &[ParamSpec] = &[
    ParamSpec::bool("keep", "Keep the other objects", false).help("They always stay in a live boolean").idle_with("live"),
    ParamSpec::bool("live", "Stay live", false)
        .help("The others stay in the scene as see-through cutters; the result follows when one of them is changed"),
];

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("mesh.combine", "Combine", "Join the selected meshes into the first one; overlapping volumes stay separate shells")
            .needs(Needs::Meshes(2))
            .repeatable()
            .support(|| support(Op::Combine)),
        |s, _| combine(s),
    ),
    edit(
        doc("mesh.separate", "Separate", "Make one object per connected shell")
            .needs(Needs::Meshes(1))
            .repeatable()
            .support(|| support(Op::Separate)),
        |s, _| separate(s),
    ),
    solve(
        doc(
            "mesh.boolean_union",
            "Union",
            "Join closed meshes into one solid. The first selected is the target: it keeps its name, pivot and ids",
        )
        .needs(Needs::Meshes(2))
        .params(KEEP)
        .repeatable()
        .support(|| support(Op::Boolean)),
        |s, p| plan(s, p, BooleanKind::Union),
        |s, p, r| boolean(s, p, BooleanKind::Union, "Union", r),
    ),
    solve(
        doc(
            "mesh.boolean_difference",
            "Difference",
            "Cut the later selected meshes out of the first selected, which is the target",
        )
        .needs(Needs::Meshes(2))
        .params(KEEP)
        .repeatable()
        .support(|| support(Op::Boolean)),
        |s, p| plan(s, p, BooleanKind::Difference),
        |s, p, r| boolean(s, p, BooleanKind::Difference, "Difference", r),
    ),
    solve(
        doc(
            "mesh.boolean_intersection",
            "Intersection",
            "Keep what closed meshes share. The first selected is the target: it keeps its name, pivot and ids",
        )
        .needs(Needs::Meshes(2))
        .params(KEEP)
        .repeatable()
        .support(|| support(Op::Boolean)),
        |s, p| plan(s, p, BooleanKind::Intersection),
        |s, p, r| boolean(s, p, BooleanKind::Intersection, "Intersection", r),
    ),
    edit(
        doc("edit_mesh.extract", "Extract", "Move the selected faces to an object of their own")
            .needs(Needs::Components(FACES, 1))
            .params(&[ParamSpec::bool("duplicate", "Keep the original faces", false)])
            .repeatable()
            .support(|| support(Op::ExtractFaces)),
        |s, p| extract(s, p.flag("duplicate")),
    ),
];

/// The selected meshes in picking order with the matrix that carries each into the first one. With `keep` only the
/// first one is changed and the others may be locked. All of them have to be up to date.
fn operands(s: &DocState, keep: bool) -> Result<Vec<(NodeId, Arc<PolyMesh>, DAffine3)>, CommandError> {
    let mut out: Vec<(NodeId, Arc<PolyMesh>, DAffine3)> = Vec::new();
    let mut home = DAffine3::IDENTITY;
    for n in s.selection.objects() {
        let Some(mesh) = s.doc.mesh_of(*n) else { continue };
        if out.is_empty() || !keep {
            s.doc.require_unlocked(*n)?;
        }
        s.doc.require_current(*n)?;
        let world = s.doc.world_matrix(*n);
        if out.is_empty() {
            if world.matrix3.determinant() == 0.0 {
                return Err(crate::SceneError::Singular(s.doc.path(*n)).into());
            }
            home = world.inverse();
        }
        let to_first = if out.is_empty() { DAffine3::IDENTITY } else { home * world };
        out.push((*n, mesh.clone(), to_first));
    }
    if out.len() < 2 {
        return Err(CommandError::NeedsSelection("Select at least 2 meshes".into()));
    }
    Ok(out)
}

/// Gives one occurrence a mesh of its own. Other occurrences of the old shape keep theirs.
fn give_mesh(doc: &mut Document, n: NodeId, mesh: impl Into<Arc<PolyMesh>>) -> Result<(), CommandError> {
    let shape = doc.make_unique(n)?;
    Ok(doc.set_mesh(shape, mesh, None)?)
}

/// Removes `gone` and puts everything that was below them under `into`. What only cut one of them is hidden: it is
/// in the result already.
fn absorb(s: &mut DocState, into: NodeId, gone: &[NodeId]) -> Result<(), CommandError> {
    let cutters: Vec<NodeId> =
        gone.iter().filter_map(|n| s.doc.live_of(*n)).flat_map(|l| &l.steps).map(|c| c.node).filter(|c| *c != into).collect();
    let doc = &mut s.doc;
    // The survivor may itself sit below one of them.
    if let Some(top) = doc.ancestors(into).into_iter().rev().find(|a| gone.contains(a)) {
        let above = doc.require(top)?.parent;
        doc.reparent(into, above, None, true)?;
    }
    for g in gone {
        for c in doc.require(*g)?.children.clone() {
            doc.require_unlocked(c)?;
            doc.reparent(c, Some(into), None, true)?;
        }
        doc.remove_node(*g)?;
    }
    retire(s, &cutters);
    Ok(())
}

fn combine(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    let parts = operands(s, false)?;
    let list: Vec<(&PolyMesh, DAffine3)> = parts.iter().map(|(_, m, t)| (m.as_ref(), *t)).collect();
    let (mesh, maps) = ops::combine(&list)?;
    let into = parts[0].0;
    s.doc.follow_in_sets(|n, c| match parts.iter().position(|p| p.0 == n) {
        Some(i) => maps[i].resolve(c, &mesh).into_iter().map(|c| SelectionItem::component(into, c)).collect(),
        None => vec![SelectionItem::component(n, c)],
    });
    give_mesh(&mut s.doc, into, mesh)?;
    absorb(s, into, &parts[1..].iter().map(|p| p.0).collect::<Vec<_>>())?;
    s.selection = Selection::of_objects([into]);
    Ok(CommandOutcome::message(format!("Combine {} into {}", objects(parts.len()), s.doc.require(into)?.name)))
}

/// The first selected mesh is the target; the others are applied to it one after the other.
fn plan(s: &DocState, p: &Params, kind: BooleanKind) -> Result<Inputs, CommandError> {
    if p.flag("live") {
        return live::plan(s, kind);
    }
    let mut parts = operands(s, p.flag("keep"))?.into_iter().map(|(_, mesh, to_base)| Step { mesh, to_base, kind });
    let base = parts.next().map(|t| t.mesh).ok_or_else(|| CommandError::NeedsSelection("Select a mesh".into()))?;
    Ok(Inputs { base, steps: parts.collect() })
}

fn boolean(
    s: &mut DocState,
    p: &Params,
    kind: BooleanKind,
    what: &str,
    result: &Result<Solved, Problem>,
) -> Result<CommandOutcome, CommandError> {
    if p.flag("live") {
        return live::apply(s, kind, what, result);
    }
    let keep = p.flag("keep");
    let parts = operands(s, keep)?;
    let names = parts.iter().map(|p| Ok(s.doc.require(p.0)?.name.clone())).collect::<Result<Vec<_>, CommandError>>()?;
    let second = |step: usize| names.get(step + 1).map_or("", String::as_str);
    let Solved { mesh, maps: steps, notes, cut } = match result {
        Ok(r) => r,
        Err(Problem { step, error: CommandError::Failed(text) }) => {
            return Err(CommandError::Failed(with_names(text, &names[0], second(step.unwrap_or(0)))));
        }
        Err(p) => return Err(p.error.clone()),
    };
    let named = |(k, d): &(usize, ops::Diagnostic)| ops::Diagnostic {
        message: with_names(&d.message, &names[0], second(*k)),
        ..d.clone()
    };
    let mut notes: Vec<ops::Diagnostic> = notes.iter().map(named).collect();
    let into = parts[0].0;
    // Operand i comes in at step i - 1 and is part of the target from then on. One that is kept is what it was, and
    // sets go on meaning that one.
    s.doc.follow_in_sets(|n, c| match parts.iter().position(|p| p.0 == n).filter(|i| *i == 0 || !keep) {
        Some(i) => {
            let mut now = vec![c];
            for (k, (maps, mesh)) in steps.iter().enumerate().skip(i.saturating_sub(1)) {
                let map = &maps[usize::from(i > 0 && k == i - 1)];
                now = now.into_iter().flat_map(|c| map.resolve(c, mesh)).collect();
            }
            now.into_iter().map(|c| SelectionItem::component(into, c)).collect()
        }
        None => vec![SelectionItem::component(n, c)],
    });
    let gone: Vec<NodeId> = if keep { Vec::new() } else { parts[1..].iter().map(|p| p.0).collect() };
    let shape = s.doc.require(into)?.shape();
    if shape.is_some_and(|x| s.doc.users_of(x).any(|u| u.id != into && !gone.contains(&u.id))) {
        notes.push(note(format!("'{}' no longer shares its shape", names[0])));
    }
    give_mesh(&mut s.doc, into, mesh.clone())?;
    if let Some(shape) = s.doc.require(into)?.shape() {
        s.doc.set_cut_faces(shape, cut.iter().copied());
    }
    absorb(s, into, &gone)?;
    s.selection = Selection::of_objects([into]);
    Ok(CommandOutcome { notes, ..CommandOutcome::message(summary(what, kind, &names)) })
}

/// "Difference: Plate minus Pin". The first name is that of the target.
pub(super) fn summary(what: &str, kind: BooleanKind, names: &[String]) -> String {
    let mut others = names[1..].iter().take(3).cloned().collect::<Vec<_>>();
    if names.len() > 4 {
        others.push(format!("{} more", names.len() - 4));
    }
    let word = if kind == BooleanKind::Difference { "minus" } else { "with" };
    format!("{what}: {} {word} {}", names[0], others.join(", "))
}

/// A new sibling right after `n`, in the same place and with the same pivot, showing `mesh`.
fn sibling_with(doc: &mut Document, n: NodeId, mesh: PolyMesh) -> Result<NodeId, CommandError> {
    let old = doc.require(n)?.clone();
    let name = doc.unique_name(&old.name);
    let (meta, cut) = doc.shape_of(n).map(|x| (x.meta.clone(), x.cut_faces.clone())).unwrap_or_default();
    let shape = doc.insert_shape(Shape { meta, ..Shape::new(name.clone(), mesh) });
    doc.set_cut_faces(shape, cut.iter().copied());
    let node =
        Node { parent: old.parent, transform: old.transform, visible: old.visible, ..Node::new(name, Payload::Mesh(shape)) };
    Ok(doc.insert_node(node)?)
}

/// Components keep their ids when a mesh is taken apart; saved sets look for them in the pieces.
fn follow_pieces(doc: &mut Document, n: NodeId, made: &[NodeId]) {
    let meshes: Vec<_> =
        std::iter::once(n).chain(made.iter().copied()).filter_map(|p| Some((p, doc.mesh_of(p)?.clone()))).collect();
    doc.follow_in_sets(|m, c| {
        let home = if m == n { meshes.iter().find(|(_, x)| x.contains(c)).map(|p| p.0) } else { Some(m) };
        home.map(|h| SelectionItem::component(h, c)).into_iter().collect()
    });
}

fn place_after(doc: &mut Document, n: NodeId, made: &[NodeId]) -> Result<(), CommandError> {
    let at = doc.siblings(n).iter().position(|x| *x == n).unwrap_or(0);
    let parent = doc.require(n)?.parent;
    for (i, m) in made.iter().enumerate() {
        doc.reparent(*m, parent, Some(at + 1 + i), true)?;
    }
    Ok(())
}

fn separate(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    let mut pieces = Vec::new();
    let mut created = Vec::new();
    for n in s.selection.objects().to_vec() {
        let Some(mesh) = s.doc.mesh_of(n).cloned() else { continue };
        s.doc.require_unlocked(n)?;
        pieces.push(n);
        let mut shells = ops::separate(&mesh)?.into_iter();
        let (Some(first), Some(second)) = (shells.next(), shells.next()) else { continue };
        give_mesh(&mut s.doc, n, first)?;
        let mut made = Vec::new();
        for shell in std::iter::once(second).chain(shells) {
            made.push(sibling_with(&mut s.doc, n, shell)?);
        }
        place_after(&mut s.doc, n, &made)?;
        follow_pieces(&mut s.doc, n, &made);
        pieces.extend(&made);
        created.extend(made);
    }
    if created.is_empty() {
        return Ok(CommandOutcome::unchanged("Nothing to separate: each mesh is one shell"));
    }
    s.selection = Selection::of_objects(pieces.iter().copied());
    Ok(CommandOutcome { created, ..CommandOutcome::message(format!("Separate into {}", objects(pieces.len()))) })
}

fn extract(s: &mut DocState, duplicate: bool) -> Result<CommandOutcome, CommandError> {
    let mut created = Vec::new();
    let mut notes = Vec::new();
    for (n, set) in s.selection.by_node() {
        let faces = faces_of(&set);
        s.doc.require_unlocked(n)?;
        s.doc.require_current(n)?;
        let Some(mesh) = s.doc.mesh_of(n).cloned() else { continue };
        if !duplicate && faces.len() == mesh.faces().len() {
            let name = &s.doc.require(n)?.name;
            return Err(CommandError::Failed(format!("All faces of '{name}' are selected; it is an object already")));
        }
        let (taken, rest) = ops::extract_faces(&mesh, &faces, duplicate)?;
        notes.extend(taken.diagnostics);
        let made = sibling_with(&mut s.doc, n, taken.mesh)?;
        place_after(&mut s.doc, n, &[made])?;
        if !duplicate {
            if s.doc.node(n).and_then(|x| x.shape()).is_some_and(|x| s.doc.users_of(x).count() > 1) {
                notes.push(note(format!("'{}' no longer shares its shape", s.doc.require(n)?.name)));
            }
            give_mesh(&mut s.doc, n, rest)?;
            follow_pieces(&mut s.doc, n, &[made]);
        }
        created.push(made);
    }
    s.selection = Selection::of_objects(created.iter().copied());
    let message = format!("Extract {}", objects(created.len()));
    Ok(CommandOutcome { created, notes, ..CommandOutcome::message(message) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::{DVec3, Transform};

    fn put(doc: &mut Document, name: &str, parent: Option<NodeId>, x: f64) -> NodeId {
        let transform = Transform { rotation: DVec3::new(0.0, 0.0, x), ..Transform::from_translation(DVec3::X * x) };
        doc.insert_node(Node { parent, transform, ..Node::new(name, Payload::Group) }).unwrap()
    }

    #[test]
    fn absorbing_keeps_what_hung_below_in_place() {
        // Gone1 > (Mid > Into > Own, Side), Gone2 > Leaf. Into survives.
        let mut d = Document::new();
        let gone1 = put(&mut d, "Gone1", None, 1.0);
        let mid = put(&mut d, "Mid", Some(gone1), 2.0);
        let into = put(&mut d, "Into", Some(mid), 3.0);
        let own = put(&mut d, "Own", Some(into), 4.0);
        let side = put(&mut d, "Side", Some(gone1), 5.0);
        let gone2 = put(&mut d, "Gone2", Some(side), 6.0);
        let leaf = put(&mut d, "Leaf", Some(gone2), 7.0);
        let keep = [mid, into, own, side, leaf];
        let before = keep.map(|n| d.world_matrix(n));
        let mut s = DocState { doc: d, ..DocState::default() };
        absorb(&mut s, into, &[gone2, gone1]).unwrap();
        let d = s.doc;
        for (n, m) in keep.iter().zip(before) {
            assert!(d.world_matrix(*n).abs_diff_eq(m, 1e-9));
        }
        assert_eq!((d.node_count(), d.roots()), (5, &[into][..]));
        assert_eq!([own, leaf, mid, side].map(|n| d.node(n).unwrap().parent), [Some(into); 4]);
    }
}
