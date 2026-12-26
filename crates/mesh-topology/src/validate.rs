use crate::{PolyMesh, TopoError, triangulate_face};
use mesh_core::{ComponentId, DVec3, FaceId, VertexId};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    NotFinite,
    IsolatedVertex,
    /// An edge no face uses.
    LooseEdge,
    ZeroLengthEdge,
    ZeroAreaFace,
    OpenBorder,
    /// More than two faces on one edge.
    NonManifoldEdge,
    /// Two faces walk a shared edge in the same direction.
    InconsistentWinding,
    /// The faces around a vertex form more than one fan.
    BowtieVertex,
    /// Two faces over the same vertices, back to back or stacked.
    DuplicateFace,
}

/// A located finding. Reports a state; it does not say the mesh is unusable (a sheet has borders).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub component: ComponentId,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MeshStats {
    pub vertices: usize,
    pub edges: usize,
    pub faces: usize,
    pub corners: usize,
    pub triangles: usize,
    pub shells: usize,
    pub border_edges: usize,
    /// V - E + F.
    pub euler: i64,
    /// Every edge has exactly two opposite uses.
    pub closed: bool,
    /// Cubic metres, positive for outward winding. Meaningful only when `closed`.
    pub signed_volume: f64,
    pub area: f64,
}

/// Strictly increasing and never 0.
fn ascending(mut ids: impl Iterator<Item = u64>) -> bool {
    let mut last = 0;
    ids.all(|id| std::mem::replace(&mut last, id) < id)
}

impl PolyMesh {
    /// Structural invariants that must hold after every operation. This is not a geometry check.
    pub fn check(&self) -> Result<(), TopoError> {
        let bad = |m: String| Err(TopoError::Inconsistent(m));
        if !ascending(self.vertices().iter().map(|v| v.id.0))
            || !ascending(self.edges().iter().map(|e| e.id.0))
            || !ascending(self.faces().iter().map(|f| f.id.0))
        {
            return bad("ids are zero, repeated or out of order".into());
        }
        let marks = self.marks();
        let over = |last: Option<u64>, mark: u64| last.is_some_and(|l| l >= mark);
        if over(self.vertices().last().map(|v| v.id.0), marks.vertex)
            || over(self.edges().last().map(|e| e.id.0), marks.edge)
            || over(self.faces().last().map(|f| f.id.0), marks.face)
        {
            return bad("an id is above the allocator mark".into());
        }
        for v in self.vertices() {
            if !v.position.is_finite() {
                return Err(TopoError::NotFinite(format!("vertex {}", v.id)));
            }
        }
        for e in self.edges() {
            self.require(e.v.map(ComponentId::from))?;
            if e.v[0] >= e.v[1] {
                return bad(format!("edge {} endpoints are not in id order", e.id));
            }
            if self.edge_between(e.v[0], e.v[1]) != Some(e.id) {
                return bad(format!("edge {} is missing from the endpoint index", e.id));
            }
        }
        let mut corners = HashSet::new();
        for f in self.faces() {
            if f.loops.is_empty() {
                return bad(format!("face {} has no loop", f.id));
            }
            for l in &f.loops {
                if l.len() < 3 {
                    return Err(TopoError::TooFewCorners(l.len()));
                }
                let mut seen = HashSet::new();
                for (i, c) in l.iter().enumerate() {
                    let next = l[(i + 1) % l.len()].vertex;
                    let edge = self.edge(c.edge).ok_or(TopoError::Missing(c.edge.into()))?;
                    if !(edge.v == [c.vertex, next] || edge.v == [next, c.vertex]) {
                        return bad(format!("corner {} of face {} does not match its edge", c.id, f.id));
                    }
                    if !seen.insert(c.vertex) {
                        return Err(TopoError::RepeatedVertex(c.vertex));
                    }
                    if c.id.0 == 0 || c.id.0 >= marks.corner || !corners.insert(c.id) {
                        return bad(format!("corner id {} is zero, repeated or above the mark", c.id));
                    }
                }
            }
        }
        Ok(())
    }

    /// Local and topological findings. Self-intersection and wall thickness are not examined.
    pub fn validate(&self) -> Vec<Issue> {
        let adj = self.adjacency();
        let mut out = Vec::new();
        let mut push = |kind, component, message: String| out.push(Issue { kind, component, message });
        for v in self.vertices() {
            if !v.position.is_finite() {
                push(IssueKind::NotFinite, v.id.into(), format!("vertex {} is not finite", v.id));
            }
            if adj.vertex_edges(v.id).is_empty() {
                push(IssueKind::IsolatedVertex, v.id.into(), format!("vertex {} is not used", v.id));
            } else if self.vertex_fans(v.id).len() > 1 {
                push(IssueKind::BowtieVertex, v.id.into(), format!("vertex {} joins separate fans", v.id));
            }
        }
        for e in self.edges() {
            let uses = adj.edge_uses(e.id);
            let id = e.id.into();
            match uses {
                [] => push(IssueKind::LooseEdge, id, format!("edge {} has no face", e.id)),
                [_] => push(IssueKind::OpenBorder, id, format!("edge {} is open", e.id)),
                [a, b] if a.forward == b.forward => {
                    push(IssueKind::InconsistentWinding, id, format!("faces {} and {} disagree on winding", a.face, b.face));
                }
                [_, _] => {}
                more => push(IssueKind::NonManifoldEdge, id, format!("edge {} has {} faces", e.id, more.len())),
            }
            if self.position(e.v[0]) == self.position(e.v[1]) {
                push(IssueKind::ZeroLengthEdge, id, format!("edge {} has no length", e.id));
            }
        }
        let mut outlines: HashMap<Vec<VertexId>, FaceId> = HashMap::new();
        for f in self.faces() {
            let mut outline: Vec<VertexId> = f.vertices().collect();
            outline.sort();
            if let Some(first) = outlines.insert(outline, f.id) {
                push(IssueKind::DuplicateFace, f.id.into(), format!("faces {first} and {} have the same vertices", f.id));
            }
            let longest = self.face_positions(f).windows(2).map(|w| w[0].distance_squared(w[1])).fold(0.0, f64::max);
            if self.face_area_vector(f).length() <= 1e-12 * longest {
                push(IssueKind::ZeroAreaFace, f.id.into(), format!("face {} has no area", f.id));
            }
        }
        out
    }

    /// The faces around a vertex in groups that are connected through edges at that vertex. More
    /// than one group is a bow-tie.
    pub fn vertex_fans(&self, v: VertexId) -> Vec<Vec<FaceId>> {
        let adj = self.adjacency();
        let faces = adj.vertex_faces(v);
        let mut groups = Groups::new(faces.iter().copied());
        for e in adj.vertex_edges(v) {
            for w in adj.edge_uses(*e).windows(2) {
                groups.join(w[0].face, w[1].face);
            }
        }
        let mut out: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
        for f in faces {
            out.entry(groups.root(*f)).or_default().push(*f);
        }
        out.into_values().collect()
    }

    pub fn stats(&self) -> MeshStats {
        let adj = self.adjacency();
        let mut groups = Groups::new(self.faces().iter().map(|f| f.id));
        let mut border_edges = 0;
        let mut closed = !self.faces().is_empty();
        for e in self.edges() {
            let uses = adj.edge_uses(e.id);
            border_edges += usize::from(uses.len() == 1);
            closed &= matches!(uses, [a, b] if a.forward != b.forward);
            for w in uses.windows(2) {
                groups.join(w[0].face, w[1].face);
            }
        }
        let origin = self.bounds().center();
        let (mut volume, mut area, mut triangles, mut corners) = (0.0, 0.0, 0, 0);
        for f in self.faces() {
            let ring: Vec<DVec3> = f.corners().map(|c| self.position(c.vertex).unwrap_or(DVec3::ZERO) - origin).collect();
            corners += ring.len();
            for [a, b, c] in triangulate_face(self, f).into_iter().map(|t| t.map(|i| ring[i])) {
                triangles += 1;
                volume += a.dot(b.cross(c)) / 6.0;
                area += (b - a).cross(c - a).length() * 0.5;
            }
        }
        let (v, e, f) = (self.vertices().len(), self.edges().len(), self.faces().len());
        MeshStats {
            vertices: v,
            edges: e,
            faces: f,
            corners,
            triangles,
            shells: groups.count(),
            border_edges,
            euler: v as i64 - e as i64 + f as i64,
            closed,
            signed_volume: volume,
            area,
        }
    }
}

/// Union-find over faces.
struct Groups {
    parent: HashMap<FaceId, FaceId>,
}

impl Groups {
    fn new(faces: impl Iterator<Item = FaceId>) -> Self {
        Groups { parent: faces.map(|f| (f, f)).collect() }
    }
    fn root(&mut self, mut f: FaceId) -> FaceId {
        while let Some(&p) = self.parent.get(&f) {
            if p == f {
                break;
            }
            let up = self.parent.get(&p).copied().unwrap_or(p);
            self.parent.insert(f, up);
            f = up;
        }
        f
    }
    fn join(&mut self, a: FaceId, b: FaceId) {
        let (a, b) = (self.root(a), self.root(b));
        self.parent.insert(a.max(b), a.min(b));
    }
    fn count(&self) -> usize {
        self.parent.iter().filter(|(f, p)| f == p).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tetra() -> PolyMesh {
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z];
        PolyMesh::from_polygons(&p, &[vec![0, 2, 1], vec![0, 1, 3], vec![0, 3, 2], vec![1, 2, 3]]).unwrap()
    }

    #[test]
    fn closed_solid_has_no_findings() {
        let m = tetra();
        assert_eq!(m.validate(), vec![]);
        let s = m.stats();
        assert!(s.closed && s.euler == 2 && s.shells == 1 && s.triangles == 4 && s.corners == 12);
        assert!((s.signed_volume - 1.0 / 6.0).abs() < 1e-15);
    }

    #[test]
    fn defects_are_located() {
        let mut m = tetra();
        m.flip_face(FaceId(4)).unwrap();
        assert_eq!(m.validate().iter().filter(|i| i.kind == IssueKind::InconsistentWinding).count(), 3);
        assert!(!m.stats().closed);
        m.remove_face(FaceId(4)).unwrap();
        assert_eq!(m.validate().iter().filter(|i| i.kind == IssueKind::OpenBorder).count(), 3);

        // Two triangles that touch in one point.
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y, -DVec3::X, -DVec3::Y];
        let bow = PolyMesh::from_polygons(&p, &[vec![0, 1, 2], vec![0, 3, 4]]).unwrap();
        let found: Vec<_> = bow.validate().into_iter().filter(|i| i.kind == IssueKind::BowtieVertex).collect();
        assert_eq!(found[0].component, ComponentId::Vertex(VertexId(1)));
        assert_eq!(bow.stats().shells, 2);

        let pillow = PolyMesh::from_polygons(&p, &[vec![0, 1, 2], vec![2, 1, 0]]).unwrap();
        assert!(pillow.stats().closed);
        assert_eq!(pillow.validate().iter().map(|i| i.kind).collect::<Vec<_>>(), {
            let loose = IssueKind::IsolatedVertex;
            [loose, loose, IssueKind::DuplicateFace]
        });
    }
}
