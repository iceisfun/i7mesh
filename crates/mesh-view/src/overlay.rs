use mesh_core::DVec3;

/// World-space marks drawn on top of the scene: manipulators, tool previews, measurements.
/// Widths are points on screen; colours are sRGB with straight alpha. Drawn in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverlayPrim {
    Line {
        a: DVec3,
        b: DVec3,
        width: f32,
        color: [f32; 4],
    },
    /// A square of `size` points.
    Point {
        at: DVec3,
        size: f32,
        color: [f32; 4],
    },
    Triangle {
        p: [DVec3; 3],
        color: [f32; 4],
    },
}
