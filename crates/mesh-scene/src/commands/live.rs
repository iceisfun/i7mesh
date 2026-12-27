//! Commands for live booleans. See `crate::live` for what they are, and `tidy` there for what other commands do to
//! them.

use super::{Action, DocCommand, bad, doc, edit, note, objects, open_shape, pick};
use crate::live::{list, retire};
use crate::{
    CommandError, CommandOutcome, DocState, Document, Inputs, LiveState, Needs, ParamSpec, Params, Problem, SelectMode, SelectOp,
    Selection, SelectionItem, Solved,
};
use mesh_core::NodeId;
use mesh_ops::{BooleanKind, Diagnostic};
use std::collections::HashSet;
use std::sync::Arc;

const KINDS: &[&str] = &["union", "difference", "intersection"];
/// The command that ends a boolean on purpose.
pub(crate) const BAKE: &str = "mesh.boolean_bake";

pub(super) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("mesh.boolean_kind", "Change Kind", "Choose what the selected cutters do; of a selected target, all of its cutters")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::choice("kind", "Kind", KINDS, "difference")])
            .repeatable(),
        change_kind,
    ),
    edit(
        doc(
            "mesh.boolean_swap",
            "Swap Target and Cutter",
            "Let the target of a live boolean cut the selected cutter instead. Two other meshes change their picking order",
        )
        .needs(Needs::Meshes(1)),
        |s, _| swap(s),
    ),
    edit(
        doc("mesh.boolean_release", "Remove from Boolean", "The selected cutters no longer cut anything")
            .needs(Needs::Meshes(1))
            .repeatable(),
        |s, _| release(s),
    ),
    edit(
        doc(BAKE, "Bake Boolean", "Keep the result of a live boolean as an ordinary mesh. Select the target or its cutters")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::choice("cutters", "Cutters", &["hide", "delete", "keep"], "hide")
                .help("One that also cuts something else always stays")])
            .repeatable(),
        bake,
    ),
    DocCommand {
        spec: doc("mesh.boolean_update", "Update Booleans", "Try live booleans again that were cancelled or that failed"),
        action: Action::Engine(|e, _| e.retry_live()),
    },
    pick(
        doc("select.cut_faces", "Cut Faces", "Select the faces that a boolean has made with the surface of its cutters")
            .needs(Needs::Meshes(1)),
        |s, _| cut_faces(s),
    ),
    pick(
        doc(
            "select.boolean_partner",
            "Cutters or Target",
            "Go to the other side of a live boolean: from the target to its cutters, from a cutter to its targets",
        )
        .needs(Needs::Meshes(1)),
        |s, _| partner(s),
    ),
];

/// Why a command of this file cannot run, beyond what its needs say.
pub(crate) fn missing(id: &str, s: &DocState) -> Option<&'static str> {
    let nodes = s.selection.objects();
    let target = || nodes.iter().any(|n| s.doc.live_of(*n).is_some());
    let cutter = || {
        let all = s.doc.cutters();
        nodes.iter().any(|n| all.contains(n))
    };
    let two = || nodes.iter().filter(|n| s.doc.mesh_of(**n).is_some()).count() == 2;
    match id {
        "mesh.boolean_kind" | BAKE => (!target() && !cutter()).then_some("Select the target or a cutter of a live boolean"),
        "mesh.boolean_release" => (!cutter()).then_some("Select a cutter of a live boolean"),
        "mesh.boolean_swap" => (!target() && !cutter() && !two()).then_some("Select a cutter of a live boolean, or two meshes"),
        "select.boolean_partner" => (!target() && !cutter()).then_some("Select the target or a cutter of a live boolean"),
        "select.cut_faces" => with_cuts(s).is_empty().then_some("No selected mesh has faces made by a boolean"),
        "mesh.boolean_update" => {
            let failed = s.doc.live_report().iter().any(|r| matches!(r.state, LiveState::Failed(_)));
            (!failed).then_some("No live boolean has failed or was cancelled")
        }
        _ => None,
    }
}

fn need(id: &str, s: &DocState) -> Result<(), CommandError> {
    missing(id, s).map_or(Ok(()), |why| Err(CommandError::NeedsSelection(why.into())))
}

/// The selected meshes: the target, and what is to cut it.
fn picked(s: &DocState) -> Result<(NodeId, Vec<NodeId>), CommandError> {
    let mut meshes = s.selection.objects().iter().copied().filter(|n| s.doc.mesh_of(*n).is_some());
    let target = meshes.next();
    let cutters: Vec<NodeId> = meshes.collect();
    let target = target.filter(|_| !cutters.is_empty());
    Ok((target.ok_or_else(|| CommandError::NeedsSelection("Select at least 2 meshes".into()))?, cutters))
}

/// Makes the relation. A target that is cut already gets more cutters, whether its result is up to date or not.
fn relate(s: &mut DocState, kind: BooleanKind) -> Result<(mesh_core::ShapeId, NodeId, Vec<NodeId>), CommandError> {
    let (target, cutters) = picked(s)?;
    let known = s.doc.live_of(target).is_some();
    for n in cutters.iter().chain((!known).then_some(&target)) {
        s.doc.require_current(*n)?;
    }
    if known {
        open_shape(&mut s.doc, target)?;
    } else {
        s.doc.require_unlocked(target)?;
    }
    Ok((s.doc.relate(target, &cutters, kind)?, target, cutters))
}

fn inputs(doc: &Document, target: NodeId) -> Result<Inputs, CommandError> {
    let live = doc.live_of(target).ok_or(crate::SceneError::MissingNode(target))?;
    doc.live_inputs(live)
}

pub(super) fn plan(s: &DocState, kind: BooleanKind) -> Result<Inputs, CommandError> {
    let mut s = s.clone();
    let (_, target, _) = relate(&mut s, kind)?;
    inputs(&s.doc, target)
}

pub(super) fn apply(
    s: &mut DocState,
    kind: BooleanKind,
    what: &str,
    result: &Result<Solved, Problem>,
) -> Result<CommandOutcome, CommandError> {
    let target = picked(s)?.0;
    let shared = s.doc.node(target).and_then(|n| n.shape()).is_some_and(|x| s.doc.users_of(x).count() > 1);
    let shared = shared && s.doc.live_of(target).is_none();
    let (shape, _, cutters) = relate(s, kind)?;
    let live = s.doc.live_of(target).ok_or(crate::SceneError::MissingNode(target))?.clone();
    let solved = match result {
        Ok(r) => r,
        Err(p @ Problem { error: CommandError::Failed(_), .. }) => {
            return Err(CommandError::Failed(s.doc.live_problem(&live, p)));
        }
        Err(p) => return Err(p.error.clone()),
    };
    let mut notes = Vec::new();
    for (step, d) in &solved.notes {
        // What was said about the earlier cutters has been said.
        if live.steps.get(*step).is_some_and(|c| cutters.contains(&c.node)) {
            let about = Problem { step: Some(*step), error: CommandError::Failed(d.message.clone()) };
            notes.push(Diagnostic { message: s.doc.live_problem(&live, &about), ..d.clone() });
        }
    }
    let name = s.doc.name_of(target).to_owned();
    if shared {
        notes.push(note(format!("'{name}' no longer shares its shape")));
    }
    let old = s.doc.mesh_of(target).cloned().unwrap_or_default();
    let of = Arc::new(inputs(&s.doc, target)?);
    s.doc.settle(shape, &of, result);
    let lost = s.doc.keep_known(Some(&mut s.selection), shape, &old);
    notes.extend(lost_sets(&name, &lost));
    let names: Vec<String> = [target].iter().chain(&cutters).map(|n| s.doc.name_of(*n).to_owned()).collect();
    // Ready to be moved.
    s.selection = Selection::of_objects(cutters);
    let message = super::solid::summary(&format!("Live {}", what.to_lowercase()), kind, &names);
    Ok(CommandOutcome { notes, ..CommandOutcome::message(message) })
}

pub(crate) fn lost_sets(target: &str, sets: &[String]) -> Option<Diagnostic> {
    let names = list(&sets.iter().map(String::as_str).collect::<Vec<_>>());
    let text = format!("'{target}' was cut anew; saved sets lost components of it: {names}");
    (!sets.is_empty()).then(|| Diagnostic::warning(text, Vec::new()))
}

/// The selected meshes with faces from a boolean; for a cutter without any, what it cuts.
fn with_cuts(s: &DocState) -> Vec<NodeId> {
    let has = |n: &NodeId| s.doc.shape_of(*n).is_some_and(|x| !x.cut_faces.is_empty());
    let mut out: Vec<NodeId> = Vec::new();
    for n in s.selection.objects() {
        let found = if has(n) { vec![*n] } else { s.doc.targets_of(*n).into_iter().filter(has).collect() };
        for t in found {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

fn cut_faces(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    need("select.cut_faces", s)?;
    let mut items = Vec::new();
    for n in with_cuts(s) {
        let faces = s.doc.shape_of(n).map(|x| x.cut_faces.clone()).unwrap_or_default();
        items.extend(faces.iter().map(|f| SelectionItem::component(n, (*f).into())));
    }
    let text = if items.len() == 1 { "1 cut face".to_owned() } else { format!("{} cut faces", items.len()) };
    s.selection = Selection::default();
    s.selection.set_mode(SelectMode::Face);
    s.selection.apply(SelectOp::Replace, items);
    Ok(CommandOutcome::message(format!("Select {text}")))
}

fn partner(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    need("select.boolean_partner", s)?;
    let mut out: Vec<NodeId> = Vec::new();
    for n in s.selection.objects() {
        let cutters = s.doc.live_of(*n).into_iter().flat_map(|l| l.steps.iter().map(|c| c.node));
        for p in cutters.chain(s.doc.targets_of(*n)) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    let message = match out[..] {
        [one] => format!("Select {}", s.doc.name_of(one)),
        _ => format!("Select {}", objects(out.len())),
    };
    s.selection = Selection::of_objects(out);
    Ok(CommandOutcome::message(message))
}

/// Targets with those of their cutters that are meant. A target and its cutter selected together mean just what is
/// between the two. A cutter alone is meant in all that it cuts, and a target alone with all of its cutters.
fn meant(s: &DocState) -> Vec<(NodeId, Vec<NodeId>)> {
    let chosen: HashSet<NodeId> = s.selection.objects().iter().copied().collect();
    let live: Vec<_> = s.doc.shapes().filter_map(|x| x.live.as_deref()).collect();
    let mut paired: HashSet<NodeId> = HashSet::new();
    for l in live.iter().filter(|l| chosen.contains(&l.target)) {
        for c in l.steps.iter().filter(|c| chosen.contains(&c.node)) {
            paired.extend([l.target, c.node]);
        }
    }
    let all = s.doc.cutters();
    let of = live.iter().filter_map(|l| {
        let own = chosen.contains(&l.target);
        let meant = |n: &NodeId| chosen.contains(n) && (own || !paired.contains(n));
        let nodes = || l.steps.iter().map(|c| c.node);
        let some: Vec<NodeId> = nodes().filter(meant).collect();
        if !some.is_empty() {
            return Some((l.target, some));
        }
        let alone = own && !paired.contains(&l.target) && !all.contains(&l.target);
        alone.then(|| (l.target, nodes().collect()))
    });
    of.collect()
}

fn change_kind(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    need("mesh.boolean_kind", s)?;
    let word = p.text("kind").to_owned();
    let kind = match word.as_str() {
        "union" => BooleanKind::Union,
        "difference" => BooleanKind::Difference,
        "intersection" => BooleanKind::Intersection,
        _ => return Err(bad("kind", "is not known")),
    };
    let mut changed = false;
    for (target, cutters) in meant(s) {
        let Some(mut live) = s.doc.live_of(target).cloned() else { continue };
        for c in live.steps.iter_mut().filter(|c| c.kind != kind && cutters.contains(&c.node)) {
            c.kind = kind;
            changed = true;
        }
        let shape = open_shape(&mut s.doc, target)?;
        s.doc.set_live(shape, Some(live));
    }
    Ok(if changed {
        CommandOutcome::message(format!("Change to {word}"))
    } else {
        CommandOutcome::unchanged(format!("The kind is {word} already"))
    })
}

fn swap(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    need("mesh.boolean_swap", s)?;
    let failed = |text: String| Err(CommandError::Failed(text));
    let all = s.doc.cutters();
    let meshes: Vec<NodeId> = s.selection.objects().iter().copied().filter(|n| s.doc.mesh_of(*n).is_some()).collect();
    let cutters: Vec<NodeId> = meshes.iter().copied().filter(|n| all.contains(n)).collect();
    let targets: Vec<NodeId> = meshes.iter().copied().filter(|n| s.doc.live_of(*n).is_some()).collect();
    let cutter = match (&cutters[..], &targets[..]) {
        ([one], _) => *one,
        ([], [target]) => match s.doc.live_of(*target).map(|l| &l.steps[..]) {
            Some([one]) => one.node,
            _ => return failed(format!("'{}' has several cutters; select the one to swap with", s.doc.name_of(*target))),
        },
        ([], []) => {
            let [a, b] = meshes[..] else { return failed("Select two meshes".into()) };
            s.selection = Selection::of_objects([b, a]);
            return Ok(CommandOutcome::message(format!("'{}' is the target now", s.doc.name_of(b))));
        }
        _ => return failed("Select one cutter".into()),
    };
    let name = s.doc.name_of(cutter).to_owned();
    if s.doc.live_of(cutter).is_some() {
        return failed(format!("'{name}' is the target of a live boolean itself; bake that first"));
    }
    let mut of = s.doc.targets_of(cutter);
    if of.iter().any(|t| targets.contains(t)) {
        of.retain(|t| targets.contains(t));
    }
    let [target] = of[..] else {
        let names: Vec<&str> = of.iter().map(|n| s.doc.name_of(*n)).collect();
        return failed(format!("'{name}' cuts {}, so it has no single target to swap with", list(&names)));
    };
    s.doc.require_current(cutter)?;
    let kind = s.doc.live_of(target).and_then(|l| l.steps.iter().find(|c| c.node == cutter)).map(|c| c.kind);
    let shape = open_shape(&mut s.doc, target)?;
    s.doc.drop_cutters(shape, |n| n == cutter);
    s.doc.require_unlocked(cutter)?;
    let mut notes = Vec::new();
    if s.doc.node(cutter).and_then(|n| n.shape()).is_some_and(|x| s.doc.users_of(x).count() > 1) {
        notes.push(note(format!("'{name}' no longer shares its shape")));
    }
    s.doc.relate(cutter, &[target], kind.unwrap_or(BooleanKind::Difference))?;
    let message = format!("Swap: '{}' cuts '{name}' now", s.doc.name_of(target));
    s.selection = Selection::of_objects([target]);
    Ok(CommandOutcome { notes, ..CommandOutcome::message(message) })
}

fn release(s: &mut DocState) -> Result<CommandOutcome, CommandError> {
    need("mesh.boolean_release", s)?;
    let chosen: HashSet<NodeId> = s.selection.objects().iter().copied().collect();
    let mut names: Vec<String> = Vec::new();
    for (target, cutters) in meant(s) {
        if !cutters.iter().any(|c| chosen.contains(c)) {
            continue;
        }
        let shape = open_shape(&mut s.doc, target)?;
        for n in s.doc.drop_cutters(shape, |n| cutters.contains(&n)) {
            let name = s.doc.name_of(n).to_owned();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let names = list(&names.iter().map(String::as_str).collect::<Vec<_>>());
    Ok(CommandOutcome::message(format!("Remove {names} from the boolean")))
}

fn bake(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    need(BAKE, s)?;
    // What is selected as a target is meant as one, also when it cuts something itself.
    let chosen: Vec<NodeId> = s.selection.objects().iter().copied().filter(|n| s.doc.live_of(*n).is_some()).collect();
    let targets = if chosen.is_empty() { meant(s).into_iter().map(|m| m.0).collect() } else { chosen };
    let mut notes = Vec::new();
    let mut cutters: Vec<NodeId> = Vec::new();
    // Before the first change, which would make the next one look out of date.
    for t in &targets {
        match s.doc.live_state(*t) {
            Some(LiveState::Working) => s.doc.require_current(*t)?,
            Some(LiveState::Failed(why)) => {
                let text = format!("'{}' keeps its last good result, not that of its present cutters ({why})", s.doc.name_of(*t));
                notes.push(Diagnostic::warning(text, Vec::new()));
            }
            _ => {}
        }
    }
    for t in &targets {
        cutters.extend(s.doc.live_of(*t).into_iter().flat_map(|l| l.steps.iter().map(|c| c.node)));
        let shape = open_shape(&mut s.doc, *t)?;
        let mesh = s.doc.mesh_of(*t).cloned().unwrap_or_default();
        s.doc.set_mesh(shape, mesh, None)?;
    }
    match p.text("cutters") {
        "delete" => {
            let busy = s.doc.cutters();
            for c in cutters.into_iter().filter(|c| !busy.contains(c)) {
                // Twice in the list when it cut two of them.
                let Some(n) = s.doc.node(c) else { continue };
                let (parent, children) = (n.parent, n.children.clone());
                s.doc.require_unlocked(c)?;
                for below in children {
                    s.doc.reparent(below, parent, None, true)?;
                }
                s.doc.remove_node(c)?;
            }
        }
        "hide" => drop(retire(s, &cutters)),
        _ => {}
    }
    s.selection = Selection::of_objects(targets.iter().copied());
    let names: Vec<&str> = targets.iter().map(|n| s.doc.name_of(*n)).collect();
    Ok(CommandOutcome { notes, ..CommandOutcome::message(format!("Bake {}", list(&names))) })
}
