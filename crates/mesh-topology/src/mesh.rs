use crate::{Adjacency, TopoError};
use mesh_core::{Aabb, ComponentId, ComponentKind, CornerId, DAffine3, DVec2, DVec3, EdgeId, FaceId, VertexId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub id: VertexId,
    /// Metres, in shape space.
    pub position: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub id: EdgeId,
    /// Lower id first.
    pub v: [VertexId; 2],
    /// Normals do not blend across a hard edge.
    pub hard: bool,
}

impl Edge {
    pub fn other(&self, v: VertexId) -> VertexId {
        if self.v[0] == v { self.v[1] } else { self.v[0] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub id: CornerId,
    pub vertex: VertexId,
    /// The edge from this vertex to the next one of the loop.
    pub edge: EdgeId,
    pub uv: Option<DVec2>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub id: FaceId,
    /// The outer loop first, counter-clockwise seen from outside; holes follow with the opposite
    /// winding. Loops close implicitly.
    pub loops: Vec<Vec<Corner>>,
    pub material: u32,
}

impl Face {
    pub fn outer(&self) -> &[Corner] {
        &self.loops[0]
    }

    pub fn corners(&self) -> impl Iterator<Item = &Corner> {
        self.loops.iter().flatten()
    }

    pub fn vertices(&self) -> impl Iterator<Item = VertexId> {
        self.corners().map(|c| c.vertex)
    }
}

/// The next id each domain will hand out. Saved with the shape so that ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdMarks {
    pub vertex: u64,
    pub edge: u64,
    pub face: u64,
    pub corner: u64,
}

impl Default for IdMarks {
    fn default() -> Self {
        IdMarks { vertex: 1, edge: 1, face: 1, corner: 1 }
    }
}

/// A polygon mesh with persistent component ids.
///
/// - Element arrays are sorted by id. New ids are larger than any id ever used, so order is stable
///   and deleting never renumbers.
/// - There is at most one edge between two vertices.
/// - Arrays are copy-on-write: cloning is cheap, and moving vertices of a clone copies only the
///   vertex array. Undo and interactive previews rely on this.
#[derive(Clone, Debug, Default)]
pub struct PolyMesh {
    vertices: Arc<Vec<Vertex>>,
    edges: Arc<Vec<Edge>>,
    faces: Arc<Vec<Face>>,
    edge_index: Arc<HashMap<[VertexId; 2], EdgeId>>,
    marks: IdMarks,
    adjacency: OnceLock<Arc<Adjacency>>,
    bounds: OnceLock<Aabb>,
}

impl PartialEq for PolyMesh {
    fn eq(&self, o: &Self) -> bool {
        /// Copies that still share an array need not be compared.
        fn same<T: PartialEq>(a: &Arc<Vec<T>>, b: &Arc<Vec<T>>) -> bool {
            Arc::ptr_eq(a, b) || a == b
        }
        self.marks == o.marks && same(&self.vertices, &o.vertices) && same(&self.edges, &o.edges) && same(&self.faces, &o.faces)
    }
}

fn key(a: VertexId, b: VertexId) -> [VertexId; 2] {
    if a < b { [a, b] } else { [b, a] }
}

macro_rules! lookup {
    ($array:expr, $id:expr) => {{
        let array = &$array;
        // Dense ids hit directly.
        let guess = ($id.0 as usize).wrapping_sub(1);
        if array.get(guess).is_some_and(|e| e.id == $id) { Some(guess) } else { array.binary_search_by_key(&$id, |e| e.id).ok() }
    }};
}

impl PolyMesh {
    pub fn new() -> Self {
        Self::default()
    }

    /// Polygons over a position list, counter-clockwise from outside. Ids are dense, in input order.
    pub fn from_polygons(positions: &[DVec3], polygons: &[Vec<usize>]) -> Result<Self, TopoError> {
        let mut m = Self::new();
        let ids: Vec<VertexId> = positions.iter().map(|p| m.add_vertex(*p)).collect();
        let mut loop_ids = Vec::new();
        for poly in polygons {
            loop_ids.clear();
            for &i in poly {
                loop_ids.push(*ids.get(i).ok_or_else(|| TopoError::Inconsistent(format!("vertex index {i} out of range")))?);
            }
            m.add_face(&loop_ids)?;
        }
        Ok(m)
    }

    /// Rebuilds a mesh from stored records (any order), then runs [`PolyMesh::check`]. `marks` are
    /// raised when they are below the ids present.
    pub fn from_parts(
        mut vertices: Vec<Vertex>,
        mut edges: Vec<Edge>,
        mut faces: Vec<Face>,
        marks: IdMarks,
    ) -> Result<Self, TopoError> {
        vertices.sort_by_key(|v| v.id);
        edges.sort_by_key(|e| e.id);
        faces.sort_by_key(|f| f.id);
        let top = |last: Option<u64>, mark: u64| mark.max(last.unwrap_or(0).saturating_add(1));
        let marks = IdMarks {
            vertex: top(vertices.last().map(|v| v.id.0), marks.vertex),
            edge: top(edges.last().map(|e| e.id.0), marks.edge),
            face: top(faces.last().map(|f| f.id.0), marks.face),
            corner: top(faces.iter().flat_map(Face::corners).map(|c| c.id.0).max(), marks.corner),
        };
        let edge_index: HashMap<_, _> = edges.iter().map(|e| (e.v, e.id)).collect();
        if edge_index.len() != edges.len() {
            return Err(TopoError::Inconsistent("two edges join the same vertices".into()));
        }
        let m = PolyMesh {
            vertices: Arc::new(vertices),
            edges: Arc::new(edges),
            faces: Arc::new(faces),
            edge_index: Arc::new(edge_index),
            marks,
            adjacency: OnceLock::new(),
            bounds: OnceLock::new(),
        };
        m.check()?;
        Ok(m)
    }

    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }
    pub fn faces(&self) -> &[Face] {
        &self.faces
    }
    pub fn marks(&self) -> IdMarks {
        self.marks
    }
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn vertex(&self, id: VertexId) -> Option<&Vertex> {
        lookup!(self.vertices, id).map(|i| &self.vertices[i])
    }
    pub fn edge(&self, id: EdgeId) -> Option<&Edge> {
        lookup!(self.edges, id).map(|i| &self.edges[i])
    }
    pub fn face(&self, id: FaceId) -> Option<&Face> {
        lookup!(self.faces, id).map(|i| &self.faces[i])
    }
    pub fn position(&self, id: VertexId) -> Option<DVec3> {
        self.vertex(id).map(|v| v.position)
    }
    pub fn edge_between(&self, a: VertexId, b: VertexId) -> Option<EdgeId> {
        self.edge_index.get(&key(a, b)).copied()
    }

    pub fn contains(&self, c: ComponentId) -> bool {
        match c {
            ComponentId::Vertex(id) => self.vertex(id).is_some(),
            ComponentId::Edge(id) => self.edge(id).is_some(),
            ComponentId::Face(id) => self.face(id).is_some(),
        }
    }

    pub fn component_ids(&self, kind: ComponentKind) -> Vec<ComponentId> {
        match kind {
            ComponentKind::Vertex => self.vertices.iter().map(|v| v.id.into()).collect(),
            ComponentKind::Edge => self.edges.iter().map(|e| e.id.into()).collect(),
            ComponentKind::Face => self.faces.iter().map(|f| f.id.into()).collect(),
        }
    }

    /// Error for the first id that is not in the mesh.
    pub fn require(&self, components: impl IntoIterator<Item = ComponentId>) -> Result<(), TopoError> {
        components.into_iter().try_for_each(|c| if self.contains(c) { Ok(()) } else { Err(TopoError::Missing(c)) })
    }

    /// Cached until a vertex moves, comes or goes.
    pub fn bounds(&self) -> Aabb {
        *self.bounds.get_or_init(|| Aabb::from_points(self.vertices.iter().map(|v| v.position)))
    }

    /// About how much memory the mesh takes, without what is derived from it.
    pub fn bytes(&self) -> u64 {
        self.bytes_beyond(&Self::default())
    }

    /// The same without the arrays that it shares with `other`.
    pub fn bytes_beyond(&self, other: &Self) -> u64 {
        // An entry of the index with its share of empty places; a face with the lists of its corners.
        const INDEXED: usize = 48;
        const FACE: usize = size_of::<Face>() + size_of::<Vec<Corner>>() + 32;
        let mut n = 0;
        if !Arc::ptr_eq(&self.vertices, &other.vertices) {
            n += self.vertices.len() * size_of::<Vertex>();
        }
        if !Arc::ptr_eq(&self.edges, &other.edges) {
            n += self.edges.len() * size_of::<Edge>();
        }
        if !Arc::ptr_eq(&self.edge_index, &other.edge_index) {
            n += self.edge_index.len() * INDEXED;
        }
        if !Arc::ptr_eq(&self.faces, &other.faces) {
            // Every corner starts one edge, and most edges have two.
            n += self.faces.len() * FACE + self.edges.len() * 2 * size_of::<Corner>();
        }
        n as u64
    }

    /// Outer-loop positions of a face, in order.
    pub fn face_positions(&self, face: &Face) -> Vec<DVec3> {
        face.outer().iter().map(|c| self.position(c.vertex).unwrap_or(DVec3::ZERO)).collect()
    }

    /// Newell normal scaled by the face area (holes subtract). Zero for a degenerate face.
    pub fn face_area_vector(&self, face: &Face) -> DVec3 {
        let mut n = DVec3::ZERO;
        for l in &face.loops {
            let p = |i: usize| self.position(l[i % l.len()].vertex).unwrap_or(DVec3::ZERO);
            let o = p(0);
            for i in 1..l.len().saturating_sub(1) {
                n += (p(i) - o).cross(p(i + 1) - o);
            }
        }
        n * 0.5
    }

    pub fn face_normal(&self, face: &Face) -> DVec3 {
        self.face_area_vector(face).normalize_or_zero()
    }

    /// Mean of the outer corners.
    pub fn face_center(&self, face: &Face) -> DVec3 {
        let p = self.face_positions(face);
        p.iter().sum::<DVec3>() / p.len().max(1) as f64
    }

    /// Cached until the topology changes; moving vertices keeps it.
    pub fn adjacency(&self) -> Arc<Adjacency> {
        self.adjacency.get_or_init(|| Arc::new(Adjacency::build(self))).clone()
    }

    fn topology_changed(&mut self) {
        self.adjacency = OnceLock::new();
        self.bounds = OnceLock::new();
    }

    pub fn add_vertex(&mut self, position: DVec3) -> VertexId {
        let id = VertexId(self.marks.vertex);
        self.marks.vertex += 1;
        Arc::make_mut(&mut self.vertices).push(Vertex { id, position });
        self.topology_changed();
        id
    }

    pub fn set_position(&mut self, id: VertexId, position: DVec3) -> Result<(), TopoError> {
        let i = lookup!(self.vertices, id).ok_or(TopoError::Missing(id.into()))?;
        Arc::make_mut(&mut self.vertices)[i].position = position;
        self.bounds = OnceLock::new();
        Ok(())
    }

    /// Applies `m` to every vertex. A reflection also reverses every face, so the outside stays out.
    pub fn transform(&mut self, m: &DAffine3) {
        self.bounds = OnceLock::new();
        for v in Arc::make_mut(&mut self.vertices) {
            v.position = m.transform_point3(v.position);
        }
        if m.matrix3.determinant() < 0.0 {
            let ids: Vec<FaceId> = self.faces.iter().map(|f| f.id).collect();
            for id in ids {
                let _ = self.flip_face(id);
            }
        }
    }

    /// The edge between two vertices, created soft when there is none.
    pub fn ensure_edge(&mut self, a: VertexId, b: VertexId) -> Result<EdgeId, TopoError> {
        if a == b {
            return Err(TopoError::RepeatedVertex(a));
        }
        self.require([a.into(), b.into()])?;
        if let Some(id) = self.edge_between(a, b) {
            return Ok(id);
        }
        let id = EdgeId(self.marks.edge);
        self.marks.edge += 1;
        Arc::make_mut(&mut self.edges).push(Edge { id, v: key(a, b), hard: false });
        Arc::make_mut(&mut self.edge_index).insert(key(a, b), id);
        self.topology_changed();
        Ok(id)
    }

    /// Adds a face over existing vertices, reusing the edges that exist.
    pub fn add_face(&mut self, vertices: &[VertexId]) -> Result<FaceId, TopoError> {
        let corners: Vec<_> = vertices.iter().map(|v| (*v, None)).collect();
        self.add_face_with(&corners, 0)
    }

    pub fn add_face_with(&mut self, corners: &[(VertexId, Option<DVec2>)], material: u32) -> Result<FaceId, TopoError> {
        if corners.len() < 3 {
            return Err(TopoError::TooFewCorners(corners.len()));
        }
        for (i, (v, _)) in corners.iter().enumerate() {
            if self.vertex(*v).is_none() {
                return Err(TopoError::Missing((*v).into()));
            }
            if corners[..i].iter().any(|(w, _)| w == v) {
                return Err(TopoError::RepeatedVertex(*v));
            }
        }
        let mut outer = Vec::with_capacity(corners.len());
        for (i, (vertex, uv)) in corners.iter().enumerate() {
            let edge = self.ensure_edge(*vertex, corners[(i + 1) % corners.len()].0)?;
            outer.push(Corner { id: CornerId(self.marks.corner), vertex: *vertex, edge, uv: *uv });
            self.marks.corner += 1;
        }
        let id = FaceId(self.marks.face);
        self.marks.face += 1;
        Arc::make_mut(&mut self.faces).push(Face { id, loops: vec![outer], material });
        self.topology_changed();
        Ok(id)
    }

    /// Replaces the outer loop of an existing face, keeping its id and material. Corners whose
    /// vertex was already in the face keep their id; a `None` uv keeps the old uv of such a corner.
    pub fn set_face_loop(&mut self, id: FaceId, corners: &[(VertexId, Option<DVec2>)]) -> Result<(), TopoError> {
        let i = lookup!(self.faces, id).ok_or(TopoError::Missing(id.into()))?;
        if self.faces[i].loops.len() != 1 {
            return Err(TopoError::HasHoles(id));
        }
        // Build through add_face_with for its checks, then move the loop over.
        let new = self.add_face_with(corners, 0)?;
        let faces = Arc::make_mut(&mut self.faces);
        let mut outer = match faces.pop() {
            Some(f) if f.id == new => f.loops.into_iter().next().unwrap_or_default(),
            _ => return Err(TopoError::Inconsistent("face list out of order".into())),
        };
        self.marks.face -= 1;
        for c in &mut outer {
            if let Some(old) = faces[i].loops[0].iter().find(|o| o.vertex == c.vertex) {
                c.id = old.id;
                c.uv = c.uv.or(old.uv);
            }
        }
        faces[i].loops[0] = outer;
        self.topology_changed();
        Ok(())
    }

    /// Removes the face only. Its edges and vertices stay; see [`PolyMesh::remove_unused`].
    pub fn remove_face(&mut self, id: FaceId) -> Result<Face, TopoError> {
        let i = lookup!(self.faces, id).ok_or(TopoError::Missing(id.into()))?;
        let face = Arc::make_mut(&mut self.faces).remove(i);
        self.topology_changed();
        Ok(face)
    }

    /// Removes many faces in one pass.
    pub fn remove_faces(&mut self, remove: impl Fn(&Face) -> bool) {
        Arc::make_mut(&mut self.faces).retain(|f| !remove(f));
        self.topology_changed();
    }

    /// Drops edges without a face and then vertices without an edge, limited to those `candidate`
    /// accepts, so loose geometry that was there before an edit can be kept.
    pub fn remove_unused(&mut self, candidate: impl Fn(ComponentId) -> bool) {
        let mut used = vec![false; self.edges.len()];
        for c in self.faces.iter().flat_map(Face::corners) {
            if let Some(i) = lookup!(self.edges, c.edge) {
                used[i] = true;
            }
        }
        let drop: Vec<bool> = self.edges.iter().zip(&used).map(|(e, used)| !used && candidate(e.id.into())).collect();
        if drop.contains(&true) {
            let index = Arc::make_mut(&mut self.edge_index);
            let mut gone = drop.iter();
            Arc::make_mut(&mut self.edges).retain(|e| {
                let keep = gone.next() != Some(&true);
                if !keep {
                    index.remove(&e.v);
                }
                keep
            });
        }
        let mut used = vec![false; self.vertices.len()];
        for v in self.edges.iter().flat_map(|e| e.v) {
            if let Some(i) = lookup!(self.vertices, v) {
                used[i] = true;
            }
        }
        let drop: Vec<bool> = self.vertices.iter().zip(&used).map(|(v, used)| !used && candidate(v.id.into())).collect();
        if drop.contains(&true) {
            let mut gone = drop.iter();
            Arc::make_mut(&mut self.vertices).retain(|_| gone.next() != Some(&true));
        }
        self.topology_changed();
    }

    /// Reverses the winding. Corner ids and uvs stay with their vertices.
    pub fn flip_face(&mut self, id: FaceId) -> Result<(), TopoError> {
        let i = lookup!(self.faces, id).ok_or(TopoError::Missing(id.into()))?;
        for l in &mut Arc::make_mut(&mut self.faces)[i].loops {
            let edges: Vec<EdgeId> = l.iter().map(|c| c.edge).collect();
            l.reverse();
            let n = l.len();
            for (k, c) in l.iter_mut().enumerate() {
                // New corner k is old corner n-1-k; its outgoing edge is the old incoming one.
                c.edge = edges[(2 * n - 2 - k) % n];
            }
        }
        self.topology_changed();
        Ok(())
    }

    pub fn set_hard(&mut self, id: EdgeId, hard: bool) -> Result<(), TopoError> {
        let i = lookup!(self.edges, id).ok_or(TopoError::Missing(id.into()))?;
        Arc::make_mut(&mut self.edges)[i].hard = hard;
        Ok(())
    }

    pub fn set_material(&mut self, id: FaceId, material: u32) -> Result<(), TopoError> {
        let i = lookup!(self.faces, id).ok_or(TopoError::Missing(id.into()))?;
        Arc::make_mut(&mut self.faces)[i].material = material;
        Ok(())
    }

    pub fn set_uv(&mut self, face: FaceId, corner: CornerId, uv: Option<DVec2>) -> Result<(), TopoError> {
        let i = lookup!(self.faces, face).ok_or(TopoError::Missing(face.into()))?;
        let c = Arc::make_mut(&mut self.faces)[i].loops.iter_mut().flatten().find(|c| c.id == corner);
        c.ok_or_else(|| TopoError::Inconsistent(format!("corner {corner} is not in face {face}")))?.uv = uv;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn quad_pair() -> PolyMesh {
        let p = [(0., 0.), (1., 0.), (1., 1.), (0., 1.), (2., 0.), (2., 1.)].map(|(x, y)| DVec3::new(x, y, 0.0));
        PolyMesh::from_polygons(&p, &[vec![0, 1, 2, 3], vec![1, 4, 5, 2]]).unwrap()
    }

    #[test]
    fn faces_share_edges_and_ids_are_never_reused() {
        let mut m = quad_pair();
        assert_eq!((m.vertices().len(), m.edges().len(), m.faces().len()), (6, 7, 2));
        m.remove_face(FaceId(2)).unwrap();
        m.remove_unused(|_| true);
        assert_eq!((m.vertices().len(), m.edges().len()), (4, 4));
        assert_eq!(m.add_vertex(DVec3::ZERO), VertexId(7));
        m.remove_unused(|_| true);
        let f = m.add_face(&[VertexId(3), VertexId(2), VertexId(1)]).unwrap();
        assert_eq!(f, FaceId(3));
        m.check().unwrap();
        assert!(m.edge_between(VertexId(2), VertexId(5)).is_none());
    }

    #[test]
    fn flipping_keeps_the_structure_valid() {
        let mut m = quad_pair();
        let before = m.face_normal(&m.faces()[0]);
        m.flip_face(FaceId(1)).unwrap();
        m.check().unwrap();
        assert_eq!(m.face_normal(&m.faces()[0]), -before);
        m.flip_face(FaceId(1)).unwrap();
        assert_eq!(m.face_normal(&m.faces()[0]), before);
        m.transform(&DAffine3::from_scale(DVec3::new(-1.0, 1.0, 1.0)));
        m.check().unwrap();
        assert_eq!(m.face_normal(&m.faces()[1]), DVec3::Z);
    }

    #[test]
    fn moving_vertices_of_a_clone_shares_the_topology() {
        let a = quad_pair();
        let adj = a.adjacency();
        let mut b = a.clone();
        b.set_position(VertexId(1), DVec3::ONE).unwrap();
        assert!(Arc::ptr_eq(&a.faces, &b.faces) && Arc::ptr_eq(&adj, &b.adjacency()));
        assert_eq!(a.position(VertexId(1)), Some(DVec3::ZERO));
    }

    #[test]
    fn bad_faces_are_rejected() {
        let mut m = quad_pair();
        let v = VertexId;
        assert_eq!(m.add_face(&[v(1), v(2)]), Err(TopoError::TooFewCorners(2)));
        assert_eq!(m.add_face(&[v(1), v(2), v(1)]), Err(TopoError::RepeatedVertex(v(1))));
        assert_eq!(m.add_face(&[v(1), v(2), v(99)]), Err(TopoError::Missing(v(99).into())));
        m.check().unwrap();
    }

    #[test]
    fn relooping_a_face_keeps_its_identity() {
        let mut m = quad_pair();
        let corner = m.faces()[0].outer()[0].id;
        let mid = m.add_vertex(DVec3::new(0.5, 0.0, 0.0));
        let ring: Vec<_> = [VertexId(1), mid, VertexId(2), VertexId(3), VertexId(4)].map(|v| (v, None)).into();
        m.set_face_loop(FaceId(1), &ring).unwrap();
        m.remove_unused(|_| true);
        m.check().unwrap();
        assert_eq!(m.faces()[0].outer().len(), 5);
        assert_eq!(m.faces()[0].outer()[0].id, corner);
        assert_eq!(m.marks().face, 3);
    }
}
