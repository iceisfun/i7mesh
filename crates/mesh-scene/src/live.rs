//! Booleans that stay live: a shape that is the result of cutting a mesh with other objects, which stay in the
//! scene and can go on changing.
//!
//! The content of the document is the mesh before the cuts, the cutters and where everything stands. The mesh that
//! is shown is a result, kept with the [`Inputs`] it was made from. Whether it is up to date is found by asking for
//! the inputs again and comparing; nobody has to report a change.

use crate::{
    CommandError, CommandOutcome, DocState, Document, Inputs, Problem, SceneError, Selection, SelectionItem, Shape, Solved, Step,
};
use mesh_core::{ComponentId, FaceId, NodeId, ShapeId};
use mesh_ops::{BooleanKind, Diagnostic, PrimitiveSource};
use mesh_topology::{Face, PolyMesh};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// One cutter of a live boolean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub node: NodeId,
    pub kind: BooleanKind,
}

/// Why a shape has the mesh it has. See the top of this file.
#[derive(Clone, Debug)]
pub struct Live {
    /// The occurrence whose place counts. Others that share the shape show the same result.
    pub target: NodeId,
    /// The mesh before the cuts.
    pub base: Arc<PolyMesh>,
    /// Its creation inputs, if there are any.
    pub base_source: Option<PrimitiveSource>,
    /// Applied one after the other. Never empty.
    pub steps: Vec<Cut>,
    /// What the mesh of the shape is the result of. `None` when that is not known.
    pub made_of: Option<Arc<Inputs>>,
    /// The last inputs without a result.
    pub failed: Option<(Arc<Inputs>, Problem)>,
    /// What there was to say about the result, with the step.
    pub notes: Vec<(usize, Diagnostic)>,
}

impl Live {
    pub fn new(target: NodeId, base: Arc<PolyMesh>, base_source: Option<PrimitiveSource>, steps: Vec<Cut>) -> Self {
        Live { target, base, base_source, steps, made_of: None, failed: None, notes: Vec::new() }
    }

    /// Whether the two describe the same thing. The results do not count.
    pub fn same_definition(&self, o: &Live) -> bool {
        self.target == o.target && Arc::ptr_eq(&self.base, &o.base) && self.base_source == o.base_source && self.steps == o.steps
    }

    fn cuts_with(&self, node: NodeId) -> bool {
        self.steps.iter().any(|c| c.node == node)
    }
}

/// How the mesh of a live boolean stands to what is in the scene now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveState {
    Current,
    /// Out of date, and being computed or about to be.
    Working,
    /// Out of date for this reason. The last good result is shown.
    Failed(String),
}

/// A live shape, and what has to be computed for it now.
#[derive(Clone, Debug)]
pub struct LiveReport {
    pub shape: ShapeId,
    pub target: NodeId,
    pub state: LiveState,
    pub(crate) wanted: Option<Inputs>,
}

/// A message about a boolean with the names of the objects.
pub(crate) fn with_names(text: &str, first: &str, second: &str) -> String {
    let words = [
        ("he first mesh", format!("'{first}'")),
        ("he second mesh", format!("'{second}'")),
        ("he meshes", format!("'{first}' and '{second}'")),
    ];
    words.iter().fold(text.to_owned(), |t, (old, new)| t.replace(&format!("T{old}"), new).replace(&format!("t{old}"), new))
}

/// The same faces between the same vertices, under the same ids.
pub(crate) fn same_rings(a: &PolyMesh, b: &PolyMesh) -> bool {
    let same = |(f, g): (&Face, &Face)| f.id == g.id && f.vertices().eq(g.vertices());
    std::ptr::eq(a, b) || (a.faces().len() == b.faces().len() && a.faces().iter().zip(b.faces()).all(same))
}

impl Shape {
    /// The creation inputs that can be edited: those of the mesh, or of the mesh before the cuts.
    pub fn inputs(&self) -> Option<PrimitiveSource> {
        self.live.as_ref().map_or(self.source, |l| l.base_source)
    }
}

impl Document {
    /// The live boolean that this node is the target of. Others that share its shape are not.
    pub fn live_of(&self, target: NodeId) -> Option<&Live> {
        self.shape_of(target)?.live.as_deref().filter(|l| l.target == target)
    }

    /// The targets that this node cuts.
    pub fn targets_of(&self, cutter: NodeId) -> Vec<NodeId> {
        let live = self.shapes().filter_map(|s| s.live.as_deref());
        live.filter(|l| l.cuts_with(cutter)).map(|l| l.target).collect()
    }

    /// Everything that cuts something.
    pub fn cutters(&self) -> HashSet<NodeId> {
        self.shapes().filter_map(|s| s.live.as_deref()).flat_map(|l| l.steps.iter().map(|c| c.node)).collect()
    }

    pub(crate) fn name_of(&self, n: NodeId) -> &str {
        self.node(n).map_or("", |n| n.name.as_str())
    }

    /// What the result depends on as the scene is now.
    pub(crate) fn live_inputs(&self, l: &Live) -> Result<Inputs, CommandError> {
        let home = self.world_matrix(l.target);
        let back = home.inverse();
        if home.matrix3.determinant() == 0.0 || !back.is_finite() {
            return Err(SceneError::Singular(self.path(l.target)).into());
        }
        let step = |c: &Cut| {
            let mesh = self.mesh_of(c.node).ok_or(SceneError::MissingNode(c.node))?.clone();
            let to_base = back * self.world_matrix(c.node);
            if !to_base.is_finite() {
                return Err(SceneError::Singular(self.path(c.node)).into());
            }
            Ok(Step { mesh, to_base, kind: c.kind })
        };
        Ok(Inputs { base: l.base.clone(), steps: l.steps.iter().map(step).collect::<Result<_, CommandError>>()? })
    }

    /// The live shapes that this one is cut by.
    fn live_below(&self, l: &Live) -> impl Iterator<Item = ShapeId> {
        let shapes = l.steps.iter().filter_map(|c| self.node(c.node)?.shape());
        shapes.filter(|s| self.shape(*s).is_some_and(|x| x.live.is_some()))
    }

    /// All live shapes, those that others are cut by before them. The second list has those without a place in this
    /// order: they are cut by themselves in the end, which commands do not allow, or by such a one.
    fn live_order(&self) -> (Vec<ShapeId>, Vec<ShapeId>) {
        let mut waits: BTreeMap<ShapeId, HashSet<ShapeId>> =
            self.shapes().filter_map(|s| Some((s.id, self.live_below(s.live.as_deref()?).collect()))).collect();
        let mut above: HashMap<ShapeId, Vec<ShapeId>> = HashMap::new();
        for (s, below) in &waits {
            below.iter().for_each(|b| above.entry(*b).or_default().push(*s));
        }
        let mut open: Vec<ShapeId> = waits.iter().rev().filter(|(_, w)| w.is_empty()).map(|(s, _)| *s).collect();
        let mut out = Vec::with_capacity(waits.len());
        while let Some(s) = open.pop() {
            waits.remove(&s);
            out.push(s);
            for a in above.remove(&s).unwrap_or_default() {
                if let Some(w) = waits.get_mut(&a)
                    && w.remove(&s)
                    && w.is_empty()
                {
                    open.push(a);
                }
            }
        }
        (out, waits.into_keys().collect())
    }

    /// The live shapes that take part in a ring of cuts.
    pub fn live_rings(&self) -> Vec<ShapeId> {
        let rest = self.live_order().1;
        let in_ring = |start: &ShapeId| {
            let (mut open, mut seen) = (vec![*start], HashSet::new());
            while let Some(l) = open.pop().and_then(|s| self.shape(s)?.live.as_deref()) {
                for b in self.live_below(l) {
                    if b == *start {
                        return true;
                    }
                    if seen.insert(b) {
                        open.push(b);
                    }
                }
            }
            false
        };
        rest.into_iter().filter(in_ring).collect()
    }

    /// Every live boolean and how it stands, cutters before what they cut.
    pub fn live_report(&self) -> Vec<LiveReport> {
        if self.shapes().all(|s| s.live.is_none()) {
            return Vec::new();
        }
        let mut states: HashMap<ShapeId, LiveState> = HashMap::new();
        let mut out = Vec::new();
        for shape in self.live_order().0 {
            let Some(l) = self.shape(shape).and_then(|s| s.live.as_deref()) else { continue };
            let below = |want: fn(&LiveState) -> bool| {
                let of = |c: &&Cut| self.node(c.node).and_then(|n| n.shape()).and_then(|s| states.get(&s)).is_some_and(want);
                l.steps.iter().find(of)
            };
            let (state, wanted) = match self.live_inputs(l) {
                Err(e) => (LiveState::Failed(e.to_string()), None),
                Ok(_) if below(|s| *s == LiveState::Working).is_some() => (LiveState::Working, None),
                Ok(now) if l.made_of.as_ref().is_some_and(|m| m.same(&now)) => {
                    let failed = below(|s| matches!(s, LiveState::Failed(_)));
                    let why = |c: &Cut| format!("its cutter '{}' has no present result", self.name_of(c.node));
                    (failed.map_or(LiveState::Current, |c| LiveState::Failed(why(c))), None)
                }
                Ok(now) => match &l.failed {
                    Some((of, problem)) if of.same(&now) => (LiveState::Failed(self.live_problem(l, problem)), None),
                    _ => (LiveState::Working, Some(now)),
                },
            };
            states.insert(shape, state.clone());
            out.push(LiveReport { shape, target: l.target, state, wanted });
        }
        out
    }

    /// How the live boolean that this node shows stands. `None` for everything else.
    pub fn live_state(&self, node: NodeId) -> Option<LiveState> {
        let shape = self.shape_of(node).filter(|s| s.live.is_some())?.id;
        self.live_report().into_iter().find(|r| r.shape == shape).map(|r| r.state)
    }

    /// In words, with the names of the objects.
    pub(crate) fn live_problem(&self, l: &Live, p: &Problem) -> String {
        let second = p.step.and_then(|k| l.steps.get(k)).map_or("", |c| self.name_of(c.node));
        with_names(&p.error.to_string(), self.name_of(l.target), second)
    }

    /// Refuses when what the node shows is not what its cutters would give now.
    pub fn require_current(&self, node: NodeId) -> Result<(), CommandError> {
        match self.live_state(node) {
            None | Some(LiveState::Current) => Ok(()),
            Some(state) => Err(out_of_date(self.name_of(node), &state)),
        }
    }

    /// Takes the cutters away for which `gone` holds, and returns them. Without any cutter left the shape is what it
    /// was before the cuts.
    pub(crate) fn drop_cutters(&mut self, shape: ShapeId, gone: impl Fn(NodeId) -> bool) -> Vec<NodeId> {
        let Some(l) = self.shape(shape).and_then(|s| s.live.as_ref()) else { return Vec::new() };
        let dropped: Vec<NodeId> = l.steps.iter().map(|c| c.node).filter(|n| gone(*n)).collect();
        if dropped.is_empty() {
            return dropped;
        }
        let mut l = (**l).clone();
        l.steps.retain(|c| !dropped.contains(&c.node));
        let Some(s) = self.shape_mut(shape) else { return dropped };
        if l.steps.is_empty() {
            s.mesh = l.base;
            s.source = l.base_source;
            s.cut_faces = Arc::default();
            s.live = None;
        } else {
            s.live = Some(Arc::new(l));
        }
        dropped
    }

    /// Replaces the relation. The mesh stays what it is until there is a result.
    pub fn set_live(&mut self, shape: ShapeId, live: Option<Live>) {
        if let Some(s) = self.shape_mut(shape) {
            s.live = live.map(Arc::new);
            if s.live.is_some() {
                s.source = None;
            }
        }
    }

    /// Makes `cutters` cut `target`. What it was cut by before goes on. Returns the shape.
    pub(crate) fn relate(&mut self, target: NodeId, cutters: &[NodeId], kind: BooleanKind) -> Result<ShapeId, CommandError> {
        let known = self.live_of(target).cloned();
        let (shape, mut live) = match known {
            Some(l) => (self.require(target)?.shape().ok_or(SceneError::MissingNode(target))?, l),
            None => {
                let old = self.shape_of(target).ok_or_else(|| SceneError::NotAMesh(self.name_of(target).to_owned()))?.id;
                let alone = self.require(target)?.pin.is_none() && self.users_of(old).count() == 1;
                let shape = if alone { old } else { self.make_unique(target)? };
                let s = self.shape(shape).ok_or(SceneError::MissingShape(shape))?;
                // Another occurrence of a live boolean has only its result.
                (shape, Live::new(target, s.mesh.clone(), s.source, Vec::new()))
            }
        };
        for c in cutters {
            self.check_ring(shape, target, *c)?;
            match live.steps.iter_mut().find(|x| x.node == *c) {
                Some(x) => x.kind = kind,
                None => live.steps.push(Cut { node: *c, kind }),
            }
        }
        self.set_live(shape, Some(live));
        Ok(shape)
    }

    /// Refuses a cutter that depends on what it would cut.
    fn check_ring(&self, shape: ShapeId, target: NodeId, cutter: NodeId) -> Result<(), CommandError> {
        let refuse = |why: &str| {
            let (c, t) = (self.name_of(cutter), self.name_of(target));
            Err(CommandError::Failed(format!("'{c}' {why} '{t}', so it cannot cut it")))
        };
        let Some(first) = self.node(cutter).and_then(|n| n.shape()) else { return Ok(()) };
        if first == shape {
            return refuse("shares the shape of");
        }
        let (mut open, mut seen) = (vec![first], HashSet::new());
        while let Some(s) = open.pop() {
            let Some(l) = self.shape(s).and_then(|x| x.live.as_deref()).filter(|_| seen.insert(s)) else { continue };
            let below: Vec<ShapeId> = l.steps.iter().filter_map(|c| self.node(c.node)?.shape()).collect();
            if below.contains(&shape) {
                return refuse("is cut by");
            }
            open.extend(below);
        }
        Ok(())
    }

    /// The shape with this result, or with the reason why there is none.
    pub(crate) fn settle(&mut self, shape: ShapeId, inputs: &Arc<Inputs>, r: &Result<Solved, Problem>) {
        let Some(l) = self.shape(shape).and_then(|s| s.live.as_ref()) else { return };
        let mut l = (**l).clone();
        match r {
            Ok(r) => {
                (l.made_of, l.failed, l.notes) = (Some(inputs.clone()), None, r.notes.clone());
                if let Some(s) = self.shape_mut(shape) {
                    s.mesh = r.mesh.clone();
                    s.cut_faces = r.cut.clone();
                    s.live = Some(Arc::new(l));
                }
            }
            Err(p) => {
                l.failed = Some((inputs.clone(), p.clone()));
                if let Some(s) = self.shape_mut(shape) {
                    s.live = Some(Arc::new(l));
                }
            }
        }
    }

    /// After a new result, components of the target go on meaning the same only when the mesh before the cuts has
    /// them as well: ids of new parts are given out anew each time. Forgetting a pick is better than moving it
    /// unnoticed. Returns the saved sets that lost something.
    pub(crate) fn keep_known(&mut self, picked: Option<&mut Selection>, shape: ShapeId, old: &PolyMesh) -> Vec<String> {
        let Some(s) = self.shape(shape) else { return Vec::new() };
        let users: HashSet<NodeId> = self.users_of(shape).map(|n| n.id).collect();
        let meant = |i: &SelectionItem| i.component.is_some() && users.contains(&i.node);
        let in_sets = self.sets.values().flatten().any(meant);
        let picked = picked.filter(|p| p.components().iter().any(|(n, _)| users.contains(n)));
        if !(in_sets || picked.is_some()) || same_rings(old, &s.mesh) {
            return Vec::new();
        }
        let (new, base) = (s.mesh.clone(), s.live.as_ref().map_or_else(|| s.mesh.clone(), |l| l.base.clone()));
        let stays = |c: ComponentId| new.contains(c) && base.contains(c);
        if let Some(p) = picked {
            p.follow(&users, |c| if stays(c) { vec![c] } else { Vec::new() });
        }
        let known = |i: &SelectionItem| !meant(i) || i.component.is_none_or(stays);
        let lost: Vec<String> =
            self.sets.iter().filter(|(_, items)| !items.iter().all(known)).map(|(name, _)| name.clone()).collect();
        if !lost.is_empty() {
            self.follow_in_sets(|n, c| {
                let i = SelectionItem::component(n, c);
                if known(&i) { vec![i] } else { Vec::new() }
            });
            self.prune_sets();
        }
        lost
    }
}

fn out_of_date(name: &str, state: &LiveState) -> CommandError {
    CommandError::Failed(match state {
        LiveState::Failed(why) => {
            format!("'{name}' does not show its present cutters ({why}); correct that or bake it first")
        }
        _ => format!("'{name}' is still being cut"),
    })
}

/// The faces that still exist.
pub(crate) fn existing(faces: &Arc<BTreeSet<FaceId>>, mesh: &PolyMesh) -> Arc<BTreeSet<FaceId>> {
    if faces.iter().all(|f| mesh.face(*f).is_some()) {
        return faces.clone();
    }
    Arc::new(faces.iter().copied().filter(|f| mesh.face(*f).is_some()).collect())
}

/// Hides cutters that have nothing left to cut, so that they do not cover the cut. Whether there were any. One with
/// other objects below it stays, since those would go with it.
pub(crate) fn retire(s: &mut DocState, cutters: &[NodeId]) -> bool {
    let busy = s.doc.cutters();
    let idle = |n: &NodeId| s.doc.node(*n).is_some_and(|x| x.visible) && !busy.contains(n);
    let idle: Vec<NodeId> = cutters.iter().copied().filter(idle).collect();
    let alone = |n: &NodeId| s.doc.subtree(*n).iter().all(|b| idle.contains(b) || s.doc.mesh_of(*b).is_none());
    let hide: Vec<NodeId> = idle.iter().copied().filter(alone).collect();
    for n in &hide {
        if let Ok(n) = s.doc.edit(*n) {
            n.visible = false;
        }
    }
    let any = !hide.is_empty();
    if any {
        s.last_hidden = hide;
    }
    any
}

/// The names in quotes, at most three of them: `'A', 'B' and 4 more`.
pub(crate) fn list(names: &[&str]) -> String {
    let mut out: Vec<String> = names.iter().take(3).map(|n| format!("'{n}'")).collect();
    if names.len() > 3 {
        out.push(format!("{} more", names.len() - 3));
    }
    match out.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => out.join(""),
    }
}

/// Brings the live booleans in line with what an edit did, whichever it was. Changing the mesh of a target ends its
/// boolean; a cutter that is gone no longer cuts; what has only the shape of a target keeps the result. Refuses what
/// would make a result out of date look final, and what would cut a locked object anew. `wanted` is the command that
/// ends booleans on purpose.
pub(crate) fn tidy(
    start: &DocState,
    next: &mut DocState,
    outcome: &mut CommandOutcome,
    wanted: bool,
) -> Result<(), CommandError> {
    let before = start.doc.live_report();
    if before.is_empty() && next.doc.shapes().all(|s| s.live.is_none()) {
        return Ok(());
    }
    // Shapes whose target has another one now, or is gone.
    let live: Vec<ShapeId> = next.doc.shapes().filter(|s| s.live.is_some()).map(|s| s.id).collect();
    for shape in live {
        let Some(target) = next.doc.shape(shape).and_then(|s| s.live.as_deref()).map(|l| l.target) else { continue };
        if next.doc.node(target).and_then(|n| n.shape()) != Some(shape) {
            next.doc.set_live(shape, None);
            let users: Vec<&str> = next.doc.users_of(shape).map(|n| n.name.as_str()).collect();
            let word = if users.len() == 1 { "keeps" } else { "keep" };
            let text = format!("{} {word} the result as an ordinary mesh", list(&users));
            outcome.notes.push(Diagnostic::note(text, Vec::new()));
            continue;
        }
        let there: HashSet<NodeId> = next.doc.nodes().filter(|n| n.shape().is_some()).map(|n| n.id).collect();
        let gone = next.doc.drop_cutters(shape, |n| !there.contains(&n));
        if !gone.is_empty() {
            let names: Vec<&str> = gone.iter().map(|n| start.doc.name_of(*n)).collect();
            let word = if names.len() == 1 { "cuts" } else { "cut" };
            let text = format!("{} no longer {word} '{}'", list(&names), next.doc.name_of(target));
            outcome.notes.push(Diagnostic::note(text, Vec::new()));
        }
    }

    let mut baked = Vec::new();
    let mut idle = Vec::new();
    for r in before.iter().filter(|_| !wanted) {
        let Some(old) = start.doc.shape(r.shape) else { continue };
        let Some(l) = old.live.as_deref() else { continue };
        if r.state != LiveState::Current && !Arc::ptr_eq(&old.mesh, &l.base) {
            // Nobody may take the old result for the final one, also not as a copy.
            let copied = |s: &&Shape| s.live.is_none() && Arc::ptr_eq(&s.mesh, &old.mesh);
            let new = next.doc.shapes().filter(copied).any(|s| start.doc.shape(s.id).is_none_or(|x| x.live.is_some()));
            if new {
                return Err(out_of_date(start.doc.name_of(l.target), &r.state));
            }
        }
        let Some(now) = next.doc.shape_of(l.target) else { continue };
        if now.live.is_some() || Arc::ptr_eq(&now.mesh, &l.base) {
            continue;
        }
        if r.state != LiveState::Current {
            return Err(out_of_date(start.doc.name_of(l.target), &r.state));
        }
        baked.push(next.doc.name_of(l.target).to_owned());
        idle.extend(l.steps.iter().map(|c| c.node));
    }
    if !baked.is_empty() {
        let hidden = if retire(next, &idle) { "; the cutters are hidden" } else { "" };
        let names = list(&baked.iter().map(String::as_str).collect::<Vec<_>>());
        let (word, it) = if baked.len() == 1 { ("boolean", "it") } else { ("booleans", "them") };
        // Also shown beside a preview, before it is done.
        let text = format!("This edit bakes the live {word} of {names}{hidden}. Undo brings {it} back");
        outcome.notes.insert(0, Diagnostic::warning(text, Vec::new()));
    }

    // Whoever cuts a target that is cut anew is before it in the list.
    let mut anew: HashSet<NodeId> = HashSet::new();
    for r in &before {
        let (Some(old), Some(now)) = (start.doc.live_of(r.target), next.doc.shape_of(r.target)) else { continue };
        let changed = match now.live.as_deref() {
            None => Arc::ptr_eq(&now.mesh, &old.base),
            Some(now) => match (start.doc.live_inputs(old), next.doc.live_inputs(now)) {
                (Ok(a), Ok(b)) => {
                    let below = |c: &Cut| {
                        next.doc.shape_of(c.node).and_then(|s| s.live.as_deref()).is_some_and(|l| anew.contains(&l.target))
                    };
                    !a.same(&b) || now.steps.iter().any(below)
                }
                (a, b) => a.is_ok() != b.is_ok(),
            },
        };
        if !changed {
            continue;
        }
        if let Some(n) = start.doc.users_of(r.shape).find(|n| start.doc.is_locked(n.id)) {
            return Err(CommandError::Failed(format!("'{}' is locked, and this would cut it anew", n.name)));
        }
        anew.insert(r.target);
    }
    if next.doc.live_rings().is_empty() {
        Ok(())
    } else {
        Err(CommandError::Failed("Then a live boolean would be cut by itself".into()))
    }
}

/// Puts one result into many states of a document, so that they go on sharing the shape.
pub(crate) struct Patch<'a> {
    pub inputs: &'a Arc<Inputs>,
    pub result: &'a Result<Solved, Problem>,
    /// With the old shape, so that its address is not used for another one meanwhile.
    made: HashMap<*const Shape, (Arc<Shape>, Arc<Shape>)>,
}

impl<'a> Patch<'a> {
    pub fn new(inputs: &'a Arc<Inputs>, result: &'a Result<Solved, Problem>) -> Self {
        Patch { inputs, result, made: HashMap::new() }
    }

    /// Wherever the document asks for just this result. Whether it did, and the saved sets that lost something.
    pub fn apply(&mut self, doc: &mut Document, mut picked: Option<&mut Selection>) -> (bool, Vec<String>) {
        let wants = |s: &&Shape| {
            let Some(l) = s.live.as_deref().filter(|l| Arc::ptr_eq(&l.base, &self.inputs.base)) else { return false };
            let has = match self.result {
                Ok(_) => l.made_of.as_ref(),
                Err(_) => l.failed.as_ref().map(|f| &f.0),
            };
            !has.is_some_and(|i| i.same(self.inputs)) && doc.live_inputs(l).is_ok_and(|i| i.same(self.inputs))
        };
        let shapes: Vec<ShapeId> = doc.shapes().filter(wants).map(|s| s.id).collect();
        let mut lost = Vec::new();
        for id in &shapes {
            lost.extend(self.put(doc, *id, picked.as_deref_mut()));
        }
        (!shapes.is_empty(), lost)
    }

    /// Whether this is what the shape asks for or not.
    pub fn put(&mut self, doc: &mut Document, id: ShapeId, picked: Option<&mut Selection>) -> Vec<String> {
        let Some(old) = doc.shape_arc(id).cloned() else { return Vec::new() };
        if let Some((_, new)) = self.made.get(&Arc::as_ptr(&old)) {
            doc.put_shape(new.clone());
        } else {
            doc.settle(id, self.inputs, self.result);
            if let Some(new) = doc.shape_arc(id) {
                self.made.insert(Arc::as_ptr(&old), (old.clone(), new.clone()));
            }
        }
        doc.keep_known(picked, id, &old.mesh)
    }
}
