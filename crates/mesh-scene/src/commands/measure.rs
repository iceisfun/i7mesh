//! Sizes and distances of the selection, in world space. Nothing is changed.

use super::{DocCommand, doc, edges_of, faces_of, pick, verts_of};
use crate::{CommandError, CommandOutcome, DocState, Needs, SelectMode};
use mesh_core::{Aabb, DVec3, LengthUnit, NodeId, units::format_short};
use mesh_topology::PolyMesh;
use serde_json::{Value, json};

pub(super) const COMMANDS: &[DocCommand] = &[pick(
    doc(
        "measure.selection",
        "Measure",
        "Report the size, area and volume of objects, or the distance, length and angle between components",
    )
    .needs(Needs::Any),
    |s, _| {
        let (message, data) = match s.selection.mode {
            SelectMode::Object => measure_objects(s),
            _ => components(s)?,
        };
        Ok(CommandOutcome { data, ..CommandOutcome::message(message) })
    },
)];

fn arr(v: DVec3) -> Value {
    v.to_array().to_vec().into()
}
/// The message is for reading; `data` has every digit.
fn value(u: LengthUnit, metres: f64) -> String {
    format_short(metres / u.metres())
}
fn length(u: LengthUnit, metres: f64) -> String {
    format!("{} {}", value(u, metres), u.symbol())
}
fn size_text(u: LengthUnit, v: DVec3) -> String {
    format!("{} x {} x {} {}", value(u, v.x), value(u, v.y), value(u, v.z), u.symbol())
}
fn area_text(u: LengthUnit, a: f64) -> String {
    format!("{} {}\u{b2}", format_short(a / u.metres().powi(2)), u.symbol())
}
fn volume_text(u: LengthUnit, v: f64) -> String {
    format!("{} {}\u{b3}", format_short(v / u.metres().powi(3)), u.symbol())
}
fn between(u: LengthUnit, a: DVec3, b: DVec3) -> (String, Value) {
    let d = b - a;
    let parts = [d.x, d.y, d.z].map(|x| value(u, x));
    let text = format!("{} (x {}, y {}, z {})", length(u, d.length()), parts[0], parts[1], parts[2]);
    (text, json!({"distance": d.length(), "delta": arr(d)}))
}

/// The mesh of a node with its vertices in world space.
fn world_mesh(s: &DocState, n: NodeId) -> Option<PolyMesh> {
    let mut mesh = (**s.doc.mesh_of(n)?).clone();
    mesh.transform(&s.doc.world_matrix(n));
    Some(mesh)
}

/// Objects count with everything below them, each mesh once.
fn measure_objects(s: &DocState) -> (String, Value) {
    let u = s.doc.display_unit;
    let (mut bounds, mut area, mut volume, mut closed) = (Aabb::EMPTY, 0.0, 0.0, true);
    let mut meshes = 0;
    for root in s.selection.top_objects(&s.doc) {
        for n in s.doc.subtree(root) {
            if let Some(mesh) = world_mesh(s, n) {
                let stats = mesh.stats();
                bounds = bounds.union(mesh.bounds());
                area += stats.area;
                volume += stats.signed_volume;
                closed &= stats.closed;
                meshes += 1;
            }
        }
    }
    let pivots: Vec<DVec3> = s.selection.objects().iter().map(|n| s.doc.world_pivot(*n)).collect();
    let mut data = json!({"meshes": meshes, "pivots": pivots.iter().map(|p| arr(*p)).collect::<Vec<_>>()});
    let mut text = Vec::new();
    if meshes > 0 {
        text.push(size_text(u, bounds.size()));
        text.push(format!("area {}", area_text(u, area)));
        data["size"] = arr(bounds.size());
        data["center"] = arr(bounds.center());
        data["area"] = area.into();
        // An open mesh has no volume to speak of.
        if closed {
            text.push(format!("volume {}", volume_text(u, volume)));
            data["volume"] = volume.into();
        } else {
            text.push("open".to_owned());
        }
    }
    if let [a, b] = pivots[..] {
        let (t, d) = between(u, a, b);
        text.push(format!("between pivots {t}"));
        data["between"] = d;
    }
    if text.is_empty() {
        let at = pivots.first().copied().unwrap_or_default();
        text.push(format!("at {}", [at.x, at.y, at.z].map(|x| length(u, x)).join(", ")));
    }
    (text.join(", "), data)
}

fn components(s: &DocState) -> Result<(String, Value), CommandError> {
    let u = s.doc.display_unit;
    let bounds = s.selection.world_bounds(&s.doc);
    let mut points = Vec::new();
    let mut lines = Vec::new();
    // Point, unit normal and area.
    let mut planes = Vec::new();
    for (n, set) in s.selection.by_node() {
        let Some(mesh) = world_mesh(s, n) else { continue };
        points.extend(verts_of(&set).into_iter().filter_map(|v| mesh.position(v)));
        for e in edges_of(&set).into_iter().filter_map(|e| mesh.edge(e)) {
            if let (Some(a), Some(b)) = (mesh.position(e.v[0]), mesh.position(e.v[1])) {
                lines.push(b - a);
            }
        }
        for f in faces_of(&set).into_iter().filter_map(|f| mesh.face(f)) {
            let v = mesh.face_area_vector(f);
            planes.push((mesh.face_center(f), v.normalize_or_zero(), v.length()));
        }
    }
    let mut data = json!({"size": arr(bounds.size()), "center": arr(bounds.center())});
    let angle = |a: DVec3, b: DVec3| a.cross(b).length().atan2(a.dot(b)).to_degrees();
    let text = match s.selection.mode {
        SelectMode::Vertex => match points[..] {
            [p] => format!("At {}", [p.x, p.y, p.z].map(|x| length(u, x)).join(", ")),
            [a, b] => {
                let (t, d) = between(u, a, b);
                data["between"] = d;
                format!("Distance {t}")
            }
            _ => format!("{} vertices, {}", points.len(), size_text(u, bounds.size())),
        },
        SelectMode::Edge => {
            let total: f64 = lines.iter().map(|l| l.length()).sum();
            data["length"] = total.into();
            let mut t = format!("Length {}", length(u, total));
            if let [a, b] = lines[..] {
                // Edges have no direction, so the smaller angle counts.
                let x = angle(a, b);
                let x = x.min(180.0 - x);
                data["angle"] = x.into();
                t += &format!(", angle {} deg", format_short(x));
            }
            t
        }
        _ => {
            let total: f64 = planes.iter().map(|p| p.2).sum();
            data["area"] = total.into();
            let mut t = format!("Area {}", area_text(u, total));
            if let [a, b] = planes[..] {
                let x = angle(a.1, b.1);
                data["angle"] = x.into();
                t += &format!(", angle between normals {} deg", format_short(x));
                if a.1.cross(b.1).length() < 1e-6 && a.1 != DVec3::ZERO && b.1 != DVec3::ZERO {
                    let d = (b.0 - a.0).dot(a.1).abs();
                    data["plane_distance"] = d.into();
                    t += &format!(", planes {} apart", length(u, d));
                }
            }
            t
        }
    };
    Ok((text, data))
}
