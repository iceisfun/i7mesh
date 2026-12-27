//! Surface that both operands have. In the result it is that of the first one, with its faces and
//! edges, whichever operand the kernel says it comes from.

use super::kernel::Soup;
use crate::watch::{Cancelled, Watch};
use mesh_core::{Aabb, DVec3};

/// Gives triangles of the second operand that lie on a face of the first one to that face.
/// Tags of the second begin at `second_tag`. Returns whether that was all there is to do: a triangle that covers
/// several faces of the first, or lies on one only in part, stays as it is, and edges of the first are missing.
pub(super) fn give_back(first: &Soup, second_tag: u32, out: &mut Soup, tolerance: f64, watch: &Watch) -> Result<bool, Cancelled> {
    let tree = Tree::new(first);
    let mut whole = true;
    let second = out.triangles.iter().zip(&mut out.tags).filter(|(_, tag)| **tag >= second_tag);
    for (i, (t, tag)) in second.enumerate() {
        watch.every(i)?;
        let p = t.map(|v| out.positions[v]);
        let normal = (p[1] - p[0]).cross(p[2] - p[0]);
        let (area, normal) = (0.5 * normal.length(), normal.normalize_or_zero());
        let around: f64 = (0..3).map(|i| p[i].distance(p[(i + 1) % 3])).sum();
        // What rounding alone may do to an area.
        let slack = tolerance * around;
        let mut under: Vec<(u32, f64)> = Vec::new();
        tree.visit(&Aabb::from_points(p), tolerance, &mut |i| {
            let q = first.triangles[i].map(|v| first.positions[v]);
            let n = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
            if n.dot(normal) <= 1.0 - 1e-6 || p.iter().any(|c| (*c - q[0]).dot(n).abs() > tolerance) {
                return;
            }
            let common = overlap(p, q, n);
            match under.iter_mut().find(|u| u.0 == first.tags[i]) {
                Some(u) => u.1 += common,
                None => under.push((first.tags[i], common)),
            }
        });
        let Some(most) = under.iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).filter(|u| u.1 > slack) else {
            continue;
        };
        if most.1 >= area - slack {
            *tag = most.0;
        } else {
            whole = false;
        }
    }
    Ok(whole)
}

/// The area that two triangles in one plane with normal `n` have in common.
fn overlap(p: [DVec3; 3], q: [DVec3; 3], n: DVec3) -> f64 {
    let mut part = p.to_vec();
    for i in 0..3 {
        let inward = n.cross(q[(i + 1) % 3] - q[i]);
        let height = |c: DVec3| (c - q[i]).dot(inward);
        let mut next = Vec::with_capacity(part.len() + 1);
        for (k, c) in part.iter().enumerate() {
            let d = part[(k + 1) % part.len()];
            let (h, j) = (height(*c), height(d));
            if h >= 0.0 {
                next.push(*c);
            }
            if h * j < 0.0 {
                next.push(c.lerp(d, h / (h - j)));
            }
        }
        part = next;
    }
    let fan = 1..part.len().saturating_sub(1);
    0.5 * fan.map(|k| (part[k] - part[0]).cross(part[k + 1] - part[0])).sum::<DVec3>().length()
}

/// The triangles of a soup by place: a binary tree of boxes, each with half of the one above it.
struct Tree {
    order: Vec<usize>,
    /// The lower half of a node comes right after it, the upper one after all of that.
    nodes: Vec<Node>,
}

struct Node {
    bounds: Aabb,
    /// Index of the upper half.
    upper: usize,
}

const LEAF: usize = 4;

impl Tree {
    fn new(s: &Soup) -> Self {
        let own: Vec<Aabb> = s.triangles.iter().map(|t| Aabb::from_points(t.map(|v| s.positions[v]))).collect();
        let mut order: Vec<usize> = (0..own.len()).collect();
        let mut nodes = Vec::new();
        Self::fill(&own, &mut order, &mut nodes);
        Tree { order, nodes }
    }

    fn fill(own: &[Aabb], part: &mut [usize], nodes: &mut Vec<Node>) {
        let bounds = part.iter().fold(Aabb::EMPTY, |b, i| b.union(own[*i]));
        let node = nodes.len();
        nodes.push(Node { bounds, upper: 0 });
        if part.len() > LEAF {
            let size = bounds.size();
            let axis = (0..3).max_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap_or(0);
            let middle = part.len() / 2;
            part.select_nth_unstable_by(middle, |a, b| {
                let at = |i: usize| own[i].min[axis] + own[i].max[axis];
                at(*a).total_cmp(&at(*b)).then(a.cmp(b))
            });
            let (low, high) = part.split_at_mut(middle);
            Self::fill(own, low, nodes);
            nodes[node].upper = nodes.len();
            Self::fill(own, high, nodes);
        }
    }

    /// Calls `f` for every triangle that may be near the box.
    fn visit(&self, near: &Aabb, tolerance: f64, f: &mut dyn FnMut(usize)) {
        let near = Aabb { min: near.min - tolerance, max: near.max + tolerance };
        self.visit_from(0, &self.order, &near, f);
    }

    fn visit_from(&self, node: usize, part: &[usize], near: &Aabb, f: &mut dyn FnMut(usize)) {
        let Node { bounds, upper } = &self.nodes[node];
        if bounds.min.cmpgt(near.max).any() || bounds.max.cmplt(near.min).any() {
            return;
        }
        if part.len() <= LEAF {
            part.iter().for_each(|i| f(*i));
            return;
        }
        let (low, high) = part.split_at(part.len() / 2);
        self.visit_from(node + 1, low, near, f);
        self.visit_from(*upper, high, near, f);
    }
}
