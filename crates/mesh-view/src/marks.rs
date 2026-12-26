//! Line art that belongs to the view and not to the model: the grid, the origin, datums and the axes
//! in the corner. Positions are relative to the eye.

use crate::render::{LineInstance, f32x3, rgba8};
use crate::{FrameInput, GridSettings, Palette, View, text};
use mesh_core::{Aabb, DVec2, DVec3, NodeId};

fn axis_color(p: &Palette, d: DVec3) -> [f32; 4] {
    if d == DVec3::X {
        p.axis_x
    } else if d == DVec3::Y {
        p.axis_y
    } else {
        p.axis_z
    }
}

fn axis_name(d: DVec3) -> &'static str {
    if d == DVec3::X {
        "X"
    } else if d == DVec3::Y {
        "Y"
    } else {
        "Z"
    }
}

pub(crate) fn grid(input: &FrameInput<'_>, out: &mut Vec<LineInstance>) {
    let lines = input.display.show_grid;
    let axes = input.display.show_axis_lines && input.grid.show_axes;
    grid_lines(input, lines, axes, out);
    if axes {
        axis_names(input, out);
    }
    if input.grid.show_labels && (lines || axes) {
        labels(input, out);
    }
}

/// Lines of the fixed-extent grid in the plane of the view, relative to the eye. Positions come from
/// integer cell indices, so they do not drift.
fn grid_lines(input: &FrameInput<'_>, lines: bool, axes: bool, out: &mut Vec<LineInstance>) {
    let g = input.grid;
    let p = input.palette;
    let eye = input.view.camera.eye();
    let (u, v) = input.view.camera.preset.grid_axes();
    let step = g.minor_step();
    if !(step > 0.0 && g.extent > 0.0) {
        return;
    }
    let sub = i64::from(g.subdivisions.max(1));
    let n = (g.extent / step + 1e-9).floor() as i64;
    let mut line = |along: DVec3, across: DVec3, at: f64, color: [f32; 4], width: f32| {
        let c = across * at;
        out.push(LineInstance {
            a: f32x3(c - along * g.extent - eye),
            width,
            b: f32x3(c + along * g.extent - eye),
            color: rgba8(color),
        });
    };
    // Minor lines fade out as they come closer than a few points, instead of turning into a pattern.
    let spacing = step / input.view.camera.height_at_focus() * input.view.size.y;
    let strength = ((spacing - 2.0) / 4.0).clamp(0.0, 1.0) as f32;
    let show_minor = g.show_minor && strength > 0.0 && n as usize <= GridSettings::MAX_LINES / 4;
    let [r, gr, b, a] = p.grid_minor;
    let minor = [r, gr, b, a * strength];
    let stride = if show_minor { 1 } else { sub };
    // Minor first, so the major lines and the axes cover them.
    for major in [false, true] {
        let mut i = -(n / stride) * stride;
        while lines && i <= n && out_len_ok(n, stride) {
            let is_major = i % sub == 0;
            if is_major == major && !(i == 0 && axes) {
                let (color, width) = if major { (p.grid_major, 1.0) } else { (minor, 1.0) };
                line(u, v, i as f64 * step, color, width);
                line(v, u, i as f64 * step, color, width);
            }
            i += stride;
        }
    }
    if axes {
        line(u, v, 0.0, axis_color(p, u), 2.0);
        line(v, u, 0.0, axis_color(p, v), 2.0);
    }
}

fn out_len_ok(n: i64, stride: i64) -> bool {
    (n / stride) as usize <= GridSettings::MAX_LINES / 4
}

/// Text standing upright at a world point, `offset` points right of and below it.
fn write_at(
    input: &FrameInput<'_>,
    at: DVec3,
    offset: DVec2,
    size: f64,
    text: &str,
    color: [f32; 4],
    out: &mut Vec<LineInstance>,
) {
    let c = &input.view.camera;
    let scale = input.view.units_per_point(at);
    let place = |p: DVec2| {
        let p = (offset + p * size) * scale;
        f32x3(at + c.right() * p.x - c.up() * p.y - c.eye())
    };
    let color = rgba8(color);
    out.extend(text::strokes(text).map(|[a, b]| LineInstance { a: place(a), width: 1.3, b: place(b), color }));
}

const LETTER: f64 = 10.0;
const DIGIT: f64 = 8.0;

/// The names of the axes at their positive ends, or as far out as there is room for them.
fn axis_names(input: &FrameInput<'_>, out: &mut Vec<LineInstance>) {
    let (u, v) = input.view.camera.preset.grid_axes();
    for d in [u, v] {
        if let Some((at, away)) = axis_name_place(input.view, d * input.grid.extent, input.display.show_view_axes) {
            let away = away - DVec2::new(text::width("X"), 1.0) * (LETTER * 0.5);
            write_at(input, at, away, LETTER, axis_name(d), axis_color(input.palette, d), out);
        }
    }
}

/// The point of an axis its name belongs to, and from there the way to the middle of the letter.
/// `None` when no part of the axis can carry it.
fn axis_name_place(view: &View, end: DVec3, corner_used: bool) -> Option<(DVec3, DVec2)> {
    const AWAY: f64 = 11.0;
    let segment = view.projector().segment(DVec3::ZERO, end)?;
    let (a, b) = (segment.a.pos, segment.b.pos);
    let along = (b - a).normalize_or_zero();
    let room = |p: DVec2| {
        let inside = p.cmpge(DVec2::splat(LETTER)).all() && p.cmple(view.size - LETTER).all();
        let corner = corner_used && p.x < CORNER && p.y > view.size.y - CORNER;
        inside && !corner
    };
    if room(b + along * AWAY) {
        return Some((segment.at(1.0).0, along * AWAY));
    }
    // Beside the line, at the outermost place that is free.
    let across = if along.x.abs() > along.y.abs() { DVec2::new(0.0, -AWAY) } else { DVec2::new(AWAY, 0.0) };
    let steps = 200;
    (0..=steps)
        .rev()
        .map(|i| f64::from(i) / f64::from(steps))
        .find(|s| room(a.lerp(b, *s) + across))
        .map(|s| (segment.at(s).0, across))
}

/// Distances along both axes at every n-th major line, as many as there is room for.
fn labels(input: &FrameInput<'_>, out: &mut Vec<LineInstance>) {
    let g = input.grid;
    let view = input.view;
    let (u, v) = view.camera.preset.grid_axes();
    let count = g.extent / g.major_every + 1e-9;
    if !(g.major_every > 0.0 && count >= 1.0 && count.is_finite()) {
        return;
    }
    let room = 44.0 * view.camera.height_at_focus() / view.size.y;
    let every = nice(room / g.major_every);
    for d in [u, v] {
        for sign in [1.0, -1.0] {
            let mut last: Option<DVec2> = None;
            for i in 1..=((count / every) as usize).min(200) {
                let at = d * (sign * i as f64 * every * g.major_every);
                let Some(p) = view.project(at) else { break };
                // Perspective crowds the far ones together.
                if last.is_some_and(|l| l.distance(p.pos) < 26.0) {
                    break;
                }
                last = Some(p.pos);
                let on_screen = p.pos.cmpge(DVec2::splat(-40.0)).all() && p.pos.cmple(view.size + 40.0).all();
                if on_screen {
                    let text = input.document.display_unit.format_value(at.dot(d));
                    write_at(input, at, DVec2::new(4.0, 4.0), DIGIT, &text, input.palette.label, out);
                }
            }
        }
    }
}

/// The next of 1, 2, 5, 10, 20, ... that is not smaller.
fn nice(v: f64) -> f64 {
    if v <= 1.0 {
        return 1.0;
    }
    let ten = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * ten).find(|n| *n >= v * (1.0 - 1e-9)).unwrap_or(ten * 10.0)
}

/// The three-axis mark at the world origin, at constant screen size.
pub(crate) fn origin(input: &FrameInput<'_>) -> Vec<LineInstance> {
    if input.view.project(DVec3::ZERO).is_none() {
        return Vec::new();
    }
    let eye = input.view.camera.eye();
    let length = input.view.units_per_point(DVec3::ZERO) * 26.0;
    let line = |d: DVec3| LineInstance {
        a: f32x3(-eye),
        width: 3.0,
        b: f32x3(d * length - eye),
        color: rgba8(axis_color(input.palette, d)),
    };
    DVec3::AXES.map(line).to_vec()
}

/// A named frame: its three directions at constant screen size, longer on the positive side.
pub(crate) fn datum(input: &FrameInput<'_>, node: NodeId, color: Option<[f32; 4]>, out: &mut Vec<LineInstance>) {
    let doc = input.document;
    let at = doc.world_pivot(node);
    if input.view.project(at).is_none() {
        return;
    }
    let eye = input.view.camera.eye();
    let m = doc.world_matrix(node).matrix3;
    let scale = input.view.units_per_point(at);
    for (d, axis) in [m.x_axis, m.y_axis, m.z_axis].into_iter().zip(DVec3::AXES) {
        let d = d.normalize_or_zero() * scale;
        let [r, g, b, _] = color.unwrap_or(axis_color(input.palette, axis));
        let color = rgba8([r, g, b, 1.0]);
        out.push(LineInstance { a: f32x3(at - d * 7.0 - eye), width: 2.0, b: f32x3(at + d * 18.0 - eye), color });
    }
    let c = rgba8(color.unwrap_or([0.9, 0.92, 0.95, 1.0]));
    out.push(LineInstance { a: f32x3(at - eye), width: 6.0, b: f32x3(at - eye), color: c });
}

/// The edges of a box, for an object that cannot be drawn itself.
pub(crate) fn box_lines(b: &Aabb, color: [u8; 4]) -> Vec<LineInstance> {
    let c = b.corners().map(f32x3);
    let ends = (0..8usize).flat_map(|i| [1, 2, 4].map(|bit| (i, i | bit))).filter(|(i, j)| i != j);
    ends.map(|(i, j)| LineInstance { a: c[i], width: 1.2, b: c[j], color }).collect()
}

/// Middle of the axes in the corner, from the left and the bottom edge.
const MARGIN: f64 = 42.0;
/// The square they need with their letters.
const CORNER: f64 = MARGIN + 42.0;

/// The orientation of the camera in the lower left corner, in points from the top-left corner.
pub(crate) fn view_axes(input: &FrameInput<'_>) -> Vec<LineInstance> {
    const LENGTH: f64 = 22.0;
    let size = input.view.size;
    if size.min_element() < 3.0 * MARGIN {
        return Vec::new();
    }
    let at = DVec2::new(MARGIN, size.y - MARGIN);
    let c = &input.view.camera;
    let flat = |p: DVec2| [p.x as f32, p.y as f32, 0.0];
    let mut axes = DVec3::AXES.map(|d| (-d.dot(c.forward()), DVec2::new(d.dot(c.right()), -d.dot(c.up())), d));
    // Nearer to the viewer last, over the others.
    axes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (_, dir, d) in axes {
        let color = rgba8(axis_color(input.palette, d));
        out.push(LineInstance { a: flat(at), width: 2.2, b: flat(at + dir * LENGTH), color });
        // An axis along the line of sight has no room for a letter.
        if dir.length() > 0.25 {
            let corner = at + dir * LENGTH + dir.normalize() * 9.0 - DVec2::new(text::width("X"), 1.0) * (LETTER * 0.5);
            let stroke = |[a, b]: [DVec2; 2]| LineInstance {
                a: flat(corner + a * LETTER),
                width: 1.5,
                b: flat(corner + b * LETTER),
                color,
            };
            out.extend(text::strokes(axis_name(d)).map(stroke));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset};

    #[test]
    fn axis_names_are_readable_in_every_standard_view() {
        // The panes of a 1280 x 800 window, of a larger one, and narrow ones.
        for size in [[404.0, 270.0], [404.0, 540.0], [900.0, 700.0], [250.0, 600.0], [700.0, 200.0]] {
            for preset in ViewPreset::ALL {
                let view = View::new(Camera::new(preset), size.into(), 1.0);
                let (u, v) = preset.grid_axes();
                for extent in [0.12, 1.0, 1e-3] {
                    for d in [u, v] {
                        let (at, away) =
                            axis_name_place(&view, d * extent, true).unwrap_or_else(|| panic!("{preset:?} {size:?}"));
                        let p = view.project(at).unwrap().pos + away;
                        assert!(p.cmpge(DVec2::splat(LETTER * 0.9)).all() && p.cmple(view.size - LETTER * 0.9).all(), "{p}");
                        assert!(p.x >= CORNER || p.y <= view.size.y - CORNER, "{preset:?}: over the axes in the corner");
                    }
                }
            }
        }
    }

    #[test]
    fn label_spacing() {
        assert_eq!([0.3, 1.0, 1.2, 2.0, 4.0, 6.0, 11.0, 70.0].map(nice), [1.0, 1.0, 2.0, 2.0, 5.0, 10.0, 20.0, 100.0]);
    }
}
