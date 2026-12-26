//! A small stroke font for marks inside the 3D view: digits, sign, point and the axis letters.

use mesh_core::DVec2;

/// Letter width and distance to the next letter, in units of the height.
const WIDTH: f64 = 0.55;
const ADVANCE: f64 = 0.80;

/// Polylines on a grid 2 wide and 4 high, y down.
fn glyph(c: char) -> &'static [&'static [(u8, u8)]] {
    match c {
        '0' => &[&[(0, 0), (2, 0), (2, 4), (0, 4), (0, 0)]],
        '1' => &[&[(0, 1), (1, 0), (1, 4)], &[(0, 4), (2, 4)]],
        '2' => &[&[(0, 0), (2, 0), (2, 2), (0, 2), (0, 4), (2, 4)]],
        '3' => &[&[(0, 0), (2, 0), (2, 4), (0, 4)], &[(0, 2), (2, 2)]],
        '4' => &[&[(0, 0), (0, 2), (2, 2)], &[(2, 0), (2, 4)]],
        '5' => &[&[(2, 0), (0, 0), (0, 2), (2, 2), (2, 4), (0, 4)]],
        '6' => &[&[(2, 0), (0, 0), (0, 4), (2, 4), (2, 2), (0, 2)]],
        '7' => &[&[(0, 0), (2, 0), (1, 4)]],
        '8' => &[&[(0, 0), (2, 0), (2, 4), (0, 4), (0, 0)], &[(0, 2), (2, 2)]],
        '9' => &[&[(2, 2), (0, 2), (0, 0), (2, 0), (2, 4), (0, 4)]],
        '-' => &[&[(0, 2), (2, 2)]],
        '.' => &[&[(1, 4), (1, 4)]],
        'X' => &[&[(0, 0), (2, 4)], &[(2, 0), (0, 4)]],
        'Y' => &[&[(0, 0), (1, 2), (2, 0)], &[(1, 2), (1, 4)]],
        'Z' => &[&[(0, 0), (2, 0), (0, 4), (2, 4)]],
        _ => &[],
    }
}

/// Segments of a text whose top left corner is the origin and whose height is 1. A segment with equal
/// ends is a dot.
pub(crate) fn strokes(text: &str) -> impl Iterator<Item = [DVec2; 2]> {
    text.chars().enumerate().flat_map(|(i, c)| {
        let at = move |(x, y): (u8, u8)| DVec2::new(i as f64 * ADVANCE + f64::from(x) * WIDTH * 0.5, f64::from(y) * 0.25);
        glyph(c).iter().flat_map(move |line| line.windows(2).map(move |w| [at(w[0]), at(w[1])]))
    })
}

pub(crate) fn width(text: &str) -> f64 {
    (text.chars().count() as f64 * ADVANCE - (ADVANCE - WIDTH)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_complete_and_stay_in_their_box() {
        for c in "0123456789.-XYZ".chars() {
            assert!(!glyph(c).is_empty(), "{c}");
        }
        let text = "-120.5";
        for p in strokes(text).flatten() {
            assert!(p.cmpge(DVec2::ZERO).all() && p.x <= width(text) + 1e-9 && p.y <= 1.0);
        }
    }
}
