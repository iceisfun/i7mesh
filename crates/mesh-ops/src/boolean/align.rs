//! Makes faces that are meant to lie on each other lie on each other exactly.
//!
//! A cutter that ends flush with the target gets its position through matrices, and its corners miss
//! the target's plane by a rounding error. Taken literally that leaves skins and slivers thinner than
//! an atom. So the kernel works in a frame in which the largest common plane is a coordinate plane,
//! and coordinates that differ by less than the tolerance are made equal there.

use mesh_core::{DMat3, DVec3};
use std::collections::BTreeMap;

/// A flat piece of an operand.
pub(super) struct Plane {
    pub normal: DVec3,
    pub point: DVec3,
    pub area: f64,
    /// Some direction in the plane that the shape itself has.
    pub along: DVec3,
}

/// What [`contacts`] finds.
pub(super) struct Contacts {
    /// The rotation whose axes are the most important common planes. Identity when those are coordinate
    /// planes already, or when there are none.
    pub frame: DMat3,
    /// Somewhere the operands may share a plane, facing the same way.
    pub flush: bool,
    /// The same, facing each other.
    pub back_to_back: bool,
}

/// All facets in one plane, whichever way they face.
struct Common {
    normal: DVec3,
    offset: f64,
    along: DVec3,
    /// Area along the normal and against it.
    area: [f64; 2],
}

fn gather(all: &[Plane], tolerance: f64) -> Vec<Common> {
    let mut found: BTreeMap<[i64; 4], Common> = BTreeMap::new();
    for p in all.iter().filter(|p| p.normal != DVec3::ZERO) {
        let lead = p.normal.to_array().into_iter().find(|x| x.abs() > 1e-6).unwrap_or(1.0);
        let normal = p.normal * lead.signum();
        let offset = normal.dot(p.point);
        let key = [normal.x / 1e-6, normal.y / 1e-6, normal.z / 1e-6, offset / tolerance].map(|x| x.round() as i64);
        let new = || Common { normal, offset, along: p.along, area: [0.0; 2] };
        found.entry(key).or_insert_with(new).area[usize::from(lead < 0.0)] += p.area;
    }
    found.into_values().collect()
}

pub(super) fn contacts(a: &[Plane], b: &[Plane], tolerance: f64) -> Contacts {
    let (a, b) = (gather(a, tolerance), gather(b, tolerance));
    let mut common: Vec<(&Common, f64)> = Vec::new();
    let (mut flush, mut back_to_back) = (false, false);
    for p in &a {
        // Sorted by the first component of the normal.
        let from = b.partition_point(|q| q.normal.x < p.normal.x - 3e-6);
        let near = b[from..].iter().take_while(|q| q.normal.x <= p.normal.x + 3e-6);
        let mut size = 0.0;
        for q in near.filter(|q| q.normal.abs_diff_eq(p.normal, 1e-8) && (q.offset - p.offset).abs() <= tolerance) {
            size += (q.area[0] + q.area[1]).min(p.area[0] + p.area[1]);
            flush |= p.area[0].min(q.area[0]) > 0.0 || p.area[1].min(q.area[1]) > 0.0;
            back_to_back |= p.area[0].min(q.area[1]) > 0.0 || p.area[1].min(q.area[0]) > 0.0;
        }
        if size > 0.0 {
            common.push((p, size));
        }
    }
    let straight = |n: DVec3| n.abs().max_element() > 1.0 - 1e-15;
    let largest = |fits: &dyn Fn(DVec3) -> bool| {
        let all = common.iter().filter(|c| fits(c.0.normal));
        all.max_by(|x, y| x.1.total_cmp(&y.1).then(x.0.normal.z.total_cmp(&y.0.normal.z))).map(|c| c.0)
    };
    let frame = match largest(&|_| true) {
        Some(z) if !straight(z.normal) => {
            let (x, z) = (largest(&|n| n.dot(z.normal).abs() < 1e-9).map_or(z.along, |c| c.normal), z.normal);
            let x = (x - z * x.dot(z)).normalize_or(z.any_orthonormal_vector());
            DMat3::from_cols(x, z.cross(x), z)
        }
        _ => DMat3::IDENTITY,
    };
    Contacts { frame, flush, back_to_back }
}

/// Makes coordinates within the tolerance equal, taking the value that `first`, the target, has.
pub(super) fn snap(first: &mut [DVec3], second: &mut [DVec3], tolerance: f64) {
    for axis in 0..3 {
        let mut all: Vec<(f64, usize)> = first.iter().chain(second.iter()).map(|p| p[axis]).zip(0..).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut rest = &all[..];
        while let Some((low, _)) = rest.first() {
            let n = rest.iter().take_while(|c| c.0 - low <= tolerance).count();
            let (group, after) = rest.split_at(n);
            rest = after;
            // The lowest index is in the target if any is. Adding zero turns -0 into 0.
            let value = group.iter().min_by_key(|c| c.1).map_or(*low, |c| c.0) + 0.0;
            for (_, i) in group {
                match i.checked_sub(first.len()) {
                    None => first[*i][axis] = value,
                    Some(k) => second[k][axis] = value,
                }
            }
        }
    }
}
