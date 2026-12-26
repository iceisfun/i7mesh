use crate::{Document, SceneError};
use mesh_core::{Aabb, ComponentId, ComponentKind, DVec3, NodeId};
use mesh_topology::vertices_of;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectMode {
    #[default]
    Object,
    Vertex,
    Edge,
    Face,
}

impl SelectMode {
    pub const ALL: [SelectMode; 4] = [SelectMode::Object, SelectMode::Vertex, SelectMode::Edge, SelectMode::Face];

    pub const fn component(self) -> Option<ComponentKind> {
        match self {
            SelectMode::Object => None,
            SelectMode::Vertex => Some(ComponentKind::Vertex),
            SelectMode::Edge => Some(ComponentKind::Edge),
            SelectMode::Face => Some(ComponentKind::Face),
        }
    }

    pub const fn of(kind: ComponentKind) -> Self {
        match kind {
            ComponentKind::Vertex => SelectMode::Vertex,
            ComponentKind::Edge => SelectMode::Edge,
            ComponentKind::Face => SelectMode::Face,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            SelectMode::Object => "Object",
            SelectMode::Vertex => "Vertex",
            SelectMode::Edge => "Edge",
            SelectMode::Face => "Face",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectOp {
    #[default]
    Replace,
    Add,
    Remove,
    Toggle,
}

/// An object, or one component of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SelectionItem {
    pub node: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<ComponentId>,
}

impl SelectionItem {
    pub const fn object(node: NodeId) -> Self {
        SelectionItem { node, component: None }
    }
    pub const fn component(node: NodeId, component: ComponentId) -> Self {
        SelectionItem { node, component: Some(component) }
    }
}

/// A list without repeats that can be edited in bulk; selecting all faces of a dense mesh must not
/// take quadratic time.
struct Ordered<T> {
    slots: Vec<Option<T>>,
    at: HashMap<T, usize>,
}

impl<T: Copy + Eq + Hash> Ordered<T> {
    fn new(items: Vec<T>) -> Self {
        let at = items.iter().enumerate().map(|(i, x)| (*x, i)).collect();
        Ordered { slots: items.into_iter().map(Some).collect(), at }
    }
    /// Returns whether the item is in the list afterwards. Added items go to the end.
    fn change(&mut self, op: SelectOp, item: T) -> bool {
        let old = self.at.remove(&item);
        if let Some(i) = old {
            self.slots[i] = None;
        }
        let add = match op {
            SelectOp::Replace | SelectOp::Add => true,
            SelectOp::Remove => false,
            SelectOp::Toggle => old.is_none(),
        };
        if add {
            self.at.insert(item, self.slots.len());
            self.slots.push(Some(item));
        }
        add
    }
    fn finish(self) -> Vec<T> {
        self.slots.into_iter().flatten().collect()
    }
}

/// Picked items in order. The last one is active (it supplies the pivot and the parent), the first
/// one is the target of a Difference.
///
/// Objects and components are kept side by side: entering a component mode keeps the objects as the
/// ones being edited, returning to object mode shows them again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub mode: SelectMode,
    /// In object mode the selection; in a component mode the meshes open for component picking.
    objects: Vec<NodeId>,
    components: Vec<(NodeId, ComponentId)>,
}

impl Selection {
    pub fn of_objects(nodes: impl IntoIterator<Item = NodeId>) -> Self {
        let mut s = Self::default();
        s.apply(SelectOp::Replace, nodes.into_iter().map(SelectionItem::object));
        s
    }

    pub fn of_components(kind: ComponentKind, node: NodeId, ids: impl IntoIterator<Item = ComponentId>) -> Self {
        let mut s = Self { mode: SelectMode::of(kind), objects: vec![node], components: Vec::new() };
        s.apply(SelectOp::Add, ids.into_iter().map(|c| SelectionItem::component(node, c)));
        s
    }

    pub fn objects(&self) -> &[NodeId] {
        &self.objects
    }
    pub fn components(&self) -> &[(NodeId, ComponentId)] {
        &self.components
    }
    pub fn active_object(&self) -> Option<NodeId> {
        self.objects.last().copied()
    }

    /// Nothing selected in the current mode.
    pub fn is_empty(&self) -> bool {
        self.items().is_empty()
    }

    /// The items of the current mode.
    pub fn items(&self) -> Vec<SelectionItem> {
        match self.mode {
            SelectMode::Object => self.objects.iter().map(|n| SelectionItem::object(*n)).collect(),
            _ => self.components.iter().map(|(n, c)| SelectionItem::component(*n, *c)).collect(),
        }
    }

    pub fn contains(&self, item: SelectionItem) -> bool {
        match item.component {
            None => self.objects.contains(&item.node),
            Some(c) => self.components.contains(&(item.node, c)),
        }
    }

    /// Components per node, nodes in the order they were first picked.
    pub fn by_node(&self) -> Vec<(NodeId, Vec<ComponentId>)> {
        let mut out: Vec<(NodeId, Vec<ComponentId>)> = Vec::new();
        let mut at: HashMap<NodeId, usize> = HashMap::new();
        for (n, c) in &self.components {
            let i = *at.entry(*n).or_insert_with(|| {
                out.push((*n, Vec::new()));
                out.len() - 1
            });
            out[i].1.push(*c);
        }
        out
    }

    /// Changes the mode. Components of another kind are dropped; objects stay.
    pub fn set_mode(&mut self, mode: SelectMode) {
        if let Some(kind) = mode.component() {
            self.components.retain(|(_, c)| c.kind() == kind);
        }
        self.mode = mode;
    }

    /// Applies items to the list their type belongs to. `Replace` clears the objects only when the
    /// items are objects or the list is empty in object mode, so clicking empty space in a component
    /// mode does not close the mesh being edited. Re-adding an item makes it active.
    pub fn apply(&mut self, op: SelectOp, items: impl IntoIterator<Item = SelectionItem>) {
        let items: Vec<SelectionItem> = items.into_iter().collect();
        if op == SelectOp::Replace {
            self.components.clear();
            if items.iter().any(|i| i.component.is_none()) || (items.is_empty() && self.mode == SelectMode::Object) {
                self.objects.clear();
            }
        }
        let mut objects = Ordered::new(std::mem::take(&mut self.objects));
        let mut components = Ordered::new(std::mem::take(&mut self.components));
        for item in items {
            match item.component {
                None => {
                    objects.change(op, item.node);
                }
                Some(c) => {
                    if components.change(op, (item.node, c)) && !objects.at.contains_key(&item.node) {
                        objects.change(SelectOp::Add, item.node);
                    }
                }
            }
        }
        self.objects = objects.finish();
        self.components = components.finish();
    }

    /// Replaces the components of `nodes` by what `follow` says became of them.
    pub(crate) fn follow(&mut self, nodes: &HashSet<NodeId>, follow: impl Fn(ComponentId) -> Vec<ComponentId>) {
        if !self.components.iter().any(|(n, _)| nodes.contains(n)) {
            return;
        }
        let mut list = Ordered::new(Vec::new());
        for (n, c) in std::mem::take(&mut self.components) {
            let now = if nodes.contains(&n) { follow(c) } else { vec![c] };
            for c in now {
                list.change(SelectOp::Add, (n, c));
            }
        }
        self.components = list.finish();
    }

    /// Drops everything that is no longer in the document.
    pub fn retain_valid(&mut self, doc: &Document) {
        self.objects.retain(|n| doc.node(*n).is_some());
        self.components.retain(|(n, c)| doc.mesh_of(*n).is_some_and(|m| m.contains(*c)));
    }

    /// Error for the first item the document does not have.
    pub fn check(&self, doc: &Document) -> Result<(), SceneError> {
        for n in &self.objects {
            doc.require(*n)?;
        }
        for (n, _) in &self.components {
            if doc.mesh_of(*n).is_none() {
                return Err(SceneError::NotAMesh(doc.require(*n)?.name.clone()));
            }
        }
        Ok(())
    }

    /// Selected objects without those that sit below another selected object, so that moving a
    /// parent and its child moves each once.
    pub fn top_objects(&self, doc: &Document) -> Vec<NodeId> {
        let all: HashSet<NodeId> = self.objects.iter().copied().collect();
        self.objects.iter().copied().filter(|n| !doc.ancestors(*n).iter().any(|a| all.contains(a))).collect()
    }

    /// World box of the selection in the current mode.
    pub fn world_bounds(&self, doc: &Document) -> Aabb {
        match self.mode {
            SelectMode::Object => self.objects.iter().fold(Aabb::EMPTY, |b, n| b.union(doc.world_bounds(*n))),
            _ => self.by_node().into_iter().fold(Aabb::EMPTY, |b, (n, comps)| match doc.mesh_of(n) {
                Some(mesh) => {
                    let m = doc.world_matrix(n);
                    let points = vertices_of(mesh, comps).into_iter().filter_map(|v| mesh.position(v));
                    b.union(Aabb::from_points(points.map(|p| m.transform_point3(p))))
                }
                None => b,
            }),
        }
    }

    /// Where a manipulator sits: the active object's pivot, or the centre of the components.
    pub fn world_pivot(&self, doc: &Document) -> Option<DVec3> {
        match self.mode {
            SelectMode::Object => self.active_object().map(|n| doc.world_pivot(n)),
            _ if self.components.is_empty() => None,
            _ => Some(self.world_bounds(doc).center()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::{FaceId, VertexId};

    #[test]
    fn order_and_modifiers() {
        let n: Vec<NodeId> = (0..3).map(|_| NodeId::new()).collect();
        let mut s = Selection::of_objects(n.clone());
        assert_eq!(s.active_object(), Some(n[2]));
        s.apply(SelectOp::Add, [SelectionItem::object(n[0])]);
        assert_eq!(s.objects(), [n[1], n[2], n[0]]);
        s.apply(SelectOp::Toggle, [SelectionItem::object(n[0])]);
        s.apply(SelectOp::Remove, [SelectionItem::object(n[1])]);
        assert_eq!(s.objects(), [n[2]]);
        s.apply(SelectOp::Replace, []);
        assert!(s.is_empty());
    }

    #[test]
    fn selecting_a_dense_mesh_is_quick() {
        let n = NodeId::new();
        let all: Vec<_> = (1..=200_000).map(|i| SelectionItem::component(n, FaceId(i).into())).collect();
        let mut s = Selection::default();
        let start = std::time::Instant::now();
        s.apply(SelectOp::Replace, all.iter().copied());
        s.apply(SelectOp::Toggle, all[1..].iter().copied());
        // Quadratic work would take minutes.
        assert!(start.elapsed().as_secs() < 5);
        assert_eq!(s.components(), [(n, FaceId(1).into())]);
    }

    #[test]
    fn components_keep_their_object_open() {
        let n = NodeId::new();
        let mut s = Selection::of_objects([n]);
        s.set_mode(SelectMode::Face);
        assert!(s.is_empty() && s.objects() == [n]);
        s.apply(SelectOp::Replace, [SelectionItem::component(n, FaceId(1).into())]);
        s.apply(SelectOp::Replace, []);
        assert!(s.is_empty() && s.objects() == [n]);
        s.apply(SelectOp::Add, [SelectionItem::component(n, FaceId(2).into())]);
        s.set_mode(SelectMode::Vertex);
        assert!(s.is_empty());
        s.apply(SelectOp::Add, [SelectionItem::component(n, VertexId(2).into())]);
        s.set_mode(SelectMode::Object);
        assert_eq!(s.items(), [SelectionItem::object(n)]);
    }
}
