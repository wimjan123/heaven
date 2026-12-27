//! The closest spot of a surface, for many points, in a tree of boxes.

use glam::Vec3;

use crate::cloth::on_triangle;

/// Triangles in the smallest box.
const FEW: usize = 6;

struct Box_ {
    low: Vec3,
    high: Vec3,
    /// The first triangle and how many, or the second of two boxes and zero. The first of them follows right behind.
    at: u32,
    many: u32,
}

/// A surface to look things up in. It keeps a copy of its corners, so the cloth may move on.
pub struct Near {
    boxes: Vec<Box_>,
    order: Vec<u32>,
    corners: Vec<[Vec3; 3]>,
    ways: Vec<[Vec3; 3]>,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub triangle: u32,
    pub share: Vec3,
    /// Out of the surface there.
    pub way: Vec3,
    pub far: f32,
    /// How far in front of the surface, below zero behind it.
    pub front: f32,
}

impl Near {
    pub fn new(points: &[Vec3], ways: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        let corners: Vec<_> = triangles.iter().map(|t| t.map(|i| points[i as usize])).collect();
        let middles: Vec<Vec3> = corners.iter().map(|[a, b, c]| (*a + *b + *c) / 3.0).collect();
        let mut out = Self {
            boxes: Vec::new(),
            order: (0..triangles.len() as u32).collect(),
            ways: triangles.iter().map(|t| t.map(|i| ways[i as usize])).collect(),
            corners,
        };
        if !triangles.is_empty() {
            let mut order = std::mem::take(&mut out.order);
            let whole = order.len();
            out.split(&mut order, 0, whole, &middles);
            out.order = order;
        }
        out
    }

    fn split(&mut self, order: &mut [u32], first: usize, end: usize, middles: &[Vec3]) {
        let some = &mut order[first..end];
        let (low, high) =
            some.iter().flat_map(|i| self.corners[*i as usize]).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(it), high.max(it)));
        let here = self.boxes.len();
        self.boxes.push(Box_ { low, high, at: first as u32, many: some.len() as u32 });
        if some.len() <= FEW {
            return;
        }
        let size = high - low;
        let axis = if size.x > size.y && size.x > size.z {
            0
        } else if size.y > size.z {
            1
        } else {
            2
        };
        let half = some.len() / 2;
        some.select_nth_unstable_by(half, |a, b| middles[*a as usize][axis].total_cmp(&middles[*b as usize][axis]));
        self.split(order, first, first + half, middles);
        let second = self.boxes.len() as u32;
        self.split(order, first + half, end, middles);
        (self.boxes[here].at, self.boxes[here].many) = (second, 0);
    }

    /// The closest spot within `reach` of the triangles that `counts`.
    pub fn closest_of(&self, p: Vec3, reach: f32, counts: impl Fn(u32) -> bool) -> Option<Hit> {
        let away = |b: &Box_| (b.low - p).max(p - b.high).max(Vec3::ZERO).length_squared();
        let (mut best, mut most) = (None, reach * reach);
        if self.boxes.is_empty() {
            return None;
        }
        let mut open = [(0u32, 0.0f32); 64];
        let mut count = 1;
        open[0] = (0, away(&self.boxes[0]));
        while count > 0 {
            count -= 1;
            let (index, far) = open[count];
            if far > most {
                continue;
            }
            let it = &self.boxes[index as usize];
            if it.many > 0 {
                for t in &self.order[it.at as usize..(it.at + it.many) as usize] {
                    let [a, b, c] = self.corners[*t as usize];
                    let (at, share) = on_triangle(p, a, b, c);
                    let far = at.distance_squared(p);
                    if far < most && counts(*t) {
                        (best, most) = (Some((*t, at, share)), far);
                    }
                }
            } else {
                let (one, two) = (index + 1, it.at);
                let (a, b) = (away(&self.boxes[one as usize]), away(&self.boxes[two as usize]));
                // The nearer one goes on top.
                let pair = if a < b { [(two, b), (one, a)] } else { [(one, a), (two, b)] };
                for next in pair.into_iter().filter(|it| it.1 <= most) {
                    open[count] = next;
                    count += 1;
                }
            }
        }
        best.map(|(triangle, at, share)| {
            let [a, b, c] = self.ways[triangle as usize];
            let way = (a * share.x + b * share.y + c * share.z).normalize_or_zero();
            Hit { triangle, share, way, far: most.sqrt(), front: (p - at).dot(way) }
        })
    }

    /// Whether anything lies between `from` and `to` metres along a way.
    pub fn blocks(&self, at: Vec3, way: Vec3, from: f32, to: f32) -> bool {
        let back = way.recip();
        let meets = |b: &Box_| {
            let (one, two) = ((b.low - at) * back, (b.high - at) * back);
            one.min(two).max_element().max(from) <= one.max(two).min_element().min(to)
        };
        let mut open = [0u32; 64];
        let mut count = usize::from(!self.boxes.is_empty());
        while count > 0 {
            count -= 1;
            let index = open[count];
            let it = &self.boxes[index as usize];
            if !meets(it) {
                continue;
            }
            if it.many == 0 {
                (open[count], open[count + 1]) = (index + 1, it.at);
                count += 2;
                continue;
            }
            for t in &self.order[it.at as usize..(it.at + it.many) as usize] {
                let [a, b, c] = self.corners[*t as usize];
                let (e, f) = (b - a, c - a);
                let p = way.cross(f);
                let det = e.dot(p);
                if det.abs() < 1e-14 {
                    continue;
                }
                let u = (at - a).dot(p) / det;
                let q = (at - a).cross(e);
                let v = way.dot(q) / det;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (from..to).contains(&(f.dot(q) / det)) {
                    return true;
                }
            }
        }
        false
    }

    pub fn closest(&self, p: Vec3, reach: f32) -> Option<Hit> {
        self.closest_of(p, reach, |_| true)
    }
}

/// Which way each point faces.
pub fn ways(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; points.len()];
    for t in triangles {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let turn = (b - a).cross(c - a);
        t.iter().for_each(|i| out[*i as usize] += turn);
    }
    out.iter_mut().for_each(|it| *it = it.normalize_or_zero());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_finds_what_looking_at_all_finds() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let points: Vec<Vec3> = (0..900).map(|_| Vec3::new(next(), next(), next())).collect();
        let triangles: Vec<[u32; 3]> = (0..300).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
        let near = Near::new(&points, &ways(&points, &triangles), &triangles);
        for _ in 0..200 {
            let p = Vec3::new(next(), next(), next()) * 1.4 - 0.2;
            let all = triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| points[i as usize]);
                    on_triangle(p, a, b, c).0.distance(p)
                })
                .fold(f32::MAX, f32::min);
            assert!((near.closest(p, 9.0).unwrap().far - all).abs() < 1e-5);
            assert!(near.closest(p, all * 0.99).is_none());
        }
    }
}
