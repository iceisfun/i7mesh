//! Placement commands that keep or copy world poses: freezing, baking, matching, aligning.

use super::{AXES, DocCommand, bad, doc, edit, note};
use crate::document::channels_near;
use crate::{CommandError, CommandOutcome, DocState, Document, Needs, ParamSpec, Params, Payload, SceneError, Selection, Shape};
use mesh_core::{Aabb, DAffine3, DMat3, DVec3, NodeId, ShapeId, Transform};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MODES: &[&str] = &["center", "min", "max", "pivot"];
const REFERENCES: &[&str] = &["last", "first", "all"];

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("modify.freeze", "Freeze Transforms", "Bake the chosen channels into the geometry without moving anything")
            .needs(Needs::Objects(1))
            .params(&[
                ParamSpec::bool("translate", "Translate", true),
                ParamSpec::bool("rotate", "Rotate", true),
                ParamSpec::bool("scale", "Scale", true).help("Includes shear"),
            ])
            .repeatable(),
        freeze,
    ),
    edit(
        doc(
            "modify.bake_in_place",
            "Bake in Place",
            "Make the selected meshes, and those in selected groups, independent static meshes in world space",
        )
        .needs(Needs::Objects(1))
        .repeatable(),
        |s, _| bake(s),
    ),
    edit(
        doc("modify.match_transform", "Match Transforms", "Give the earlier objects the world placement of the last one")
            .needs(Needs::Objects(2))
            .params(&[
                ParamSpec::bool("translate", "Position", true).help("Brings the pivots together"),
                ParamSpec::bool("rotate", "Rotation", true),
                ParamSpec::bool("scale", "Scale", true).help("Includes shear"),
            ])
            .repeatable(),
        match_transform,
    ),
    edit(
        doc("modify.align", "Align", "Line up the selected objects along world axes")
            .needs(Needs::Objects(2))
            .params(&[
                ParamSpec::choice("mode", "Line up", MODES, "center").help("Which part of the bounding box, or the pivot"),
                ParamSpec::bool("x", "Along X", true),
                ParamSpec::bool("y", "Along Y", false),
                ParamSpec::bool("z", "Along Z", false),
                ParamSpec::choice("to", "To", REFERENCES, "last")
                    .help("The last or first selected object, which stays, or the box around all of them"),
            ])
            .repeatable(),
        align,
    ),
];

/// Moves a node by a world-space change, keeping its channels as close to the old ones as it can.
pub(super) fn move_by(doc: &mut Document, n: NodeId, world: &DAffine3) -> Result<(), CommandError> {
    if *world == DAffine3::IDENTITY {
        return Ok(());
    }
    let singular = |doc: &Document| SceneError::Singular(doc.path(n));
    let up = doc.parent_matrix(n);
    if up.matrix3.determinant() == 0.0 {
        return Err(singular(doc).into());
    }
    let old = doc.require(n)?.transform;
    let new = if world.matrix3 == DMat3::IDENTITY {
        // Moves leave the other channels alone.
        Transform { translation: old.translation + up.matrix3.inverse() * world.translation, ..old }
    } else {
        channels_near(&(up.inverse() * *world * up * old.to_affine()), &old).ok_or_else(|| singular(doc))?
    };
    if !new.is_finite() {
        return Err(SceneError::TooLarge(doc.path(n)).into());
    }
    doc.edit(n)?.transform = new;
    Ok(())
}

/// Puts a node at a local matrix, with angles and signs like those of `near`.
pub(super) fn set_local(doc: &mut Document, n: NodeId, local: &DAffine3, near: &Transform) -> Result<(), CommandError> {
    let old = doc.require(n)?.transform;
    if local.abs_diff_eq(old.to_affine(), 1e-14) {
        return Ok(());
    }
    if !local.is_finite() {
        return Err(SceneError::TooLarge(doc.path(n)).into());
    }
    let near = Transform { pivot: old.pivot, ..*near };
    let new = channels_near(local, &near).ok_or_else(|| SceneError::Singular(doc.path(n)))?;
    doc.edit(n)?.transform = new;
    Ok(())
}

/// Applies matrices to the geometry of single occurrences. Others that share a shape are not
/// touched; occurrences that end up with the same geometry share it again.
#[derive(Default)]
struct Baker {
    done: HashMap<(ShapeId, [u64; 12]), ShapeId>,
    lost_inputs: Vec<String>,
}

impl Baker {
    fn bake(&mut self, doc: &mut Document, n: NodeId, by: &DAffine3) -> Result<(), CommandError> {
        let Some(shape) = doc.shape_of(n) else { return Ok(()) };
        let (id, name) = (shape.id, doc.require(n)?.name.clone());
        if by.matrix3.determinant() == 0.0 || !by.is_finite() {
            return Err(SceneError::Singular(doc.path(n)).into());
        }
        if shape.source.is_some() {
            self.lost_inputs.push(name);
        }
        // Adding zero makes both zeros the same key.
        let key = (id, by.to_cols_array().map(|x| (x + 0.0).to_bits()));
        if let Some(made) = self.done.get(&key) {
            return Ok(doc.assign_shape(n, *made)?);
        }
        let mut mesh = (*shape.mesh).clone();
        mesh.transform(by);
        mesh.check()?;
        let copy = Shape { id: ShapeId::new(), mesh: Arc::new(mesh), source: None, live: None, stored: None, ..shape.clone() };
        let new = doc.insert_shape(copy);
        self.done.insert(key, new);
        Ok(doc.assign_shape(n, new)?)
    }

    fn notes(self) -> Vec<mesh_ops::Diagnostic> {
        match self.lost_inputs.len() {
            0 => Vec::new(),
            _ => vec![note(format!("Creation inputs are no longer editable: {}", self.lost_inputs.join(", ")))],
        }
    }
}

/// Keeps the hierarchy: what leaves the channels of a node goes into its own geometry and into the
/// placement of its direct children.
fn freeze(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let (t, r, k) = (p.flag("translate"), p.flag("rotate"), p.flag("scale"));
    if !(t || r || k) {
        return Err(CommandError::Failed("Choose at least one of translate, rotate and scale".into()));
    }
    let mut baker = Baker::default();
    let mut datums = Vec::new();
    let mut frozen = 0;
    // Parents first, so that a selected child bakes what its parent handed down.
    for n in s.doc.in_order(s.selection.objects()) {
        let node = s.doc.require_unlocked(n)?;
        if node.payload == Payload::Datum {
            // Its placement is all a datum has.
            datums.push(node.name.clone());
            continue;
        }
        let (old, children) = (node.transform, node.children.clone());
        let mut new = old;
        if t {
            new.translation = DVec3::ZERO;
        }
        if r {
            new.rotation = DVec3::ZERO;
        }
        if k {
            (new.scale, new.shear) = (DVec3::ONE, DVec3::ZERO);
        }
        if new == old {
            continue;
        }
        // The pivot keeps its place in the parent.
        new.pivot = old.translation + old.pivot - new.translation;
        let by = match (t, r, k) {
            (true, false, false) => DAffine3::from_translation(old.translation),
            (true, true, true) => old.to_affine(),
            _ => new.to_affine().inverse() * old.to_affine(),
        };
        baker.bake(&mut s.doc, n, &by)?;
        for c in children {
            let old = s.doc.require_unlocked(c)?.transform;
            set_local(&mut s.doc, c, &(by * old.to_affine()), &old)?;
        }
        s.doc.edit(n)?.transform = new;
        frozen += 1;
    }
    let mut out = if frozen == 0 && !datums.is_empty() {
        return Err(CommandError::Failed("Freezing would move a datum; its placement is all it has".into()));
    } else if frozen == 0 {
        CommandOutcome::unchanged("The transforms are frozen already")
    } else {
        CommandOutcome::message("Freeze transforms")
    };
    out.notes = baker.notes();
    if !datums.is_empty() {
        out.notes.push(note(format!("Datums were left alone: {}", datums.join(", "))));
    }
    Ok(out)
}

/// Every selected mesh becomes an independent one at the top level with neutral channels. The world
/// pivot stays as the pivot.
fn bake(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    let mut below: Vec<NodeId> = Vec::new();
    for n in s.selection.top_objects(&s.doc) {
        below.extend(s.doc.subtree(n));
    }
    // Under a selected mesh only what is selected too; a selected group stands for its contents.
    let chosen: HashSet<NodeId> = s.selection.objects().iter().copied().collect();
    let in_chosen_group = |n: &NodeId| {
        let group = |a: &NodeId| chosen.contains(a) && s.doc.node(*a).is_some_and(|x| x.payload == Payload::Group);
        s.doc.ancestors(*n).iter().any(group)
    };
    let meshes: Vec<NodeId> =
        below.iter().copied().filter(|n| s.doc.mesh_of(*n).is_some() && (chosen.contains(n) || in_chosen_group(n))).collect();
    let (meshes, hidden): (Vec<_>, Vec<_>) = meshes.into_iter().partition(|n| s.doc.is_shown(*n));
    if meshes.is_empty() {
        return Err(CommandError::NeedsSelection("Select a visible mesh".into()));
    }
    // All placements before the first change.
    let mut poses: Vec<(NodeId, DAffine3, DVec3)> = Vec::new();
    for n in &meshes {
        s.doc.require_unlocked(*n)?;
        poses.push((*n, s.doc.world_matrix(*n), s.doc.world_pivot(*n)));
    }
    // Selected groups, and groups in them, that only wrap what is baked are not needed afterwards.
    let wrappers: Vec<NodeId> = below
        .iter()
        .copied()
        .filter(|n| s.doc.node(*n).is_some_and(|x| x.payload == Payload::Group && !x.children.is_empty() && !x.locked))
        .filter(|n| chosen.contains(n) || in_chosen_group(n))
        .collect();
    let baked: HashSet<NodeId> = meshes.iter().copied().collect();
    let mut baker = Baker::default();
    for (n, world, pivot) in poses {
        for c in s.doc.require(n)?.children.clone() {
            if !baked.contains(&c) {
                let old = s.doc.require_unlocked(c)?.transform;
                set_local(&mut s.doc, c, &(world * old.to_affine()), &old)?;
            }
        }
        if world != DAffine3::IDENTITY {
            baker.bake(&mut s.doc, n, &world)?;
        }
        // Independent also when the mesh itself stays as it is.
        let shared = s.doc.node(n).and_then(|x| x.shape()).is_some_and(|x| s.doc.users_of(x).count() > 1);
        if shared || s.doc.require(n)?.pin.is_some() {
            s.doc.make_unique(n)?;
        }
        if let Some(x) = s.doc.shape_of(n).filter(|x| x.source.is_some() || x.live.is_some()) {
            let (id, mesh, primitive) = (x.id, (*x.mesh).clone(), x.source.is_some());
            if primitive {
                baker.lost_inputs.push(s.doc.require(n)?.name.clone());
            }
            s.doc.set_mesh(id, mesh, None)?;
        }
        let neutral = Transform { pivot, ..Transform::IDENTITY };
        if s.doc.require(n)?.transform != neutral {
            s.doc.edit(n)?.transform = neutral;
        }
        if s.doc.require(n)?.parent.is_some() {
            s.doc.reparent(n, None, None, false)?;
        }
    }
    for n in wrappers.iter().rev() {
        if s.doc.node(*n).is_some_and(|x| x.children.is_empty()) {
            s.doc.remove_node(*n)?;
        }
    }
    s.selection = Selection::of_objects(meshes.iter().copied());
    let mut out = CommandOutcome::message(format!("Bake in place, {}", super::objects(meshes.len())));
    out.notes = baker.notes();
    if !hidden.is_empty() {
        out.notes.push(note(format!("{} hidden and left alone", super::objects(hidden.len()))));
    }
    Ok(out)
}

/// The reference must not move along with what is placed relative to it.
fn check_outside(doc: &Document, moving: &[NodeId], reference: NodeId) -> Result<(), CommandError> {
    match doc.ancestors(reference).into_iter().find(|a| moving.contains(a)) {
        Some(a) => {
            let (a, r) = (doc.require(a)?.name.clone(), doc.require(reference)?.name.clone());
            Err(CommandError::Failed(format!("'{r}' is inside '{a}' and would move with it")))
        }
        None => Ok(()),
    }
}

fn match_transform(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let (t, r, k) = (p.flag("translate"), p.flag("rotate"), p.flag("scale"));
    let to = s.selection.active_object().ok_or_else(|| CommandError::NeedsSelection("Select an object".into()))?;
    let others: Vec<NodeId> = s.doc.in_order(s.selection.objects()).into_iter().filter(|n| *n != to).collect();
    check_outside(&s.doc, &others, to)?;
    let (goal, goal_pivot, goal_node) = (s.doc.world_matrix(to), s.doc.world_pivot(to), s.doc.require(to)?.clone());
    let singular = |doc: &Document, n| CommandError::from(SceneError::Singular(doc.path(n)));
    let goal_parts = Transform::from_affine(&goal, DVec3::ZERO).ok_or_else(|| singular(&s.doc, to))?;
    for n in others {
        let node = s.doc.require_unlocked(n)?.clone();
        let world = s.doc.world_matrix(n);
        let linear = match (r, k) {
            (true, true) => goal.matrix3,
            (false, false) => world.matrix3,
            _ => {
                let own = Transform::from_affine(&world, DVec3::ZERO).ok_or_else(|| singular(&s.doc, n))?;
                let (turn, size) = if r { (goal_parts, own) } else { (own, goal_parts) };
                Transform { rotation: turn.rotation, scale: size.scale, shear: size.shear, ..Transform::IDENTITY }.linear()
            }
        };
        if t && r && k && node.parent == goal_node.parent && node.transform.pivot == goal_node.transform.pivot {
            // No detour over matrices when the channels can simply be copied.
            if node.transform != goal_node.transform {
                s.doc.edit(n)?.transform = goal_node.transform;
            }
            continue;
        }
        let pivot = if t { goal_pivot } else { s.doc.world_pivot(n) };
        let new = DAffine3 { matrix3: linear, translation: pivot - linear * node.transform.pivot };
        let up = s.doc.parent_matrix(n);
        if up.matrix3.determinant() == 0.0 {
            return Err(singular(&s.doc, n));
        }
        // Under the same parent the channels themselves become equal.
        let near = if r && node.parent == goal_node.parent { goal_node.transform } else { node.transform };
        set_local(&mut s.doc, n, &(up.inverse() * new), &near)?;
    }
    Ok(CommandOutcome::message(format!("Match transforms to {}", goal_node.name)))
}

fn align(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let mode = p.text("mode").to_owned();
    let axes: Vec<usize> = (0..3).filter(|i| p.flag(AXES[*i])).collect();
    if axes.is_empty() {
        return Err(bad("x", "or another axis has to be on"));
    }
    let top = s.selection.top_objects(&s.doc);
    // Objects without geometry line up by their pivot.
    let extent = |doc: &Document, n: NodeId| {
        let b = if mode == "pivot" { Aabb::EMPTY } else { doc.world_bounds(n) };
        if b.is_empty() { Aabb::from_points([doc.world_pivot(n)]) } else { b }
    };
    let place = |b: &Aabb| match mode.as_str() {
        "min" => b.min,
        "max" => b.max,
        _ => b.center(),
    };
    let objects = s.selection.objects();
    let still = match p.text("to") {
        "last" => objects.last().copied(),
        "first" => objects.first().copied(),
        _ => None,
    };
    let moving: Vec<NodeId> = top.iter().copied().filter(|n| Some(*n) != still).collect();
    let goal = match still {
        Some(n) => {
            check_outside(&s.doc, &moving, n)?;
            extent(&s.doc, n)
        }
        None => top.iter().fold(Aabb::EMPTY, |b, n| b.union(extent(&s.doc, *n))),
    };
    if moving.is_empty() {
        return Err(CommandError::Failed("Select objects that are not inside each other".into()));
    }
    for n in moving {
        s.doc.require_unlocked(n)?;
        let distance = place(&goal) - place(&extent(&s.doc, n));
        let mut delta = DVec3::ZERO;
        for a in &axes {
            delta[*a] = distance[*a];
        }
        move_by(&mut s.doc, n, &DAffine3::from_translation(delta))?;
    }
    Ok(CommandOutcome::message("Align"))
}
