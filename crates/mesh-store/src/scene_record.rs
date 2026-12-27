//! Nodes of `scene.v1`: JSON to and from [`Node`].

use crate::json::{Fields, number, numbers};
use mesh_core::{DAffine3, DVec3, NodeId, Transform};
use mesh_scene::{Material, Node, Payload, Pin};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Deepest nesting of nodes. Far beyond real scenes; keeps a crafted file from making every walk up
/// the hierarchy slow.
pub(crate) const MAX_DEPTH: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Group,
    Datum,
    Mesh,
}

impl Kind {
    pub(crate) fn of(p: Payload) -> Self {
        match p {
            Payload::Group => Kind::Group,
            Payload::Datum => Kind::Datum,
            Payload::Mesh(_) => Kind::Mesh,
        }
    }
    fn word(self) -> Option<&'static str> {
        match self {
            Kind::Group => Some("group"),
            Kind::Datum => Some("datum"),
            Kind::Mesh => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NodeRecord {
    pub id: NodeId,
    pub name: String,
    pub parent: Option<NodeId>,
    pub transform: Transform,
    pub visible: bool,
    pub locked: bool,
    pub kind: Kind,
    /// Alias in the refs of the scene; set for meshes.
    pub part: Option<String>,
    pub pin: Option<Pin>,
    /// The stored channels were unusable or contradicted the matrix, which won.
    pub channels_ignored: bool,
}

impl NodeRecord {
    pub(crate) fn new(n: &Node, part: Option<String>, pin: Option<Pin>) -> Self {
        NodeRecord {
            id: n.id,
            name: n.name.clone(),
            parent: n.parent,
            transform: n.transform,
            visible: n.visible,
            locked: n.locked,
            kind: Kind::of(n.payload),
            part,
            pin,
            channels_ignored: false,
        }
    }

    pub(crate) fn decode(v: &Value) -> Result<Self, String> {
        let m = v.as_object().ok_or("a node is not an object")?;
        let id: NodeId = m.parsed("id")?;
        Self::decode_fields(m, id).map_err(|e| format!("node {id}: {e}"))
    }

    fn decode_fields(m: &Map<String, Value>, id: NodeId) -> Result<Self, String> {
        let optional = |name: &str| m.get(name).filter(|v| !v.is_null());
        let part = optional("part").map(|_| m.text("part").map(str::to_owned)).transpose()?;
        let kind = match (&part, optional("kind").map(|_| m.text("kind")).transpose()?) {
            (Some(_), _) => Kind::Mesh,
            (None, Some("group")) => Kind::Group,
            (None, Some("datum")) => Kind::Datum,
            (None, Some(other)) => return Err(format!("the kind '{other}' is not known")),
            (None, None) => return Err("it has neither a part nor a kind".into()),
        };
        let pin = match optional("pin") {
            None => None,
            Some(Value::Object(p)) => Some(Pin { asset: p.parsed("asset")?, revision: p.text("revision")?.to_owned() }),
            Some(_) => return Err("'pin' is not an object".into()),
        };
        let (transform, channels_ignored) = decode_transform(m)?;
        Ok(NodeRecord {
            id,
            name: m.text("label")?.to_owned(),
            parent: optional("parent").map(|_| m.parsed("parent")).transpose()?,
            transform,
            visible: !m.flag("hidden")?,
            locked: m.flag("locked")?,
            kind,
            part,
            pin,
            channels_ignored,
        })
    }

    /// Writes over `old`, the record this node had before, so that fields this version does not know
    /// stay. What did not change keeps its exact spelling.
    pub(crate) fn encode(&self, old: Option<&Value>) -> Value {
        let before = old.and_then(|v| Self::decode(v).ok());
        if before.as_ref() == Some(self) {
            return old.cloned().unwrap_or_default();
        }
        let mut m = old.and_then(Value::as_object).cloned().unwrap_or_default();
        let mut set = |name: &str, v: Option<Value>| match v {
            Some(v) => {
                m.insert(name.into(), v);
            }
            None => {
                m.remove(name);
            }
        };
        set("id", Some(json!(self.id)));
        set("label", Some(json!(self.name)));
        set("parent", Some(json!(self.parent)));
        set("part", Some(json!(self.part)));
        set("kind", self.kind.word().map(Value::from));
        set("pin", Some(json!(self.pin)));
        set("hidden", (!self.visible).then(|| true.into()));
        set("locked", self.locked.then(|| true.into()));
        if before.is_none_or(|b| b.transform != self.transform || b.channels_ignored) {
            let m = self.transform.to_affine();
            set("matrix", Some(numbers(matrix_values(&m))));
            // Channels are written when the matrix alone would not bring them back.
            let implied = Transform::from_affine(&m, DVec3::ZERO) == Some(self.transform);
            set("channels", (!implied).then(|| channels(&self.transform)));
        }
        Value::Object(m)
    }
}

pub(crate) fn matrix_values(m: &DAffine3) -> [f64; 16] {
    let (x, y, z, t) = (m.matrix3.x_axis, m.matrix3.y_axis, m.matrix3.z_axis, m.translation);
    [x.x, x.y, x.z, 0.0, y.x, y.y, y.z, 0.0, z.x, z.y, z.z, 0.0, t.x, t.y, t.z, 1.0]
}

fn channels(t: &Transform) -> Value {
    let v = |x: DVec3| numbers(x.to_array());
    json!({
        "translation": v(t.translation),
        "rotation": v(t.rotation),
        "scale": v(t.scale),
        "shear": v(t.shear),
        "pivot": v(t.pivot),
    })
}

/// 16 numbers in columns, with a last row of 0 0 0 1.
pub(crate) fn decode_matrix(v: &Value) -> Result<DAffine3, String> {
    let list = v.as_array().ok_or("'matrix' is not a list")?;
    let list: Vec<f64> = list.iter().filter_map(Value::as_f64).filter(|x| x.is_finite()).collect();
    let v: [f64; 16] = list.try_into().map_err(|_| "'matrix' does not have 16 finite numbers")?;
    if [v[3], v[7], v[11], v[15]] != [0.0, 0.0, 0.0, 1.0] {
        return Err("'matrix' is not an affine placement".into());
    }
    let c = |i: usize| DVec3::new(v[i], v[i + 1], v[i + 2]);
    Ok(DAffine3::from_cols(c(0), c(4), c(8), c(12)))
}

/// The matrix is what counts: it is the field every reader understands. Channels are used when they
/// give that matrix, and otherwise recomputed (second result true).
fn decode_transform(m: &Map<String, Value>) -> Result<(Transform, bool), String> {
    let matrix = decode_matrix(m.field("matrix")?)?;
    let given = m.get("channels");
    if let Some(t) = given.and_then(|v| Transform::deserialize(v).ok()).filter(Transform::is_finite) {
        let size = matrix_values(&matrix).iter().fold(1.0f64, |a, b| a.max(b.abs()));
        let made = t.to_affine();
        if made.is_finite() && made.abs_diff_eq(matrix, 1e-9 * size) {
            return Ok((t, false));
        }
    }
    let t = Transform::from_affine(&matrix, DVec3::ZERO).filter(Transform::is_finite);
    Ok((t.ok_or("the placement is singular")?, given.is_some()))
}

pub(crate) fn encode_materials(list: &[Material]) -> Value {
    // The shortest decimal that is the same f32, not the f64 next to it.
    let short = |x: f32| number(x.to_string().parse().unwrap_or(f64::from(x)));
    list.iter().map(|m| json!({"slot": m.slot, "name": m.name, "color": m.color.map(short)})).collect()
}

pub(crate) fn decode_materials(v: &Value) -> Result<Vec<Material>, String> {
    let list: Vec<Material> = serde_json::from_value(v.clone()).map_err(|e| format!("'materials': {e}"))?;
    for (i, m) in list.iter().enumerate() {
        if !m.color.iter().all(|c| (0.0..=1.0).contains(c)) {
            return Err(format!("the color of material '{}' is out of range", m.name));
        }
        if list[..i].iter().any(|o| o.slot == m.slot) {
            return Err(format!("material slot {} is used twice", m.slot));
        }
    }
    Ok(list)
}
