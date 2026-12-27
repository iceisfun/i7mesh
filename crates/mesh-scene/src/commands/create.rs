use super::{AXES, DocCommand, doc, edit};
use crate::live::same_rings;
use crate::{
    CommandError, CommandOutcome, CommandSpec, DocState, Node, ParamKind, ParamSpec, Params, Payload, Selection, SelectionItem,
    Shape,
};
use mesh_core::{LengthUnit, NodeId, Support, Transform, ValueEdit};
use mesh_ops::{Op, PrimitiveKind, PrimitiveSource, support};
use serde_json::Value;
use std::collections::HashSet;

const POSITION: ParamSpec = ParamSpec::point("position", "Position", [0.0; 3]).help("World position of the centre").per_call();
const NAME: ParamSpec = ParamSpec::text("name", "Name").help("Object name; numbered when taken").per_call();
const AXIS: ParamSpec = ParamSpec::choice("axis", "Axis", AXES, "y").help("Main axis of the shape");

const MIN: f64 = 1e-6;

const fn size(name: &'static str, label: &'static str, metres: f64) -> ParamSpec {
    ParamSpec::length(name, label, metres).min(MIN)
}
const fn count(name: &'static str, label: &'static str, v: i64, min: f64, max: f64) -> ParamSpec {
    ParamSpec::integer(name, label, v).range(min, max)
}

const fn primitive(
    id: &'static str,
    label: &'static str,
    help: &'static str,
    params: &'static [ParamSpec],
    ready: fn() -> Support,
) -> CommandSpec {
    doc(id, label, help).params(params).repeatable().support(ready)
}

pub(crate) const COMMANDS: &[DocCommand] = &[
    edit(
        primitive(
            "create.box",
            "Box",
            "Create a box",
            &[
                size("width", "Width", 0.02),
                size("height", "Height", 0.02),
                size("depth", "Depth", 0.02),
                count("sub_width", "Width subdivisions", 1, 1.0, 500.0),
                count("sub_height", "Height subdivisions", 1, 1.0, 500.0),
                count("sub_depth", "Depth subdivisions", 1, 1.0, 500.0),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Box)),
        ),
        |s, p| create(s, p, PrimitiveKind::Box),
    ),
    edit(
        primitive(
            "create.plane",
            "Plane",
            "Create a flat grid of quads",
            &[
                size("width", "Width", 0.04),
                size("depth", "Depth", 0.04),
                count("sub_width", "Width subdivisions", 4, 1.0, 1000.0),
                count("sub_depth", "Depth subdivisions", 4, 1.0, 1000.0),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Plane)),
        ),
        |s, p| create(s, p, PrimitiveKind::Plane),
    ),
    edit(
        primitive(
            "create.sphere",
            "Sphere",
            "Create a sphere of quads with triangle poles",
            &[
                size("radius", "Radius", 0.01),
                count("segments", "Around axis", 20, 3.0, 500.0),
                count("rings", "Along axis", 12, 2.0, 500.0),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Sphere)),
        ),
        |s, p| create(s, p, PrimitiveKind::Sphere),
    ),
    edit(
        primitive(
            "create.icosphere",
            "Icosphere",
            "Create a sphere of evenly sized triangles",
            &[size("radius", "Radius", 0.01), count("subdivisions", "Subdivisions", 2, 0.0, 7.0), AXIS, POSITION, NAME],
            || support(Op::Primitive(PrimitiveKind::Icosphere)),
        ),
        |s, p| create(s, p, PrimitiveKind::Icosphere),
    ),
    edit(
        primitive(
            "create.cylinder",
            "Cylinder",
            "Create a cylinder",
            &[
                size("radius", "Radius", 0.01),
                size("height", "Height", 0.02),
                count("segments", "Around axis", 20, 3.0, 500.0),
                count("sub_height", "Height subdivisions", 1, 1.0, 500.0),
                count("cap_rings", "Cap rings", 1, 0.0, 100.0).help("0 leaves the ends open"),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Cylinder)),
        ),
        |s, p| create(s, p, PrimitiveKind::Cylinder),
    ),
    edit(
        primitive(
            "create.cone",
            "Cone",
            "Create a cone",
            &[
                size("radius", "Radius", 0.01),
                size("height", "Height", 0.02),
                count("segments", "Around axis", 20, 3.0, 500.0),
                count("sub_height", "Height subdivisions", 1, 1.0, 500.0),
                count("cap_rings", "Cap rings", 1, 0.0, 100.0).help("0 leaves the base open"),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Cone)),
        ),
        |s, p| create(s, p, PrimitiveKind::Cone),
    ),
    edit(
        primitive(
            "create.torus",
            "Torus",
            "Create a torus",
            &[
                size("radius", "Radius", 0.01).help("From the centre to the middle of the tube"),
                size("section_radius", "Section radius", 0.003),
                count("segments", "Around axis", 24, 3.0, 500.0),
                count("sides", "Around section", 12, 3.0, 500.0),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Torus)),
        ),
        |s, p| create(s, p, PrimitiveKind::Torus),
    ),
    edit(
        primitive(
            "create.pipe",
            "Pipe",
            "Create a cylinder with a bore",
            &[
                size("radius", "Outer radius", 0.01),
                size("thickness", "Wall thickness", 0.002),
                size("height", "Height", 0.02),
                count("segments", "Around axis", 20, 3.0, 500.0),
                count("sub_height", "Height subdivisions", 1, 1.0, 500.0),
                AXIS,
                POSITION,
                NAME,
            ],
            || support(Op::Primitive(PrimitiveKind::Pipe)),
        ),
        |s, p| create(s, p, PrimitiveKind::Pipe),
    ),
    edit(
        primitive(
            "create.disc",
            "Disc",
            "Create one regular polygon",
            &[size("radius", "Radius", 0.01), count("segments", "Sides", 20, 3.0, 500.0), AXIS, POSITION, NAME],
            || support(Op::Primitive(PrimitiveKind::Disc)),
        ),
        |s, p| create(s, p, PrimitiveKind::Disc),
    ),
    edit(doc("create.datum", "Datum", "Create a named frame without geometry").params(&[POSITION, NAME]).repeatable(), |s, p| {
        insert(s, p, "Datum", Payload::Datum)
    }),
    edit(
        doc("shape.set_param", "Set Creation Input", "Change a creation input of the active primitive").params(&[
            ParamSpec::text("param", "Input").required().per_call(),
            ParamSpec::json("value", "Value").required().per_call(),
        ]),
        set_param,
    ),
];

/// The source described by canonical `create.*` parameters.
fn source_from(kind: PrimitiveKind, p: &serde_json::Map<String, Value>) -> Result<PrimitiveSource, CommandError> {
    let mut v = p.clone();
    let word = serde_json::to_value(kind).map_err(|e| CommandError::Failed(e.to_string()))?;
    v.insert("kind".into(), word);
    serde_json::from_value(Value::Object(v)).map_err(|e| CommandError::Failed(format!("{}: {e}", kind.label())))
}

fn create(s: &mut DocState, p: &Params, kind: PrimitiveKind) -> Result<CommandOutcome, CommandError> {
    let source = source_from(kind, &p.0)?;
    let mut shape = Shape::new(kind.label(), source.build()?);
    shape.source = Some(source);
    let shape = s.doc.insert_shape(shape);
    insert(s, p, kind.label(), Payload::Mesh(shape))
}

fn insert(s: &mut DocState, p: &Params, base: &str, payload: Payload) -> Result<CommandOutcome, CommandError> {
    let name = match p.opt_text("name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => super::free_name(&s.doc, n, None)?,
        None => s.doc.unique_name(base),
    };
    let transform = Transform::from_translation(p.vec3("position"));
    let id = s.doc.insert_node(Node { transform, ..Node::new(name.clone(), payload) })?;
    s.selection = Selection::of_objects([id]);
    Ok(CommandOutcome { created: vec![id], ..CommandOutcome::message(format!("Create {name}")) })
}

/// The value after a change such as `+=5 mm` or `*=2`. `None` for plain values and mistakes, which
/// [`ParamSpec::canonical`] handles.
fn relative(spec: &ParamSpec, text: &str, old: f64, unit: LengthUnit) -> Option<Value> {
    let edit = match spec.kind {
        ParamKind::Length => ValueEdit::parse_length(text, unit),
        ParamKind::Angle => ValueEdit::parse_angle(text),
        ParamKind::Number | ParamKind::Integer => ValueEdit::parse_plain(text),
        _ => return None,
    };
    edit.ok().filter(|e| e.is_relative()).map(|e| e.apply(old).into())
}

fn set_param(s: &mut DocState, p: &Params) -> Result<CommandOutcome, CommandError> {
    let node = s.selection.active_object().ok_or_else(|| CommandError::NeedsSelection("Select an object".into()))?;
    let name = s.doc.require_unlocked(node)?.name.clone();
    let source = s.doc.shape_of(node).and_then(Shape::inputs);
    let source = source.ok_or_else(|| CommandError::Failed(format!("{name} has no creation inputs (its mesh was edited)")))?;
    let kind = source.primitive.kind();
    let word = serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let param = p.text("param");
    let spec = COMMANDS
        .iter()
        .find(|c| c.spec.id.strip_prefix("create.") == Some(word.as_str()))
        .and_then(|c| c.spec.params.iter().find(|x| x.name == param && x.option))
        .ok_or_else(|| CommandError::BadParameter {
            name: "param".into(),
            problem: format!("'{param}' is not an input of {}", kind.label()),
        })?;
    let Ok(Value::Object(mut fields)) = serde_json::to_value(source) else {
        return Err(CommandError::Failed("creation inputs are not readable".into()));
    };
    let given = p.get("value").unwrap_or(&Value::Null);
    let changed = given.as_str().and_then(|t| relative(spec, t, fields.get(param)?.as_f64()?, s.doc.display_unit));
    // The caller knows the parameter as `value`; what it is the value of says more.
    let value = spec.canonical(changed.as_ref().unwrap_or(given), s.doc.display_unit).map_err(|e| match e {
        CommandError::BadParameter { problem, .. } => super::bad(spec.label, problem),
        e => e,
    })?;
    fields.insert(param.to_owned(), value);
    let source = source_from(kind, &fields)?;
    let mesh = source.build().map_err(|e| CommandError::from(e).in_words(COMMANDS.iter().flat_map(|c| c.spec.params)))?;
    if s.doc.shape_of(node).and_then(Shape::inputs) == Some(source) {
        return Ok(CommandOutcome::unchanged(format!("{} stays the same", spec.label)));
    }
    let shape = super::open_shape(&mut s.doc, node)?;
    let mut out = CommandOutcome::message(format!("Set {} of {name}", spec.label.to_lowercase()));
    // Of a live boolean this is the mesh before the cuts.
    let old = |x: &Shape| x.live.as_ref().map_or_else(|| x.mesh.clone(), |l| l.base.clone());
    if s.doc.shape(shape).is_some_and(|x| !same_rings(&old(x), &mesh)) {
        // The same id now means another face. Forgetting a pick is better than moving it unnoticed.
        let users: HashSet<NodeId> = s.doc.users_of(shape).map(|n| n.id).collect();
        let before = s.doc.sets.clone();
        s.selection.follow(&users, |_| Vec::new());
        let keep = |n, c| if users.contains(&n) { Vec::new() } else { vec![SelectionItem::component(n, c)] };
        s.doc.follow_in_sets(keep);
        if s.doc.sets != before {
            let what = "Saved sets lost their components of this mesh, which was built anew";
            out.notes.push(mesh_ops::Diagnostic::warning(what, Vec::new()));
        }
    }
    s.doc.set_base(shape, mesh, Some(source))?;
    Ok(out)
}
