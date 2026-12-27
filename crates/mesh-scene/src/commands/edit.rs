use super::{Action, DocCommand, doc, edit, free_name, note, on_components};
use crate::document::one_line;
use crate::{CommandError, CommandOutcome, DocState, Needs, ParamSpec, Params, SelectMode, Selection};
use mesh_core::{LengthUnit, NodeId};
use mesh_ops as ops;

const UNITS: &[&str] = &["mm", "cm", "m", "in", "ft"];

pub(crate) const COMMANDS: &[DocCommand] = &[
    DocCommand { spec: doc("edit.undo", "Undo", "Undo the last change"), action: Action::Engine(|e, _| e.step_back()) },
    DocCommand {
        spec: doc("edit.redo", "Redo", "Redo the change that was undone"),
        action: Action::Engine(|e, _| e.step_forward()),
    },
    DocCommand {
        spec: doc("edit.repeat_last", "Repeat Last", "Run the last command again on the current selection"),
        action: Action::Engine(|e, _| e.repeat_last()),
    },
    DocCommand {
        spec: doc("edit.cancel_work", "Cancel Work", "Stop what is being computed; the scene stays as it is"),
        action: Action::Engine(|e, _| match e.cancel_work() {
            Some(text) => Ok(CommandOutcome::unchanged(text)),
            None => Err(CommandError::Failed(crate::engine::NO_WORK.into())),
        }),
    },
    edit(doc("edit.delete", "Delete", "Delete the selected objects or components").needs(Needs::Any).repeatable(), delete),
    edit(
        doc("edit.rename", "Rename", "Rename the active object; the name is numbered when it is taken")
            .needs(Needs::Objects(1))
            .params(&[ParamSpec::text("name", "Name").required().per_call()]),
        |s, p| {
            let n = active(s)?;
            s.doc.require_unlocked(n)?;
            let wanted = one_line(p.text("name"));
            let name = free_name(&s.doc, &wanted, Some(n))?;
            if s.doc.require(n)?.name == name {
                return Ok(CommandOutcome::unchanged(format!("The name is {name} already")));
            }
            s.doc.edit(n)?.name.clone_from(&name);
            let mut out = CommandOutcome::message(format!("Rename to {name}"));
            if name != wanted {
                out.notes.push(note(format!("'{wanted}' is taken")));
            }
            Ok(out)
        },
    ),
    edit(
        doc("edit.set_visible", "Set Visible", "Show or hide the selected objects")
            .needs(Needs::Objects(1))
            .params(&[ParamSpec::bool("visible", "Visible", true).required().per_call()]),
        |s, p| {
            let on = p.flag("visible");
            for n in s.selection.objects().to_vec() {
                if s.doc.require(n)?.visible != on {
                    s.doc.edit(n)?.visible = on;
                }
            }
            Ok(CommandOutcome::message(if on { "Show" } else { "Hide" }))
        },
    ),
    edit(
        doc("edit.set_locked", "Set Locked", "Lock or unlock the selected objects")
            .needs(Needs::Objects(1))
            .params(&[ParamSpec::bool("locked", "Locked", true).required().per_call()]),
        |s, p| {
            let on = p.flag("locked");
            for n in s.selection.objects().to_vec() {
                if s.doc.require(n)?.locked != on {
                    s.doc.edit(n)?.locked = on;
                }
            }
            Ok(CommandOutcome::message(if on { "Lock" } else { "Unlock" }))
        },
    ),
    edit(doc("edit.hide", "Hide Selection", "Hide the selected objects and deselect them").needs(Needs::Objects(1)), |s, _| {
        // What was hidden already stays hidden when this is undone by Show Last Hidden.
        let nodes: Vec<NodeId> =
            s.selection.objects().iter().copied().filter(|n| s.doc.node(*n).is_some_and(|x| x.visible)).collect();
        if nodes.is_empty() {
            return Ok(CommandOutcome::unchanged("The selection is hidden already"));
        }
        for n in &nodes {
            s.doc.edit(*n)?.visible = false;
        }
        s.last_hidden = nodes;
        s.selection = Selection::default();
        Ok(CommandOutcome::message("Hide selection"))
    }),
    edit(doc("edit.show", "Show Selection", "Show the selected objects").needs(Needs::Objects(1)), |s, _| {
        let nodes = s.selection.objects().to_vec();
        let nothing = nodes.iter().all(|n| s.doc.node(*n).is_some_and(|x| x.visible));
        let out = show(s, &nodes, "Show selection")?;
        if nothing {
            // The notes still say what hides it, if anything does.
            return Ok(CommandOutcome { notes: out.notes, ..CommandOutcome::unchanged("The selection is not hidden") });
        }
        Ok(out)
    }),
    edit(doc("edit.show_all", "Show All", "Show every hidden object"), |s, _| {
        let hidden: Vec<NodeId> = s.doc.nodes().filter(|n| !n.visible).map(|n| n.id).collect();
        if hidden.is_empty() {
            return Ok(CommandOutcome::unchanged("Nothing is hidden"));
        }
        show(s, &hidden, "Show all")
    }),
    edit(doc("edit.show_last_hidden", "Show Last Hidden", "Show and select what was hidden last"), |s, _| {
        let nodes: Vec<NodeId> = std::mem::take(&mut s.last_hidden).into_iter().filter(|n| s.doc.node(*n).is_some()).collect();
        if nodes.is_empty() {
            return Ok(CommandOutcome::unchanged("Nothing was hidden"));
        }
        let out = show(s, &nodes, "Show last hidden")?;
        s.selection = Selection::of_objects(nodes);
        Ok(out)
    }),
    edit(
        doc("document.set_unit", "Display Unit", "Choose the unit lengths are shown and typed in; sizes do not change")
            .params(&[ParamSpec::choice("unit", "Unit", UNITS, "mm").required().per_call()]),
        |s, p| {
            s.doc.display_unit = LengthUnit::from_symbol(p.text("unit")).unwrap_or_default();
            Ok(CommandOutcome::message(format!("Display unit {}", s.doc.display_unit.symbol())))
        },
    ),
];

pub(super) fn active(s: &DocState) -> Result<NodeId, CommandError> {
    s.selection.active_object().ok_or_else(|| CommandError::NeedsSelection("Select an object".into()))
}

fn show(s: &mut DocState, nodes: &[NodeId], what: &str) -> Result<CommandOutcome, CommandError> {
    for n in nodes {
        s.doc.edit(*n)?.visible = true;
    }
    let mut out = CommandOutcome::message(what);
    let under: Vec<&str> =
        nodes.iter().filter(|n| !s.doc.is_shown(**n)).filter_map(|n| s.doc.node(*n)).map(|n| n.name.as_str()).collect();
    if !under.is_empty() {
        out.notes.push(note(format!("Still hidden by an object above: {}", under.join(", "))));
    }
    Ok(out)
}

fn delete(s: &mut DocState, _: &Params) -> Result<CommandOutcome, CommandError> {
    if s.selection.mode == SelectMode::Object {
        let nodes = s.selection.top_objects(&s.doc);
        for n in &nodes {
            s.doc.require_unlocked(*n)?;
            if let Some(below) = s.doc.subtree(*n).into_iter().find(|c| s.doc.is_locked(*c)) {
                s.doc.require_unlocked(below)?;
            }
        }
        for n in &nodes {
            s.doc.remove_node(*n)?;
        }
        s.selection = Selection::default();
        return Ok(CommandOutcome::message(format!("Delete {}", super::objects(nodes.len()))));
    }
    let nodes: Vec<NodeId> = s.selection.by_node().into_iter().map(|(n, _)| n).collect();
    let what = match s.selection.components().first() {
        Some((_, c)) => format!("Delete {}", c.kind().count_label(s.selection.components().len())),
        None => "Delete".to_owned(),
    };
    let mut out = on_components(s, &what, ops::delete_components)?;
    // Other occurrences of the shape are as empty as the one that was edited.
    let shapes: Vec<_> = nodes.iter().filter_map(|n| s.doc.node(*n)?.shape()).collect();
    let nodes: Vec<NodeId> = shapes.into_iter().flat_map(|x| s.doc.users_of(x).map(|n| n.id).collect::<Vec<_>>()).collect();
    // A mesh without geometry is not worth keeping, unless other objects hang below it.
    for n in nodes {
        let empty = s.doc.mesh_of(n).is_some_and(|m| m.is_empty());
        if empty && s.doc.node(n).is_some_and(|x| x.children.is_empty()) {
            s.doc.remove_node(n)?;
        }
    }
    s.selection.retain_valid(&s.doc);
    out.message = what;
    Ok(out)
}
