//! Smooth bodies out of simple lumps. Every lump says how far a point is from it, lumps flow into each other where they meet, and a net over
//! that becomes a mesh. So a finger tapers and a thumb grows out of a palm without anybody modelling it.

use glam::{IVec3, Vec3};

/// A rod that is thicker at one end, or a ball. `flat` presses it along one way: less than 1 is thinner there and more is wider.
#[derive(Clone, Copy, Debug)]
pub struct Lump {
    pub from: Vec3,
    pub to: Vec3,
    pub radii: [f32; 2],
    pub flat: Option<(Vec3, f32)>,
    /// Which bone it goes along with.
    pub bone: u16,
}

impl Lump {
    pub fn new(from: Vec3, to: Vec3, radii: [f32; 2], bone: u16) -> Self {
        Self { from, to, radii, flat: None, bone }
    }

    pub fn ball(at: Vec3, radius: f32, bone: u16) -> Self {
        Self::new(at, at, [radius; 2], bone)
    }

    pub fn flat(self, along: Vec3, times: f32) -> Self {
        Self { flat: Some((along.normalize_or(Vec3::X), times)), ..self }
    }

    /// Metres to its skin, less than nothing inside.
    pub fn off(&self, at: Vec3) -> f32 {
        let mut from_here = at - self.from;
        let mut axis = self.to - self.from;
        let mut less = 1.0;
        if let Some((along, times)) = self.flat {
            let press = |it: Vec3| it + along * (it.dot(along) * (1.0 / times - 1.0));
            (from_here, axis, less) = (press(from_here), press(axis), times.min(1.0));
        }
        let [thick, thin] = self.radii;
        let long = axis.length_squared();
        let slope = thick - thin;
        if long <= slope * slope + 1e-12 {
            return (from_here.length() - thick).min((from_here - axis).length() - thin) * less;
        }
        // A cone that touches both balls, as Inigo Quilez writes it.
        let a2 = long - slope * slope;
        let y = from_here.dot(axis);
        let z = y - long;
        let x2 = (from_here * long - axis * y).length_squared();
        let (y2, z2) = (y * y * long, z * z * long);
        let k = slope.signum() * slope * slope * x2;
        let off = if z.signum() * a2 * z2 > k {
            (x2 + z2).sqrt() / long - thin
        } else if y.signum() * a2 * y2 < k {
            (x2 + y2).sqrt() / long - thick
        } else {
            ((x2 * a2 / long).sqrt() + y * slope) / long - thick
        };
        off * less
    }
}

/// Lumps that flow into each other over `soft` metres. `cuts` take away what lies beyond a plane, given by a point on it and its way out,
/// and `holes` press a hollow into it.
#[derive(Clone, Debug, Default)]
pub struct Limb {
    pub lumps: Vec<Lump>,
    pub soft: f32,
    pub holes: Vec<(Lump, f32)>,
    pub cuts: Vec<(Vec3, Vec3)>,
}

impl Limb {
    pub fn new(soft: f32, lumps: Vec<Lump>) -> Self {
        Self { lumps, soft, ..Self::default() }
    }

    fn off(&self, at: Vec3) -> f32 {
        let mut off = self.lumps.iter().fold(f32::MAX, |off, it| join(off, it.off(at), self.soft));
        for (hole, soft) in &self.holes {
            off = -join(-off, hole.off(at), *soft);
        }
        self.cuts.iter().fold(off, |off, (on, out)| off.max((at - on).dot(*out)))
    }
}

/// The smaller of two distances, with a soft corner.
fn join(a: f32, b: f32, soft: f32) -> f32 {
    let near = (soft - (a - b).abs()).max(0.0);
    if soft <= 0.0 { a.min(b) } else { a.min(b) - near * near / (4.0 * soft) }
}

/// A trunk with limbs that grow out of it. Limbs never flow into each other, so two fingers stay two fingers.
#[derive(Clone, Debug, Default)]
pub struct Body {
    pub trunk: Limb,
    pub limbs: Vec<Limb>,
    /// Metres over which a limb flows into the trunk.
    pub soft: f32,
}

impl Body {
    pub fn off(&self, at: Vec3) -> f32 {
        let trunk = self.trunk.off(at);
        self.limbs.iter().fold(trunk, |off, it| off.min(join(trunk, it.off(at), self.soft)))
    }

    /// Which way the skin looks.
    pub fn out(&self, at: Vec3) -> Vec3 {
        const STEP: f32 = 2e-4;
        // Four corners of a tetrahedron say as much as six sides.
        [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE]
            .into_iter()
            .map(|way| way * self.off(at + way * STEP))
            .sum::<Vec3>()
            .normalize_or(Vec3::Z)
    }

    pub fn lumps(&self) -> impl Iterator<Item = &Lump> {
        self.trunk.lumps.iter().chain(self.limbs.iter().flat_map(|it| &it.lumps))
    }

    /// The point on the skin that is met from `at` along `way`, or nothing within `far` metres.
    pub fn meet(&self, at: Vec3, way: Vec3, far: f32) -> Option<Vec3> {
        let mut gone = 0.0;
        for _ in 0..200 {
            let off = self.off(at + way * gone);
            if off < 2e-5 {
                return Some(at + way * gone);
            }
            gone += off * 0.7;
            if gone > far {
                break;
            }
        }
        None
    }

    fn bounds(&self) -> [Vec3; 2] {
        self.lumps().fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], it| {
            let wide = it.radii[0].max(it.radii[1]) * it.flat.map_or(1.0, |it| it.1.max(1.0)) + self.soft * 0.3;
            [low.min(it.from.min(it.to) - wide), high.max(it.from.max(it.to) + wide)]
        })
    }

    /// A net with squares of about `cell` metres, pulled onto the skin.
    pub fn net(&self, cell: f32) -> Net {
        /// Cells along the side of a block that is looked at as a whole first.
        const BLOCK: i32 = 8;
        let [low, high] = self.bounds();
        let low = low - 2.0 * cell;
        let count = ((high - low) / cell).ceil().as_ivec3() + 2;
        let blocks = (count + BLOCK - 1) / BLOCK;
        let at = |it: IVec3| low + it.as_vec3() * cell;
        // Only blocks near the skin matter. A flat lump may be a little further than it says, so the reach is generous.
        let reach = BLOCK as f32 * cell * 1.6;
        let all: Vec<IVec3> = (0..blocks.z).flat_map(|z| (0..blocks.y).flat_map(move |y| (0..blocks.x).map(move |x| IVec3::new(x, y, z)))).collect();
        let near = spread(&all, |block| (self.off(at(block * BLOCK + BLOCK / 2)).abs() < reach).then_some(*block));
        let near: Vec<IVec3> = near.into_iter().flatten().collect();
        let side = BLOCK + 1;
        let index = move |it: IVec3| ((it.z * side + it.y) * side + it.x) as usize;
        let values = spread(&near, |block| {
            let mut out = vec![0.0f32; (side * side * side) as usize];
            for z in 0..side {
                for y in 0..side {
                    for x in 0..side {
                        out[index(IVec3::new(x, y, z))] = self.off(at(*block * BLOCK + IVec3::new(x, y, z)));
                    }
                }
            }
            out
        });

        // One point in every cell that the skin goes through.
        let mut of_cell = std::collections::HashMap::new();
        let mut points = Vec::new();
        for (block, values) in near.iter().zip(&values) {
            for z in 0..BLOCK {
                for y in 0..BLOCK {
                    for x in 0..BLOCK {
                        let cell_at = IVec3::new(x, y, z);
                        let corner = |k: i32| cell_at + IVec3::new(k & 1, k >> 1 & 1, k >> 2 & 1);
                        let value = |k: i32| values[index(corner(k))];
                        let (mut sum, mut many) = (Vec3::ZERO, 0.0f32);
                        for a in 0..8 {
                            for axis in 0..3 {
                                let b = a | 1 << axis;
                                if a != b && (value(a) < 0.0) != (value(b) < 0.0) {
                                    let share = value(a) / (value(a) - value(b));
                                    sum += corner(a).as_vec3().lerp(corner(b).as_vec3(), share);
                                    many += 1.0;
                                }
                            }
                        }
                        if many > 0.0 {
                            of_cell.insert(*block * BLOCK + cell_at, points.len() as u32);
                            points.push(low + ((*block * BLOCK).as_vec3() + sum / many) * cell);
                        }
                    }
                }
            }
        }

        // Every edge of the grid that goes through the skin gets the four points around it.
        let mut triangles = Vec::new();
        for (block, values) in near.iter().zip(&values) {
            for z in 0..BLOCK {
                for y in 0..BLOCK {
                    for x in 0..BLOCK {
                        let here = IVec3::new(x, y, z);
                        for axis in 0..3usize {
                            let step = IVec3::AXES[axis];
                            let (a, b) = (values[index(here)], values[index(here + step)]);
                            if (a < 0.0) == (b < 0.0) {
                                continue;
                            }
                            let (one, two) = (IVec3::AXES[(axis + 1) % 3], IVec3::AXES[(axis + 2) % 3]);
                            let cell_at = *block * BLOCK + here;
                            let four = [cell_at - one - two, cell_at - two, cell_at, cell_at - one].map(|it| of_cell.get(&it).copied());
                            let [Some(p), Some(q), Some(r), Some(s)] = four else { continue };
                            triangles.extend(if a < 0.0 { [[p, q, r], [p, r, s]] } else { [[p, r, q], [p, s, r]] });
                        }
                    }
                }
            }
        }

        let pulled = spread(&points, |point| {
            let mut at = *point;
            for _ in 0..4 {
                at -= self.out(at) * (self.off(at) * 0.9).clamp(-cell, cell);
            }
            (at, self.out(at))
        });
        let (points, normals) = pulled.into_iter().unzip();
        Net { points, normals, triangles }
    }
}

/// Does the same for all of them, on a few threads, and keeps their order.
fn spread<T: Sync, U: Send>(all: &[T], work: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(4);
    let each = all.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let work = &work;
        let parts: Vec<_> = all.chunks(each).map(|part| scope.spawn(move || part.iter().map(work).collect::<Vec<U>>())).collect();
        parts.into_iter().flat_map(|it| it.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
    })
}

/// Triangles whose corners go around against the clock, seen from outside.
#[derive(Clone, Debug, Default)]
pub struct Net {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl Net {
    pub fn add(&mut self, other: &Self) {
        let first = self.points.len() as u32;
        self.points.extend(&other.points);
        self.normals.extend(&other.normals);
        self.triangles.extend(other.triangles.iter().map(|it| it.map(|corner| corner + first)));
    }

    /// A strip of rings, each `around` points, with the normals that belong to them.
    pub fn rings(rings: &[Vec<(Vec3, Vec3)>], closed: bool) -> Self {
        let around = rings.first().map_or(0, Vec::len);
        let (points, normals) = rings.iter().flatten().copied().unzip();
        let mut triangles = Vec::new();
        for ring in 0..rings.len().saturating_sub(1) {
            for step in 0..if closed { around } else { around.saturating_sub(1) } {
                let [a, b] = [step, (step + 1) % around].map(|it| (ring * around + it) as u32);
                let [c, d] = [a, b].map(|it| it + around as u32);
                triangles.extend([[a, b, d], [a, d, c]]);
            }
        }
        Self { points, normals, triangles }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lump_knows_how_far_it_is() {
        let rod = Lump::new(Vec3::ZERO, Vec3::X, [0.2, 0.2], 0);
        assert!((rod.off(Vec3::new(0.5, 0.5, 0.0)) - 0.3).abs() < 1e-5);
        assert!((rod.off(Vec3::new(1.5, 0.0, 0.0)) - 0.3).abs() < 1e-5);
        let cone = Lump::new(Vec3::ZERO, Vec3::X, [0.3, 0.1], 0);
        assert!((cone.off(Vec3::new(-0.5, 0.0, 0.0)) - 0.2).abs() < 1e-5 && (cone.off(Vec3::new(1.4, 0.0, 0.0)) - 0.3).abs() < 1e-5);
        // Square to its side it is as thick as both ends say on the way.
        assert!(cone.off(Vec3::new(0.5, 0.2, 0.0)).abs() < 0.01);
    }

    #[test]
    fn a_net_over_a_ball_lies_on_the_ball_and_looks_outwards() {
        let ball = Body { trunk: Limb::new(0.0, vec![Lump::ball(Vec3::new(0.1, 0.2, 0.3), 0.05, 0)]), ..Body::default() };
        let net = ball.net(0.006);
        assert!(net.points.len() > 300);
        let middle = Vec3::new(0.1, 0.2, 0.3);
        assert!(net.points.iter().all(|it| (it.distance(middle) - 0.05).abs() < 1e-4));
        for corners in &net.triangles {
            let [a, b, c] = corners.map(|it| net.points[it as usize]);
            assert!((b - a).cross(c - a).dot((a + b + c) / 3.0 - middle) >= 0.0);
        }
        // Every edge has two sides, so it has no hole.
        let mut edges = std::collections::HashMap::new();
        for [a, b, c] in &net.triangles {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                *edges.entry((from.min(to), from.max(to))).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|it| *it == 2));
    }

    #[test]
    fn two_limbs_that_touch_stay_two() {
        let limb = |y: f32| Limb::new(0.0, vec![Lump::new(Vec3::new(0.0, y, 0.0), Vec3::new(0.1, y, 0.0), [0.01; 2], 0)]);
        let far = Limb::new(0.0, vec![Lump::ball(Vec3::new(-1.0, 0.0, 0.0), 0.01, 0)]);
        let hand = Body { trunk: far, limbs: vec![limb(0.0), limb(0.021)], soft: 0.01 };
        assert!((hand.off(Vec3::new(0.05, 0.0105, 0.0)) - 0.0005).abs() < 1e-5);
    }
}
