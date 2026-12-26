//! Named selections. They are part of the document, so saving and deleting them can be undone.

use super::{DocCommand, bad, doc, edit, pick};
use crate::{CommandError, CommandOutcome, DocState, Needs, ParamSpec, Params, SelectMode, SelectionItem};
use mesh_core::ComponentId;
use std::sync::Arc;

const NAME: ParamSpec = ParamSpec::text("name", "Name").required().per_call();

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("select.save_set", "Save Selection Set", "Store the selection under a name").needs(Needs::Any).params(&[NAME]),
        |s, p| {
            let name = crate::document::one_line(p.text("name"));
            if name.is_empty() {
                return Err(bad("name", "must not be empty"));
            }
            let items = s.selection.items();
            let old = Arc::make_mut(&mut s.doc.sets).insert(name.clone(), items);
            let what = if old.is_some() { "Replace" } else { "Save" };
            Ok(CommandOutcome::message(format!("{what} set {name}")))
        },
    ),
    pick(
        doc("select.load_set", "Select Set", "Select what a saved set holds")
            .params(&[NAME, ParamSpec::choice("op", "Operation", super::select::OPS, "replace").per_call()]),
        |s, p| {
            let (name, items) = find(s, p)?;
            let mode =
                items.iter().find_map(|i| i.component).map_or(SelectMode::Object, |c| SelectMode::of(ComponentId::kind(c)));
            s.selection.set_mode(mode);
            s.selection.apply(super::select::op(p), items);
            Ok(CommandOutcome::message(format!("Select set {name}")))
        },
    ),
    edit(doc("select.delete_set", "Delete Selection Set", "Forget a saved set; what it holds stays").params(&[NAME]), |s, p| {
        let (name, _) = find(s, p)?;
        Arc::make_mut(&mut s.doc.sets).remove(&name);
        Ok(CommandOutcome::message(format!("Delete set {name}")))
    }),
];

fn find(s: &DocState, p: &Params) -> Result<(String, Vec<SelectionItem>), CommandError> {
    let name = p.text("name").trim();
    let known = || s.doc.sets.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
    match s.doc.sets.get(name) {
        Some(items) => Ok((name.to_owned(), items.clone())),
        None => Err(bad("name", format!("'{name}' is not a saved set (known: {})", known()))),
    }
}
