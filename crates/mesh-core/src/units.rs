//! Unit-aware numeric entry: `25 mm`, `1/8 in`, `1' 6 1/2"`, `50 mm - 1/8 in`, `+=5 mm`, `*=2`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthUnit {
    #[default]
    Mm,
    Cm,
    M,
    In,
    Ft,
}

impl LengthUnit {
    pub const ALL: [LengthUnit; 5] = [LengthUnit::Mm, LengthUnit::Cm, LengthUnit::M, LengthUnit::In, LengthUnit::Ft];

    pub const fn metres(self) -> f64 {
        match self {
            LengthUnit::Mm => 0.001,
            LengthUnit::Cm => 0.01,
            LengthUnit::M => 1.0,
            LengthUnit::In => 0.0254,
            LengthUnit::Ft => 0.3048,
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            LengthUnit::Mm => "mm",
            LengthUnit::Cm => "cm",
            LengthUnit::M => "m",
            LengthUnit::In => "in",
            LengthUnit::Ft => "ft",
        }
    }

    pub fn from_symbol(s: &str) -> Option<Self> {
        Some(match s {
            "mm" => LengthUnit::Mm,
            "cm" => LengthUnit::Cm,
            "m" => LengthUnit::M,
            "in" | "\"" => LengthUnit::In,
            "ft" | "'" => LengthUnit::Ft,
            _ => return None,
        })
    }

    /// Number without the symbol, trimmed: `12.5`, `-0.003`.
    pub fn format_value(self, metres: f64) -> String {
        format_number(metres / self.metres())
    }

    /// Number and symbol: `12.5 mm`.
    pub fn format(self, metres: f64) -> String {
        format!("{} {}", self.format_value(metres), self.symbol())
    }
}

/// Up to six decimals, trailing zeros and negative zero removed.
pub fn format_number(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// Up to five digits that matter, for results that are read rather than typed again.
pub fn format_short(v: f64) -> String {
    let before_point = v.abs().max(1.0).log10().floor() as usize + 1;
    let s = format!("{v:.*}", 5usize.saturating_sub(before_point));
    // Only zeros behind the point are noise.
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// Worded to follow the name of the field: "Width must not be empty".
#[derive(Clone, Debug, PartialEq, Error)]
pub enum UnitError {
    #[error("must not be empty")]
    Empty,
    #[error("is not a number: '{0}'")]
    NotANumber(String),
    #[error("has a unit that does not fit here: '{0}'")]
    UnknownUnit(String),
    #[error("divides by zero")]
    DivisionByZero,
}

/// What a numeric field asks for. Lengths are metres, angles are degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ValueEdit {
    Set(f64),
    /// `+=x` and `-=x`.
    Add(f64),
    /// `*=x` and `/=x`.
    Multiply(f64),
}

impl ValueEdit {
    pub fn apply(self, old: f64) -> f64 {
        match self {
            ValueEdit::Set(v) => v,
            ValueEdit::Add(d) => old + d,
            ValueEdit::Multiply(f) => old * f,
        }
    }

    pub fn is_relative(self) -> bool {
        !matches!(self, ValueEdit::Set(_))
    }

    /// `default_unit` applies to numbers written without a unit.
    pub fn parse_length(text: &str, default_unit: LengthUnit) -> Result<Self, UnitError> {
        parse_edit(text, |t| parse_length(t, default_unit))
    }

    /// Degrees, or `rad` when written.
    pub fn parse_angle(text: &str) -> Result<Self, UnitError> {
        parse_edit(text, parse_angle_deg)
    }

    pub fn parse_plain(text: &str) -> Result<Self, UnitError> {
        parse_edit(text, |t| sum(t, false, |unit| unit.is_empty().then_some(1.0)))
    }
}

fn parse_edit(text: &str, value: impl Fn(&str) -> Result<f64, UnitError>) -> Result<ValueEdit, UnitError> {
    let t = text.trim();
    let factor = |t: &str| ValueEdit::parse_plain(t).map(|e| e.apply(0.0));
    if let Some(rest) = t.strip_prefix("+=") {
        value(rest).map(ValueEdit::Add)
    } else if let Some(rest) = t.strip_prefix("-=") {
        value(rest).map(|v| ValueEdit::Add(-v))
    } else if let Some(rest) = t.strip_prefix("*=") {
        plain_only(rest, factor).map(ValueEdit::Multiply)
    } else if let Some(rest) = t.strip_prefix("/=") {
        match plain_only(rest, factor)? {
            0.0 => Err(UnitError::DivisionByZero),
            v => Ok(ValueEdit::Multiply(1.0 / v)),
        }
    } else {
        value(t).map(ValueEdit::Set)
    }
}

fn plain_only(t: &str, f: impl Fn(&str) -> Result<f64, UnitError>) -> Result<f64, UnitError> {
    let t = t.trim();
    if t.contains('=') { Err(UnitError::NotANumber(t.to_owned())) } else { f(t) }
}

/// Metres. `1 ft 6 in` is one length, and a sign before it applies to all of it.
pub fn parse_length(text: &str, default_unit: LengthUnit) -> Result<f64, UnitError> {
    sum(text, true, |unit| {
        if unit.is_empty() { Some(default_unit) } else { LengthUnit::from_symbol(unit) }.map(LengthUnit::metres)
    })
}

/// Degrees.
pub fn parse_angle_deg(text: &str) -> Result<f64, UnitError> {
    sum(text, false, |unit| match unit {
        "" | "deg" | "\u{b0}" => Some(1.0),
        "rad" => Some(1f64.to_degrees()),
        _ => None,
    })
}

/// Adds and subtracts numbers with units. `scale` knows the units, the empty one included. With
/// `compound`, further numbers with a unit may follow the first without a sign, as in `1 ft 6 in`.
fn sum(text: &str, compound: bool, scale: impl Fn(&str) -> Option<f64>) -> Result<f64, UnitError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(UnitError::Empty);
    }
    let not_a_number = |t: &str| UnitError::NotANumber(t.to_owned());
    let (mut rest, mut total, mut sign, mut follows) = (text, 0.0, 1.0, false);
    loop {
        if let Some(after) = rest.strip_prefix(['+', '-']) {
            sign = if rest.starts_with('-') { -1.0 } else { 1.0 };
            rest = after.trim_start();
            follows = false;
            if rest.is_empty() {
                return Err(not_a_number(text));
            }
        }
        let (v, tail) = split_number(rest)?;
        let end = tail.find(|c: char| c.is_ascii_digit() || c.is_whitespace() || "+-.".contains(c)).unwrap_or(tail.len());
        let unit = tail[..end].to_ascii_lowercase();
        if follows && (!compound || unit.is_empty()) {
            return Err(UnitError::UnknownUnit(rest.to_owned()));
        }
        total += sign * v * scale(&unit).ok_or(UnitError::UnknownUnit(unit))?;
        rest = tail[end..].trim_start();
        follows = true;
        if rest.is_empty() {
            return if total.is_finite() { Ok(total) } else { Err(not_a_number(text)) };
        }
    }
}

/// Leading number (`2`, `-1.5e-3`, `1/8`, `3 1/2`) and the trimmed remainder.
fn split_number(text: &str) -> Result<(f64, &str), UnitError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(UnitError::Empty);
    }
    let (whole, rest) = decimal(text)?;
    if let Some(den) = rest.trim_start().strip_prefix('/') {
        let (d, rest) = decimal(den.trim_start())?;
        return divide(whole, d).map(|v| (v, rest.trim_start()));
    }
    // Mixed number: "3 1/2".
    if rest.starts_with(char::is_whitespace)
        && let Ok((num, after)) = decimal(rest.trim_start())
        && !rest.trim_start().starts_with(['+', '-'])
        && let Some(den) = after.trim_start().strip_prefix('/')
    {
        let (d, rest) = decimal(den.trim_start())?;
        let fraction = divide(num, d)?;
        let v = if whole.is_sign_negative() { whole - fraction } else { whole + fraction };
        return Ok((v, rest.trim_start()));
    }
    Ok((whole, rest.trim_start()))
}

fn divide(a: f64, b: f64) -> Result<f64, UnitError> {
    if b == 0.0 { Err(UnitError::DivisionByZero) } else { Ok(a / b) }
}

fn decimal(text: &str) -> Result<(f64, &str), UnitError> {
    let b = text.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    i = digits(i);
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let end = digits(j);
        if end > j {
            i = end;
        }
    }
    match text[..i].parse::<f64>() {
        Ok(v) if v.is_finite() => Ok((v, &text[i..])),
        _ => Err(UnitError::NotANumber(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(text: &str) -> f64 {
        parse_length(text, LengthUnit::Mm).unwrap() * 1000.0
    }

    #[test]
    fn short_numbers() {
        let text = [0.0, -0.000001, 13.341_664, 1234.567, 123_456.7, 0.5, 1000.0, 99.999_9].map(format_short);
        assert_eq!(text, ["0", "0", "13.342", "1234.6", "123457", "0.5", "1000", "100"]);
    }

    #[test]
    fn lengths() {
        for (text, want) in [
            ("25 mm", 25.0),
            ("25", 25.0),
            ("2.5cm", 25.0),
            ("1/8 in", 3.175),
            ("3 1/2 in", 88.9),
            ("1 ft 6 in", 457.2),
            ("1' 6 1/2\"", 469.9),
            ("-1 ft 6 in", -457.2),
            ("1e-3 m", 1.0),
            ("  .5 ", 0.5),
            ("1 in + 5 mm", 30.4),
            ("50-2.5", 47.5),
            ("2 ft - 1 ft 6 in + 1 mm", 153.4),
            ("-1 ft 6 in + 7.2 mm", -450.0),
            ("3 1/2 in - 1/2 in", 76.2),
            ("5 mm - -2 mm", 7.0),
        ] {
            assert!((mm(text) - want).abs() < 1e-9, "{text}: {}", mm(text));
        }
        assert!((parse_length("2", LengthUnit::M).unwrap() - 2.0).abs() < 1e-15);
    }

    #[test]
    fn rejected_lengths() {
        let bad = |t| parse_length(t, LengthUnit::Mm).unwrap_err();
        assert_eq!(bad(""), UnitError::Empty);
        assert_eq!(bad("1/0 in"), UnitError::DivisionByZero);
        assert!(matches!(bad("abc"), UnitError::NotANumber(_)));
        assert!(matches!(bad("5 deg"), UnitError::UnknownUnit(_)));
        for text in ["5 mm -", "+", "5 mm * 2 mm", "5 ++", "1e308 m + 1e308 m"] {
            assert!(matches!(bad(text), UnitError::NotANumber(_) | UnitError::UnknownUnit(_)), "{text}");
        }
        assert!(matches!(bad("nan"), UnitError::NotANumber(_)));
        assert!(matches!(bad("5 6 7"), UnitError::UnknownUnit(_) | UnitError::NotANumber(_)));
    }

    #[test]
    fn relative_entries() {
        let e = |t| ValueEdit::parse_length(t, LengthUnit::Mm).unwrap();
        assert!((e("+=5 mm").apply(0.02) - 0.025).abs() < 1e-15);
        assert!((e("-=1").apply(0.02) - 0.019).abs() < 1e-15);
        assert_eq!(e("*=2").apply(0.02), 0.04);
        assert_eq!(e("/=4").apply(0.02), 0.005);
        assert!(ValueEdit::parse_length("*=2 mm", LengthUnit::Mm).is_err());
        assert_eq!(ValueEdit::parse_length("/=0", LengthUnit::Mm), Err(UnitError::DivisionByZero));
        assert!(!e("-5").is_relative());
        assert!((e("+=1 in - 5.4 mm").apply(0.0) - 0.02).abs() < 1e-15);
        let plain = |t| ValueEdit::parse_plain(t);
        assert_eq!((plain("3 + 1/2"), plain("*=2 - 1/2")), (Ok(ValueEdit::Set(3.5)), Ok(ValueEdit::Multiply(1.5))));
        assert!(plain("5 6").is_err() && plain("5 mm").is_err());
    }

    #[test]
    fn angles_and_formatting() {
        assert_eq!(ValueEdit::parse_angle("45 deg").unwrap(), ValueEdit::Set(45.0));
        assert_eq!(parse_angle_deg("90 - 22.5\u{b0}"), Ok(67.5));
        assert!(parse_angle_deg("90 deg 30 deg").is_err());
        assert!((parse_angle_deg("3.141592653589793 rad").unwrap() - 180.0).abs() < 1e-9);
        assert_eq!(LengthUnit::Mm.format(0.0125), "12.5 mm");
        assert_eq!(LengthUnit::Mm.format(-1e-12), "0 mm");
        assert_eq!(format_number(100.0), "100");
    }
}
