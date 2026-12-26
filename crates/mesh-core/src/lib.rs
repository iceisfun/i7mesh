//! Shared value types: identifiers, transforms, units, bounds, rays.
//!
//! Conventions used by every crate:
//! - right-handed, Y up, lengths in metres (`f64`), angles in radians unless a name says `deg`;
//! - column vectors, `world(child) = world(parent) * local(child)`;
//! - component ids are scoped by shape and element domain, 0 is never a valid id.

pub mod bounds;
pub mod ids;
pub mod memory;
pub mod ray;
pub mod support;
pub mod transform;
pub mod units;

pub use bounds::Aabb;
pub use glam::{DAffine3, DMat3, DMat4, DQuat, DVec2, DVec3, DVec4, EulerRot};
pub use ids::{ComponentId, ComponentKind, CornerId, DocumentId, EdgeId, FaceId, NodeId, ShapeId, VertexId};
pub use ray::Ray;
pub use support::Support;
pub use transform::{Axis, Transform};
pub use units::{LengthUnit, UnitError, ValueEdit};
