use super::{DocCommand, doc, edit};
use crate::{CommandOutcome, Needs, ParamSpec};
use mesh_core::Transform;

fn done(changed: bool, what: &str, nothing: &str) -> CommandOutcome {
    if changed { CommandOutcome::message(what) } else { CommandOutcome::unchanged(nothing) }
}

pub(crate) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("modify.reset", "Reset Transforms", "Return the channels to neutral; this can move the object")
            .needs(Needs::Objects(1)),
        |s, _| {
            let mut changed = false;
            for n in s.selection.objects().to_vec() {
                let pivot = s.doc.require_unlocked(n)?.transform.pivot;
                let neutral = Transform { pivot, ..Transform::IDENTITY };
                if s.doc.require(n)?.transform != neutral {
                    s.doc.edit(n)?.transform = neutral;
                    changed = true;
                }
            }
            Ok(done(changed, "Reset transforms", "The transforms are neutral already"))
        },
    ),
    edit(
        doc("modify.center_pivot", "Center Pivot", "Put the pivot in the middle of the object").needs(Needs::Objects(1)),
        |s, _| {
            for n in s.selection.objects().to_vec() {
                s.doc.require_unlocked(n)?;
                let center = s.doc.world_bounds(n).center();
                let local = s.doc.world_matrix(n).inverse().transform_point3(center);
                if !s.doc.world_bounds(n).is_empty() && s.doc.require(n)?.transform.pivot != local {
                    let node = s.doc.edit(n)?;
                    node.transform = node.transform.with_pivot(local);
                }
            }
            Ok(CommandOutcome::message("Center pivot"))
        },
    ),
    edit(
        doc("modify.set_pivot", "Set Pivot", "Move the pivot to a world position; the object stays")
            .needs(Needs::Objects(1))
            .params(&[ParamSpec::point("position", "Position", [0.0; 3]).required().per_call()]),
        |s, p| {
            let at = p.vec3("position");
            for n in s.selection.objects().to_vec() {
                s.doc.require_unlocked(n)?;
                let local = s.doc.world_matrix(n).inverse().transform_point3(at);
                let node = s.doc.edit(n)?;
                node.transform = node.transform.with_pivot(local);
            }
            Ok(CommandOutcome::message("Set pivot"))
        },
    ),
    edit(
        doc("modify.make_unique", "Make Unique", "Give each selected occurrence its own copy of the shape")
            .needs(Needs::Meshes(1)),
        |s, _| {
            let mut changed = false;
            for n in s.selection.objects().to_vec() {
                let shared = s.doc.node(n).and_then(|x| x.shape()).is_some_and(|x| s.doc.users_of(x).count() > 1);
                let pinned = s.doc.require_unlocked(n)?.pin.is_some();
                if shared || pinned {
                    s.doc.make_unique(n)?;
                    changed = true;
                }
            }
            Ok(done(changed, "Make unique", "The shape is not shared, so it is unique already"))
        },
    ),
    edit(
        doc("modify.delete_history", "Delete History", "Forget creation inputs and live booleans, and keep the mesh")
            .needs(Needs::Meshes(1)),
        |s, _| {
            let mut changed = false;
            for n in s.selection.objects().to_vec() {
                s.doc.require_unlocked(n)?;
                if let Some(x) = s.doc.shape_of(n).filter(|x| x.source.is_some() || x.live.is_some()) {
                    let (id, mesh) = (x.id, (*x.mesh).clone());
                    s.doc.set_mesh(id, mesh, None)?;
                    changed = true;
                }
            }
            Ok(done(changed, "Delete history", "There are no creation inputs to forget"))
        },
    ),
];
