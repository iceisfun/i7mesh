use crate::commands::{self, Action, DocCommand};
use crate::live::{Patch, tidy};
use crate::solve::Solver;
use crate::{
    Availability, CommandCall, CommandError, CommandOutcome, CommandSpec, Document, Inputs, LiveState, Needs, OptionStore,
    Params, Problem, SceneError, Selection, Solved,
};
use mesh_core::memory::Memory;
use mesh_core::{DAffine3, NodeId};
use mesh_ops::{Diagnostic, OpError};
use mesh_topology::TopoError;
use serde_json::Map;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

const UNDO_LIMIT: usize = 200;
const SELECTION_HISTORY_LIMIT: usize = 100;
/// How long whoever starts a job waits for it. What is small is done in the same frame then.
const GRACE: Duration = Duration::from_millis(12);
pub(crate) const NO_WORK: &str = "Nothing is being computed";
const TOO_LONG: &str = "This takes too long: the meshes are too dense or cross themselves too often";
const STOPPED: &str = "it was cancelled; Update Booleans or the next change computes it again";

/// Everything undo restores. Cloning is cheap (see [`Document`]).
#[derive(Clone, Debug, Default)]
pub struct DocState {
    pub doc: Document,
    pub selection: Selection,
    /// The objects hidden by the last hide command.
    pub last_hidden: Vec<NodeId>,
    /// What `edit.repeat_duplicate` continues from.
    pub last_duplicate: Option<LastDuplicate>,
}

/// The result of the last duplicate command. The placement change to repeat is measured when it is
/// needed, so moving the copy after duplicating it is part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct LastDuplicate {
    /// The newest copies, each with the world matrix of what it was copied from.
    pub copies: Vec<(NodeId, DAffine3)>,
    /// Older copies of the same array. They are not copied again.
    pub earlier: Vec<NodeId>,
    pub linked: bool,
}

#[derive(Clone, Debug)]
struct UndoEntry {
    label: String,
    before: DocState,
    after: DocState,
    /// Memory for the meshes that this step made.
    bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    /// A captured drag or multi-step tool. Other document commands are refused until it ends.
    Drag,
    /// The preview behind an open option box. Other commands may run; the preview is then
    /// evaluated again on the new state and the new selection. Only a call with explicit targets
    /// stays with those.
    Draft,
}

/// An interactive edit: one document command whose parameters are still changing.
///
/// Every update evaluates from the state at the start with the total parameters, so nothing
/// accumulates. The document shows the preview; only [`Engine::commit_session`] makes an undo entry.
#[derive(Clone, Debug)]
pub struct Session {
    serial: u64,
    kind: SessionKind,
    call: CommandCall,
    base: DocState,
    preview: Draft,
}

#[derive(Clone, Debug)]
enum Draft {
    Ready(Box<Preview>),
    /// Being computed. Until then the base is shown.
    Waiting(Arc<Inputs>),
    Bad(CommandError),
}

#[derive(Clone, Debug)]
struct Preview {
    /// What a commit publishes.
    after: DocState,
    /// What is shown meanwhile. A draft leaves the selection to the user, who can go on picking;
    /// the one the command makes comes with the commit.
    shown: DocState,
    outcome: CommandOutcome,
}

impl Preview {
    /// Puts a result in where just this one is asked for. Sets that lose something by that are named with the commit,
    /// except for `told`.
    fn take(&mut self, patch: &mut Patch<'_>, target: NodeId, told: &[String]) {
        let (_, mut lost) = patch.apply(&mut self.after.doc, Some(&mut self.after.selection));
        lost.retain(|name| !told.contains(name));
        self.outcome.notes.extend(commands::live::lost_sets(self.after.doc.name_of(target), &lost));
    }
}

impl Session {
    /// Different for every session of an engine.
    pub fn serial(&self) -> u64 {
        self.serial
    }
    pub fn kind(&self) -> SessionKind {
        self.kind
    }
    /// The command with the parameters given so far.
    pub fn call(&self) -> &CommandCall {
        &self.call
    }
    /// The document and the selection or targets the edit works on.
    pub fn base(&self) -> &DocState {
        &self.base
    }
    /// Why the current parameters cannot be committed.
    pub fn error(&self) -> Option<&CommandError> {
        match &self.preview {
            Draft::Bad(e) => Some(e),
            _ => None,
        }
    }
    pub fn outcome(&self) -> Option<&CommandOutcome> {
        match &self.preview {
            Draft::Ready(p) => Some(&p.outcome),
            _ => None,
        }
    }
    /// The preview is still being computed. It can be committed all the same.
    pub fn is_working(&self) -> bool {
        matches!(self.preview, Draft::Waiting(_))
    }
}

/// A command whose result is computed while the interface goes on. See [`Engine::start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(u64);

/// The end of a command that was pending.
#[derive(Clone, Debug)]
pub struct WorkEvent {
    pub id: JobId,
    /// Whatever ended it has already said so.
    pub told: bool,
    pub result: Result<CommandOutcome, CommandError>,
}

/// What is being computed right now.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    /// Of the command, or `Boolean of Plate` for a live one.
    pub label: String,
    /// Which of its meshes, from 1.
    pub step: usize,
    pub of: usize,
    /// Of all steps, from 0 to 1. It grows with every stage, and says nothing about the time that is left.
    pub progress: f32,
    pub seconds: f64,
}

/// A started command that waits for its result. It belongs to the document as it was at the start: when something
/// that it depends on changes, it is dropped.
#[derive(Debug)]
struct Pending {
    id: JobId,
    cmd: DocCommand,
    params: Params,
    /// The state at the start, with what the command works on selected.
    start: DocState,
    /// It was given targets.
    targeted: bool,
    /// What the user had selected.
    selection: Selection,
    /// For Repeat Last.
    repeat: Option<CommandCall>,
    inputs: Arc<Inputs>,
    /// The revision for which `inputs` were compared last.
    checked: u64,
}

impl Pending {
    fn dropped(&self, why: &str) -> CommandError {
        CommandError::Cancelled(format!("{} was dropped: {why}", self.cmd.spec.label))
    }

    /// The name of the first object that is not what it was.
    fn changed(&self, now: &Document) -> String {
        let was = &self.start.doc;
        let same = |n: NodeId| match (was.mesh_of(n), now.mesh_of(n)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) && was.world_matrix(n) == now.world_matrix(n),
            _ => false,
        };
        let n = self.start.selection.objects().iter().find(|n| was.mesh_of(**n).is_some() && !same(**n));
        n.and_then(|n| was.node(*n)).map_or_else(|| "the scene".into(), |n| format!("'{}'", n.name))
    }
}

/// A live boolean that is out of date.
#[derive(Clone, Debug)]
struct Stale {
    target: NodeId,
    inputs: Arc<Inputs>,
    /// Only in the scene itself. The open preview shows something else.
    behind: bool,
}

/// The newest result for a target during an edit, whether it is that of the present inputs or not.
#[derive(Clone, Debug)]
struct Trail {
    target: NodeId,
    inputs: Arc<Inputs>,
    result: Arc<Result<Solved, Problem>>,
}

/// What came of a command.
enum Evaluated {
    Done(Box<DocState>, CommandOutcome),
    /// This has to be computed first.
    Waiting(Arc<Inputs>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub label: String,
    /// False for entries that have been undone and can be redone.
    pub applied: bool,
}

/// Owns the document and runs [`Scope::Document`](crate::Scope::Document) commands.
#[derive(Debug)]
pub struct Engine {
    state: DocState,
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    selection_back: Vec<Selection>,
    selection_forward: Vec<Selection>,
    session: Option<Session>,
    last_repeatable: Option<CommandCall>,
    /// The content last written to disk; `None` for a document that never was.
    saved: Option<Document>,
    pristine: Document,
    /// Saved option-box settings, for all scopes.
    pub options: OptionStore,
    /// Asks how much memory there is. Tests put their own answer here.
    pub memory: fn() -> Option<Memory>,
    revision: u64,
    solver: Solver,
    /// At most one.
    pending: Option<Pending>,
    jobs: u64,
    /// Ends of pending commands that nobody has asked for yet.
    events: Vec<WorkEvent>,
    /// What is to be computed for live booleans, in this order.
    stale: Vec<Stale>,
    /// The revision that `stale` was found in.
    looked: u64,
    /// The one that is being computed.
    live_job: Option<Stale>,
    trail: Vec<Trail>,
    /// The scene with the results in `trail`: what is shown between the end of an edit and the exact result.
    late: Option<Box<DocState>>,
    /// Failures of live booleans that were reported, with what they were about.
    told: HashMap<NodeId, Arc<Inputs>>,
    /// What there is to say about live booleans, until somebody asks.
    notices: Vec<Diagnostic>,
    table: BTreeMap<&'static str, DocCommand>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(Document::new())
    }
}

impl Engine {
    pub fn new(doc: Document) -> Self {
        Engine {
            pristine: doc.clone(),
            state: DocState { doc, ..DocState::default() },
            undo: Vec::new(),
            redo: Vec::new(),
            selection_back: Vec::new(),
            selection_forward: Vec::new(),
            session: None,
            last_repeatable: None,
            saved: None,
            options: OptionStore::default(),
            memory: Memory::now,
            revision: 1,
            solver: Solver::default(),
            pending: None,
            jobs: 0,
            events: Vec::new(),
            stale: Vec::new(),
            looked: 0,
            live_job: None,
            trail: Vec::new(),
            late: None,
            told: HashMap::new(),
            notices: Vec::new(),
            table: commands::all().map(|c| (c.spec.id, *c)).collect(),
        }
    }

    // State.

    /// What the user sees: the preview of a running session, else the committed state. Live booleans that are being
    /// computed can show a newer result than the committed state has.
    pub fn state(&self) -> &DocState {
        match &self.session {
            Some(Session { preview: Draft::Ready(p), .. }) => &p.shown,
            _ => self.late.as_deref().unwrap_or(&self.state),
        }
    }
    pub fn document(&self) -> &Document {
        &self.state().doc
    }
    pub fn selection(&self) -> &Selection {
        &self.state().selection
    }
    /// The state without a running preview. This is what gets saved.
    pub fn committed(&self) -> &DocState {
        &self.state
    }
    /// Changes whenever [`Engine::state`] may have changed. Caches compare it.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// Replaces the document. Undo, selection history and sessions go; options stay.
    /// `on_disk` marks the content as already saved (after opening a file).
    pub fn load_document(&mut self, doc: Document, on_disk: bool) {
        let options = std::mem::take(&mut self.options);
        let (memory, revision, jobs) = (self.memory, self.revision + 1, self.jobs);
        let saved = on_disk.then(|| doc.clone());
        self.drop_pending("another scene was opened", true);
        // The thread may still have to end.
        self.solver.keep(&[], false);
        let (solver, events) = (std::mem::take(&mut self.solver), std::mem::take(&mut self.events));
        *self = Engine { options, memory, revision, saved, solver, jobs, events, ..Engine::new(doc) };
        // A file can have results that are out of date.
        self.refresh();
    }

    /// Like [`Engine::load_document`], for content that is in no file yet: it counts as changed.
    pub fn load_unsaved(&mut self, doc: Document) {
        self.load_document(doc, false);
        self.pristine = Document::new();
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.state.doc.clone());
    }
    /// Differs from the file, or from the empty document when there is no file.
    pub fn is_dirty(&self) -> bool {
        !self.state.doc.same_as(self.saved.as_ref().unwrap_or(&self.pristine))
    }

    // Commands.

    pub fn specs(&self) -> impl Iterator<Item = &CommandSpec> {
        self.table.values().map(|c| &c.spec)
    }

    pub fn availability(&self, id: &str) -> Availability {
        let Some(c) = self.table.get(id) else {
            return Availability::disabled(format!("There is no command '{id}'"));
        };
        // An open draft is judged by what it works on; everything else by the committed state, which
        // is what a command would run on.
        let on = match &self.session {
            Some(s) if s.kind == SessionKind::Draft && s.call.command == id => &s.base,
            _ => &self.state,
        };
        let base = Availability::of(&c.spec, &on.doc, &on.selection);
        if !base.enabled {
            return base;
        }
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Availability::disabled(CommandError::Busy(self.label_of(&s.call.command)).to_string());
        }
        if let Some(p) = self.pending.as_ref().filter(|_| matches!(c.action, Action::Solve { .. })) {
            return Availability::disabled(CommandError::Busy(p.cmd.spec.label.to_owned()).to_string());
        }
        if let Some(why) = commands::live::missing(id, on) {
            return Availability::disabled(why);
        }
        match id {
            "edit.cancel_work" if self.work().is_none() => Availability::disabled(NO_WORK),
            "edit.undo" if self.undo.is_empty() && self.pending.is_none() => Availability::disabled("Nothing to undo"),
            "edit.redo" if self.redo.is_empty() => Availability::disabled("Nothing to redo"),
            // It can run when the command behind it can.
            "edit.repeat_last" => match &self.last_repeatable {
                None => Availability::disabled("Nothing to repeat"),
                Some(last) => self.availability(&last.command),
            },
            "edit.repeat_duplicate" if self.state.last_duplicate.is_none() => Availability::disabled("Duplicate something first"),
            "edit.show_last_hidden" if self.state.last_hidden.is_empty() => Availability::disabled("Nothing was hidden"),
            "select.load_set" | "select.delete_set" if self.state.doc.sets.is_empty() => {
                Availability::disabled("There are no saved selection sets")
            }
            "select.back" if self.selection_back.is_empty() => Availability::disabled("No earlier selection"),
            "select.forward" if self.selection_forward.is_empty() => Availability::disabled("No later selection"),
            _ => base,
        }
    }

    fn label_of(&self, id: &str) -> String {
        self.table.get(id).map_or_else(|| id.to_owned(), |c| c.spec.label.to_owned())
    }

    fn lookup(&self, id: &str) -> Result<DocCommand, CommandError> {
        let c = self.table.get(id).copied().ok_or_else(|| CommandError::Unknown(id.to_owned()))?;
        match (c.spec.support)().reason() {
            Some(why) => Err(CommandError::Unavailable(why.to_owned())),
            None => Ok(c),
        }
    }

    /// Parameters as the command will see them: given, else saved option, else factory default.
    pub fn resolve(&self, spec: &CommandSpec, call: &CommandCall) -> Result<Params, CommandError> {
        Params::resolve(spec.params, &call.params, self.options.get(spec.id), self.state.doc.display_unit)
    }

    /// Runs a command to completion, and all other work with it. A failed command changes nothing.
    pub fn run(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let r = self.start(call);
        self.wait(None);
        let r = self.answer(r);
        self.with_notices(r)
    }

    /// Runs a command without waiting for what takes long. The outcome is `pending` then: nothing has changed, and
    /// [`Engine::poll`] tells the end. Other commands can run meanwhile. If one of them changes what this one
    /// depends on, this one is dropped; undo cancels it.
    pub fn start(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let r = self.start_command(call);
        self.refresh();
        let r = self.answer(r);
        self.with_notices(r)
    }

    /// What there is to say about live booleans since this was last asked: one could not be computed, or saved sets
    /// lost something. Outcomes of commands have it already when it is known by then.
    pub fn take_notices(&mut self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.notices)
    }

    fn with_notices(&mut self, r: Result<CommandOutcome, CommandError>) -> Result<CommandOutcome, CommandError> {
        r.map(|mut o| {
            o.notes.extend(self.take_notices());
            o
        })
    }

    /// The end of the command in the place of `pending`, if it has come.
    fn answer(&mut self, r: Result<CommandOutcome, CommandError>) -> Result<CommandOutcome, CommandError> {
        let Ok(CommandOutcome { pending: Some(id), .. }) = &r else { return r };
        let Some(i) = self.events.iter().position(|e| e.id == *id) else { return r };
        self.events.remove(i).result
    }

    fn start_command(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let cmd = self.lookup(&call.command)?;
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Err(CommandError::Busy(self.label_of(&s.call.command)));
        }
        let params = self.resolve(&cmd.spec, call)?;
        // This one is about the draft itself.
        let draft = if cmd.spec.id == "edit.cancel_work" { None } else { self.session.take() };
        let result = self.run_resolved(&cmd, &params, call);
        self.revision += 1;
        let Some(d) = draft else { return result };
        let result = result.map_err(|e| self.only_in_preview(&d, call, e));
        self.resume(d);
        result
    }

    /// Goes on with a draft on the present state.
    fn resume(&mut self, d: Session) {
        let mut base = self.state.clone();
        if d.call.targets.is_some() {
            base.selection = d.base.selection.clone();
        }
        let same = || base.selection == d.base.selection && base.doc.same_as(&d.base.doc);
        let preview = match d.preview {
            // It starts again when something has changed.
            Draft::Bad(e @ CommandError::Cancelled(_)) if same() => Draft::Bad(e),
            _ => self.draft(d.kind, &d.call, &base),
        };
        self.session = Some(Session { base, preview, ..d });
    }

    /// The new parts of a draft can be seen and clicked, but are not there yet for other commands.
    fn only_in_preview(&self, d: &Session, call: &CommandCall, e: CommandError) -> CommandError {
        let Draft::Ready(p) = &d.preview else { return e };
        let doc = &p.after.doc;
        let found = match &e {
            CommandError::Scene(SceneError::UnknownName(n)) => doc.find(n).is_ok(),
            CommandError::Scene(SceneError::MissingNode(n)) => doc.node(*n).is_some(),
            CommandError::Op(OpError::Topology(TopoError::Missing(c))) => doc.shapes().any(|x| x.mesh.contains(*c)),
            _ => false,
        };
        if !found || call.command == d.call.command {
            return e;
        }
        CommandError::Failed(format!("This is only a preview of {}; apply it first", self.label_of(&d.call.command)))
    }

    fn run_resolved(&mut self, cmd: &DocCommand, params: &Params, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        if let Action::Engine(f) = cmd.action {
            return f(self, params);
        }
        if let Some(p) = self.pending.as_ref().filter(|_| matches!(cmd.action, Action::Solve { .. })) {
            return Err(CommandError::Busy(p.cmd.spec.label.to_owned()));
        }
        let mut start = self.state.clone();
        if let Some(t) = &call.targets {
            start.selection = t.resolve(&start.doc)?;
        }
        let repeat = CommandCall { command: call.command.clone(), params: params.0.clone(), targets: None };
        let repeat = cmd.spec.repeatable.then_some(repeat);
        let targeted = call.targets.is_some();
        match evaluate(cmd, params, start.clone(), self.memory, &self.solver)? {
            Evaluated::Done(after, outcome) => {
                Ok(self.complete(cmd, targeted.then_some(start.selection), *after, outcome, repeat))
            }
            Evaluated::Waiting(inputs) => Ok(self.postpone(*cmd, params.clone(), start, targeted, repeat, inputs)),
        }
    }

    /// Publishes what a command made. `targeted` is what it was told to work on.
    fn complete(
        &mut self,
        cmd: &DocCommand,
        targeted: Option<Selection>,
        mut after: DocState,
        mut outcome: CommandOutcome,
        repeat: Option<CommandCall>,
    ) -> CommandOutcome {
        self.restore_selection(targeted, &mut after);
        outcome.notes.extend(self.publish(cmd, after, outcome.message.clone()));
        self.last_repeatable = repeat.or(self.last_repeatable.take());
        outcome
    }

    fn postpone(
        &mut self,
        cmd: DocCommand,
        params: Params,
        start: DocState,
        targeted: bool,
        repeat: Option<CommandCall>,
        inputs: Arc<Inputs>,
    ) -> CommandOutcome {
        self.jobs += 1;
        let id = JobId(self.jobs);
        let selection = self.state.selection.clone();
        self.pending = Some(Pending { id, cmd, params, start, targeted, selection, repeat, inputs, checked: self.revision });
        let message = format!("{} is being computed", cmd.spec.label);
        CommandOutcome { pending: Some(id), ..CommandOutcome::unchanged(message) }
    }

    /// Adds what a file holds as one undo entry and selects it. `add` works on a private copy and
    /// returns the new nodes; when it fails nothing changes. For the import commands of the shell,
    /// whose content does not fit into command parameters.
    pub fn import(
        &mut self,
        label: impl Into<String>,
        add: impl FnOnce(&mut Document) -> Result<Vec<NodeId>, CommandError>,
    ) -> Result<CommandOutcome, CommandError> {
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Err(CommandError::Busy(self.label_of(&s.call.command)));
        }
        let before = self.state.clone();
        let mut after = before.clone();
        let created = add(&mut after.doc)?;
        after.selection = Selection::of_objects(created.iter().copied());
        let changed = !after.doc.same_as(&before.doc);
        let label = label.into();
        // An open draft was made for the scene as it was.
        self.session = None;
        self.revision += 1;
        push_limited(&mut self.selection_back, before.selection.clone(), SELECTION_HISTORY_LIMIT);
        self.selection_forward.clear();
        self.state = after;
        let mut notes = Vec::new();
        if changed {
            notes.extend(self.remember(label.clone(), before));
        }
        self.refresh();
        Ok(CommandOutcome { created, changed, notes, ..CommandOutcome::message(label) })
    }

    /// Working on explicit targets is not selecting them: unless the command chose a selection of
    /// its own, the user's stays.
    fn restore_selection(&self, targeted: Option<Selection>, after: &mut DocState) {
        let Some(mut untouched) = targeted else { return };
        untouched.retain_valid(&after.doc);
        if after.selection == untouched {
            after.selection = self.state.selection.clone();
            after.selection.retain_valid(&after.doc);
        }
    }

    /// Makes the change that led from `before` to the present state one step of the history. Returns what to say
    /// about that.
    fn remember(&mut self, label: String, before: DocState) -> Option<Diagnostic> {
        let bytes = self.state.doc.mesh_bytes_beyond(&before.doc);
        self.redo.clear();
        push_limited(&mut self.undo, UndoEntry { label, before, after: self.state.clone(), bytes }, UNDO_LIMIT);
        if bytes < 1 << 20 { None } else { self.trim_history() }
    }

    /// Meshes are large, so the oldest steps go when the history takes too much of the memory.
    fn trim_history(&mut self) -> Option<Diagnostic> {
        let memory = (self.memory)()?;
        let held: u64 = self.undo.iter().map(|e| e.bytes).sum();
        // Memory that others need, or that is nearly used up, counts more than a long history.
        let mut over = held
            .saturating_sub(memory.total / 4)
            .max((memory.total / 8 + self.state.doc.bytes_to_save()).saturating_sub(memory.free));
        let mut gone = 0;
        while over > 0 && gone + 1 < self.undo.len() {
            over = over.saturating_sub(self.undo[gone].bytes);
            gone += 1;
        }
        // Without a gain nothing is given up.
        if self.undo[..gone].iter().all(|e| e.bytes == 0) {
            return None;
        }
        self.undo.drain(..gone);
        let steps = if gone == 1 { "The oldest undo step was" } else { "The oldest undo steps were" };
        Some(Diagnostic::warning(format!("{steps} dropped to free memory ({gone})"), Vec::new()))
    }

    fn publish(&mut self, cmd: &DocCommand, after: DocState, label: String) -> Option<Diagnostic> {
        if after.selection != self.state.selection {
            push_limited(&mut self.selection_back, self.state.selection.clone(), SELECTION_HISTORY_LIMIT);
            self.selection_forward.clear();
        }
        let before = std::mem::replace(&mut self.state, after);
        if !self.state.doc.same_as(&before.doc) {
            debug_assert!(!matches!(cmd.action, Action::Select(_)), "{} changed the document", cmd.spec.id);
            let label = if label.is_empty() { cmd.spec.label.to_owned() } else { label };
            return self.remember(label, before);
        }
        None
    }

    // Interactive edits.

    /// Starts an edit of an undoable command. It takes the place of an open draft. For a drag the
    /// first evaluation must succeed; a draft may start invalid and says why in [`Session::error`].
    pub fn begin_session(&mut self, kind: SessionKind, call: CommandCall) -> Result<(), CommandError> {
        let cmd = self.lookup(&call.command)?;
        if !cmd.action.is_edit() {
            return Err(CommandError::Unavailable(format!("{} has no preview", cmd.spec.label)));
        }
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Err(CommandError::Busy(self.label_of(&s.call.command)));
        }
        let mut base = self.state.clone();
        if let Some(t) = &call.targets {
            base.selection = t.resolve(&base.doc)?;
        }
        let preview = self.draft(kind, &call, &base);
        if let (SessionKind::Drag, Draft::Bad(e)) = (kind, &preview) {
            return Err(e.clone());
        }
        self.revision += 1;
        self.session = Some(Session { serial: self.revision, kind, call, base, preview });
        self.refresh();
        Ok(())
    }

    fn draft(&self, kind: SessionKind, call: &CommandCall, base: &DocState) -> Draft {
        self.preview(kind, call, base).unwrap_or_else(Draft::Bad)
    }

    fn preview(&self, kind: SessionKind, call: &CommandCall, base: &DocState) -> Result<Draft, CommandError> {
        let cmd = self.lookup(&call.command)?;
        let params = self.resolve(&cmd.spec, call)?;
        let (after, outcome) = match evaluate(&cmd, &params, base.clone(), self.memory, &self.solver)? {
            Evaluated::Done(after, outcome) => (*after, outcome),
            Evaluated::Waiting(inputs) => return Ok(Draft::Waiting(inputs)),
        };
        let mut shown = after.clone();
        if kind == SessionKind::Draft {
            shown.selection = self.state.selection.clone();
            shown.selection.retain_valid(&shown.doc);
        }
        Ok(Draft::Ready(Box::new(Preview { after, shown, outcome })))
    }

    /// Replaces the listed parameters and evaluates again. An error is returned and also kept in the
    /// session; the last good preview is dropped so an invalid edit never looks valid.
    pub fn update_session(&mut self, params: Map<String, serde_json::Value>) -> Result<(), CommandError> {
        let mut s = self.session.take().ok_or_else(no_session)?;
        s.call.params.extend(params);
        s.preview = self.draft(s.kind, &s.call, &s.base);
        self.session = Some(s);
        self.revision += 1;
        self.refresh();
        self.session.as_ref().and_then(Session::error).map_or(Ok(()), |e| Err(e.clone()))
    }

    /// Publishes the preview as one undo entry and ends the session. When the preview is invalid the
    /// session stays open and the error is returned. One that is still being computed becomes a pending command, as
    /// with [`Engine::start`].
    pub fn commit_session(&mut self) -> Result<CommandOutcome, CommandError> {
        let mut s = self.session.take().ok_or_else(no_session)?;
        if matches!(s.preview, Draft::Bad(CommandError::Cancelled(_))) {
            // Only the preview was not wanted.
            s.preview = self.draft(s.kind, &s.call, &s.base);
        }
        let r = self.try_commit(&s);
        if r.is_err() {
            self.session = Some(s);
        } else {
            self.revision += 1;
        }
        self.refresh();
        let r = self.answer(r);
        self.with_notices(r)
    }

    fn try_commit(&mut self, s: &Session) -> Result<CommandOutcome, CommandError> {
        let cmd = self.lookup(&s.call.command)?;
        let params = self.resolve(&cmd.spec, &s.call)?;
        // What was pulled by hand is not repeated: after Extrude and a drag, Repeat Last extrudes
        // again and leaves the new faces where they are made.
        let repeat = CommandCall { command: s.call.command.clone(), params: params.0.clone(), targets: None };
        let repeat = (cmd.spec.repeatable && s.kind != SessionKind::Drag).then_some(repeat);
        let targeted = s.call.targets.is_some();
        match &s.preview {
            Draft::Ready(p) => {
                let on = targeted.then(|| s.base.selection.clone());
                Ok(self.complete(&cmd, on, p.after.clone(), p.outcome.clone(), repeat))
            }
            Draft::Waiting(inputs) => {
                if let Some(p) = &self.pending {
                    return Err(CommandError::Busy(p.cmd.spec.label.to_owned()));
                }
                Ok(self.postpone(cmd, params, s.base.clone(), targeted, repeat, inputs.clone()))
            }
            Draft::Bad(e) => Err(e.clone()),
        }
    }

    /// Drops the preview. The document and selection are exactly as before the session.
    pub fn cancel_session(&mut self) {
        if self.session.take().is_some() {
            self.trail.clear();
            self.revision += 1;
            self.refresh();
        }
    }

    // Work on another thread.

    /// The command that waits for its result.
    pub fn pending(&self) -> Option<JobId> {
        self.pending.as_ref().map(|p| p.id)
    }

    /// What is being computed, if anything is.
    pub fn work(&self) -> Option<Work> {
        let left = |i: &Arc<Inputs>| self.solver.result(i).is_none();
        // While something is dragged, the one that is computed may be for where it just was.
        let present = |j: &&Stale| self.solver.progress(&j.inputs).is_some() && self.stale.iter().any(|s| s.target == j.target);
        let live = self.live_job.as_ref().filter(present).or(self.stale.first());
        let live = live.map(|s| (format!("Boolean of {}", self.document().name_of(s.target)), &s.inputs));
        let pending = self.pending.as_ref().map(|p| (p.cmd.spec.label.to_owned(), &p.inputs)).filter(|p| left(p.1));
        let draft = || match self.session.as_ref()? {
            Session { preview: Draft::Waiting(i), call, .. } => Some((self.label_of(&call.command), i)),
            _ => None,
        };
        let (label, inputs) = live.or(pending).or_else(draft)?;
        let (at, part, time) = self.solver.progress(inputs).unwrap_or_default();
        let of = inputs.steps.len();
        let progress = (at as f32 + part) / of.max(1) as f32;
        Some(Work { label, step: at + 1, of, progress, seconds: time.as_secs_f64() })
    }

    /// Takes over what has been computed, and returns how pending commands ended. Never waits longer than a small
    /// job takes. Call it often while there is [`Engine::work`].
    pub fn poll(&mut self) -> Vec<WorkEvent> {
        self.refresh();
        std::mem::take(&mut self.events)
    }

    /// Like [`Engine::poll`] after waiting until there is nothing left to compute. What takes longer than `limit`
    /// is given up.
    pub fn finish(&mut self, limit: Option<Duration>) -> Vec<WorkEvent> {
        self.wait(limit);
        std::mem::take(&mut self.events)
    }

    fn wait(&mut self, limit: Option<Duration>) {
        let began = Instant::now();
        loop {
            self.refresh();
            if self.solver.held || self.work().is_none() {
                return;
            }
            if limit.is_some_and(|l| began.elapsed() >= l) {
                self.give_up_work();
            }
            self.solver.wait(Duration::from_millis(20));
        }
    }

    /// Stops what is being computed and says so: all live booleans, which then show their last results until something
    /// changes or [`Engine::retry_live`]; else the pending command, or else a preview. `None` when there is nothing
    /// to stop.
    pub fn cancel_work(&mut self) -> Option<String> {
        let text = match self.stale.len() {
            0 | 1 => format!("Cancelled {}", self.work()?.label),
            n => format!("Cancelled {n} live booleans"),
        };
        self.stop_work(&CommandError::Cancelled(text.clone()));
        self.refresh();
        Some(text)
    }

    /// The same because it takes too long, which is an error.
    pub fn give_up_work(&mut self) {
        if self.work().is_some() {
            self.stop_work(&CommandError::Failed(TOO_LONG.into()));
            self.refresh();
        }
    }

    fn stop_work(&mut self, why: &CommandError) {
        if !self.stale.is_empty() {
            return self.stop_live(why);
        }
        if let Some(p) = self.pending.take() {
            let told = matches!(why, CommandError::Cancelled(_));
            self.events.push(WorkEvent { id: p.id, told, result: Err(why.clone()) });
        } else if let Some(s) = self.session.as_mut().filter(|s| s.is_working()) {
            s.preview = Draft::Bad(why.clone());
            self.revision += 1;
        }
        // Also when a draft wants the same: it starts again then.
        self.solver.cancel();
    }

    fn stop_live(&mut self, why: &CommandError) {
        let error = match why {
            CommandError::Cancelled(_) => CommandError::Cancelled(STOPPED.into()),
            e => e.clone(),
        };
        let result = Err(Problem { step: None, error });
        // What waits for one of them is next in the list when that has no result.
        while let Some(s) = self.stale.first().cloned() {
            self.patch(s.target, &s.inputs, &result);
            if matches!(why, CommandError::Cancelled(_)) {
                // Whoever stopped it knows.
                self.told.insert(s.target, s.inputs.clone());
            }
            self.revision += 1;
            self.look();
        }
        self.solver.cancel();
    }

    /// Computes live booleans again that were cancelled or failed.
    pub(crate) fn retry_live(&mut self) -> Result<CommandOutcome, CommandError> {
        let doc = &mut self.state.doc;
        let mut names = Vec::new();
        for r in doc.live_report().into_iter().filter(|r| matches!(r.state, LiveState::Failed(_))) {
            let Some(l) = doc.live_of(r.target).filter(|l| l.failed.is_some()).cloned() else { continue };
            names.push(doc.name_of(r.target).to_owned());
            doc.set_live(r.shape, Some(crate::Live { failed: None, ..l }));
        }
        if names.is_empty() {
            return Err(CommandError::Failed("No live boolean has failed or was cancelled".into()));
        }
        self.told.clear();
        let names = crate::live::list(&names.iter().map(String::as_str).collect::<Vec<_>>());
        Ok(CommandOutcome::unchanged(format!("Update {names}")))
    }

    fn drop_pending(&mut self, why: &str, told: bool) {
        if let Some(p) = self.pending.take() {
            self.events.push(WorkEvent { id: p.id, told, result: Err(p.dropped(why)) });
        }
    }

    /// For tests: from now on jobs wait, and nothing waits for them.
    pub fn hold_work(&mut self, on: bool) {
        self.solver.held = on;
        self.refresh();
    }

    /// Brings the work in line with the state: takes what is done, drops what is outdated, starts what is wanted.
    /// To be called after every change.
    fn refresh(&mut self) {
        loop {
            let nothing = self.stale.is_empty() && self.pending.is_none() && self.session.is_none();
            if nothing && self.looked == self.revision && self.solver.is_idle() {
                return;
            }
            self.solver.wait(Duration::ZERO);
            self.settle_live();
            self.settle_pending();
            self.settle_session();
            self.look();
            // The most urgent first. During a drag all of them are asked for again and again, so they take turns.
            let mut stale: Vec<&Stale> = self.stale.iter().collect();
            if self.is_dragging() {
                stale.sort_by_key(|s| self.trail.iter().position(|t| t.target == s.target).map_or(0, |i| i + 1));
            }
            let mut wanted: Vec<Arc<Inputs>> = stale.iter().map(|s| s.inputs.clone()).collect();
            wanted.extend(self.pending.iter().map(|p| p.inputs.clone()));
            if let Some(Session { preview: Draft::Waiting(i), .. }) = &self.session {
                wanted.push(i.clone());
            }
            let mut keep = wanted.clone();
            // A drag asks for something else with every movement. If that stopped the job, none would ever be done
            // before the hand rests.
            if self.is_dragging()
                && let Some(j) = &self.live_job
                && self.stale.iter().any(|s| s.target == j.target)
            {
                keep.push(j.inputs.clone());
            }
            self.solver.keep(&keep, self.pending.is_some() || self.session.is_some());
            let Some(next) = wanted.iter().find(|i| self.solver.result(i).is_none()) else { return };
            let room = || crate::budget::check_solve(next, &self.state.doc, self.memory);
            if !self.solver.start(next, room) {
                return;
            }
            self.live_job = self.stale.iter().find(|s| Arc::ptr_eq(&s.inputs, next)).cloned();
            if !self.solver.wait(GRACE) {
                return;
            }
        }
    }

    fn is_dragging(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.kind == SessionKind::Drag)
    }

    /// Takes over the result for a live boolean.
    fn settle_live(&mut self) {
        let Some(job) = &self.live_job else { return };
        let Some(result) = self.solver.take(&job.inputs) else { return };
        let Some(job) = self.live_job.take() else { return };
        self.patch(job.target, &job.inputs, &result);
        if self.session.is_some() && result.is_ok() && !job.behind {
            self.trail.retain(|t| t.target != job.target);
            self.trail.push(Trail { target: job.target, inputs: job.inputs, result });
        }
        self.revision += 1;
        // What was refused because of an old result may be possible now.
        if let Some(s) = self.session.as_ref().filter(|s| s.error().is_some_and(|e| e.code() != "cancelled")) {
            let preview = self.draft(s.kind, &s.call, &s.base);
            if let Some(s) = &mut self.session {
                s.preview = preview;
            }
        }
    }

    /// Puts a result into every state that asks for just this one: also into the history, where otherwise undo would
    /// have to compute it again. It is not a change of its own.
    fn patch(&mut self, target: NodeId, inputs: &Arc<Inputs>, result: &Result<Solved, Problem>) {
        let mut p = Patch::new(inputs, result);
        let (_, lost) = p.apply(&mut self.state.doc, Some(&mut self.state.selection));
        if !lost.is_empty() {
            self.notices.extend(commands::live::lost_sets(self.state.doc.name_of(target), &lost));
        }
        if let Some(s) = &mut self.session {
            p.apply(&mut s.base.doc, Some(&mut s.base.selection));
            if let Draft::Ready(v) = &mut s.preview {
                v.take(&mut p, target, &lost);
            }
        }
        if let Some(w) = &mut self.pending {
            p.apply(&mut w.start.doc, Some(&mut w.start.selection));
        }
        for d in self.saved.iter_mut().chain([&mut self.pristine]) {
            p.apply(d, None);
        }
        let mut grown = 0;
        for e in self.undo.iter_mut().chain(&mut self.redo) {
            let before = p.apply(&mut e.before.doc, Some(&mut e.before.selection)).0;
            let after = p.apply(&mut e.after.doc, Some(&mut e.after.selection)).0;
            if before || after {
                let bytes = e.after.doc.mesh_bytes_beyond(&e.before.doc);
                grown += bytes.saturating_sub(e.bytes);
                e.bytes = bytes;
            }
        }
        if grown >= 1 << 20 {
            let note = self.trim_history();
            self.notices.extend(note);
        }
    }

    /// Finds what is out of date, and reports what has failed.
    fn look(&mut self) {
        if self.looked == self.revision {
            return;
        }
        self.looked = self.revision;
        self.follow_trail();
        let of = |doc: &Document, behind| -> Vec<Stale> {
            let wanted = doc.live_report().into_iter().filter_map(|r| Some((r.target, r.wanted?)));
            wanted.map(|(target, i)| Stale { target, inputs: Arc::new(i), behind }).collect()
        };
        let mut stale = match &self.session {
            Some(Session { preview: Draft::Ready(p), .. }) => of(&p.after.doc, false),
            _ => of(&self.state.doc, false),
        };
        // Beside an open option box other commands go on, and they work on the scene itself.
        if self.session.is_some() && !self.is_dragging() {
            let mut behind = of(&self.state.doc, true);
            behind.retain(|b| !stale.iter().any(|s| s.target == b.target && s.inputs.same(&b.inputs)));
            stale.append(&mut behind);
        }
        for s in &mut stale {
            // The same as before stays the same, also by identity.
            if let Some(old) = self.stale.iter().find(|o| o.target == s.target && o.inputs.same(&s.inputs)) {
                s.inputs = old.inputs.clone();
            }
        }
        self.stale = stale;
        if self.is_dragging() {
            return;
        }
        let mut told = HashMap::new();
        for r in self.state.doc.live_report() {
            let failed = self.state.doc.live_of(r.target).and_then(|l| l.failed.as_ref());
            let (LiveState::Failed(why), Some((of, _))) = (r.state, failed) else { continue };
            if self.told.get(&r.target).is_none_or(|t| !t.same(of)) {
                let text = format!("'{}' shows its last result: {why}", self.state.doc.name_of(r.target));
                self.notices.push(Diagnostic::warning(text, Vec::new()));
            }
            told.insert(r.target, of.clone());
        }
        self.told = told;
    }

    /// Until there is the exact result, the newest one is shown. That is only for the eye: what gets committed, and
    /// with it the saved sets, must not depend on which results came in time.
    fn follow_trail(&mut self) {
        self.late = None;
        let Some(s) = &mut self.session else {
            if self.trail.is_empty() {
                return;
            }
            let mut late = Box::new(self.state.clone());
            if show_trail(&self.trail, &mut late) {
                self.late = Some(late);
            } else {
                self.trail.clear();
            }
            return;
        };
        let Draft::Ready(p) = &mut s.preview else { return };
        // An edit is evaluated from its beginning each time, without results that were there before. As often as there
        // are results, because one can make the inputs of another what they were.
        for t in self.trail.iter().flat_map(|_| &self.trail) {
            p.take(&mut Patch::new(&t.inputs, &t.result), t.target, &[]);
        }
        p.shown = p.after.clone();
        if s.kind == SessionKind::Draft {
            p.shown.selection = self.state.selection.clone();
            p.shown.selection.retain_valid(&p.shown.doc);
        }
        show_trail(&self.trail, &mut p.shown);
    }

    /// Ends the pending command if its result is there, or if it is about something that has changed.
    fn settle_pending(&mut self) {
        // The end of a drag puts the state in place that the drag began with.
        if self.session.as_ref().is_some_and(|s| s.kind == SessionKind::Drag) {
            return;
        }
        let Some(p) = &mut self.pending else { return };
        let on = || DocState { selection: p.start.selection.clone(), ..self.state.clone() };
        if std::mem::replace(&mut p.checked, self.revision) != self.revision {
            let why = match plan(&p.cmd, &p.params, &on()) {
                Ok(now) if now.same(&p.inputs) => None,
                // Of an object that is gone it knows only the id.
                Ok(_) | Err(CommandError::Scene(SceneError::MissingNode(_))) => {
                    Some(format!("{} changed while it was computed", p.changed(&self.state.doc)))
                }
                Err(e) => Some(e.to_string()),
            };
            if let Some(why) = why {
                return self.drop_pending(&why, false);
            }
        }
        if self.solver.result(&p.inputs).is_none() {
            return;
        }
        let made = evaluate(&p.cmd, &p.params, on(), self.memory, &self.solver);
        let Some(p) = self.pending.take() else { return };
        let result = match made {
            Ok(Evaluated::Done(mut after, outcome)) => {
                if self.state.selection != p.selection {
                    // The user has gone on to something else.
                    after.selection = self.state.selection.clone();
                    after.selection.retain_valid(&after.doc);
                }
                let draft = self.session.take();
                let outcome = self.complete(&p.cmd, p.targeted.then_some(p.start.selection), *after, outcome, p.repeat);
                self.revision += 1;
                if let Some(d) = draft {
                    self.resume(d);
                }
                Ok(outcome)
            }
            // Cannot be: the result is there.
            Ok(Evaluated::Waiting(_)) => Err(CommandError::Failed(NO_WORK.into())),
            Err(e) => Err(e),
        };
        self.events.push(WorkEvent { id: p.id, told: false, result });
    }

    /// Shows the preview when it is there.
    fn settle_session(&mut self) {
        let Some(s) = &self.session else { return };
        if matches!(&s.preview, Draft::Waiting(i) if self.solver.result(i).is_some()) {
            let preview = self.draft(s.kind, &s.call, &s.base);
            if let Some(s) = &mut self.session {
                s.preview = preview;
            }
            self.revision += 1;
        }
    }

    // History.

    /// The same as running `edit.undo`.
    pub fn undo(&mut self) -> Result<CommandOutcome, CommandError> {
        self.run(&CommandCall::new("edit.undo"))
    }

    /// The same as running `edit.redo`.
    pub fn redo(&mut self) -> Result<CommandOutcome, CommandError> {
        self.run(&CommandCall::new("edit.redo"))
    }

    /// A pending command is the last thing the user did, so that is what is taken back.
    pub(crate) fn step_back(&mut self) -> Result<CommandOutcome, CommandError> {
        if let Some(p) = self.pending.take() {
            let text = format!("Cancelled {}", p.cmd.spec.label);
            // Live booleans in work go on. If this is what is being computed, it stops as nobody asks for it now.
            self.events.push(WorkEvent { id: p.id, told: true, result: Err(CommandError::Cancelled(text.clone())) });
            return Ok(CommandOutcome::unchanged(text));
        }
        let e = self.undo.pop().ok_or_else(|| CommandError::Failed("Nothing to undo".into()))?;
        self.state = e.before.clone();
        let message = format!("Undo {}", e.label);
        self.redo.push(e);
        self.revision += 1;
        Ok(CommandOutcome::message(message))
    }

    pub(crate) fn step_forward(&mut self) -> Result<CommandOutcome, CommandError> {
        let e = self.redo.pop().ok_or_else(|| CommandError::Failed("Nothing to redo".into()))?;
        self.state = e.after.clone();
        let message = format!("Redo {}", e.label);
        self.undo.push(e);
        self.revision += 1;
        Ok(CommandOutcome::message(message))
    }

    /// Whether undoing the newest step gives back `earlier`, and changes anything.
    pub fn undo_restores(&self, earlier: &Document) -> bool {
        self.undo.last().is_some_and(|e| e.before.doc.same_as(earlier) && !self.state.doc.same_as(earlier))
    }

    /// Oldest first, undone entries at the end.
    /// Name of the last step that can be undone, and the memory that its meshes took.
    pub fn last_step(&self) -> Option<(&str, u64)> {
        self.undo.last().map(|e| (e.label.as_str(), e.bytes))
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        let entry = |e: &UndoEntry, applied| HistoryEntry { label: e.label.clone(), applied };
        self.undo.iter().map(|e| entry(e, true)).chain(self.redo.iter().rev().map(|e| entry(e, false))).collect()
    }

    pub(crate) fn repeat_last(&mut self) -> Result<CommandOutcome, CommandError> {
        let call = self.last_repeatable.clone().ok_or_else(|| CommandError::Failed("Nothing to repeat".into()))?;
        self.start_command(&call)
    }

    /// The command `edit.repeat_last` would run.
    pub fn last_repeatable(&self) -> Option<&CommandCall> {
        self.last_repeatable.as_ref()
    }

    pub(crate) fn step_selection(&mut self, back: bool) -> Result<CommandOutcome, CommandError> {
        let (from, to, none) = if back {
            (&mut self.selection_back, &mut self.selection_forward, "No earlier selection")
        } else {
            (&mut self.selection_forward, &mut self.selection_back, "No later selection")
        };
        // Skip steps that show nothing new because their objects are gone.
        let next = loop {
            let mut next = from.pop().ok_or_else(|| CommandError::Failed(none.into()))?;
            let empty = next.is_empty();
            next.retain_valid(&self.state.doc);
            if next != self.state.selection && next.is_empty() == empty {
                break next;
            }
        };
        to.push(std::mem::replace(&mut self.state.selection, next));
        self.revision += 1;
        Ok(CommandOutcome::message(if back { "Previous selection" } else { "Next selection" }))
    }
}

/// Puts results into live booleans that are still being computed. They say themselves what they were made of, so
/// these go on counting as out of date. Whether there was any.
fn show_trail(trail: &[Trail], s: &mut DocState) -> bool {
    let mut any = false;
    for r in s.doc.live_report().iter().filter(|r| r.state == LiveState::Working) {
        if let Some(t) = trail.iter().find(|t| t.target == r.target) {
            Patch::new(&t.inputs, &t.result).put(&mut s.doc, r.shape, Some(&mut s.selection));
            any = true;
        }
    }
    any
}

fn no_session() -> CommandError {
    CommandError::Failed("There is no edit in progress".into())
}

fn push_limited<T>(list: &mut Vec<T>, item: T, limit: usize) {
    if list.len() >= limit {
        list.remove(0);
    }
    list.push(item);
}

/// Checks that the command can work on what is selected.
fn admit(cmd: &DocCommand, start: &DocState) -> Result<(), CommandError> {
    start.selection.check(&start.doc).map_err(|e| match e {
        SceneError::MissingNode(_) => CommandError::Failed("What this was opened for has been deleted".into()),
        e => e.into(),
    })?;
    cmd.spec.needs.missing(&start.selection, &start.doc).map_or(Ok(()), |why| Err(CommandError::NeedsSelection(why)))
}

/// What a command would have computed on this state.
fn plan(cmd: &DocCommand, params: &Params, start: &DocState) -> Result<Inputs, CommandError> {
    start.selection.check(&start.doc)?;
    admit(cmd, start)?;
    match cmd.action {
        Action::Solve { plan, .. } => plan(start, params),
        _ => Err(CommandError::Unavailable(format!("{} computes nothing", cmd.spec.label))),
    }
}

/// Runs an edit or selection command on a private copy of the state.
fn evaluate(
    cmd: &DocCommand,
    params: &Params,
    mut start: DocState,
    memory: fn() -> Option<Memory>,
    solver: &Solver,
) -> Result<Evaluated, CommandError> {
    if cmd.spec.needs == Needs::Nothing {
        // Whatever happened to the selection is no reason not to create something.
        start.selection.retain_valid(&start.doc);
    }
    admit(cmd, &start)?;
    let mut next = start.clone();
    let mut outcome = match cmd.action {
        Action::Edit(f) => {
            crate::budget::check(cmd.spec.id, params, &start, memory)?;
            f(&mut next, params)?
        }
        Action::Select(f) => f(&mut next, params)?,
        Action::Solve { plan, apply } => {
            let inputs = plan(&start, params)?;
            let Some(result) = solver.result(&inputs) else { return Ok(Evaluated::Waiting(Arc::new(inputs))) };
            apply(&mut next, params, &result)?
        }
        Action::Engine(_) => return Err(CommandError::Unavailable(format!("{} has no preview", cmd.spec.label))),
    };
    if cmd.action.is_edit() {
        tidy(&start, &mut next, &mut outcome, cmd.spec.id == commands::live::BAKE)?;
    }
    next.selection.retain_valid(&next.doc);
    if cmd.action.is_edit() {
        next.doc.prune_sets();
        next.doc.check_size(&start.doc)?;
    }
    let changed = !next.doc.same_as(&start.doc) || next.selection != start.selection;
    if outcome.changed && !changed && cmd.action.is_edit() {
        // Commands that know better have said so themselves.
        outcome.message = format!("{}: nothing to change", cmd.spec.label);
    }
    outcome.changed = changed;
    Ok(Evaluated::Done(Box::new(next), outcome))
}
