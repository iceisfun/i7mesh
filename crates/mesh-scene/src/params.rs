//! Typed command parameters.
//!
//! One [`ParamSpec`] table drives the option box, the control protocol and validation. JSON forms:
//! - length: a number in **metres**, or text with a unit (`"25 mm"`, bare text numbers use the
//!   document's display unit);
//! - angle: a number in **degrees**, or text (`"45 deg"`, `"0.5 rad"`);
//! - point: `[x, y, z]` of lengths; vector: `[x, y, z]` of plain numbers; angles: `[x, y, z]` of angles;
//! - choice: one of the listed words.

use crate::CommandError;
use mesh_core::{DVec3, LengthUnit, UnitError, ValueEdit};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "choices", rename_all = "snake_case")]
pub enum ParamKind {
    Length,
    Angle,
    Number,
    Integer,
    Bool,
    Choice(&'static [&'static str]),
    Text,
    Point,
    Vector,
    Angles,
    /// Any JSON; the command checks it.
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamDefault {
    /// The caller has to give it.
    Required,
    /// May be left out; the command decides what that means.
    Optional,
    Num(f64),
    Int(i64),
    Bool(bool),
    Text(&'static str),
    Vec3([f64; 3]),
}

impl ParamDefault {
    pub fn to_json(self) -> Option<Value> {
        Some(match self {
            ParamDefault::Required | ParamDefault::Optional => return None,
            ParamDefault::Num(v) => v.into(),
            ParamDefault::Int(v) => v.into(),
            ParamDefault::Bool(v) => v.into(),
            ParamDefault::Text(v) => v.into(),
            ParamDefault::Vec3(v) => v.to_vec().into(),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: ParamKind,
    pub default: ParamDefault,
    /// In the JSON unit of the kind (metres, degrees). For vectors, per component.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Shown in the option box and remembered as a saved setting. Off for per-call values such as
    /// a drag delta.
    pub option: bool,
    /// A bool parameter that makes this one mean nothing while it is on.
    pub idle_with: Option<&'static str>,
}

impl ParamSpec {
    const fn new(name: &'static str, label: &'static str, kind: ParamKind, default: ParamDefault) -> Self {
        ParamSpec { name, label, help: "", kind, default, min: None, max: None, option: true, idle_with: None }
    }
    pub const fn length(name: &'static str, label: &'static str, metres: f64) -> Self {
        Self::new(name, label, ParamKind::Length, ParamDefault::Num(metres))
    }
    pub const fn angle(name: &'static str, label: &'static str, degrees: f64) -> Self {
        Self::new(name, label, ParamKind::Angle, ParamDefault::Num(degrees))
    }
    pub const fn number(name: &'static str, label: &'static str, v: f64) -> Self {
        Self::new(name, label, ParamKind::Number, ParamDefault::Num(v))
    }
    pub const fn integer(name: &'static str, label: &'static str, v: i64) -> Self {
        Self::new(name, label, ParamKind::Integer, ParamDefault::Int(v))
    }
    pub const fn bool(name: &'static str, label: &'static str, v: bool) -> Self {
        Self::new(name, label, ParamKind::Bool, ParamDefault::Bool(v))
    }
    pub const fn choice(name: &'static str, label: &'static str, of: &'static [&'static str], v: &'static str) -> Self {
        Self::new(name, label, ParamKind::Choice(of), ParamDefault::Text(v))
    }
    pub const fn text(name: &'static str, label: &'static str) -> Self {
        Self::new(name, label, ParamKind::Text, ParamDefault::Optional)
    }
    pub const fn point(name: &'static str, label: &'static str, v: [f64; 3]) -> Self {
        Self::new(name, label, ParamKind::Point, ParamDefault::Vec3(v))
    }
    pub const fn vector(name: &'static str, label: &'static str, v: [f64; 3]) -> Self {
        Self::new(name, label, ParamKind::Vector, ParamDefault::Vec3(v))
    }
    pub const fn angles(name: &'static str, label: &'static str, v: [f64; 3]) -> Self {
        Self::new(name, label, ParamKind::Angles, ParamDefault::Vec3(v))
    }
    pub const fn json(name: &'static str, label: &'static str) -> Self {
        Self::new(name, label, ParamKind::Json, ParamDefault::Optional)
    }
    pub const fn range(mut self, min: f64, max: f64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }
    pub const fn min(mut self, min: f64) -> Self {
        self.min = Some(min);
        self
    }
    pub const fn help(mut self, help: &'static str) -> Self {
        self.help = help;
        self
    }
    pub const fn required(mut self) -> Self {
        self.default = ParamDefault::Required;
        self
    }
    pub const fn optional(mut self) -> Self {
        self.default = ParamDefault::Optional;
        self
    }
    pub const fn idle_with(mut self, other: &'static str) -> Self {
        self.idle_with = Some(other);
        self
    }
    /// Not an option: a value that belongs to one call.
    pub const fn per_call(mut self) -> Self {
        self.option = false;
        self
    }

    /// Checks a JSON value and brings it to the canonical form (numbers in metres or degrees).
    pub fn canonical(&self, v: &Value, unit: LengthUnit) -> Result<Value, CommandError> {
        let bad = |problem: String| CommandError::BadParameter { name: self.name.to_owned(), problem };
        let from_unit = |e: UnitError| bad(e.to_string());
        let ranged = |x: f64| -> Result<f64, CommandError> {
            if !x.is_finite() {
                return Err(bad("must be a finite number".into()));
            }
            if x.abs() > crate::MAX_SIZE && self.kind != ParamKind::Integer {
                return Err(bad("is too large".into()));
            }
            // Text entry in other units may land a rounding error outside the limit.
            let slack = |limit: f64| limit.abs() * 1e-9;
            let shown = |limit: f64| match self.kind {
                ParamKind::Length | ParamKind::Point => {
                    // Six decimals of a large unit would show a small limit as 0.
                    let u = if limit != 0.0 && limit.abs() < unit.metres() * 1e-3 { LengthUnit::Mm } else { unit };
                    u.format(limit)
                }
                ParamKind::Angle | ParamKind::Angles => format!("{limit} deg"),
                _ => limit.to_string(),
            };
            match (self.min, self.max) {
                (Some(m), _) if x < m - slack(m) => Err(bad(format!("must be at least {}", shown(m)))),
                (_, Some(m)) if x > m + slack(m) => Err(bad(format!("must be at most {}", shown(m)))),
                _ => Ok(x),
            }
        };
        let scalar = |v: &Value| -> Result<f64, CommandError> {
            let x = match (self.kind, v) {
                (_, Value::Number(n)) => n.as_f64().ok_or_else(|| bad("is not a number".into()))?,
                (ParamKind::Length | ParamKind::Point, Value::String(s)) => {
                    mesh_core::units::parse_length(s, unit).map_err(from_unit)?
                }
                (ParamKind::Angle | ParamKind::Angles, Value::String(s)) => {
                    mesh_core::units::parse_angle_deg(s).map_err(from_unit)?
                }
                (ParamKind::Number | ParamKind::Integer | ParamKind::Vector, Value::String(s)) => {
                    match ValueEdit::parse_plain(s).map_err(from_unit)? {
                        ValueEdit::Set(x) => x,
                        _ => return Err(bad("needs a value, not a change".into())),
                    }
                }
                _ => return Err(bad(format!("expects a number, got {v}"))),
            };
            ranged(x)
        };
        Ok(match self.kind {
            ParamKind::Length | ParamKind::Angle | ParamKind::Number => scalar(v)?.into(),
            ParamKind::Integer => {
                let x = scalar(v)?;
                if x.fract() != 0.0 || x.abs() > 9e15 {
                    return Err(bad("must be a whole number".into()));
                }
                (x as i64).into()
            }
            ParamKind::Point | ParamKind::Vector | ParamKind::Angles => match v.as_array().map(Vec::as_slice) {
                Some([x, y, z]) => vec![scalar(x)?, scalar(y)?, scalar(z)?].into(),
                _ => return Err(bad("expects [x, y, z]".into())),
            },
            ParamKind::Bool => v.as_bool().ok_or_else(|| bad(format!("expects true or false, got {v}")))?.into(),
            ParamKind::Text => v.as_str().ok_or_else(|| bad(format!("expects text, got {v}")))?.into(),
            ParamKind::Choice(of) => match v.as_str() {
                Some(s) if of.contains(&s) => s.into(),
                _ => return Err(bad(format!("must be one of {}", of.join(", ")))),
            },
            ParamKind::Json => v.clone(),
        })
    }
}

/// Resolved parameters: every spec with a default is present and in canonical form.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Params(pub Map<String, Value>);

impl Params {
    /// Fills missing values from the saved options, then from the factory defaults. Unknown names
    /// and wrong types are errors.
    pub fn resolve(
        specs: &[ParamSpec],
        given: &Map<String, Value>,
        saved: Option<&Map<String, Value>>,
        unit: LengthUnit,
    ) -> Result<Self, CommandError> {
        if let Some(name) = given.keys().find(|k| !specs.iter().any(|s| s.name == k.as_str())) {
            let known: Vec<_> = specs.iter().map(|s| s.name).collect();
            let problem = format!("is not a parameter here (known: {})", known.join(", "));
            return Err(CommandError::BadParameter { name: name.clone(), problem });
        }
        let mut out = Map::new();
        for s in specs {
            let saved = saved.filter(|_| s.option).and_then(|m| m.get(s.name));
            let value = match given.get(s.name).filter(|v| !v.is_null()).or(saved) {
                Some(v) => Some(s.canonical(v, unit)?),
                None => s.default.to_json(),
            };
            match value {
                Some(v) => {
                    out.insert(s.name.to_owned(), v);
                }
                None if s.default == ParamDefault::Required => {
                    let problem = "is required".to_owned();
                    return Err(CommandError::BadParameter { name: s.name.to_owned(), problem });
                }
                None => {}
            }
        }
        Ok(Params(out))
    }

    // Typed access after `resolve`. Asking for a name the spec does not define is a programming
    // error: it asserts in debug builds and reads as zero otherwise.

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }
    pub fn num(&self, name: &str) -> f64 {
        let v = self.opt_num(name);
        debug_assert!(v.is_some(), "no numeric parameter '{name}'");
        v.unwrap_or(0.0)
    }
    /// An angle parameter in radians.
    pub fn radians(&self, name: &str) -> f64 {
        self.num(name).to_radians()
    }
    pub fn int(&self, name: &str) -> i64 {
        let v = self.get(name).and_then(Value::as_i64);
        debug_assert!(v.is_some(), "no integer parameter '{name}'");
        v.unwrap_or(0)
    }
    /// An integer clamped to `u32`.
    pub fn count(&self, name: &str) -> u32 {
        self.int(name).clamp(0, i64::from(u32::MAX)) as u32
    }
    pub fn flag(&self, name: &str) -> bool {
        let v = self.get(name).and_then(Value::as_bool);
        debug_assert!(v.is_some(), "no bool parameter '{name}'");
        v.unwrap_or(false)
    }
    pub fn text(&self, name: &str) -> &str {
        let v = self.opt_text(name);
        debug_assert!(v.is_some(), "no text parameter '{name}'");
        v.unwrap_or("")
    }
    pub fn vec3(&self, name: &str) -> DVec3 {
        let v = self.opt_vec3(name);
        debug_assert!(v.is_some(), "no vector parameter '{name}'");
        v.unwrap_or(DVec3::ZERO)
    }
    pub fn opt_num(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(Value::as_f64)
    }
    pub fn opt_text(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }
    pub fn opt_flag(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(Value::as_bool)
    }
    pub fn opt_vec3(&self, name: &str) -> Option<DVec3> {
        let a = self.get(name)?.as_array()?;
        Some(DVec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
    }
}

/// Saved option-box settings per command. Part of the user profile, never of a document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OptionStore(BTreeMap<String, Map<String, Value>>);

impl OptionStore {
    pub fn get(&self, command: &str) -> Option<&Map<String, Value>> {
        self.0.get(command)
    }
    /// Keeps only values that are options of the command, and beside them the saved ones that no
    /// parameter has the name of: they may belong to a newer version.
    pub fn save(&mut self, command: &str, specs: &[ParamSpec], params: &Params) {
        let keep = |k: &str| specs.iter().any(|s| s.option && s.name == k);
        let map = self.0.entry(command.to_owned()).or_default();
        map.retain(|k, _| specs.iter().all(|s| s.name != k));
        map.extend(params.0.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), v.clone())));
    }
    /// Replaces the saved values of a command as they are.
    pub fn put(&mut self, command: &str, values: Map<String, Value>) {
        self.0.insert(command.to_owned(), values);
    }
    /// Drops saved values that the table of the command no longer allows and says which. Values with an
    /// unknown name stay: they do no harm and may belong to a newer version.
    pub fn drop_invalid(&mut self, command: &str, specs: &[ParamSpec]) -> Vec<CommandError> {
        let mut bad = Vec::new();
        if let Some(map) = self.0.get_mut(command) {
            map.retain(|k, v| {
                let Some(s) = specs.iter().find(|s| s.name == k) else { return true };
                s.canonical(v, LengthUnit::default()).map_err(|e| bad.push(e)).is_ok()
            });
        }
        bad
    }
    /// Back to factory defaults.
    pub fn reset(&mut self, command: &str) {
        self.0.remove(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SPECS: &[ParamSpec] = &[
        ParamSpec::length("width", "Width", 0.02).min(1e-6),
        ParamSpec::integer("sub", "Sub", 1).range(1.0, 10.0),
        ParamSpec::choice("axis", "Axis", &["x", "y"], "y"),
        ParamSpec::point("at", "At", [0.0; 3]),
        ParamSpec::angle("turn", "Turn", 0.0),
        ParamSpec::text("name", "Name").per_call(),
    ];

    fn resolve(v: Value) -> Result<Params, CommandError> {
        Params::resolve(SPECS, v.as_object().unwrap(), None, LengthUnit::Mm)
    }

    #[test]
    fn units_and_defaults() {
        let p = resolve(json!({"width": "1 in", "at": ["5", 0.01, "1 cm"], "turn": "1 rad"})).unwrap();
        assert!((p.num("width") - 0.0254).abs() < 1e-15);
        assert!((p.vec3("at") - DVec3::new(0.005, 0.01, 0.01)).length() < 1e-15);
        assert!((p.radians("turn") - 1.0).abs() < 1e-12);
        assert_eq!((p.int("sub"), p.text("axis"), p.opt_text("name")), (1, "y", None));
    }

    #[test]
    fn mistakes_are_named() {
        for (v, name) in [
            (json!({"widht": 1}), "widht"),
            (json!({"width": -1}), "width"),
            (json!({"sub": 1.5}), "sub"),
            (json!({"sub": 11}), "sub"),
            (json!({"axis": "q"}), "axis"),
            (json!({"at": [1, 2]}), "at"),
            (json!({"width": 1e20}), "width"),
            (json!({"at": [0, "1e300", 0]}), "at"),
            (json!({"turn": 1e308}), "turn"),
        ] {
            match resolve(v.clone()) {
                Err(CommandError::BadParameter { name: n, .. }) => assert_eq!(n, name),
                other => panic!("{v}: {other:?}"),
            }
        }
    }

    #[test]
    fn limits_are_shown_in_the_unit_of_the_document() {
        let text = |unit| SPECS[0].canonical(&json!(0), unit).unwrap_err().to_string();
        assert_eq!(text(LengthUnit::Mm), "width must be at least 0.001 mm");
        assert_eq!(text(LengthUnit::M), "width must be at least 0.001 mm");
    }

    #[test]
    fn saved_options_sit_between_given_and_factory() {
        let mut store = OptionStore::default();
        store.save("c", SPECS, &resolve(json!({"width": 0.5, "name": "n"})).unwrap());
        assert!(store.get("c").unwrap().get("name").is_none());
        store.0.get_mut("c").unwrap().insert("future".into(), json!(1));
        store.save("c", SPECS, &resolve(json!({"width": 0.5})).unwrap());
        assert_eq!(store.get("c").unwrap()["future"], 1);
        let p = Params::resolve(SPECS, &Map::new(), store.get("c"), LengthUnit::Mm).unwrap();
        assert_eq!(p.num("width"), 0.5);
        store.reset("c");
        assert_eq!(store.get("c"), None);
    }
}
