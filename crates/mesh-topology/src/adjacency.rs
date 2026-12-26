use crate::PolyMesh;
use mesh_core::{CornerId, EdgeId, FaceId, VertexId};

/// One face corner whose outgoing edge is the edge asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeUse {
    pub face: FaceId,
    pub corner: CornerId,
    /// The face walks the edge from its lower to its higher vertex id.
    pub forward: bool,
}

/// Read-only incidence of one topology. Lists are in face or edge id order.
#[derive(Clone, Debug, Default)]
pub struct Adjacency {
    edge_uses: Lists<EdgeUse>,
    vertex_edges: Lists<EdgeId>,
    vertex_faces: Lists<FaceId>,
}

/// One list per element, packed into a single array. Elements are found by their sorted ids.
#[derive(Clone, Debug)]
struct Lists<T> {
    ids: Vec<u64>,
    /// `items[start[i]..start[i + 1]]` belongs to `ids[i]`.
    start: Vec<usize>,
    items: Vec<T>,
}

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Lists { ids: Vec::new(), start: vec![0], items: Vec::new() }
    }
}

impl<T: Copy> Lists<T> {
    /// `visit` calls back with every (id, item), in the order wanted within each list, and does the
    /// same each time.
    fn new(ids: Vec<u64>, blank: T, visit: impl Fn(&mut dyn FnMut(u64, T))) -> Self {
        let mut start = vec![0; ids.len() + 1];
        visit(&mut |id, _| {
            if let Some(i) = find(&ids, id) {
                start[i + 1] += 1;
            }
        });
        for i in 1..start.len() {
            start[i] += start[i - 1];
        }
        let mut next = start.clone();
        let mut items = vec![blank; start[ids.len()]];
        visit(&mut |id, item| {
            if let Some(i) = find(&ids, id) {
                items[next[i]] = item;
                next[i] += 1;
            }
        });
        Lists { ids, start, items }
    }

    fn get(&self, id: u64) -> &[T] {
        find(&self.ids, id).map_or(&[], |i| &self.items[self.start[i]..self.start[i + 1]])
    }
}

fn find(ids: &[u64], id: u64) -> Option<usize> {
    // Dense ids hit directly.
    let guess = (id as usize).wrapping_sub(1);
    if ids.get(guess) == Some(&id) { Some(guess) } else { ids.binary_search(&id).ok() }
}

impl Adjacency {
    pub(crate) fn build(mesh: &PolyMesh) -> Self {
        let edge_ids: Vec<u64> = mesh.edges().iter().map(|e| e.id.0).collect();
        let vertex_ids: Vec<u64> = mesh.vertices().iter().map(|v| v.id.0).collect();
        let blank = EdgeUse { face: FaceId(0), corner: CornerId(0), forward: false };
        let edge_uses = Lists::new(edge_ids, blank, |add| {
            for f in mesh.faces() {
                for l in &f.loops {
                    for (i, c) in l.iter().enumerate() {
                        // Edges store their lower vertex first.
                        let forward = c.vertex < l[(i + 1) % l.len()].vertex;
                        add(c.edge.0, EdgeUse { face: f.id, corner: c.id, forward });
                    }
                }
            }
        });
        let vertex_edges = Lists::new(vertex_ids.clone(), EdgeId(0), |add| {
            for e in mesh.edges() {
                e.v.iter().for_each(|v| add(v.0, e.id));
            }
        });
        let vertex_faces = Lists::new(vertex_ids, FaceId(0), |add| {
            for f in mesh.faces() {
                for (n, l) in f.loops.iter().enumerate() {
                    for c in l {
                        // A vertex may be on the outline and on a hole; the face counts once.
                        if !f.loops[..n].iter().flatten().any(|o| o.vertex == c.vertex) {
                            add(c.vertex.0, f.id);
                        }
                    }
                }
            }
        });
        Adjacency { edge_uses, vertex_edges, vertex_faces }
    }

    pub fn edge_uses(&self, e: EdgeId) -> &[EdgeUse] {
        self.edge_uses.get(e.0)
    }
    pub fn vertex_edges(&self, v: VertexId) -> &[EdgeId] {
        self.vertex_edges.get(v.0)
    }
    pub fn vertex_faces(&self, v: VertexId) -> &[FaceId] {
        self.vertex_faces.get(v.0)
    }
    pub fn is_border(&self, e: EdgeId) -> bool {
        self.edge_uses(e).len() == 1
    }
}
