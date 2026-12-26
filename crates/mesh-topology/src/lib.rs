//! The editable polygon mesh: stable component ids, face corners, adjacency, selection walkers,
//! validation. No knowledge of scenes, commands or rendering.

mod adjacency;
mod mesh;
mod rim;
mod row;
mod triangulate;
mod validate;
mod walk;

pub use adjacency::{Adjacency, EdgeUse};
pub use mesh::{Corner, Edge, Face, IdMarks, PolyMesh, Vertex};
pub use rim::rim;
pub use row::{Span, face_loops, grow_row, row_between, row_seeds, shrink_row, vertex_loops};
pub use triangulate::triangulate_face;
pub use validate::{Issue, IssueKind, MeshStats};
pub use walk::{
    Convert, EdgePath, Ring, Walk, boundary_edges, convert, edge_loop, edge_path, edge_ring, grow, perimeter_edges, ring_quads,
    shell_faces, shortest_path, shrink, support, vertices_of,
};

use mesh_core::{ComponentId, EdgeId, FaceId, VertexId};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Error)]
pub enum TopoError {
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    #[error("{0} is not in this mesh")]
    Missing(ComponentId),
    #[error("a face needs at least three corners, got {0}")]
    TooFewCorners(usize),
    #[error("vertex {0} is used twice in one face")]
    RepeatedVertex(VertexId),
    #[error("vertex {0} is still used by an edge")]
    VertexInUse(VertexId),
    #[error("edge {0} is still used by a face")]
    EdgeInUse(EdgeId),
    #[error("face {0} has inner loops, which this operation does not support")]
    HasHoles(FaceId),
    #[error("not finite: {0}")]
    NotFinite(String),
    #[error("inconsistent mesh: {0}")]
    Inconsistent(String),
    #[error("{0}")]
    NoResult(String),
}
