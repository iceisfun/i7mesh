//! Who is under whom. World placements are kept unless the user asks otherwise.

use super::{DocCommand, doc, edit, edit::active, free_name, objects};
use crate::{CommandError, CommandOutcome, DocState, Needs, Node, ParamSpec, Params, Payload, Selection};
use mesh_core::{DVec3, NodeId, Transform};

const KEEP_WORLD: ParamSpec = ParamSpec::bool("keep_world", "Keep world placement", true);
const INDEX: ParamSpec = ParamSpec::integer("index", "Position", 0)
    .min(0.0)
    .help("Place among the siblings that stay; the end when left out")
    .optional()
    .per_call();

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("edit.group", "Group", "Put the selected objects under a new group")
            .needs(Needs::Objects(1))
            .params(&[
                ParamSpec::choice("pivot", "Group pivot", &["center", "origin"], "center")
                    .help("The middle of the contents, or the origin of the parent"),
                ParamSpec::text("name", "Name").per_call(),
            ])
            .repeatable(),
        group,
    ),
    edit(
        doc("edit.ungroup", "Ungroup", "Move the children out and remove the group").needs(Needs::Groups(1)).repeatable(),
        |s, _| ungroup(s),
    ),
    edit(
        doc("edit.parent", "Parent", "Put the earlier selected objects under the last one, keeping their placement")
            .needs(Needs::Objects(2))
            .params(&[KEEP_WORLD, INDEX])
            .repeatable(),
        parent,
    ),
    edit(
        doc("edit.unparent", "Unparent", "Move the selected objects to the top level, keeping their placement")
            .needs(Needs::Objects(1))
            .params(&[KEEP_WORLD, INDEX])
            .repeatable(),
        |s, p| {
            let nodes = s.selection.top_objects(&s.doc);
            let at_top = nodes.iter().all(|n| s.doc.node(*n).is_some_and(|x| x.parent.is_none()));
            if at_top && p.get("index").is_none() {
                return Ok(CommandOutcome::unchanged("Already at the top level"));
            }
            move_under(s, &nodes, None, p)?;
            Ok(CommandOutcome::message("Unparent"))
        },
    ),
    edit(
        doc("edit.place", "Move in Hierarchy", "Put the selected objects under a parent and among its children")
            .needs(Needs::Objects(1))
            .params(&[
                ParamSpec::text("parent", "Parent").help("Name, path or id; the top level when left out").per_call(),
                KEEP_WORLD,
                INDEX,
            ]),
        |s, p| {
            let to = match p.opt_text("parent").map(str::trim).filter(|t| !t.is_empty()) {
                Some(t) => Some(s.doc.find(t)?),
                None => None,
            };
            if let Some(n) = to {
                s.doc.require_unlocked(n)?;
            }
            let nodes = s.selection.top_objects(&s.doc);
            move_under(s, &nodes, to, p)?;
            let place = to.and_then(|n| s.doc.node(n)).map_or("the top level", |n| n.name.as_str());
            Ok(CommandOutcome::message(format!("Move {} to {place}", objects(nodes.len()))))
        },
    ),
    edit(
        doc("edit.reorder", "Reorder", "Move the active object among its siblings")
            .needs(Needs::Objects(1))
            .params(&[ParamSpec::integer("index", "Position", 0).min(0.0).required().per_call()]),
        |s, p| {
            let n = active(s)?;
            let parent = s.doc.require_unlocked(n)?.parent;
            s.doc.reparent(n, parent, Some(p.count("index") as usize), true)?;
            Ok(CommandOutcome::message("Reorder"))
        },
    ),
];

/// The group goes where the objects have their closest common parent, at the place of the first one.
fn group(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let roots = s.doc.in_order(&s.selection.top_objects(&s.doc));
    for n in &roots {
        s.doc.require_unlocked(*n)?;
    }
    let name = match p.opt_text("name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => free_name(&s.doc, n, None)?,
        None => s.doc.unique_name("Group"),
    };
    let parent = s.doc.common_parent(&roots);
    let index = roots
        .iter()
        .find(|n| s.doc.node(**n).is_some_and(|x| x.parent == parent))
        .and_then(|n| s.doc.siblings(*n).iter().position(|x| x == n));
    let group = s.doc.insert_node(Node { parent, ..Node::new(name.clone(), Payload::Group) })?;
    for n in &roots {
        s.doc.reparent(*n, Some(group), None, true)?;
    }
    if let Some(i) = index {
        s.doc.reparent(group, parent, Some(i), true)?;
    }
    if p.text("pivot") == "center" {
        let bounds = s.doc.world_bounds(group);
        // Without geometry, the middle of the pivots.
        let center = if bounds.is_empty() {
            roots.iter().map(|n| s.doc.world_pivot(*n)).sum::<DVec3>() / roots.len() as f64
        } else {
            bounds.center()
        };
        let pivot = s.doc.world_matrix(group).inverse().transform_point3(center);
        s.doc.edit(group)?.transform = Transform::IDENTITY.with_pivot(pivot);
    }
    s.selection = Selection::of_objects([group]);
    Ok(CommandOutcome { created: vec![group], ..CommandOutcome::message(format!("Group {} as {name}", objects(roots.len()))) })
}

fn ungroup(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    let mut freed = Vec::new();
    let mut count = 0;
    for g in s.doc.in_order(s.selection.objects()) {
        let node = s.doc.require_unlocked(g)?.clone();
        if node.payload != Payload::Group {
            continue;
        }
        let at = s.doc.siblings(g).iter().position(|x| *x == g).unwrap_or(0);
        for (i, c) in node.children.iter().enumerate() {
            s.doc.require_unlocked(*c)?;
            s.doc.reparent(*c, node.parent, Some(at + i), true)?;
            if !node.visible {
                // Removing a hidden group must not reveal what was in it.
                s.doc.edit(*c)?.visible = false;
            }
        }
        freed.extend(node.children);
        s.doc.remove_node(g)?;
        count += 1;
    }
    s.selection = Selection::of_objects(freed.into_iter().filter(|n| s.doc.node(*n).is_some()));
    Ok(CommandOutcome::message(if count == 1 { "Ungroup".to_owned() } else { format!("Ungroup {count} groups") }))
}

fn parent(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let to = active(s)?;
    s.doc.require_unlocked(to)?;
    // An object goes along with a selected one above it. The new parent does not count for that.
    let mut moving = Selection::of_objects(s.selection.objects().iter().copied().filter(|n| *n != to));
    moving.apply(crate::SelectOp::Replace, moving.top_objects(&s.doc).into_iter().map(crate::SelectionItem::object));
    move_under(s, moving.objects(), Some(to), p)?;
    s.selection = moving;
    Ok(CommandOutcome::message(format!("Parent under {}", s.doc.require(to)?.name)))
}

fn move_under(s: &mut DocState, nodes: &[NodeId], to: Option<NodeId>, p: &Params) -> Result<(), CommandError> {
    let index = p.get("index").map(|_| p.count("index") as usize);
    for n in nodes {
        if s.doc.require_unlocked(*n)?.parent != to || index.is_some() {
            s.doc.reparent(*n, to, None, p.flag("keep_world"))?;
        }
    }
    // Now they are all at the end, so the index counts the siblings that stay.
    for (i, n) in nodes.iter().enumerate() {
        if let Some(x) = index {
            s.doc.reparent(*n, to, Some(x + i), true)?;
        }
    }
    Ok(())
}
