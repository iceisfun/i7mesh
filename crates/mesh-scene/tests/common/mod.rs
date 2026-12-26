//! A scene driven by commands. Every command that runs through [`Scene::run`] is also undone and
//! redone, and the document is checked for broken links afterwards.
#![allow(dead_code, reason = "each test program uses a part of this")]

use mesh_core::{DAffine3, DVec3, NodeId, VertexId};
use mesh_scene::{CommandCall, CommandError, CommandOutcome, Document, Engine, Node, Payload, Targets};
use serde_json::Value;
use std::collections::BTreeMap;

pub struct Scene(pub Engine);

pub fn call(command: &str, params: Value) -> CommandCall {
    CommandCall { params: params.as_object().expect("an object").clone(), ..CommandCall::new(command) }
}

impl Scene {
    pub fn new() -> Self {
        Scene(Engine::default())
    }

    pub fn try_run(&mut self, command: &str, params: Value) -> Result<CommandOutcome, CommandError> {
        self.try_call(&call(command, params))
    }

    pub fn try_call(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let before = self.0.committed().clone();
        let entries = self.0.history().iter().filter(|h| h.applied).count();
        let result = self.0.run(call);
        let after = self.0.committed().clone();
        let what = &call.command;
        let now = self.0.history().iter().filter(|h| h.applied).count();
        check_links(&after.doc);
        if result.is_err() {
            assert!(after.doc.same_as(&before.doc) && after.selection == before.selection, "{what} failed and left a change");
            assert_eq!(now, entries);
        } else if !matches!(what.as_str(), "edit.undo" | "edit.redo") {
            assert_eq!(now - entries, usize::from(!after.doc.same_as(&before.doc)), "{what}: one entry for one change");
            if now > entries {
                self.0.undo().unwrap();
                assert!(self.0.committed().doc.same_as(&before.doc), "undo of {what}");
                assert_eq!(self.0.selection(), &before.selection, "selection after undo of {what}");
                assert_eq!(self.0.committed().last_hidden, before.last_hidden);
                self.0.redo().unwrap();
                assert!(self.0.committed().doc.same_as(&after.doc), "redo of {what}");
                assert_eq!(self.0.selection(), &after.selection, "selection after redo of {what}");
            }
        }
        result
    }

    #[track_caller]
    pub fn run(&mut self, command: &str, params: Value) -> CommandOutcome {
        self.try_run(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
    }

    /// The message of the refusal.
    #[track_caller]
    pub fn refused(&mut self, command: &str, params: Value) -> String {
        match self.try_run(command, params) {
            Err(e) => e.to_string(),
            Ok(o) => panic!("{command} was accepted: {}", o.message),
        }
    }

    pub fn doc(&self) -> &Document {
        self.0.document()
    }
    #[track_caller]
    pub fn id(&self, name: &str) -> NodeId {
        self.doc().find(name).unwrap()
    }
    #[track_caller]
    pub fn node(&self, name: &str) -> &Node {
        self.doc().node(self.id(name)).unwrap()
    }
    #[track_caller]
    pub fn world(&self, name: &str) -> DAffine3 {
        self.doc().world_matrix(self.id(name))
    }

    #[track_caller]
    pub fn select(&mut self, names: &[&str]) {
        self.run("select.set", serde_json::json!({"items": {"nodes": names}}));
    }
    #[track_caller]
    pub fn pick(&mut self, name: &str, kind: &str, ids: &[u64]) {
        self.run("select.set", serde_json::json!({"items": {"nodes": [name], kind: ids}}));
    }
    /// Names of the selected objects, in order.
    pub fn selected(&self) -> Vec<String> {
        self.0.selection().objects().iter().map(|n| self.doc().node(*n).unwrap().name.clone()).collect()
    }
    /// Raw ids of the selected components.
    pub fn components(&self) -> Vec<u64> {
        self.0.selection().components().iter().map(|(_, c)| c.raw()).collect()
    }
    /// Outliner lines: two dots per level and the name.
    pub fn tree(&self) -> Vec<String> {
        self.doc().walk().iter().map(|(d, n)| format!("{}{}", "..".repeat(*d), n.name)).collect()
    }

    #[track_caller]
    pub fn create(&mut self, name: &str, params: Value) -> NodeId {
        let mut c = call("create.box", params);
        c.params.insert("name".into(), name.into());
        self.try_call(&c).unwrap().created[0]
    }
    /// Sets channels without touching the selection.
    #[track_caller]
    pub fn set(&mut self, name: &str, params: Value) {
        let id = self.id(name);
        self.try_call(&call("transform.set", params).on(Targets::nodes([id]))).unwrap();
    }
    #[track_caller]
    pub fn on(&mut self, names: &[&str], command: &str, params: Value) -> CommandOutcome {
        let t = Targets { nodes: names.iter().map(|n| (*n).to_owned()).collect(), ..Targets::default() };
        self.try_call(&call(command, params).on(t)).unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    /// World positions of all vertices, by vertex id.
    #[track_caller]
    pub fn points(&self, name: &str) -> BTreeMap<VertexId, DVec3> {
        let (id, m) = (self.id(name), self.world(name));
        self.doc().mesh_of(id).unwrap().vertices().iter().map(|v| (v.id, m.transform_point3(v.position))).collect()
    }
}

#[track_caller]
pub fn same_points(a: &BTreeMap<VertexId, DVec3>, b: &BTreeMap<VertexId, DVec3>) {
    assert_eq!(a.len(), b.len());
    for ((i, p), (j, q)) in a.iter().zip(b) {
        assert!(i == j && (*p - *q).length() < 1e-12, "vertex {i}: {p} is not {q}");
    }
}

#[track_caller]
pub fn near(a: DVec3, b: impl Into<DVec3>) {
    let b = b.into();
    assert!((a - b).length() < 1e-9, "{a} is not {b}");
}

/// Degrees of the rotation channels.
pub fn degrees(n: &Node) -> DVec3 {
    n.transform.rotation * 180.0 / std::f64::consts::PI
}

pub fn check_links(doc: &Document) {
    assert_eq!(doc.walk().len(), doc.node_count(), "every node is reachable once");
    for r in doc.roots() {
        assert_eq!(doc.node(*r).unwrap().parent, None);
    }
    for n in doc.nodes() {
        assert!(n.transform.is_finite());
        for c in &n.children {
            assert_eq!(doc.node(*c).unwrap().parent, Some(n.id));
        }
        if let Payload::Mesh(s) = n.payload {
            doc.shape(s).expect("the shape exists").mesh.check().unwrap();
        }
    }
    for s in doc.shapes() {
        assert!(doc.users_of(s.id).next().is_some(), "an unused shape was kept");
    }
    for item in doc.sets.values().flatten() {
        assert!(doc.node(item.node).is_some(), "a set holds something that is gone");
        if let Some(c) = item.component {
            assert!(doc.mesh_of(item.node).unwrap().contains(c));
        }
    }
}
