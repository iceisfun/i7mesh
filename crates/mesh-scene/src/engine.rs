use crate::commands::{self, Action, DocCommand};
use crate::{
    Availability, CommandCall, CommandError, CommandOutcome, CommandSpec, Document, Needs, OptionStore, Params, SceneError,
    Selection,
};
use mesh_core::memory::Memory;
use mesh_core::{DAffine3, NodeId};
use mesh_ops::{Diagnostic, OpError};
use mesh_topology::TopoError;
use serde_json::Map;
use std::collections::BTreeMap;

const UNDO_LIMIT: usize = 200;
const SELECTION_HISTORY_LIMIT: usize = 100;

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
    preview: Result<Preview, CommandError>,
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
        self.preview.as_ref().err()
    }
    pub fn outcome(&self) -> Option<&CommandOutcome> {
        self.preview.as_ref().ok().map(|p| &p.outcome)
    }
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
            table: commands::all().map(|c| (c.spec.id, *c)).collect(),
        }
    }

    // State.

    /// What the user sees: the preview of a running session, else the committed state.
    pub fn state(&self) -> &DocState {
        match &self.session {
            Some(Session { preview: Ok(p), .. }) => &p.shown,
            _ => &self.state,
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
        let (memory, revision) = (self.memory, self.revision + 1);
        let saved = on_disk.then(|| doc.clone());
        *self = Engine { options, memory, revision, saved, ..Engine::new(doc) };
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
        match id {
            "edit.undo" if self.undo.is_empty() => Availability::disabled("Nothing to undo"),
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

    /// Runs a command to completion. A failed command changes nothing.
    pub fn run(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let cmd = self.lookup(&call.command)?;
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Err(CommandError::Busy(self.label_of(&s.call.command)));
        }
        let params = self.resolve(&cmd.spec, call)?;
        let draft = self.session.take();
        let result = self.run_resolved(&cmd, &params, call);
        self.revision += 1;
        let Some(d) = draft else { return result };
        let result = result.map_err(|e| self.only_in_preview(&d, call, e));
        let mut base = self.state.clone();
        if d.call.targets.is_some() {
            base.selection = d.base.selection;
        }
        let preview = self.preview(d.kind, &d.call, &base);
        self.session = Some(Session { base, preview, ..d });
        result
    }

    /// The new parts of a draft can be seen and clicked, but are not there yet for other commands.
    fn only_in_preview(&self, d: &Session, call: &CommandCall, e: CommandError) -> CommandError {
        let Ok(p) = &d.preview else { return e };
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
        let mut start = self.state.clone();
        if let Some(t) = &call.targets {
            start.selection = t.resolve(&start.doc)?;
        }
        let targeted = call.targets.is_some().then(|| start.selection.clone());
        let (mut after, mut outcome) = evaluate(cmd, params, start, self.memory)?;
        self.restore_selection(targeted, &mut after);
        outcome.notes.extend(self.publish(cmd, after, outcome.message.clone()));
        if cmd.spec.repeatable {
            self.last_repeatable = Some(CommandCall { command: call.command.clone(), params: params.0.clone(), targets: None });
        }
        Ok(outcome)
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

    /// Makes the change that led from `before` to the present state one step of the history. Meshes are large, so
    /// the oldest steps go when the history takes too much of the memory. Returns what to say about that.
    fn remember(&mut self, label: String, before: DocState) -> Option<Diagnostic> {
        let bytes = self.state.doc.mesh_bytes_beyond(&before.doc);
        self.redo.clear();
        push_limited(&mut self.undo, UndoEntry { label, before, after: self.state.clone(), bytes }, UNDO_LIMIT);
        if bytes < 1 << 20 {
            return None;
        }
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
        if !matches!(cmd.action, Action::Edit(_)) {
            return Err(CommandError::Unavailable(format!("{} has no preview", cmd.spec.label)));
        }
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == SessionKind::Drag) {
            return Err(CommandError::Busy(self.label_of(&s.call.command)));
        }
        let mut base = self.state.clone();
        if let Some(t) = &call.targets {
            base.selection = t.resolve(&base.doc)?;
        }
        let preview = self.preview(kind, &call, &base);
        if let (SessionKind::Drag, Err(e)) = (kind, &preview) {
            return Err(e.clone());
        }
        self.revision += 1;
        self.session = Some(Session { serial: self.revision, kind, call, base, preview });
        Ok(())
    }

    fn preview(&self, kind: SessionKind, call: &CommandCall, base: &DocState) -> Result<Preview, CommandError> {
        let cmd = self.lookup(&call.command)?;
        let params = self.resolve(&cmd.spec, call)?;
        let (after, outcome) = evaluate(&cmd, &params, base.clone(), self.memory)?;
        let mut shown = after.clone();
        if kind == SessionKind::Draft {
            shown.selection = self.state.selection.clone();
            shown.selection.retain_valid(&shown.doc);
        }
        Ok(Preview { after, shown, outcome })
    }

    /// Replaces the listed parameters and evaluates again. An error is returned and also kept in the
    /// session; the last good preview is dropped so an invalid edit never looks valid.
    pub fn update_session(&mut self, params: Map<String, serde_json::Value>) -> Result<(), CommandError> {
        let mut s = self.session.take().ok_or_else(no_session)?;
        s.call.params.extend(params);
        s.preview = self.preview(s.kind, &s.call, &s.base);
        let result = s.preview.as_ref().map(|_| ()).map_err(Clone::clone);
        self.session = Some(s);
        self.revision += 1;
        result
    }

    /// Publishes the preview as one undo entry and ends the session. When the preview is invalid the
    /// session stays open and the error is returned.
    pub fn commit_session(&mut self) -> Result<CommandOutcome, CommandError> {
        let s = self.session.take().ok_or_else(no_session)?;
        match s.preview {
            Ok(Preview { mut after, mut outcome, .. }) => {
                let cmd = self.lookup(&s.call.command)?;
                let params = self.resolve(&cmd.spec, &s.call)?;
                self.restore_selection(s.call.targets.is_some().then_some(s.base.selection), &mut after);
                outcome.notes.extend(self.publish(&cmd, after, outcome.message.clone()));
                // What was pulled by hand is not repeated: after Extrude and a drag, Repeat Last extrudes
                // again and leaves the new faces where they are made.
                if cmd.spec.repeatable && s.kind != SessionKind::Drag {
                    self.last_repeatable = Some(CommandCall { command: s.call.command, params: params.0, targets: None });
                }
                self.revision += 1;
                Ok(outcome)
            }
            Err(ref e) => {
                let e = e.clone();
                self.session = Some(s);
                Err(e)
            }
        }
    }

    /// Drops the preview. The document and selection are exactly as before the session.
    pub fn cancel_session(&mut self) {
        if self.session.take().is_some() {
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

    pub(crate) fn step_back(&mut self) -> Result<CommandOutcome, CommandError> {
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
        self.run(&call)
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

fn no_session() -> CommandError {
    CommandError::Failed("There is no edit in progress".into())
}

fn push_limited<T>(list: &mut Vec<T>, item: T, limit: usize) {
    if list.len() >= limit {
        list.remove(0);
    }
    list.push(item);
}

/// Runs an edit or selection command on a private copy of the state.
fn evaluate(
    cmd: &DocCommand,
    params: &Params,
    mut start: DocState,
    memory: fn() -> Option<Memory>,
) -> Result<(DocState, CommandOutcome), CommandError> {
    if cmd.spec.needs == Needs::Nothing {
        // Whatever happened to the selection is no reason not to create something.
        start.selection.retain_valid(&start.doc);
    }
    start.selection.check(&start.doc).map_err(|e| match e {
        SceneError::MissingNode(_) => CommandError::Failed("What this was opened for has been deleted".into()),
        e => e.into(),
    })?;
    if let Some(why) = cmd.spec.needs.missing(&start.selection, &start.doc) {
        return Err(CommandError::NeedsSelection(why));
    }
    if matches!(cmd.action, Action::Edit(_)) {
        crate::budget::check(cmd.spec.id, params, &start, memory)?;
    }
    let mut next = start.clone();
    let mut outcome = match cmd.action {
        Action::Edit(f) | Action::Select(f) => f(&mut next, params)?,
        Action::Engine(_) => return Err(CommandError::Unavailable(format!("{} has no preview", cmd.spec.label))),
    };
    next.selection.retain_valid(&next.doc);
    if matches!(cmd.action, Action::Edit(_)) {
        next.doc.prune_sets();
        next.doc.check_size(&start.doc)?;
    }
    let changed = !next.doc.same_as(&start.doc) || next.selection != start.selection;
    if outcome.changed && !changed && matches!(cmd.action, Action::Edit(_)) {
        // Commands that know better have said so themselves.
        outcome.message = format!("{}: nothing to change", cmd.spec.label);
    }
    outcome.changed = changed;
    Ok((next, outcome))
}
