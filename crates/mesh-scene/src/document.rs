use crate::live::existing;
use crate::{Live, SelectionItem};
use mesh_core::{Aabb, ComponentId, DAffine3, DVec3, DocumentId, FaceId, LengthUnit, NodeId, ShapeId, Transform};
use mesh_ops::PrimitiveSource;
use mesh_topology::PolyMesh;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

/// Limit for coordinates, in metres, and for scale factors. Far beyond any real part, and small
/// enough that areas, volumes and the camera stay finite.
pub const MAX_SIZE: f64 = 1e9;

#[derive(Clone, Debug, PartialEq, Error)]
pub enum SceneError {
    #[error("the object is no longer in the scene (id {0})")]
    MissingNode(NodeId),
    #[error("nothing is called '{0}'")]
    UnknownName(String),
    #[error("'{0}' matches more than one object; use its path or id")]
    AmbiguousName(String),
    #[error("'{0}' is locked")]
    Locked(String),
    #[error("'{0}' is not a mesh")]
    NotAMesh(String),
    #[error("'{child}' cannot go under '{parent}', which is inside it")]
    Cycle { child: String, parent: String },
    #[error("'{0}' has a singular placement")]
    Singular(String),
    /// See [`MAX_SIZE`].
    #[error("'{0}' would be too large or too far away (the limit is 1000000 km)")]
    TooLarge(String),
    #[error("node {0} is already in the scene")]
    DuplicateNode(NodeId),
    #[error("shape {0} is not in the document")]
    MissingShape(ShapeId),
}

/// Reference to a published part revision. Kept until the geometry is edited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub asset: Uuid,
    /// Digest of the part record.
    pub revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payload {
    Group,
    Mesh(ShapeId),
    /// A named frame without geometry.
    Datum,
}

/// One occurrence. Parent and child links are kept by [`Document`]; change them through its
/// methods only.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub transform: Transform,
    pub visible: bool,
    pub locked: bool,
    pub payload: Payload,
    pub pin: Option<Pin>,
}

impl Node {
    pub fn new(name: impl Into<String>, payload: Payload) -> Self {
        Node {
            id: NodeId::new(),
            name: name.into(),
            parent: None,
            children: Vec::new(),
            transform: Transform::IDENTITY,
            visible: true,
            locked: false,
            payload,
            pin: None,
        }
    }

    pub fn shape(&self) -> Option<ShapeId> {
        match self.payload {
            Payload::Mesh(s) => Some(s),
            _ => None,
        }
    }
}

/// Channels that reproduce `m`, written the way the object had them in `near`: the same signs of
/// scale where possible and angles without jumps, so turning an object to 120 degrees about Y shows
/// 120 and not 180, 60, 180. `None` when `m` is singular.
pub(crate) fn channels_near(m: &DAffine3, near: &Transform) -> Option<Transform> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let base = Transform::from_affine(m, near.pivot)?;
    let r = base.rotation;
    // Turning two axes by half a turn and negating their scales gives the same matrix.
    let flips = [
        (DVec3::ONE, r),
        (DVec3::new(1.0, -1.0, -1.0), DVec3::new(r.x + PI, r.y, r.z)),
        (DVec3::new(-1.0, -1.0, 1.0), DVec3::new(-r.x, -r.y, r.z + PI)),
        (DVec3::new(-1.0, 1.0, -1.0), DVec3::new(-r.x - PI, -r.y, r.z + PI)),
    ];
    let mut best: Option<((usize, f64), Transform)> = None;
    for (sign, r) in flips {
        let scale = base.scale * sign;
        let shear = base.shear * DVec3::new(sign.x * sign.y, sign.x * sign.z, sign.y * sign.z);
        let mut angles = vec![r, DVec3::new(r.x + PI, PI - r.y, r.z + PI)];
        if r.y.cos().abs() < 1e-6 {
            // X and Z turn about the same axis here: keep the old Z.
            let (y, z) = (FRAC_PI_2.copysign(r.y.sin()), near.rotation.z);
            angles.push(DVec3::new(if y > 0.0 { r.x - r.z + z } else { r.x + r.z - z }, y, z));
        }
        let flipped = (0..3).filter(|i| (scale[*i] < 0.0) != (near.scale[*i] < 0.0)).count();
        for a in angles {
            let rotation = a - DVec3::from_array((a - near.rotation).to_array().map(|d| (d / TAU).round() * TAU));
            // Half a turn leaves rounding errors where a plain zero is meant.
            let rotation = DVec3::from_array(rotation.to_array().map(|x| if x.abs() < 1e-12 { 0.0 } else { x }));
            let t = Transform { rotation, scale, shear, ..base };
            if !t.linear().abs_diff_eq(m.matrix3, 1e-12 * (1.0 + scale.abs().max_element())) {
                continue;
            }
            let rank = (flipped, (rotation - near.rotation).length_squared());
            if best.as_ref().is_none_or(|(b, _)| rank.0 < b.0 || (rank.0 == b.0 && rank.1 < b.1 - 1e-12)) {
                best = Some((rank, t));
            }
        }
    }
    let mut t = best.map_or(base, |(_, t)| t);
    if t.pivot != DVec3::ZERO {
        t.translation = m.translation - t.pivot + t.linear() * t.pivot;
    }
    Some(t)
}

/// Gives out names no object has, for commands that make many at once.
pub(crate) struct Names {
    used: HashSet<String>,
    next: HashMap<String, u64>,
}

impl Names {
    pub fn of(doc: &Document) -> Self {
        Names { used: doc.nodes().map(|n| n.name.clone()).collect(), next: HashMap::new() }
    }
    /// The same rule as [`Document::unique_name`].
    pub fn make(&mut self, base: &str) -> String {
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit());
        if stem.len() != base.len() && self.used.insert(base.to_owned()) {
            return base.to_owned();
        }
        let stem = if stem.is_empty() { "Node" } else { stem };
        let next = self.next.entry(stem.to_owned()).or_insert(1);
        loop {
            let name = format!("{stem}{next}");
            *next += 1;
            if self.used.insert(name.clone()) {
                return name;
            }
        }
    }
}

/// Digests of the records a shape was loaded from. Dropped as soon as the shape changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredShape {
    pub part: String,
    pub surface: String,
}

/// A definition shared by the nodes that reference it.
#[derive(Clone, Debug)]
pub struct Shape {
    pub id: ShapeId,
    pub label: String,
    pub mesh: Arc<PolyMesh>,
    /// The creation inputs while they still describe the mesh.
    pub source: Option<PrimitiveSource>,
    /// Set while the mesh is the result of a live boolean.
    pub live: Option<Arc<Live>>,
    /// The faces that the last boolean took from the cutters, as far as they still exist.
    pub cut_faces: Arc<BTreeSet<FaceId>>,
    /// Extra fields of the part record, written back unchanged.
    pub meta: Map<String, Value>,
    pub stored: Option<StoredShape>,
}

impl Shape {
    pub fn new(label: impl Into<String>, mesh: impl Into<Arc<PolyMesh>>) -> Self {
        Shape {
            id: ShapeId::new(),
            label: label.into(),
            mesh: mesh.into(),
            source: None,
            live: None,
            cut_faces: Arc::default(),
            meta: Map::new(),
            stored: None,
        }
    }

    /// Whether the two are the same content by identity. The result of a live boolean is not content: it follows
    /// from the rest.
    fn same_as(&self, o: &Shape) -> bool {
        let same = match (&self.live, &o.live) {
            (None, None) => Arc::ptr_eq(&self.mesh, &o.mesh),
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.same_definition(b),
            _ => false,
        };
        same && self.source == o.source && self.label == o.label
    }

    /// The meshes that it holds: the one that is shown, and the one before the cuts of a live boolean.
    fn meshes(&self) -> impl Iterator<Item = &Arc<PolyMesh>> {
        std::iter::once(&self.mesh).chain(self.live.as_ref().map(|l| &l.base))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// The value of `Face::material`.
    pub slot: u32,
    pub name: String,
    /// sRGB, 0..=1.
    pub color: [f32; 3],
}

/// A record of the source file, kept so unchanged content is written back byte for byte.
#[derive(Clone, Debug, PartialEq)]
pub struct RawObject {
    pub kind: String,
    pub data: Arc<[u8]>,
}

/// A name as the document takes it: one line, without the `/` that separates the parts of a path.
/// `fallback` when nothing is left.
pub fn clean_name(text: &str, fallback: &str) -> String {
    let name: String = one_line(text).replace('/', "_");
    if name.is_empty() { fallback.to_owned() } else { name }
}

/// Line breaks, tabs and other control characters become spaces.
pub fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

/// Scene hierarchy and shape definitions. Cloning shares nodes and meshes, which is what undo
/// snapshots and previews are made of.
#[derive(Clone, Debug)]
pub struct Document {
    pub id: DocumentId,
    pub scene_id: Uuid,
    pub display_unit: LengthUnit,
    pub materials: Arc<Vec<Material>>,
    /// Named selections, in the order they were picked.
    pub sets: Arc<BTreeMap<String, Vec<SelectionItem>>>,
    /// By digest.
    pub raw_objects: Arc<BTreeMap<String, RawObject>>,
    nodes: BTreeMap<NodeId, Arc<Node>>,
    roots: Vec<NodeId>,
    shapes: BTreeMap<ShapeId, Arc<Shape>>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Document {
            id: DocumentId::new(),
            scene_id: Uuid::new_v4(),
            display_unit: LengthUnit::Mm,
            materials: Arc::new(vec![Material { slot: 0, name: "Default".into(), color: [0.62, 0.64, 0.67] }]),
            sets: Arc::default(),
            raw_objects: Arc::default(),
            nodes: BTreeMap::new(),
            roots: Vec::new(),
            shapes: BTreeMap::new(),
        }
    }

    /// Whether the two are the same content by identity: no node, shape or setting was replaced.
    /// Cheap; used for the dirty state and for commands that turned out to change nothing.
    pub fn same_as(&self, o: &Document) -> bool {
        self.id == o.id
            && self.display_unit == o.display_unit
            && self.roots == o.roots
            && self.materials == o.materials
            && self.sets == o.sets
            && self.nodes.len() == o.nodes.len()
            && self.nodes.iter().zip(&o.nodes).all(|(a, b)| a.0 == b.0 && (Arc::ptr_eq(a.1, b.1) || a.1 == b.1))
            && self.shapes.len() == o.shapes.len()
            && self.shapes.iter().zip(&o.shapes).all(|(a, b)| a.0 == b.0 && (Arc::ptr_eq(a.1, b.1) || a.1.same_as(b.1)))
    }

    // Lookup.

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id).map(Arc::as_ref)
    }
    pub fn require(&self, id: NodeId) -> Result<&Node, SceneError> {
        self.node(id).ok_or(SceneError::MissingNode(id))
    }
    /// In id order. Use [`Document::walk`] for hierarchy order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values().map(Arc::as_ref)
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }
    pub fn shape(&self, id: ShapeId) -> Option<&Shape> {
        self.shapes.get(&id).map(Arc::as_ref)
    }
    pub fn shapes(&self) -> impl Iterator<Item = &Shape> {
        self.shapes.values().map(Arc::as_ref)
    }
    pub fn shape_of(&self, node: NodeId) -> Option<&Shape> {
        self.shape(self.node(node)?.shape()?)
    }
    pub fn mesh_of(&self, node: NodeId) -> Option<&Arc<PolyMesh>> {
        self.shape_of(node).map(|s| &s.mesh)
    }
    pub fn users_of(&self, shape: ShapeId) -> impl Iterator<Item = &Node> {
        self.nodes().filter(move |n| n.shape() == Some(shape))
    }

    /// Depth-first in Outliner order, with the depth.
    pub fn walk(&self) -> Vec<(usize, &Node)> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack: Vec<(usize, NodeId)> = self.roots.iter().rev().map(|r| (0, *r)).collect();
        while let Some((depth, id)) = stack.pop() {
            if let Some(n) = self.node(id) {
                out.push((depth, n));
                stack.extend(n.children.iter().rev().map(|c| (depth + 1, *c)));
            }
        }
        out
    }

    /// The node and everything below it, parents first.
    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            if let Some(n) = self.node(id) {
                out.push(id);
                stack.extend(n.children.iter().rev());
            }
        }
        out
    }

    /// Parent first, root last.
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut at = self.node(id).and_then(|n| n.parent);
        while let Some(p) = at {
            out.push(p);
            at = self.node(p).and_then(|n| n.parent);
        }
        out
    }

    /// Names from the root, joined by `/`.
    pub fn path(&self, id: NodeId) -> String {
        let mut names: Vec<&str> =
            std::iter::once(id).chain(self.ancestors(id)).filter_map(|n| self.node(n)).map(|n| n.name.as_str()).collect();
        names.reverse();
        names.join("/")
    }

    /// Accepts a node id, a unique name, or a path of names. A leading `/` makes it a path from the
    /// top even without another one. Names are labels, so this is for people and scripts; stored
    /// references use ids.
    pub fn find(&self, text: &str) -> Result<NodeId, SceneError> {
        if let Ok(id) = text.parse::<NodeId>() {
            return self.require(id).map(|n| n.id);
        }
        let (path, rooted) = text.strip_prefix('/').map_or((text, false), |p| (p, true));
        let by_path = rooted || text.contains('/');
        let mut hits = self.nodes().filter(|n| (!rooted && n.name == text) || (by_path && self.path(n.id) == path));
        match (hits.next(), hits.next()) {
            (Some(n), None) => Ok(n.id),
            (Some(_), Some(_)) => Err(SceneError::AmbiguousName(text.to_owned())),
            (None, _) => Err(SceneError::UnknownName(text.to_owned())),
        }
    }

    /// `base` with the lowest free number appended, or `base` itself when it already ends in a
    /// number that is free.
    pub fn unique_name(&self, base: &str) -> String {
        let used: HashSet<&str> = self.nodes().map(|n| n.name.as_str()).collect();
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit());
        if stem.len() != base.len() && !used.contains(base) {
            return base.to_owned();
        }
        let stem = if stem.is_empty() { "Node" } else { stem };
        (1..).map(|i| format!("{stem}{i}")).find(|n| !used.contains(n.as_str())).unwrap_or_else(|| stem.to_owned())
    }

    /// Visible itself and through all its parents.
    pub fn is_shown(&self, id: NodeId) -> bool {
        self.node(id).is_some_and(|n| n.visible) && self.ancestors(id).iter().all(|a| self.node(*a).is_some_and(|n| n.visible))
    }

    /// Locked itself or through a parent.
    pub fn is_locked(&self, id: NodeId) -> bool {
        std::iter::once(id).chain(self.ancestors(id)).any(|a| self.node(a).is_some_and(|n| n.locked))
    }

    pub fn require_unlocked(&self, id: NodeId) -> Result<&Node, SceneError> {
        let n = self.require(id)?;
        if self.is_locked(id) { Err(SceneError::Locked(n.name.clone())) } else { Ok(n) }
    }

    pub fn local_matrix(&self, id: NodeId) -> DAffine3 {
        self.node(id).map_or(DAffine3::IDENTITY, |n| n.transform.to_affine())
    }

    /// Identity for the world itself (`None`).
    pub fn parent_matrix(&self, id: NodeId) -> DAffine3 {
        self.node(id).and_then(|n| n.parent).map_or(DAffine3::IDENTITY, |p| self.world_matrix(p))
    }

    pub fn world_matrix(&self, id: NodeId) -> DAffine3 {
        self.ancestors(id).into_iter().fold(self.local_matrix(id), |m, a| self.local_matrix(a) * m)
    }

    /// The deepest node that is above all of these, `None` for the world.
    pub fn common_parent(&self, nodes: &[NodeId]) -> Option<NodeId> {
        let mut chains = nodes.iter().map(|n| self.ancestors(*n));
        let first = chains.next()?;
        let rest: Vec<_> = chains.collect();
        first.into_iter().find(|a| rest.iter().all(|c| c.contains(a)))
    }

    /// The nodes in Outliner order, each once.
    pub fn in_order(&self, nodes: &[NodeId]) -> Vec<NodeId> {
        let wanted: HashSet<NodeId> = nodes.iter().copied().collect();
        self.walk().into_iter().map(|(_, n)| n.id).filter(|n| wanted.contains(n)).collect()
    }

    /// World position of the node's pivot.
    pub fn world_pivot(&self, id: NodeId) -> DVec3 {
        let pivot = self.node(id).map_or(DVec3::ZERO, |n| n.transform.pivot);
        self.world_matrix(id).transform_point3(pivot)
    }

    /// World box of the vertices of the subtree.
    pub fn world_bounds(&self, id: NodeId) -> Aabb {
        self.subtree(id).into_iter().fold(Aabb::EMPTY, |b, n| b.union(self.own_bounds(n)))
    }

    /// World box of everything shown.
    pub fn scene_bounds(&self) -> Aabb {
        self.nodes().filter(|n| self.is_shown(n.id)).fold(Aabb::EMPTY, |b, n| b.union(self.own_bounds(n.id)))
    }

    /// World box of the vertices of one node.
    fn own_bounds(&self, id: NodeId) -> Aabb {
        let Some(mesh) = self.mesh_of(id) else { return Aabb::EMPTY };
        let m = self.world_matrix(id);
        // Without a rotation the box of the shape becomes the box in the world, which spares the vertices.
        let straight = |v: DVec3| v.to_array().iter().filter(|x| **x != 0.0).count() == 1;
        let l = m.matrix3;
        if [l.x_axis, l.y_axis, l.z_axis, l.row(0), l.row(1), l.row(2)].into_iter().all(straight) {
            let b = mesh.bounds();
            return if b.is_empty() { b } else { b.transformed(&m) };
        }
        Aabb::from_points(mesh.vertices().iter().map(|v| m.transform_point3(v.position)))
    }

    /// About how much memory it takes to write the scene to a file.
    pub fn bytes_to_save(&self) -> u64 {
        /// For a face with its vertices and edges, as a record and on its way to the file.
        const FACE: u64 = 400;
        let mut seen = HashSet::new();
        let meshes = self.shapes().flat_map(Shape::meshes).filter(|m| seen.insert(Arc::as_ptr(m)));
        meshes.map(|m| m.faces().len() as u64 * FACE).sum()
    }

    /// Memory for the meshes that `before` did not have. What is shared counts once.
    pub(crate) fn mesh_bytes_beyond(&self, before: &Document) -> u64 {
        let mut seen: HashSet<*const PolyMesh> = before.shapes().flat_map(Shape::meshes).map(Arc::as_ptr).collect();
        let all = self.shapes().flat_map(|s| s.meshes().map(move |m| (s.id, m)));
        let new = all.filter(|(_, m)| seen.insert(Arc::as_ptr(m)));
        new.map(|(id, m)| before.shape(id).map_or_else(|| m.bytes(), |old| m.bytes_beyond(&old.mesh))).sum()
    }

    /// Refuses what is not finite or beyond [`MAX_SIZE`]. Only what differs from `before` is looked at.
    pub(crate) fn check_size(&self, before: &Document) -> Result<(), SceneError> {
        let within = |v: DVec3| v.abs().cmple(DVec3::splat(MAX_SIZE)).all();
        // Parents come before their children in the walk.
        let worlds = |doc: &Document| {
            let mut out: HashMap<NodeId, DAffine3> = HashMap::new();
            for (_, n) in doc.walk() {
                let up = n.parent.and_then(|p| out.get(&p).copied()).unwrap_or_default();
                out.insert(n.id, up * n.transform.to_affine());
            }
            out
        };
        let (old, new) = (worlds(before), worlds(self));
        let mut boxes: HashMap<ShapeId, Aabb> = HashMap::new();
        for (_, n) in self.walk() {
            let world = new.get(&n.id).copied().unwrap_or_default();
            let mesh = self.mesh_of(n.id);
            let same_mesh = match (mesh, before.mesh_of(n.id)) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if same_mesh && before.node(n.id).is_some_and(|o| o.transform == n.transform) && old.get(&n.id) == Some(&world) {
                continue;
            }
            let t = &n.transform;
            let mut ok = t.is_finite() && world.is_finite() && within(t.translation) && within(t.pivot) && within(t.scale);
            if let (Some(shape), Some(mesh)) = (n.shape(), mesh) {
                // A box cannot hold a NaN, so those are looked for while it is made.
                let local = *boxes.entry(shape).or_insert_with(|| {
                    let finite = mesh.vertices().iter().all(|v| v.position.is_finite());
                    if finite { mesh.bounds() } else { Aabb { min: DVec3::NEG_INFINITY, max: DVec3::INFINITY } }
                });
                ok &= local.is_empty() || local.corners().iter().all(|c| within(*c) && within(world.transform_point3(*c)));
            }
            if !ok {
                return Err(SceneError::TooLarge(n.name.clone()));
            }
        }
        Ok(())
    }

    // Changes. These keep the links consistent; they do not check locks.

    /// Appends the node under its `parent`. `children` must be empty.
    pub fn insert_node(&mut self, node: Node) -> Result<NodeId, SceneError> {
        let id = node.id;
        if self.nodes.contains_key(&id) {
            return Err(SceneError::DuplicateNode(id));
        }
        if let Some(s) = node.shape()
            && !self.shapes.contains_key(&s)
        {
            return Err(SceneError::MissingShape(s));
        }
        debug_assert!(node.children.is_empty(), "children are linked by inserting them");
        match node.parent {
            Some(p) => self.edit(p)?.children.push(id),
            None => self.roots.push(id),
        }
        self.nodes.insert(id, Arc::new(Node { children: Vec::new(), ..node }));
        Ok(id)
    }

    /// Name, transform, visibility, lock, payload and pin may be changed. The links may not.
    pub fn edit(&mut self, id: NodeId) -> Result<&mut Node, SceneError> {
        self.nodes.get_mut(&id).map(Arc::make_mut).ok_or(SceneError::MissingNode(id))
    }

    /// Removes the subtree and the shapes only it used.
    pub fn remove_node(&mut self, id: NodeId) -> Result<(), SceneError> {
        let parent = self.require(id)?.parent;
        let gone = self.subtree(id);
        self.siblings_mut(parent)?.retain(|c| *c != id);
        for n in &gone {
            self.nodes.remove(n);
        }
        self.drop_unused_shapes();
        Ok(())
    }

    fn siblings_mut(&mut self, parent: Option<NodeId>) -> Result<&mut Vec<NodeId>, SceneError> {
        match parent {
            Some(p) => Ok(&mut self.edit(p)?.children),
            None => Ok(&mut self.roots),
        }
    }

    pub fn siblings(&self, id: NodeId) -> &[NodeId] {
        match self.node(id).and_then(|n| n.parent).and_then(|p| self.node(p)) {
            Some(p) => &p.children,
            None => &self.roots,
        }
    }

    /// Moves a node under another parent (`None` is the world) at `index` (`None` is the end). With
    /// `keep_world` the local channels are recomputed so nothing moves.
    pub fn reparent(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        index: Option<usize>,
        keep_world: bool,
    ) -> Result<(), SceneError> {
        let node = self.require(id)?;
        let (name, old_parent) = (node.name.clone(), node.parent);
        if let Some(p) = parent {
            let target = self.require(p)?;
            if p == id || self.ancestors(p).contains(&id) {
                return Err(SceneError::Cycle { child: name, parent: target.name.clone() });
            }
        }
        if keep_world && parent != old_parent {
            let to = parent.map_or(DAffine3::IDENTITY, |p| self.world_matrix(p));
            if to.matrix3.determinant() == 0.0 {
                return Err(SceneError::Singular(parent.map(|p| self.path(p)).unwrap_or_default()));
            }
            let local = to.inverse() * self.world_matrix(id);
            // Channels that already say the right thing stay bit-exact.
            if !local.abs_diff_eq(node.transform.to_affine(), 1e-14) {
                let t = channels_near(&local, &node.transform).ok_or(SceneError::Singular(name))?;
                self.edit(id)?.transform = t;
            }
        }
        self.siblings_mut(old_parent)?.retain(|c| *c != id);
        let list = self.siblings_mut(parent)?;
        let at = index.unwrap_or(list.len()).min(list.len());
        list.insert(at, id);
        self.edit(id)?.parent = parent;
        Ok(())
    }

    pub fn insert_shape(&mut self, shape: Shape) -> ShapeId {
        let id = shape.id;
        self.shapes.insert(id, Arc::new(shape));
        id
    }

    /// The shape a geometry edit on `node` should change: the shared one, or a private copy when the
    /// node is pinned to a published part (which also drops the pin). Pinned occurrences that share
    /// the shape of an unpinned node keep the published geometry, and their pins.
    pub fn editable_shape(&mut self, node: NodeId) -> Result<ShapeId, SceneError> {
        let n = self.require(node)?;
        let shape = n.shape().ok_or_else(|| SceneError::NotAMesh(n.name.clone()))?;
        if n.pin.is_some() {
            return self.make_unique(node);
        }
        let pinned: Vec<NodeId> = self.users_of(shape).filter(|u| u.pin.is_some()).map(|u| u.id).collect();
        if !pinned.is_empty() {
            let mut published = self.shape(shape).ok_or(SceneError::MissingShape(shape))?.clone();
            published.id = ShapeId::new();
            let kept = self.insert_shape(published);
            for p in pinned {
                self.edit(p)?.payload = Payload::Mesh(kept);
            }
        }
        Ok(shape)
    }

    /// Gives the node its own copy of its shape and drops the pin.
    pub fn make_unique(&mut self, node: NodeId) -> Result<ShapeId, SceneError> {
        let n = self.require(node)?;
        let id = n.shape().ok_or_else(|| SceneError::NotAMesh(n.name.clone()))?;
        let mut copy = self.shape(id).ok_or(SceneError::MissingShape(id))?.clone();
        copy.id = ShapeId::new();
        copy.stored = None;
        let new = self.insert_shape(copy);
        let n = self.edit(node)?;
        n.payload = Payload::Mesh(new);
        n.pin = None;
        self.drop_unused_shapes();
        Ok(new)
    }

    /// For changes to the content of a shape; the record it was loaded from no longer has it.
    pub(crate) fn shape_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        let s = self.shapes.get_mut(&id).map(Arc::make_mut)?;
        s.stored = None;
        Some(s)
    }

    pub(crate) fn shape_arc(&self, id: ShapeId) -> Option<&Arc<Shape>> {
        self.shapes.get(&id)
    }

    pub(crate) fn put_shape(&mut self, shape: Arc<Shape>) {
        self.shapes.insert(shape.id, shape);
    }

    /// Replaces the mesh of a shape. `source` says whether creation inputs still describe it. A live boolean ends:
    /// this is the only way to change the geometry of its result.
    pub fn set_mesh(
        &mut self,
        shape: ShapeId,
        mesh: impl Into<Arc<PolyMesh>>,
        source: Option<PrimitiveSource>,
    ) -> Result<(), SceneError> {
        let s = self.shape_mut(shape).ok_or(SceneError::MissingShape(shape))?;
        s.mesh = mesh.into();
        s.source = source;
        s.live = None;
        // A primitive that is built anew gives its ids out anew.
        s.cut_faces = if source.is_some() { Arc::default() } else { existing(&s.cut_faces, &s.mesh) };
        Ok(())
    }

    /// The same for the mesh before the cuts of a live boolean, which goes on.
    pub(crate) fn set_base(
        &mut self,
        shape: ShapeId,
        mesh: impl Into<Arc<PolyMesh>>,
        source: Option<PrimitiveSource>,
    ) -> Result<(), SceneError> {
        let Some(live) = self.shape(shape).ok_or(SceneError::MissingShape(shape))?.live.clone() else {
            return self.set_mesh(shape, mesh, source);
        };
        self.set_live(shape, Some(Live { base: mesh.into(), base_source: source, ..(*live).clone() }));
        Ok(())
    }

    /// Those that do not exist are left out.
    pub fn set_cut_faces(&mut self, shape: ShapeId, faces: impl IntoIterator<Item = FaceId>) {
        let faces = Arc::new(faces.into_iter().collect());
        if let Some(s) = self.shape_mut(shape) {
            s.cut_faces = existing(&faces, &s.mesh);
        }
    }

    /// Makes a node an occurrence of another shape. The pin goes, since it named the old one.
    pub fn assign_shape(&mut self, node: NodeId, shape: ShapeId) -> Result<(), SceneError> {
        if !self.shapes.contains_key(&shape) {
            return Err(SceneError::MissingShape(shape));
        }
        let n = self.edit(node)?;
        n.payload = Payload::Mesh(shape);
        n.pin = None;
        self.drop_unused_shapes();
        Ok(())
    }

    /// Removes what no longer exists from the saved sets, and sets with nothing left.
    pub(crate) fn prune_sets(&mut self) {
        let alive = |i: &SelectionItem| match i.component {
            None => self.node(i.node).is_some(),
            Some(c) => self.mesh_of(i.node).is_some_and(|m| m.contains(c)),
        };
        if self.sets.values().all(|items| !items.is_empty() && items.iter().all(alive)) {
            return;
        }
        let mut sets = (*self.sets).clone();
        sets.retain(|_, items| {
            items.retain(alive);
            !items.is_empty()
        });
        self.sets = Arc::new(sets);
    }

    /// Replaces the components in the saved sets by what `follow` says became of them; one that was
    /// split becomes all of its parts. Whole objects stay.
    pub(crate) fn follow_in_sets(&mut self, follow: impl Fn(NodeId, ComponentId) -> Vec<SelectionItem>) {
        if !self.sets.values().flatten().any(|i| i.component.is_some()) {
            return;
        }
        let mut sets = (*self.sets).clone();
        for items in sets.values_mut() {
            let mut seen = HashSet::new();
            let now = items.iter().flat_map(|i| i.component.map_or_else(|| vec![*i], |c| follow(i.node, c)));
            *items = now.filter(|i| seen.insert(*i)).collect();
        }
        if sets != *self.sets {
            self.sets = Arc::new(sets);
        }
    }

    fn drop_unused_shapes(&mut self) {
        let used: HashSet<ShapeId> = self.nodes.values().filter_map(|n| n.shape()).collect();
        self.shapes.retain(|id, _| used.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(doc: &mut Document, name: &str, parent: Option<NodeId>, t: Transform) -> NodeId {
        doc.insert_node(Node { parent, transform: t, ..Node::new(name, Payload::Group) }).unwrap()
    }

    #[test]
    fn reparenting_keeps_the_world_placement_and_rejects_cycles() {
        let mut d = Document::new();
        let skew = Transform {
            rotation: DVec3::new(0.0, 0.0, 0.5),
            scale: DVec3::new(2.0, 1.0, 1.0),
            ..Transform::from_translation(DVec3::X)
        };
        let a = group(&mut d, "A", None, skew);
        let b =
            group(&mut d, "B", None, Transform { rotation: DVec3::new(0.3, 0.0, 0.9), ..Transform::from_translation(DVec3::Y) });
        let before = d.world_matrix(b);
        d.reparent(b, Some(a), None, true).unwrap();
        assert!(d.world_matrix(b).abs_diff_eq(before, 1e-12));
        assert_eq!(d.path(b), "A/B");
        assert_eq!(d.roots(), [a]);
        assert!(matches!(d.reparent(a, Some(b), None, true), Err(SceneError::Cycle { .. })));
        d.reparent(b, None, Some(0), true).unwrap();
        assert!(d.world_matrix(b).abs_diff_eq(before, 1e-12));
        assert_eq!(d.roots(), [b, a]);
    }

    #[test]
    fn channels_stay_close_to_what_was_there() {
        let deg = |x: f64, y: f64, z: f64| DVec3::new(x, y, z) * std::f64::consts::PI / 180.0;
        let turned = |r: DVec3| Transform { rotation: r, ..Transform::IDENTITY };
        for (near, now) in [
            (turned(deg(0.0, 80.0, 0.0)), turned(deg(0.0, 120.0, 0.0))),
            (turned(deg(0.0, 170.0, 0.0)), turned(deg(0.0, 190.0, 0.0))),
            (turned(deg(350.0, 0.0, 0.0)), turned(deg(370.0, 0.0, 0.0))),
            (turned(deg(5.0, 80.0, 30.0)), turned(deg(5.0, 90.0, 30.0))),
            (Transform { scale: DVec3::new(1.0, -2.0, 1.0), ..Transform::IDENTITY }, turned(deg(10.0, 20.0, 30.0))),
            (Transform { scale: DVec3::new(-1.0, 1.0, -2.0), ..Transform::IDENTITY }, turned(deg(10.0, 20.0, 30.0))),
        ] {
            let want = Transform { scale: near.scale, shear: DVec3::new(0.1, 0.2, -0.3), ..now };
            let got = channels_near(&want.to_affine(), &near).unwrap();
            assert!((got.rotation - want.rotation).length() < 1e-7, "{:?} is not {:?}", got.rotation, want.rotation);
            assert!((got.scale - want.scale).length() < 1e-9, "{:?}", got.scale);
            assert!(got.to_affine().abs_diff_eq(want.to_affine(), 1e-9));
        }
    }

    #[test]
    fn names_resolve_by_name_path_and_id() {
        let mut d = Document::new();
        let a = group(&mut d, "A", None, Transform::IDENTITY);
        let b = group(&mut d, "A", Some(a), Transform::IDENTITY);
        assert!(matches!(d.find("A"), Err(SceneError::AmbiguousName(_))));
        assert_eq!(d.find("A/A"), Ok(b));
        assert_eq!(d.find(&a.to_string()), Ok(a));
        assert_eq!(d.find("Q"), Err(SceneError::UnknownName("Q".into())));
        assert_eq!(d.find("/A"), Ok(a));
        assert_eq!(d.unique_name("A"), "A1");
        let mut names = Names::of(&d);
        assert_eq!([names.make("A"), names.make("A"), names.make("A7"), names.make("A7")], ["A1", "A2", "A7", "A3"]);
        assert_eq!(d.unique_name("Bolt7"), "Bolt7");
    }

    #[test]
    fn pinned_occurrences_fork_on_edit_and_plain_instances_share() {
        let mut d = Document::new();
        let s = d.insert_shape(Shape::new("Plate", PolyMesh::new()));
        let pin = Pin { asset: Uuid::new_v4(), revision: "x".into() };
        let a = d.insert_node(Node { pin: Some(pin), ..Node::new("P1", Payload::Mesh(s)) }).unwrap();
        let b = d.insert_node(Node::new("P2", Payload::Mesh(s))).unwrap();
        let c = d.insert_node(Node::new("P3", Payload::Mesh(s))).unwrap();
        // The plain ones are edited together; the pinned one stays what was published.
        assert_eq!(d.editable_shape(b).unwrap(), s);
        assert_eq!(d.node(c).unwrap().shape(), Some(s));
        let kept = d.node(a).unwrap().shape().unwrap();
        assert!(kept != s && d.node(a).unwrap().pin.is_some());
        let forked = d.editable_shape(a).unwrap();
        assert!(forked != s && d.node(a).unwrap().pin.is_none());
        d.remove_node(c).unwrap();
        d.remove_node(b).unwrap();
        assert_eq!(d.shapes().map(|s| s.id).collect::<Vec<_>>(), [forked]);
    }

    #[test]
    fn lock_and_visibility_are_inherited() {
        let mut d = Document::new();
        let a = group(&mut d, "A", None, Transform::IDENTITY);
        let b = group(&mut d, "B", Some(a), Transform::IDENTITY);
        d.edit(a).unwrap().locked = true;
        d.edit(a).unwrap().visible = false;
        assert!(d.is_locked(b) && !d.is_shown(b));
        assert_eq!(d.require_unlocked(b).unwrap_err(), SceneError::Locked("B".into()));
    }
}
