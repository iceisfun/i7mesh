struct Draw {
    clip: mat4x4f,
    normal: mat4x4f,
    // rgb replaces the vertex colour by the amount in a.
    tint: vec4f,
    // Size in pixels, then the depth bias (relative, absolute). Depth is reversed: larger is nearer.
    viewport: vec4f,
    // lit, cull back faces, mirrored placement, pixels per point
    flags: vec4f,
    // opacity, added line width in points
    extra: vec4f,
};
@group(0) @binding(0) var<uniform> draw: Draw;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) normal: vec3f,
    @location(1) color: vec4f,
};

fn biased(p: vec4f) -> vec4f {
    return vec4f(p.xy, p.z * (1.0 + draw.viewport.z) + draw.viewport.w * p.w, p.w);
}

fn tinted(c: vec4f) -> vec4f {
    return vec4f(mix(c.rgb, draw.tint.rgb, draw.tint.a), c.a * draw.extra.x);
}

@vertex
fn tri_vertex(@location(0) position: vec3f, @location(1) normal: vec3f, @location(2) color: vec4f) -> Varying {
    var out: Varying;
    out.position = biased(draw.clip * vec4f(position, 1.0));
    out.normal = (draw.normal * vec4f(normal, 0.0)).xyz;
    out.color = tinted(color);
    return out;
}

@fragment
fn tri_fragment(in: Varying, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let outside = front != (draw.flags.z > 0.5);
    if (!outside && draw.flags.y > 0.5) {
        discard;
    }
    if (draw.flags.x < 0.5) {
        return in.color;
    }
    var n = normalize(in.normal);
    var shade = 1.0;
    if (!outside) {
        n = -n;
        shade = 0.6;
    }
    // Studio light fixed to the camera: key from the upper left, a weak fill from the right.
    let key = max(dot(n, normalize(vec3f(-0.35, 0.55, 0.75))), 0.0);
    let fill = max(dot(n, normalize(vec3f(0.8, -0.1, 0.4))), 0.0);
    let light = shade * (0.16 + 0.78 * key + 0.14 * fill);
    let linear = pow(in.color.rgb, vec3f(2.2)) * light;
    return vec4f(pow(linear, vec3f(1.0 / 2.2)), in.color.a);
}

// One instance is a segment expanded to a quad of constant width, or a square when a == b.
@vertex
fn line_vertex(
    @builtin(vertex_index) index: u32,
    @location(0) a: vec3f,
    @location(1) width: f32,
    @location(2) b: vec3f,
    @location(3) color: vec4f,
) -> Varying {
    var corners = array<vec2f, 6>(
        vec2f(0.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
        vec2f(0.0, -1.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let corner = corners[index];
    var out: Varying;
    out.normal = vec3f(0.0);
    out.color = tinted(color);
    var ca = draw.clip * vec4f(a, 1.0);
    var cb = draw.clip * vec4f(b, 1.0);
    // Cut at the near plane (z = w) before dividing.
    let da = ca.w - ca.z;
    let db = cb.w - cb.z;
    if (da < 0.0 && db < 0.0) {
        out.position = vec4f(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    if (da < 0.0) {
        ca = mix(ca, cb, da / (da - db));
    } else if (db < 0.0) {
        cb = mix(cb, ca, db / (db - da));
    }
    let half_size = draw.viewport.xy * 0.5;
    let sa = ca.xy / ca.w * half_size;
    let sb = cb.xy / cb.w * half_size;
    let radius = max((width + draw.extra.y) * draw.flags.w, 1.0) * 0.5;
    var along = sb - sa;
    let len = length(along);
    let is_point = all(a == b);
    along = select(vec2f(1.0, 0.0), along / max(len, 1e-6), len > 1e-6);
    let side = vec2f(-along.y, along.x);
    let end = mix(ca, cb, corner.x);
    var s = mix(sa, sb, corner.x) + side * corner.y * radius;
    if (is_point) {
        s += along * (corner.x * 2.0 - 1.0) * radius;
    }
    out.position = biased(vec4f(s / half_size * end.w, end.z, end.w));
    return out;
}

@fragment
fn line_fragment(in: Varying) -> @location(0) vec4f {
    return in.color;
}
