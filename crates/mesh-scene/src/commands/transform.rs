use super::{DocCommand, apply, doc, edit, open_shape, place::move_by};
use crate::{CommandError, CommandOutcome, DocState, Needs, ParamSpec, SelectMode};
use mesh_core::{DAffine3, DMat3, DQuat, DVec3, NodeId, Transform, ValueEdit};
use mesh_ops as ops;
use mesh_topology::vertices_of;
use std::collections::HashSet;

const SPACES: &[&str] = &["world", "local", "parent"];

const SPACE: ParamSpec = ParamSpec::choice("space", "Axis orientation", SPACES, "world").per_call();
const PIVOT: ParamSpec = ParamSpec::point("pivot", "Pivot", [0.0; 3])
    .help("World point that stays put; each object's own pivot, or the centre of the components, when left out")
    .optional()
    .per_call();

pub(crate) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("transform.move", "Move", "Move the selection")
            .needs(Needs::Any)
            .params(&[ParamSpec::point("delta", "Distance", [0.0; 3]).per_call(), SPACE])
            .repeatable(),
        |s, p| {
            let (delta, space) = (p.vec3("delta"), p.text("space").to_owned());
            transform(s, "Move", move |frame, _| DAffine3::from_translation(frame.basis(&space) * delta))
        },
    ),
    edit(
        doc("transform.rotate", "Rotate", "Turn the selection about an axis through its pivot")
            .needs(Needs::Any)
            .params(&[
                ParamSpec::vector("axis", "Axis", [0.0, 1.0, 0.0]).per_call(),
                ParamSpec::angle("angle", "Angle", 0.0).per_call(),
                SPACE,
                PIVOT,
            ])
            .repeatable(),
        |s, p| {
            let (axis, angle, space) = (p.vec3("axis"), p.radians("angle"), p.text("space").to_owned());
            if axis.length_squared() == 0.0 {
                return Err(CommandError::BadParameter { name: "axis".into(), problem: "must not be zero".into() });
            }
            let fixed = p.opt_vec3("pivot");
            transform(s, "Rotate", move |frame, pivot| {
                let axis = (frame.basis(&space) * axis).normalize_or(DVec3::Y);
                about(fixed.unwrap_or(pivot), DMat3::from_quat(DQuat::from_axis_angle(axis, angle)))
            })
        },
    ),
    edit(
        doc("transform.scale", "Scale", "Scale the selection about its pivot")
            .needs(Needs::Any)
            .params(&[
                ParamSpec::vector("factor", "Factor", [1.0; 3]).per_call(),
                ParamSpec::choice("space", "Axis orientation", SPACES, "local").per_call(),
                PIVOT,
            ])
            .repeatable(),
        |s, p| {
            let (factor, space) = (p.vec3("factor"), p.text("space").to_owned());
            if factor.to_array().contains(&0.0) {
                return Err(CommandError::BadParameter { name: "factor".into(), problem: "must not be zero".into() });
            }
            let fixed = p.opt_vec3("pivot");
            if s.selection.mode == SelectMode::Object && tiny(factor) {
                return Err(super::bad("factor", TINY));
            }
            if s.selection.mode == SelectMode::Object && space == "local" && fixed.is_none() {
                return scale_channels(s, factor);
            }
            transform(s, "Scale", move |frame, pivot| {
                let b = frame.basis(&space);
                about(fixed.unwrap_or(pivot), b * DMat3::from_diagonal(factor) * b.transpose())
            })
        },
    ),
    edit(
        doc("transform.set", "Set Channels", "Set the local channels of the selected objects").needs(Needs::Objects(1)).params(
            &[
                ParamSpec::point("translate", "Translate", [0.0; 3]).optional().per_call(),
                ParamSpec::angles("rotate", "Rotate", [0.0; 3]).optional().per_call(),
                ParamSpec::vector("scale", "Scale", [1.0; 3]).optional().per_call(),
                ParamSpec::vector("shear", "Shear", [0.0; 3]).optional().per_call(),
            ],
        ),
        |s, p| {
            for n in s.selection.objects().to_vec() {
                s.doc.require_unlocked(n)?;
                let mut t = s.doc.require(n)?.transform;
                t.translation = p.opt_vec3("translate").unwrap_or(t.translation);
                t.rotation = p.opt_vec3("rotate").map_or(t.rotation, |r| r * std::f64::consts::PI / 180.0);
                t.scale = p.opt_vec3("scale").unwrap_or(t.scale);
                t.shear = p.opt_vec3("shear").unwrap_or(t.shear);
                if p.get("scale").is_some() && tiny(t.scale) {
                    return Err(super::bad("scale", TINY));
                }
                if s.doc.require(n)?.transform != t {
                    s.doc.edit(n)?.transform = t;
                }
            }
            Ok(CommandOutcome::message("Set channels"))
        },
    ),
    edit(
        doc("transform.edit_channel", "Edit Channel", "Type into one channel of every selected object")
            .needs(Needs::Objects(1))
            .params(&[
                ParamSpec::choice("channel", "Channel", CHANNELS, "tx").required().per_call(),
                ParamSpec::text("value", "Value")
                    .help("A value with an optional unit, or a change: +=5 mm, -=5, *=2, /=2")
                    .required()
                    .per_call(),
            ]),
        |s, p| {
            let at = CHANNELS.iter().position(|c| *c == p.text("channel")).unwrap_or(0);
            let (group, axis) = (at / 3, at % 3);
            let text = p.text("value");
            let change = match group {
                0 | 4 => ValueEdit::parse_length(text, s.doc.display_unit),
                1 => ValueEdit::parse_angle(text),
                _ => ValueEdit::parse_plain(text),
            };
            // The caller knows the parameter as `value`; what it is the value of says more.
            let label = CHANNEL_LABELS[at];
            let bad = |problem: String| super::bad(label, problem);
            let change = change.map_err(|e| bad(e.to_string()))?;
            let mut changed = false;
            for n in s.selection.objects().to_vec() {
                let mut t = s.doc.require_unlocked(n)?.transform;
                if group == 4 {
                    // Moving the pivot leaves the object where it is.
                    let mut pivot = t.pivot;
                    pivot[axis] = change.apply(pivot[axis]);
                    t = t.with_pivot(pivot);
                } else {
                    let v = match group {
                        0 => &mut t.translation[axis],
                        1 => &mut t.rotation[axis],
                        2 => &mut t.scale[axis],
                        _ => &mut t.shear[axis],
                    };
                    let new = change.apply(if group == 1 { v.to_degrees() } else { *v });
                    // Lengths are checked with the whole object; an angle or shear without end would pass there.
                    if matches!(group, 1 | 3) && (new.is_nan() || new.abs() > crate::MAX_SIZE) {
                        return Err(bad("is too large".into()));
                    }
                    *v = if group == 1 { new.to_radians() } else { new };
                }
                if group == 2 && tiny(t.scale) {
                    return Err(bad(TINY.into()));
                }
                if s.doc.require(n)?.transform != t {
                    s.doc.edit(n)?.transform = t;
                    changed = true;
                }
            }
            Ok(if changed {
                CommandOutcome::message(format!("Set {label}"))
            } else {
                CommandOutcome::unchanged(format!("{label} stays the same"))
            })
        },
    ),
];

/// Translate, rotate, scale, shear (xy, xz, yz) and pivot.
const CHANNELS: &[&str] = &["tx", "ty", "tz", "rx", "ry", "rz", "sx", "sy", "sz", "hxy", "hxz", "hyz", "px", "py", "pz"];

const CHANNEL_LABELS: [&str; 15] = [
    "Translate X",
    "Translate Y",
    "Translate Z",
    "Rotate X",
    "Rotate Y",
    "Rotate Z",
    "Scale X",
    "Scale Y",
    "Scale Z",
    "Shear XY",
    "Shear XZ",
    "Shear YZ",
    "Pivot X",
    "Pivot Y",
    "Pivot Z",
];

/// A smaller factor would be shown as 0, and what is this flat cannot be brought back.
const MIN_SCALE: f64 = 1e-6;
pub(super) const TINY: &str = "must be at least 0.000001 (or at most -0.000001)";

pub(super) fn tiny(scale: DVec3) -> bool {
    scale.abs().min_element() < MIN_SCALE
}

/// Axis frames of one object, orthonormal, as world directions.
struct Frame {
    local: DMat3,
    parent: DMat3,
}

impl Frame {
    fn of(s: &DocState, n: NodeId) -> Self {
        Frame { local: orthonormal(s.doc.world_matrix(n).matrix3), parent: orthonormal(s.doc.parent_matrix(n).matrix3) }
    }
    fn basis(&self, space: &str) -> DMat3 {
        match space {
            "local" => self.local,
            "parent" => self.parent,
            _ => DMat3::IDENTITY,
        }
    }
}

/// Directions of the columns, X exact and the rest squared up to it. Always a rotation.
fn orthonormal(m: DMat3) -> DMat3 {
    let x = m.x_axis.normalize_or(DVec3::X);
    let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or(x.any_orthonormal_vector());
    DMat3::from_cols(x, y, x.cross(y))
}

/// Scaling along the object's own axes about its own pivot is exactly the scale channels, so the
/// others (and the sign of a mirrored axis) are left alone.
fn scale_channels(s: &mut DocState, factor: DVec3) -> Result<CommandOutcome, CommandError> {
    for n in s.selection.top_objects(&s.doc) {
        let old = s.doc.require_unlocked(n)?.transform;
        let new = Transform { scale: old.scale * factor, ..old };
        if tiny(new.scale) && new != old {
            return Err(super::bad("factor", "would make the object too small"));
        }
        if new != old {
            s.doc.edit(n)?.transform = new;
        }
    }
    Ok(CommandOutcome::message("Scale"))
}

pub(super) fn about(pivot: DVec3, linear: DMat3) -> DAffine3 {
    DAffine3 { matrix3: linear, translation: pivot - linear * pivot }
}

/// Applies a world-space change to every selected object (parents before children count once) or to
/// the selected components.
fn transform(s: &mut DocState, what: &str, change: impl Fn(&Frame, DVec3) -> DAffine3) -> Result<CommandOutcome, CommandError> {
    if s.selection.mode == SelectMode::Object {
        for n in s.selection.top_objects(&s.doc) {
            s.doc.require_unlocked(n)?;
            let world = change(&Frame::of(s, n), s.doc.world_pivot(n));
            move_by(&mut s.doc, n, &world)?;
        }
        return Ok(CommandOutcome::message(what));
    }
    let pivot = s.selection.world_pivot(&s.doc).unwrap_or(DVec3::ZERO);
    let kept = s.selection.clone();
    // A vertex picked on two occurrences of one shape moves once, with the first of them.
    let mut moved = HashSet::new();
    for (n, set) in s.selection.by_node() {
        let world = change(&Frame::of(s, n), pivot);
        if world == DAffine3::IDENTITY {
            s.doc.require_unlocked(n)?;
            continue;
        }
        let shape = open_shape(&mut s.doc, n)?;
        let vertices = s.doc.mesh_of(n).map(|mesh| vertices_of(mesh, set.iter().copied())).unwrap_or_default();
        let vertices: Vec<_> = vertices.into_iter().filter(|v| moved.insert((shape, *v))).collect();
        if vertices.is_empty() {
            continue;
        }
        let m = s.doc.world_matrix(n);
        let inverse = m.inverse();
        // Pure moves avoid the round trip through the matrix, which keeps untouched axes exact.
        let local = if world.matrix3 == DMat3::IDENTITY {
            DAffine3::from_translation(inverse.transform_vector3(world.translation))
        } else {
            inverse * world * m
        };
        apply(s, what, vec![(n, set)], |mesh, _| ops::transform_vertices(mesh, &vertices, &local, &[]))?;
    }
    s.selection = kept;
    let n = s.selection.components().len();
    let kind = s.selection.components().first().map(|(_, c)| c.kind().count_label(n)).unwrap_or_default();
    Ok(CommandOutcome::message(format!("{what} {kind}")))
}
