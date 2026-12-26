use crate::OpError;
use mesh_core::DAffine3;
use mesh_topology::PolyMesh;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanKind {
    Union,
    Difference,
    Intersection,
}

/// `a` op `b`, with `b_to_a` carrying the second operand into the space of the first. Both must be
/// closed. The boundary for a later solid kernel; there is none in this build.
pub fn boolean(a: &PolyMesh, b: &PolyMesh, b_to_a: &DAffine3, kind: BooleanKind) -> Result<PolyMesh, OpError> {
    let _ = (a, b, b_to_a, kind);
    Err(OpError::NotImplemented("Boolean"))
}
