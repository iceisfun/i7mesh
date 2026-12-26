use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! element_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u64);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

element_id!(
    /// Persistent vertex id, scoped by shape.
    VertexId
);
element_id!(
    /// Persistent edge id, scoped by shape.
    EdgeId
);
element_id!(
    /// Persistent face id, scoped by shape.
    FaceId
);
element_id!(
    /// Persistent face-corner id, scoped by shape.
    CornerId
);

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);
        impl $name {
            #[allow(clippy::new_without_default, reason = "a random id is not a default value")]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

uuid_id!(
    /// One working document.
    DocumentId
);
uuid_id!(
    /// One occurrence in the scene hierarchy.
    NodeId
);
uuid_id!(
    /// One shared shape definition. Element ids are scoped by it.
    ShapeId
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Vertex,
    Edge,
    Face,
}

impl ComponentKind {
    pub const ALL: [ComponentKind; 3] = [ComponentKind::Vertex, ComponentKind::Edge, ComponentKind::Face];

    pub const fn label(self) -> &'static str {
        match self {
            ComponentKind::Vertex => "vertex",
            ComponentKind::Edge => "edge",
            ComponentKind::Face => "face",
        }
    }

    /// With the count, for messages: "1 vertex", "3 vertices".
    pub fn count_label(self, n: usize) -> String {
        let plural = match self {
            ComponentKind::Vertex => "vertices",
            ComponentKind::Edge => "edges",
            ComponentKind::Face => "faces",
        };
        format!("{n} {}", if n == 1 { self.label() } else { plural })
    }
}

/// A vertex, edge or face of one shape. Serialises as `{"vertex": 12}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentId {
    Vertex(VertexId),
    Edge(EdgeId),
    Face(FaceId),
}

impl ComponentId {
    pub const fn kind(self) -> ComponentKind {
        match self {
            ComponentId::Vertex(_) => ComponentKind::Vertex,
            ComponentId::Edge(_) => ComponentKind::Edge,
            ComponentId::Face(_) => ComponentKind::Face,
        }
    }

    pub const fn raw(self) -> u64 {
        match self {
            ComponentId::Vertex(VertexId(n)) | ComponentId::Edge(EdgeId(n)) | ComponentId::Face(FaceId(n)) => n,
        }
    }

    pub const fn from_raw(kind: ComponentKind, id: u64) -> Self {
        match kind {
            ComponentKind::Vertex => ComponentId::Vertex(VertexId(id)),
            ComponentKind::Edge => ComponentId::Edge(EdgeId(id)),
            ComponentKind::Face => ComponentId::Face(FaceId(id)),
        }
    }
}

/// For messages: "face 7".
impl fmt::Display for ComponentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.kind().label(), self.raw())
    }
}

impl From<VertexId> for ComponentId {
    fn from(id: VertexId) -> Self {
        ComponentId::Vertex(id)
    }
}
impl From<EdgeId> for ComponentId {
    fn from(id: EdgeId) -> Self {
        ComponentId::Edge(id)
    }
}
impl From<FaceId> for ComponentId {
    fn from(id: FaceId) -> Self {
        ComponentId::Face(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_id_json_is_readable() {
        let c = ComponentId::Edge(EdgeId(7));
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(text, r#"{"edge":7}"#);
        assert_eq!(serde_json::from_str::<ComponentId>(&text).unwrap(), c);
        assert_eq!(ComponentId::from_raw(c.kind(), c.raw()), c);
        assert_eq!(c.to_string(), "edge 7");
    }
}
