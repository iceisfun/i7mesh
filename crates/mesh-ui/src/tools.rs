use mesh_core::units::format_number;
use mesh_core::{DVec3, LengthUnit, Support};
use mesh_scene::CommandCall;
use mesh_view::{Feature, GizmoDelta, GizmoKind, Handle};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
}

impl Tool {
    pub const fn command(self) -> &'static str {
        match self {
            Tool::Select => "tool.select",
            Tool::Move => "tool.move",
            Tool::Rotate => "tool.rotate",
            Tool::Scale => "tool.scale",
        }
    }
    pub const fn gizmo(self) -> Option<GizmoKind> {
        match self {
            Tool::Select => None,
            Tool::Move => Some(GizmoKind::Move),
            Tool::Rotate => Some(GizmoKind::Rotate),
            Tool::Scale => Some(GizmoKind::Scale),
        }
    }
    pub fn support(self) -> Support {
        self.gizmo().map_or(Support::Ready, |k| mesh_view::support(Feature::Gizmo(k)))
    }
}

/// The total change so far in words, for the status line.
pub(crate) fn drag_text(handle: Handle, delta: &GizmoDelta, pivot: bool, unit: LengthUnit) -> String {
    let axes = |v: DVec3, still: f64, text: &dyn Fn(f64) -> String| {
        let parts = ["X", "Y", "Z"].into_iter().zip(v.to_array());
        // What stays as it is goes without saying, unless everything does.
        let moved: Vec<_> = parts.filter(|(_, v)| (v - still).abs() > 1e-9).map(|(a, v)| format!("{a} {}", text(v))).collect();
        if moved.is_empty() { text(still) } else { moved.join(", ") }
    };
    let number = |v: f64, digits: i32| format_number((v * 10f64.powi(digits)).round() / 10f64.powi(digits));
    match delta {
        GizmoDelta::Move { delta } => {
            let length = |v: f64| format!("{} {}", number(v / unit.metres(), 3), unit.symbol());
            format!("{} {}", if pivot { "Move pivot" } else { "Move" }, axes(*delta, 0.0, &length))
        }
        GizmoDelta::Rotate { angle, .. } => {
            let around = match handle {
                Handle::Axis(a) => format!(" {}", format!("{a:?}").to_uppercase()),
                _ => String::new(),
            };
            format!("Rotate{around} {}\u{b0}", number(angle.to_degrees(), 2))
        }
        GizmoDelta::Scale { factor } => format!("Scale {}", axes(*factor, 1.0, &|v| number(v, 3))),
    }
}

/// The command that carries out a manipulator drag, with the total change so far.
pub(crate) fn drag_call(delta: &GizmoDelta) -> CommandCall {
    match delta {
        GizmoDelta::Move { delta } => {
            CommandCall::new("transform.move").with("delta", delta.to_array().to_vec()).with("space", "world")
        }
        GizmoDelta::Rotate { axis, angle } => CommandCall::new("transform.rotate")
            .with("axis", axis.to_array().to_vec())
            .with("angle", angle.to_degrees())
            .with("space", "world"),
        GizmoDelta::Scale { factor } => {
            CommandCall::new("transform.scale").with("factor", factor.to_array().to_vec()).with("space", "local")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::Axis;

    #[test]
    fn a_drag_is_told_in_words() {
        let text = |h, d| drag_text(h, &d, false, LengthUnit::Mm);
        let moved = GizmoDelta::Move { delta: DVec3::new(0.012_345_6, 0.0, -0.002) };
        assert_eq!(text(Handle::Plane(Axis::Y), moved), "Move X 12.346 mm, Z -2 mm");
        assert_eq!(text(Handle::Center, GizmoDelta::Move { delta: DVec3::ZERO }), "Move 0 mm");
        let turned = GizmoDelta::Rotate { axis: DVec3::X, angle: 400f64.to_radians() };
        assert_eq!(text(Handle::Axis(Axis::X), turned), "Rotate X 400\u{b0}");
        assert_eq!(text(Handle::Center, GizmoDelta::Scale { factor: DVec3::splat(1.5) }), "Scale X 1.5, Y 1.5, Z 1.5");
    }
}
