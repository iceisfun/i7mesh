//! Geometry operations on [`PolyMesh`].
//!
//! Every operation takes an immutable input mesh and returns a new one, so a drag can re-evaluate
//! from the same start with the total parameter each time. Contract for all of them:
//!
//! - the input is never changed, and on error there is no partial result;
//! - components that survive keep their id; what was replaced is listed in [`IdMap`];
//! - uvs are interpolated inside each source face, materials are inherited;
//! - [`OpOutput::select`] is what should be selected next (new caps after an extrude, so that
//!   repeating the command continues from them);
//! - the result passes `PolyMesh::check` (asserted in debug builds by [`OpOutput::new`]).

mod bevel;
mod boolean;
mod edges;
mod faces;
mod primitives;
mod shape;
mod vertices;
mod watch;
mod work;

pub use bevel::{BevelEdges, bevel_edges};
pub use boolean::{BooleanKind, BooleanOutput, boolean, boolean_watched, not_solid};
pub use edges::{
    BridgeEdges, InsertEdgeLoop, SplitEdges, bridge_edges, collapse_edges, connect, dissolve, extrude_edges, fill_holes,
    insert_edge_loop, set_edge_hardness, slide_edges, split_edges,
};
pub use faces::{
    CutPoint, ExtrudeFaces, InsetFaces, cut_path, detach_faces, extract_faces, extrude_faces, inset_faces, poke_faces,
    quadrangulate_faces, reverse_faces, triangulate_faces,
};
pub use primitives::{Primitive, PrimitiveKind, PrimitiveSource};
pub use shape::{FACE_BYTES, Mirror, cleanup, combine, mirror, separate, subdivide, subdivided_faces};
pub use vertices::{MergeTarget, bevel_vertices, delete_components, merge_to, merge_vertices, transform_vertices};
pub use watch::Watch;

use mesh_core::{ComponentId, EdgeId, FaceId, Support, VertexId};
use mesh_topology::{PolyMesh, TopoError};
use serde::Serialize;
use std::collections::BTreeMap;
use thiserror::Error;

/// Every operation whose availability is reported on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Primitive(PrimitiveKind),
    TransformVertices,
    DeleteComponents,
    MergeVertices,
    MergeTo,
    BevelVertices,
    ExtrudeFaces,
    ExtrudeEdges,
    InsetFaces,
    PokeFaces,
    DetachFaces,
    ExtractFaces,
    ReverseFaces,
    TriangulateFaces,
    QuadrangulateFaces,
    CutPath,
    BevelEdges,
    BridgeEdges,
    FillHoles,
    SplitEdges,
    InsertEdgeLoop,
    Connect,
    CollapseEdges,
    Dissolve,
    SlideEdges,
    EdgeHardness,
    Mirror,
    Combine,
    Separate,
    Subdivide,
    Cleanup,
    Boolean,
}

/// What works in this build. Flip an entry when the operation is done and tested; the commands,
/// menus and shelf follow.
pub const fn support(op: Op) -> Support {
    use Support::Ready;
    match op {
        Op::Primitive(kind) => primitives::support(kind),
        Op::TransformVertices
        | Op::DeleteComponents
        | Op::MergeVertices
        | Op::MergeTo
        | Op::BevelVertices
        | Op::ExtrudeFaces
        | Op::ExtrudeEdges
        | Op::InsetFaces
        | Op::PokeFaces
        | Op::DetachFaces
        | Op::ExtractFaces
        | Op::ReverseFaces
        | Op::TriangulateFaces
        | Op::QuadrangulateFaces
        | Op::CutPath
        | Op::BevelEdges
        | Op::BridgeEdges
        | Op::FillHoles
        | Op::SplitEdges
        | Op::InsertEdgeLoop
        | Op::Connect
        | Op::CollapseEdges
        | Op::Dissolve
        | Op::SlideEdges
        | Op::EdgeHardness
        | Op::Mirror
        | Op::Combine
        | Op::Separate
        | Op::Subdivide
        | Op::Cleanup
        | Op::Boolean => Ready,
    }
}

#[derive(Clone, Debug, PartialEq, Error)]
pub enum OpError {
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    #[error(transparent)]
    Topology(#[from] TopoError),
    #[error("nothing to work on: {0}")]
    EmptyInput(&'static str),
    #[error("{name} {problem}")]
    BadParameter { name: &'static str, problem: String },
    /// The geometry does not allow it. `at` names the offending components so the UI can show them.
    #[error("{message}")]
    Unsupported { message: String, at: Vec<ComponentId> },
    /// By its [`Watch`].
    #[error("cancelled")]
    Cancelled,
}

impl OpError {
    pub fn bad(name: &'static str, problem: impl Into<String>) -> Self {
        OpError::BadParameter { name, problem: problem.into() }
    }
}

/// Where old components went. An id that is absent either survived unchanged (it is in the new
/// mesh) or was deleted (it is not).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdMap {
    pub vertices: BTreeMap<VertexId, Vec<VertexId>>,
    pub edges: BTreeMap<EdgeId, Vec<EdgeId>>,
    pub faces: BTreeMap<FaceId, Vec<FaceId>>,
}

impl IdMap {
    /// The components of `mesh` that `old` became, possibly none.
    pub fn resolve(&self, old: ComponentId, mesh: &PolyMesh) -> Vec<ComponentId> {
        let mapped: Option<Vec<ComponentId>> = match old {
            ComponentId::Vertex(v) => self.vertices.get(&v).map(|n| n.iter().map(|v| (*v).into()).collect()),
            ComponentId::Edge(e) => self.edges.get(&e).map(|n| n.iter().map(|e| (*e).into()).collect()),
            ComponentId::Face(f) => self.faces.get(&f).map(|n| n.iter().map(|f| (*f).into()).collect()),
        };
        mapped.unwrap_or_else(|| vec![old]).into_iter().filter(|c| mesh.contains(*c)).collect()
    }
}

/// Something the user should know about a successful operation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Diagnostic {
    pub message: String,
    pub at: Vec<ComponentId>,
    /// The result needs attention: something broke, or did not happen as asked.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub warning: bool,
}

impl Diagnostic {
    pub fn note(message: impl Into<String>, at: Vec<ComponentId>) -> Self {
        Diagnostic { message: message.into(), at, warning: false }
    }
    pub fn warning(message: impl Into<String>, at: Vec<ComponentId>) -> Self {
        Diagnostic { warning: true, ..Self::note(message, at) }
    }
}

#[derive(Clone, Debug)]
pub struct OpOutput {
    pub mesh: PolyMesh,
    pub map: IdMap,
    pub select: Vec<ComponentId>,
    pub diagnostics: Vec<Diagnostic>,
}

impl OpOutput {
    pub fn new(mesh: PolyMesh, map: IdMap, select: Vec<ComponentId>) -> Self {
        debug_assert_eq!(mesh.check(), Ok(()), "an operation produced an inconsistent mesh");
        debug_assert!(select.iter().all(|c| mesh.contains(*c)), "an operation selected missing components");
        OpOutput { mesh, map, select, diagnostics: Vec::new() }
    }

    #[must_use]
    pub fn with_note(mut self, message: impl Into<String>, at: Vec<ComponentId>) -> Self {
        self.diagnostics.push(Diagnostic::note(message, at));
        self
    }

    #[must_use]
    pub fn with_warning(mut self, message: impl Into<String>, at: Vec<ComponentId>) -> Self {
        self.diagnostics.push(Diagnostic::warning(message, at));
        self
    }
}

pub type OpResult = Result<OpOutput, OpError>;

/// Shared input checks: at least one element, all present.
fn require<T: Copy + Into<ComponentId>>(mesh: &PolyMesh, ids: &[T], what: &'static str) -> Result<(), OpError> {
    if ids.is_empty() {
        return Err(OpError::EmptyInput(what));
    }
    Ok(mesh.require(ids.iter().map(|i| (*i).into()))?)
}
