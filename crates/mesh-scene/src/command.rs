use crate::{JobId, ParamSpec, SceneError, SelectMode, Selection, SelectionItem};
use mesh_core::{ComponentId, ComponentKind, NodeId, Support};
use mesh_ops::{Diagnostic, OpError};
use mesh_topology::TopoError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use thiserror::Error;

/// Which part of the program executes a command. `Shell::dispatch` routes on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Changes the document or the selection; run by [`crate::Engine`].
    Document,
    /// Files, cameras, panes, tools, windows; run by the shell in `mesh-ui`.
    Shell,
}

/// What has to be selected. Checked before the command runs and used for the disabled reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// Objects of any kind (in a component mode, the objects being edited count).
    Objects(usize),
    Meshes(usize),
    Groups(usize),
    /// Components of one of these kinds.
    Components(&'static [ComponentKind], usize),
    /// Objects in object mode, components in a component mode.
    Any,
}

impl Needs {
    /// `None` when satisfied, otherwise why not.
    pub fn missing(self, selection: &Selection, doc: &crate::Document) -> Option<String> {
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 { format!("Select {one}") } else { format!("Select at least {n} {many}") }
        };
        match self {
            Needs::Nothing => None,
            Needs::Objects(n) => (selection.objects().len() < n).then(|| plural(n, "an object", "objects")),
            Needs::Meshes(n) => {
                let have = selection.objects().iter().filter(|o| doc.mesh_of(**o).is_some()).count();
                (have < n).then(|| plural(n, "a mesh", "meshes"))
            }
            Needs::Groups(n) => {
                let group = |o: &&NodeId| doc.node(**o).is_some_and(|x| x.payload == crate::Payload::Group);
                (selection.objects().iter().filter(group).count() < n).then(|| plural(n, "a group", "groups"))
            }
            Needs::Components(kinds, n) => {
                let have = match selection.mode {
                    SelectMode::Object => 0,
                    _ => selection.components().iter().filter(|(_, c)| kinds.contains(&c.kind())).count(),
                };
                (have < n).then(|| {
                    let names: Vec<_> = kinds.iter().map(|k| k.count_label(2)[2..].to_owned()).collect();
                    let names = names.join(" or ");
                    if n <= 1 { format!("Select {names}") } else { format!("Select at least {n} {names}") }
                })
            }
            Needs::Any => selection.is_empty().then(|| "Select something first".to_owned()),
        }
    }
}

/// The description of a command. The single source for menus, tooltips, option boxes, shortcuts
/// and the control protocol.
#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    /// `group.name`. Stable; saved in shelves, key maps and scripts.
    pub id: &'static str,
    pub label: &'static str,
    /// One sentence for the help line.
    pub help: &'static str,
    pub scope: Scope,
    pub params: &'static [ParamSpec],
    pub needs: Needs,
    /// `edit.repeat_last` may run it again.
    pub repeatable: bool,
    pub support: fn() -> Support,
}

impl CommandSpec {
    pub const fn new(scope: Scope, id: &'static str, label: &'static str, help: &'static str) -> Self {
        CommandSpec { id, label, help, scope, params: &[], needs: Needs::Nothing, repeatable: false, support: || Support::Ready }
    }
    pub const fn params(mut self, params: &'static [ParamSpec]) -> Self {
        self.params = params;
        self
    }
    pub const fn needs(mut self, needs: Needs) -> Self {
        self.needs = needs;
        self
    }
    pub const fn repeatable(mut self) -> Self {
        self.repeatable = true;
        self
    }
    pub const fn support(mut self, support: fn() -> Support) -> Self {
        self.support = support;
        self
    }

    /// Whether the menu shows an option square.
    pub fn has_options(&self) -> bool {
        self.params.iter().any(|p| p.option)
    }
}

/// All commands by id.
#[derive(Clone, Debug, Default)]
pub struct Registry(BTreeMap<&'static str, CommandSpec>);

impl Registry {
    /// Later duplicates of an id are a programming error and are reported.
    pub fn new(specs: impl IntoIterator<Item = CommandSpec>) -> Result<Self, String> {
        let mut map = BTreeMap::new();
        for s in specs {
            if map.insert(s.id, s).is_some() {
                return Err(format!("command '{}' is defined twice", s.id));
            }
        }
        Ok(Registry(map))
    }
    pub fn get(&self, id: &str) -> Option<&CommandSpec> {
        self.0.get(id)
    }
    pub fn iter(&self) -> impl Iterator<Item = &CommandSpec> {
        self.0.values()
    }
}

/// What to work on instead of the current selection. Nodes are ids, unique names or paths.
/// Component ids belong to the single node listed. The command runs as if this had been selected.
/// Afterwards the user's selection is back, unless the command selects something itself (like the
/// objects it created).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Targets {
    pub nodes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vertices: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<u64>,
}

impl Targets {
    pub fn nodes(nodes: impl IntoIterator<Item = NodeId>) -> Self {
        Targets { nodes: nodes.into_iter().map(|n| n.to_string()).collect(), ..Self::default() }
    }

    pub fn components(node: NodeId, components: impl IntoIterator<Item = ComponentId>) -> Self {
        let mut t = Self::nodes([node]);
        for c in components {
            match c.kind() {
                ComponentKind::Vertex => t.vertices.push(c.raw()),
                ComponentKind::Edge => t.edges.push(c.raw()),
                ComponentKind::Face => t.faces.push(c.raw()),
            }
        }
        t
    }

    pub fn resolve(&self, doc: &crate::Document) -> Result<Selection, CommandError> {
        let nodes = self.nodes.iter().map(|n| doc.find(n)).collect::<Result<Vec<_>, _>>()?;
        let lists =
            [(ComponentKind::Vertex, &self.vertices), (ComponentKind::Edge, &self.edges), (ComponentKind::Face, &self.faces)];
        let bad = |problem: &str| CommandError::BadParameter { name: "targets".into(), problem: problem.into() };
        let mut used = lists.iter().filter(|(_, ids)| !ids.is_empty());
        let Some((kind, ids)) = used.next() else {
            return Ok(Selection::of_objects(nodes));
        };
        if used.next().is_some() {
            return Err(bad("lists components of more than one kind"));
        }
        let [node] = nodes[..] else {
            return Err(bad("components need exactly one node"));
        };
        let mesh = doc.mesh_of(node).ok_or_else(|| bad("the node is not a mesh"))?;
        let ids: Vec<ComponentId> = ids.iter().map(|i| ComponentId::from_raw(*kind, *i)).collect();
        mesh.require(ids.iter().copied())?;
        let mut s = Selection::of_components(*kind, node, []);
        s.apply(crate::SelectOp::Add, ids.into_iter().map(|c| SelectionItem::component(node, c)));
        Ok(s)
    }
}

/// A request to run a command. Every menu item, key, shelf button, script and test makes one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandCall {
    pub command: String,
    #[serde(default)]
    pub params: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Targets>,
}

impl CommandCall {
    pub fn new(command: impl Into<String>) -> Self {
        CommandCall { command: command.into(), params: Map::new(), targets: None }
    }
    #[must_use]
    pub fn with(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.params.insert(name.to_owned(), value.into());
        self
    }
    #[must_use]
    pub fn on(mut self, targets: Targets) -> Self {
        self.targets = Some(targets);
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CommandOutcome {
    /// For the status line.
    pub message: String,
    /// False when the command ran and there was nothing to change (no undo entry then).
    pub changed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<NodeId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Diagnostic>,
    /// The result is still being computed. Nothing has changed yet; what becomes of it is told by
    /// [`crate::Engine::poll`].
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "as_true")]
    pub pending: Option<JobId>,
    /// Results of commands that answer something.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

/// The number of the job is of no use to a client.
fn as_true<S: serde::Serializer>(_: &Option<JobId>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_bool(true)
}

impl CommandOutcome {
    pub fn message(text: impl Into<String>) -> Self {
        CommandOutcome { message: text.into(), changed: true, ..Self::default() }
    }
    pub fn unchanged(text: impl Into<String>) -> Self {
        CommandOutcome { message: text.into(), ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Error)]
pub enum CommandError {
    #[error("there is no command '{0}'")]
    Unknown(String),
    /// Not implemented, or switched off. The text is the reason shown on the disabled control.
    #[error("{0}")]
    Unavailable(String),
    #[error("{name} {problem}")]
    BadParameter { name: String, problem: String },
    /// The selection does not fit.
    #[error("{0}")]
    NeedsSelection(String),
    /// An interactive edit is in progress.
    #[error("finish the current {0} first, or cancel it with Escape")]
    Busy(String),
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error(transparent)]
    Op(#[from] OpError),
    #[error("{0}")]
    Io(String),
    /// More than this computer can hold.
    #[error("{0}")]
    TooMuch(String),
    /// Somebody stopped it, or what it worked on has changed. The text says which.
    #[error("{0}")]
    Cancelled(String),
    #[error("{0}")]
    Failed(String),
}

impl From<TopoError> for CommandError {
    fn from(e: TopoError) -> Self {
        CommandError::Op(e.into())
    }
}

impl CommandError {
    /// Stable word for the control protocol.
    pub fn code(&self) -> &'static str {
        match self {
            CommandError::Unknown(_) => "unknown_command",
            CommandError::Unavailable(_) => "unavailable",
            CommandError::BadParameter { .. } => "bad_parameter",
            CommandError::NeedsSelection(_) => "needs_selection",
            CommandError::Busy(_) => "busy",
            CommandError::Scene(_) => "scene",
            CommandError::Op(OpError::NotImplemented(_) | OpError::Topology(TopoError::NotImplemented(_))) => "unavailable",
            CommandError::Op(OpError::Cancelled) | CommandError::Cancelled(_) => "cancelled",
            CommandError::Op(_) => "operation",
            CommandError::Io(_) => "io",
            CommandError::TooMuch(_) => "too_much",
            CommandError::Failed(_) => "failed",
        }
    }

    /// The same mistake with the label of the parameter instead of its name, for the user interface.
    #[must_use]
    pub fn in_words<'a>(self, specs: impl IntoIterator<Item = &'a ParamSpec>) -> Self {
        let (name, problem) = match &self {
            CommandError::BadParameter { name, problem } => (name.as_str(), problem),
            CommandError::Op(OpError::BadParameter { name, problem }) => (*name, problem),
            _ => return self,
        };
        match specs.into_iter().find(|s| s.name == name) {
            Some(s) => CommandError::BadParameter { name: s.label.to_owned(), problem: problem.clone() },
            None => self,
        }
    }

    /// Components to highlight, if the failure is about some.
    pub fn at(&self) -> &[ComponentId] {
        match self {
            CommandError::Op(OpError::Unsupported { at, .. }) => at,
            _ => &[],
        }
    }
}

/// Whether a command can run right now, with the reason when it cannot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Availability {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Availability {
    pub const ENABLED: Availability = Availability { enabled: true, reason: None };

    pub fn disabled(reason: impl Into<String>) -> Self {
        Availability { enabled: false, reason: Some(reason.into()) }
    }

    /// Implementation state first, then the selection.
    pub fn of(spec: &CommandSpec, doc: &crate::Document, selection: &Selection) -> Self {
        let reason = (spec.support)().reason().map(str::to_owned).or_else(|| spec.needs.missing(selection, doc));
        reason.map_or(Self::ENABLED, Self::disabled)
    }
}
