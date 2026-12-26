//! The byte form of JSON records, and small helpers to take them apart.

use serde_json::{Map, Value};
use std::fmt::Write;

/// UTF-8, keys sorted, no spaces, everything outside printable ASCII escaped. The same value always
/// gives the same bytes, and so the same digest.
pub(crate) fn to_bytes(v: &Value) -> Vec<u8> {
    let mut out = String::new();
    write_value(v, &mut out);
    out.into_bytes()
}

fn write_value(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            // Sorted here because another crate can switch serde_json's map to insertion order.
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_text(k, out);
                out.push(':');
                write_value(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(x, out);
            }
            out.push(']');
        }
        Value::String(s) => write_text(s, out),
        Value::Null | Value::Bool(_) | Value::Number(_) => {
            let _ = write!(out, "{v}");
        }
    }
}

fn write_text(s: &str, out: &mut String) {
    out.push('"');
    for unit in s.encode_utf16() {
        match char::from_u32(u32::from(unit)) {
            Some(c @ ('"' | '\\')) => out.extend(['\\', c]),
            Some('\n') => out.push_str("\\n"),
            Some('\r') => out.push_str("\\r"),
            Some('\t') => out.push_str("\\t"),
            Some(c @ ' '..='~') => out.push(c),
            _ => {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out.push('"');
}

/// Whole numbers without a fraction, like the existing files. Keeps every bit, negative zero too.
pub(crate) fn number(x: f64) -> Value {
    let whole = x.fract() == 0.0 && x.abs() < 1e15 && !(x == 0.0 && x.is_sign_negative());
    if whole { Value::from(x as i64) } else { Value::from(x) }
}

pub(crate) fn numbers(x: impl IntoIterator<Item = f64>) -> Value {
    x.into_iter().map(number).collect()
}

/// A record or a part of one. Errors name the field; the caller adds the record.
pub(crate) trait Fields {
    fn field(&self, name: &str) -> Result<&Value, String>;
    fn text(&self, name: &str) -> Result<&str, String>;
    fn flag(&self, name: &str) -> Result<bool, String>;
    fn parsed<T: std::str::FromStr<Err: std::fmt::Display>>(&self, name: &str) -> Result<T, String>;
    /// Alias to digest.
    fn refs(&self) -> Result<Vec<(&str, &str)>, String>;
    fn reference(&self, alias: &str) -> Result<&str, String>;
}

impl Fields for Map<String, Value> {
    fn field(&self, name: &str) -> Result<&Value, String> {
        self.get(name).ok_or_else(|| format!("'{name}' is missing"))
    }
    fn text(&self, name: &str) -> Result<&str, String> {
        self.field(name)?.as_str().ok_or_else(|| format!("'{name}' is not text"))
    }
    /// False when absent.
    fn flag(&self, name: &str) -> Result<bool, String> {
        self.get(name).map_or(Ok(false), |v| v.as_bool().ok_or_else(|| format!("'{name}' is not true or false")))
    }
    fn parsed<T: std::str::FromStr<Err: std::fmt::Display>>(&self, name: &str) -> Result<T, String> {
        self.text(name)?.parse().map_err(|e| format!("'{name}': {e}"))
    }
    fn refs(&self) -> Result<Vec<(&str, &str)>, String> {
        let Some(v) = self.get("refs") else { return Ok(Vec::new()) };
        let map = v.as_object().ok_or("'refs' is not an object")?;
        map.iter()
            .map(|(alias, v)| match v.as_str() {
                Some(d) if is_digest(d) => Ok((alias.as_str(), d)),
                _ => Err(format!("reference '{alias}' is not a digest")),
            })
            .collect()
    }
    fn reference(&self, alias: &str) -> Result<&str, String> {
        let found = self.refs()?.into_iter().find(|(a, _)| *a == alias);
        found.map(|(_, d)| d).ok_or_else(|| format!("there is no reference '{alias}'"))
    }
}

pub(crate) fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bytes_are_sorted_escaped_and_exact() {
        let v = json!({"b": [1, 0.1, -0.0], "a": "é\"\u{1F600}\n\u{7f}", "c": null});
        let text = String::from_utf8(to_bytes(&v)).unwrap();
        assert_eq!(text, r#"{"a":"\u00e9\"\ud83d\ude00\n\u007f","b":[1,0.1,-0.0],"c":null}"#);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
        for x in [0.1 + 0.2, f64::MIN_POSITIVE, 5e-324, 1e300, -0.0, 3.0, 1e15, 0.020099999999999996] {
            let back: f64 = serde_json::from_slice(&to_bytes(&number(x))).unwrap();
            assert_eq!(back.to_bits(), x.to_bits());
        }
    }
}
