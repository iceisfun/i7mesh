//! Original line icons, drawn as vectors so they stay sharp at every display scale.
//!
//! An icon is a list of strokes on a 100 by 100 field, separated by `|`: `l` open line, `p` closed
//! outline, `f` filled polygon (all followed by x y pairs), `c` circle and `d` dot (x y radius),
//! `h` closed outline at half strength for context, `a` like `f` in the accent colour.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

const ICONS: &[(&str, &str)] = &[
    // Tools.
    ("tool.select", "p 28 12 28 78 45 62 57 88 69 82 57 57 80 56"),
    ("tool.move", "l 50 14 50 86|l 14 50 86 50|f 50 6 40 22 60 22|f 50 94 40 78 60 78|f 6 50 22 40 22 60|f 94 50 78 40 78 60"),
    ("tool.rotate", "l 78 30 66 19 50 15 32 20 19 34 15 52 21 69 35 81 52 85 69 79 81 66|f 92 40 66 40 82 18|d 50 50 6"),
    ("tool.scale", "p 14 56 44 56 44 86 14 86|h 14 14 86 14 86 86 14 86|l 50 50 76 24|f 86 14 82 36 64 18"),
    ("tool.multi_cut", "h 12 24 88 24 88 88 12 88|l 8 66 92 40|f 60 4 72 8 58 48 52 46|d 12 65 5|d 88 41 5"),
    ("tool.soft_select", "c 50 50 12|h 50 22 74 36 74 64 50 78 26 64 26 36|h 50 6 88 28 88 72 50 94 12 72 12 28"),
    ("tool.pivot_mode", "c 50 50 16|l 50 8 50 92|l 8 50 92 50"),
    // Primitives.
    ("create.box", "p 50 10 88 28 88 70 50 90 12 70 12 28|l 12 28 50 46 88 28|l 50 46 50 90"),
    ("create.plane", "p 34 28 94 28 66 74 6 74|h 64 28 36 74 36 74|h 20 51 80 51 80 51"),
    ("create.sphere", "c 50 50 40|l 10 50 24 60 50 65 76 60 90 50|l 50 10 38 26 34 50 38 74 50 90"),
    ("create.icosphere", "p 50 10 86 30 86 70 50 90 14 70 14 30|p 50 30 70 62 30 62|l 50 10 50 30|l 86 70 70 62|l 14 70 30 62"),
    ("create.cylinder", "p 18 24 34 14 66 14 82 24 66 34 34 34|l 18 24 18 78 34 88 66 88 82 78 82 24"),
    ("create.cone", "l 14 76 50 8 86 76|p 14 76 32 66 68 66 86 76 68 88 32 88"),
    ("create.torus", "p 8 50 26 28 74 28 92 50 74 74 26 74|p 32 49 42 42 58 42 68 49 58 56 42 56"),
    (
        "create.pipe",
        "p 14 26 32 14 68 14 86 26 68 38 32 38|p 34 26 42 21 58 21 66 26 58 31 42 31|l 14 26 14 76 32 88 68 88 86 76 86 26",
    ),
    ("create.disc", "p 8 50 24 30 76 30 92 50 76 72 24 72|l 8 50 92 50|l 24 30 76 72|l 76 30 24 72"),
    ("create.datum", "l 50 8 50 92|l 8 50 92 50|c 50 50 14"),
    // Edit Mesh.
    ("edit_mesh.extrude", "h 14 60 86 60 86 92 14 92|p 32 38 68 38 68 60 32 60|l 50 34 50 14|a 50 4 38 20 62 20"),
    (
        "edit_mesh.inset",
        "p 10 10 90 10 90 90 10 90|a 34 34 66 34 66 66 34 66|l 10 10 34 34|l 90 10 66 34|l 90 90 66 66|l 10 90 34 66",
    ),
    ("edit_mesh.bevel", "l 10 90 10 44 44 10 90 10 90 90 10 90|a 10 44 44 10 56 10 10 56"),
    ("edit_mesh.bridge", "p 6 16 28 16 28 84 6 84|p 72 16 94 16 94 84 72 84|a 28 34 72 34 72 66 28 66"),
    ("edit_mesh.insert_loop", "p 10 18 90 18 90 82 10 82|h 10 50 90 50 90 50|a 54 10 62 10 62 90 54 90"),
    ("edit_mesh.merge", "l 14 14 44 44|l 86 14 56 44|l 14 86 44 56|l 86 86 56 56|a 40 40 60 40 60 60 40 60"),
    (
        "edit_mesh.dissolve",
        "p 10 18 90 18 90 82 10 82|h 50 18 50 34 50 34|h 50 66 50 82 50 82|a 38 44 44 38 62 56 56 62|a 56 38 62 44 44 62 38 56",
    ),
    ("edit_mesh.fill_hole", "p 10 10 90 10 90 90 10 90|a 50 28 72 50 50 72 28 50"),
    ("edit_mesh.connect", "p 10 18 90 18 90 82 10 82|a 47 18 53 18 53 82 47 82|d 50 18 7|d 50 82 7"),
    // Mesh.
    ("mesh.mirror", "p 8 82 40 82 40 24|a 60 24 60 82 92 82|h 50 6 50 94 50 94"),
    ("mesh.smooth", "h 10 10 90 10 90 90 10 90|c 50 50 38"),
    ("mesh.combine", "p 8 8 60 8 60 40 92 40 92 92 40 92 40 60 8 60"),
    ("mesh.separate", "p 8 8 44 8 44 44 8 44|p 56 56 92 56 92 92 56 92"),
    ("mesh.boolean_union", "f 8 8 62 8 62 38 92 38 92 92 38 92 38 62 8 62"),
    ("mesh.boolean_difference", "f 8 8 62 8 62 38 38 38 38 62 8 62|h 38 38 92 38 92 92 38 92"),
    ("mesh.boolean_intersection", "p 8 8 62 8 62 62 8 62|p 38 38 92 38 92 92 38 92|a 38 38 62 38 62 62 38 62"),
    (
        "mesh.boolean_swap",
        "p 8 8 50 8 50 50 8 50|f 50 50 92 50 92 92 50 92|l 62 18 82 18 82 36|a 82 44 74 32 90 32|l 38 82 18 82 18 64|a 18 56 10 68 26 68",
    ),
    ("mesh.boolean_release", "p 8 30 50 30 50 92 8 92|h 58 8 92 8 92 42 58 42|l 40 60 66 34|a 72 28 56 32 68 44"),
    ("mesh.boolean_bake", "f 8 40 62 40 62 62 40 62 40 92 8 92|l 74 8 74 34|a 74 44 64 30 84 30"),
    ("select.cut_faces", "p 8 8 62 8 62 38 92 38 92 92 8 92|a 38 38 62 38 62 62 92 62 92 74 50 74 50 50 38 50"),
    ("select.boolean_partner", "p 8 8 52 8 52 52 8 52|h 48 48 92 48 92 92 48 92|a 62 10 90 10 90 38"),
    // A target of a live boolean: a body with a bite, and what bites.
    ("boolean.target", "f 6 6 94 6 94 40 50 40 50 94 6 94|p 62 54 94 54 94 94 62 94"),
    ("mesh.triangulate", "p 10 14 90 14 90 86 10 86|l 10 86 90 14"),
    ("mesh.validate", "c 42 42 30|l 64 64 92 92|l 28 42 38 53 57 31"),
    ("mesh.cleanup", "l 88 8 52 50|p 40 44 58 62 40 92 8 60|l 30 70 40 80"),
    ("mesh.reverse", "h 10 58 50 40 90 58 50 78|l 34 40 34 12|f 34 4 26 18 42 18|l 66 62 66 88|f 66 96 58 82 74 82"),
    // Objects.
    ("edit.duplicate", "p 8 30 66 30 66 92 8 92|l 32 30 32 8 92 8 92 70 66 70"),
    ("edit.duplicate_special", "p 6 44 38 44 38 92 6 92|l 32 36 32 28 66 28 66 78 46 78|l 60 20 60 12 94 12 94 64 74 64"),
    ("edit.group", "p 8 16 38 16 48 28 92 28 92 84 8 84"),
    ("edit.delete", "l 14 24 86 24|l 38 24 38 10 62 10 62 24|p 24 24 76 24 70 92 30 92"),
    ("modify.match_transform", "h 8 40 44 40 44 92 8 92|p 56 8 92 8 92 60 56 60|l 36 30 50 18|a 56 12 40 14 50 28"),
    ("modify.align", "l 10 6 10 94|p 20 18 88 18 88 42 20 42|p 20 58 60 58 60 82 20 82"),
    ("modify.center_pivot", "h 10 10 90 10 90 90 10 90|c 50 50 14|l 50 26 50 74|l 26 50 74 50"),
    ("modify.freeze", "l 50 6 50 94|l 12 28 88 72|l 88 28 12 72|l 38 12 50 24 62 12|l 38 88 50 76 62 88"),
    // Selection modes and snapping.
    ("mode.object", "f 50 10 88 28 88 70 50 90 12 70 12 28"),
    ("mode.vertex", "h 16 20 84 20 84 84 16 84|a 2 6 32 6 32 36 2 36"),
    ("mode.edge", "h 16 20 84 20 84 84 16 84|a 9 14 23 14 23 90 9 90"),
    ("mode.face", "a 16 20 84 20 84 84 16 84|p 16 20 84 20 84 84 16 84"),
    ("snap.grid", "l 6 32 94 32|l 6 68 94 68|l 32 6 32 94|l 68 6 68 94|a 54 18 82 18 82 46 54 46"),
    ("snap.edge", "l 6 88 94 20|a 34 38 62 38 62 66 34 66"),
    ("snap.vertex", "l 10 90 50 30 90 90|a 36 14 64 14 64 42 36 42"),
    ("snap.step", "l 8 88 8 64 34 64 34 40 60 40 60 16 90 16"),
    // Layouts.
    ("layout.single", "p 8 14 92 14 92 86 8 86"),
    ("layout.two_side", "p 8 14 92 14 92 86 8 86|l 50 14 50 86"),
    ("layout.two_stacked", "p 8 14 92 14 92 86 8 86|l 8 50 92 50"),
    ("layout.four", "p 8 14 92 14 92 86 8 86|l 50 14 50 86|l 8 50 92 50"),
    // Outliner.
    ("node.mesh", "p 50 10 88 28 88 70 50 90 12 70 12 28|l 12 28 50 46 88 28|l 50 46 50 90"),
    ("node.group", "p 8 16 38 16 48 28 92 28 92 84 8 84"),
    ("node.datum", "l 50 8 50 92|l 8 50 92 50|c 50 50 14"),
    ("eye.open", "p 4 50 26 27 50 20 74 27 96 50 74 73 50 80 26 73|d 50 50 15"),
    ("eye.shut", "l 4 44 26 60 50 66 74 60 96 44|l 26 60 18 76|l 50 66 50 84|l 74 60 82 76"),
    ("lock", "f 18 46 82 46 82 92 18 92|l 32 46 32 26 42 12 58 12 68 26 68 46"),
    ("open", "f 14 30 86 30 50 76"),
    ("closed", "f 30 14 30 86 76 50"),
];

pub(crate) fn exists(name: &str) -> bool {
    ICONS.iter().any(|(n, _)| *n == name)
}

/// Draws the icon as large as fits into a square in the middle of `rect`.
pub(crate) fn paint(painter: &Painter, rect: Rect, name: &str, color: Color32) {
    let Some((_, text)) = ICONS.iter().find(|(n, _)| *n == name) else { return };
    let side = rect.width().min(rect.height());
    let origin = rect.center() - egui::Vec2::splat(side * 0.5);
    let line = Stroke::new((side / 15.0).clamp(1.0, 2.5), color);
    let enabled = color.a() == 255;
    for part in text.split('|') {
        let Some((kind, numbers)) = parse(part) else { continue };
        let points =
            || numbers.as_chunks::<2>().0.iter().map(|p| origin + egui::vec2(p[0], p[1]) * side / 100.0).collect::<Vec<Pos2>>();
        painter.add(match (kind, &numbers[..]) {
            ('c' | 'd', [x, y, r]) => {
                let (at, r) = (origin + egui::vec2(*x, *y) * side / 100.0, r * side / 100.0);
                if kind == 'c' { Shape::circle_stroke(at, r, line) } else { Shape::circle_filled(at, r, color) }
            }
            ('l', _) => Shape::line(points(), line),
            ('p', _) => Shape::closed_line(points(), line),
            ('h', _) => Shape::closed_line(points(), Stroke::new(line.width, color.gamma_multiply(0.65))),
            // Filled shapes may be concave (letters L and the like), which egui's fill does not do.
            ('f' | 'a', _) => fill(points(), if kind == 'a' && enabled { crate::theme::of(painter.ctx()).accent } else { color }),
            _ => continue,
        });
    }
}

fn parse(part: &str) -> Option<(char, Vec<f32>)> {
    let (kind, rest) = part.split_at_checked(1)?;
    Some((kind.chars().next()?, rest.split_whitespace().filter_map(|n| n.parse().ok()).collect()))
}

/// Ear clipping; the icons have a dozen corners at most.
fn fill(mut p: Vec<Pos2>, color: Color32) -> Shape {
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let area: f32 = (0..p.len()).map(|i| cross(Pos2::ZERO, p[i], p[(i + 1) % p.len()])).sum();
    if area < 0.0 {
        p.reverse();
    }
    let mut mesh = egui::Mesh::default();
    let mut left: Vec<usize> = (0..p.len()).collect();
    p.iter().for_each(|at| mesh.colored_vertex(*at, color));
    while left.len() >= 3 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (left[(i + n - 1) % n], left[i], left[(i + 1) % n]);
            let inside = |q: usize| [(a, b), (b, c), (c, a)].iter().all(|&(s, t)| cross(p[s], p[t], p[q]) > 0.0);
            cross(p[a], p[b], p[c]) > 0.0 && !left.iter().any(|&q| inside(q))
        });
        // Only points on one line are left over.
        let Some(i) = ear else { break };
        let index = |k: usize| u32::try_from(left[k]).unwrap_or(0);
        mesh.add_triangle(index((i + n - 1) % n), index(i), index((i + 1) % n));
        left.remove(i);
    }
    Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_well_formed() {
        for (i, (name, text)) in ICONS.iter().enumerate() {
            assert!(ICONS[..i].iter().all(|(n, _)| n != name), "{name} twice");
            for part in text.split('|') {
                let (kind, numbers) = parse(part).unwrap();
                let count = part[1..].split_whitespace().count();
                assert_eq!(numbers.len(), count, "{name}: {part}");
                assert!(numbers.iter().all(|n| (0.0..=100.0).contains(n)), "{name}: {part}");
                match kind {
                    'c' | 'd' => assert_eq!(count, 3, "{name}: {part}"),
                    'l' => assert!(count >= 4 && count % 2 == 0, "{name}: {part}"),
                    'p' | 'f' | 'h' | 'a' => assert!(count >= 6 && count % 2 == 0, "{name}: {part}"),
                    _ => panic!("{name}: {part}"),
                }
            }
        }
    }

    #[test]
    fn concave_shapes_are_filled_exactly() {
        let l = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (4.0, 4.0), (4.0, 10.0), (0.0, 10.0)];
        let Shape::Mesh(m) = fill(l.map(Pos2::from).to_vec(), Color32::WHITE) else { panic!() };
        let area: f32 = m
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].pos);
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() * 0.5
            })
            .sum();
        assert!((area - 64.0).abs() < 1e-3, "{area}");
    }
}
