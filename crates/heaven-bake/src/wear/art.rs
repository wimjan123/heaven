//! Where artwork lies on a piece that somebody wears. The cloth around the place is laid out flat as she wears it, so a drawing keeps
//! its size and its angles on everybody, and folds with the cloth. Every point gets where it is on that flat piece, in metres from
//! the middle of the place. shaders/looks/art.slang draws from there, so another drawing needs nothing from here.

use std::collections::{HashMap, VecDeque};

use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};

use super::layers::Laid;

/// Raise this when the same place should come out differently.
pub const VERSION: u32 = 1;
/// Metres of cloth around the place that are laid out as well.
const AROUND: f32 = 0.05;
/// How often the flat cloth turns every triangle to where it fits best, and then moves its points there.
const ROUNDS: usize = 30;
/// A place never reaches further than this from its middle, because two bytes hold it.
const REACH: f32 = 0.49;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Front,
    Back,
    LeftSleeve,
    RightSleeve,
}

/// Where artwork goes. All of it in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub side: Side,
    /// From the neck, or from the shoulder on a sleeve, down to its upper edge. With `hem` from there up to its lower edge.
    pub away: f32,
    pub hem: bool,
    /// From the middle to her left.
    pub aside: f32,
    pub size: [f32; 2],
    /// Degrees, against the clock.
    pub turn: f32,
}

/// The way in which a place is looked at.
struct View {
    from: Vec3,
    right: Vec3,
    up: Vec3,
    out: Vec3,
}

/// The cloth of a place, laid out flat.
pub struct Flat {
    /// For each point of the shell, as far as the cloth was laid out.
    pub at: Vec<Option<Vec2>>,
    half: Vec2,
}

impl Flat {
    /// Whether some of the artwork lies on this triangle.
    pub fn shows(&self, t: [Option<Vec2>; 3]) -> bool {
        let [Some(a), Some(b), Some(c)] = t else { return false };
        let edge = self.half + 0.004;
        a.max(b).max(c).cmpge(-edge).all() && a.min(b).min(c).cmple(edge).all()
    }

    /// Four bytes for a point, as `art_at` in shaders/surface.slang reads them.
    pub fn bytes(at: Vec2) -> [u8; 4] {
        let two = |it: f32| (((it + 0.5) * 65535.0).round().clamp(0.0, 65535.0) as u16).to_le_bytes();
        let ([a, b], [c, d]) = (two(at.x), two(at.y));
        [a, b, c, d]
    }
}

impl View {
    fn new(it: &Laid, place: &Place) -> Option<Self> {
        let left = match place.side {
            // She looks towards -Y, and her left is +X.
            Side::Front => return Some(Self { from: Vec3::X * place.aside, right: Vec3::X, up: Vec3::Z, out: Vec3::NEG_Y }),
            Side::Back => return Some(Self { from: Vec3::X * place.aside, right: Vec3::NEG_X, up: Vec3::Z, out: Vec3::Y }),
            Side::LeftSleeve => 1.0,
            Side::RightSleeve => -1.0,
        };
        let mine: Vec<Vec3> = it.points.iter().zip(&it.piece.shell.arm).filter(|(at, arm)| **arm && at.x * left > 0.0).map(|it| *it.0).collect();
        if mine.is_empty() {
            return None;
        }
        // An arm runs outwards and down. Its two ends give the way.
        let far = |it: &Vec3| it.x * left - it.z;
        let mut order = mine;
        order.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let few = (order.len() / 8).max(1);
        let middle = |some: &[Vec3]| some.iter().sum::<Vec3>() / some.len() as f32;
        let (high, low) = (middle(&order[..few]), middle(&order[order.len() - few..]));
        let up = (high - low).try_normalize()?;
        let out = (Vec3::X * left - up * (Vec3::X * left).dot(up)).try_normalize()?;
        let right = up.cross(out);
        Some(Self { from: low + right * place.aside * left, right, up, out })
    }

    /// The outermost cloth on the line up and down through `aside`: how high, which triangle, and where in it.
    fn line(&self, it: &Laid, counts: &[bool], aside: f32) -> Vec<(f32, usize, Vec3)> {
        const STEP: f32 = 0.004;
        let from = self.from + self.right * aside;
        let mut best: HashMap<i32, (f32, usize, Vec3)> = HashMap::new();
        for (index, t) in it.piece.shell.triangles.iter().enumerate().filter(|it| counts[it.0]) {
            let c = t.map(|k| {
                let d = it.points[k as usize] - from;
                Vec3::new(d.dot(self.right), d.dot(self.up), d.dot(self.out))
            });
            let (low, high) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            if low.x > 0.0 || high.x < 0.0 {
                continue;
            }
            let (e, f) = (c[1] - c[0], c[2] - c[0]);
            let whole = e.x * f.y - e.y * f.x;
            if whole.abs() < 1e-12 {
                continue;
            }
            for row in (low.y / STEP).ceil() as i32..=(high.y / STEP).floor() as i32 {
                let p = Vec2::new(-c[0].x, row as f32 * STEP - c[0].y);
                let (v, w) = ((p.x * f.y - p.y * f.x) / whole, (e.x * p.y - e.y * p.x) / whole);
                if v < -1e-4 || w < -1e-4 || v + w > 1.0002 {
                    continue;
                }
                let share = Vec3::new(1.0 - v - w, v, w);
                let deep = c[0].z * share.x + c[1].z * share.y + c[2].z * share.z;
                let known = best.entry(row).or_insert((f32::MIN, index, share));
                if deep > known.0 {
                    *known = (deep, index, share);
                }
            }
        }
        let mut out: Vec<_> = best.into_iter().map(|(row, (_, index, share))| (row as f32 * STEP, index, share)).collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out
    }
}

fn spot(it: &Laid, triangle: usize, share: Vec3) -> Vec3 {
    let [a, b, c] = it.piece.shell.triangles[triangle].map(|k| it.points[k as usize]);
    a * share.x + b * share.y + c * share.z
}

/// Lays the cloth around a place out flat.
pub fn lay(it: &Laid, place: &Place) -> Result<Flat> {
    let shell = &it.piece.shell;
    let half = Vec2::from(place.size) / 2.0;
    ensure!(half.max_element() > 0.0 && half.length() < REACH, "artwork of {:.0} by {:.0} cm does not fit", place.size[0] * 100.0, place.size[1] * 100.0);
    let nowhere = || anyhow::anyhow!("{} has no cloth where its artwork goes: {place:?}", it.piece.name);
    let view = View::new(it, place).ok_or_else(nowhere)?;
    let sleeve = matches!(place.side, Side::LeftSleeve | Side::RightSleeve);
    let ways: Vec<Vec3> = shell
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|k| it.points[k as usize]);
            let way = (b - a).cross(c - a);
            if way.dot(t.iter().map(|k| it.ways[*k as usize]).sum()) < 0.0 { -way } else { way }
        })
        .collect();
    let counts: Vec<bool> = shell
        .triangles
        .iter()
        .zip(&ways)
        .map(|(t, way)| {
            let arm = t.iter().filter(|k| shell.arm[**k as usize]).count() >= 2;
            arm == sleeve
                && (!sleeve || (it.points[t[0] as usize] - view.from).dot(view.out) > -0.2 && it.points[t[0] as usize].x * view.out.x >= 0.0)
                && way.normalize_or_zero().dot(view.out) > 0.02
        })
        .collect();

    // Where the cloth begins or ends in the middle. An open jacket has nothing there, so then it is beside it.
    let end = (0..12)
        .flat_map(|k| [k as f32 * 0.01, k as f32 * -0.01])
        .find_map(|x| {
            let line = view.line(it, &counts, x - place.aside * view.right.x.signum() * f32::from(u8::from(!sleeve)));
            if place.hem { line.last().copied() } else { line.first().copied() }
        })
        .ok_or_else(nowhere)?;
    let line = view.line(it, &counts, 0.0);
    let mut line: Vec<_> =
        if place.hem { line.into_iter().rev().filter(|it| it.0 >= end.0).collect() } else { line.into_iter().filter(|it| it.0 <= end.0).collect() };
    line.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    let wanted = place.away + half.y;
    let (mut gone, mut anchor) = (0.0, *line.first().ok_or_else(nowhere)?);
    for pair in line.windows(2) {
        if gone >= wanted {
            break;
        }
        gone += spot(it, pair[0].1, pair[0].2).distance(spot(it, pair[1].1, pair[1].2));
        anchor = pair[1];
    }
    let middle = spot(it, anchor.1, anchor.2);

    // The cloth around it that hangs together. A seam is no end, because the shell has one point there.
    let first = |k: u32| {
        let d = it.points[k as usize] - middle;
        Vec2::new(d.dot(view.right), d.dot(view.up))
    };
    let edge = half.length() + AROUND;
    let mut sides: HashMap<[u32; 2], Vec<u32>> = HashMap::new();
    for (index, t) in shell.triangles.iter().enumerate().filter(|it| counts[it.0]) {
        if t.iter().all(|k| first(*k).length() < edge) {
            for [a, b] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
                sides.entry([a.min(b), a.max(b)]).or_default().push(index as u32);
            }
        }
    }
    let mut chosen = vec![false; shell.triangles.len()];
    let mut open = VecDeque::from([anchor.1 as u32]);
    chosen[anchor.1] = true;
    let mut mine = Vec::new();
    while let Some(index) = open.pop_front() {
        mine.push(index as usize);
        let t = shell.triangles[index as usize];
        for [a, b] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
            for next in sides.get(&[a.min(b), a.max(b)]).into_iter().flatten() {
                if !std::mem::replace(&mut chosen[*next as usize], true) {
                    open.push_back(*next);
                }
            }
        }
    }
    let mut place_of: HashMap<u32, usize> = HashMap::new();
    let mut points = Vec::new();
    let tris: Vec<[usize; 3]> = mine
        .iter()
        .map(|index| {
            let mut t = shell.triangles[*index];
            let [a, b, c] = t.map(|k| it.points[k as usize]);
            if (b - a).cross(c - a).dot(ways[*index]) < 0.0 {
                t.swap(1, 2);
            }
            t.map(|k| {
                *place_of.entry(k).or_insert_with(|| {
                    points.push(k);
                    points.len() - 1
                })
            })
        })
        .collect();
    let at = |k: usize| it.points[points[k] as usize];
    let mut flat = Unfolded::new(&tris, &at);
    let along = flat.triangles[0].along;
    flat.unroll(Vec2::new(along.dot(view.right), along.dot(view.up)), points.len());
    for _ in 0..ROUNDS {
        flat.round();
    }

    // Up on her is up on the artwork, and the middle is the middle.
    let mut up = Vec2::ZERO;
    for (t, one) in tris.iter().zip(&flat.triangles) {
        let [a, b, c] = t.map(|k| flat.now[k]);
        let middle = (a + b + c) / 3.0 - flat.now[tris[0][0]];
        if middle.abs().cmple(half + 0.01).all() {
            let there = Vec2::new(view.up.dot(one.along), view.up.dot(one.across));
            up += one.turn.rotate(there) * one.area;
        }
    }
    let up = up.try_normalize().unwrap_or(Vec2::Y);
    let turned = Vec2::from_angle(place.turn.to_radians()).rotate(up);
    let shell_t = shell.triangles[anchor.1];
    let zero = shell_t.iter().zip(anchor.2.to_array()).map(|(k, share)| flat.now[place_of[k]] * share).sum::<Vec2>();
    let mut out = vec![None; shell.points.len()];
    for (k, now) in points.iter().zip(&flat.now) {
        let d = *now - zero;
        out[*k as usize] = Some(Vec2::new(d.dot(-turned.perp()), d.dot(turned))).filter(|it| it.abs().max_element() < REACH);
    }
    Ok(Flat { at: out, half })
}

struct One {
    /// Its corners in a frame of its own, and how much each side counts.
    own: [Vec2; 3],
    weights: [f32; 3],
    along: Vec3,
    across: Vec3,
    area: f32,
    turn: Vec2,
}

/// Triangles in a plane that stay as much as they can what they are in space ("As-rigid-as-possible", Liu and others 2008).
struct Unfolded<'a> {
    tris: &'a [[usize; 3]],
    triangles: Vec<One>,
    now: Vec<Vec2>,
}

impl<'a> Unfolded<'a> {
    fn new(tris: &'a [[usize; 3]], at: &impl Fn(usize) -> Vec3) -> Self {
        let triangles = tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(at);
                let along = (b - a).normalize_or(Vec3::X);
                let way = (b - a).cross(c - a);
                let across = way.normalize_or(Vec3::Z).cross(along);
                let own = [Vec2::ZERO, Vec2::new((b - a).length(), 0.0), Vec2::new((c - a).dot(along), (c - a).dot(across))];
                // The side from corner k to the next counts by the angle that looks at it.
                let weights = [0, 1, 2].map(|k| {
                    let (e, f) = (own[k] - own[(k + 2) % 3], own[(k + 1) % 3] - own[(k + 2) % 3]);
                    (e.dot(f) / e.perp_dot(f).abs().max(1e-10)).clamp(0.02, 20.0)
                });
                One { own, weights, along, across, area: way.length() / 2.0, turn: Vec2::X }
            })
            .collect();
        Self { tris, triangles, now: Vec::new() }
    }

    /// Lays one triangle after the other beside those that lie there. Each of them shares a side with an earlier one. `along` is the way
    /// of the first side of the first one.
    fn unroll(&mut self, along: Vec2, many: usize) {
        let mut there: Vec<Option<Vec2>> = vec![None; many];
        for (t, one) in self.tris.iter().zip(&self.triangles) {
            let Some(new) = (0..3).find(|k| there[t[(k + 1) % 3]].is_some() && there[t[(k + 2) % 3]].is_some()) else {
                let way = along.normalize_or(Vec2::X);
                (0..3).for_each(|k| there[t[k]] = Some(way.rotate(one.own[k])));
                continue;
            };
            if there[t[new]].is_none() {
                let (a, b) = ((new + 1) % 3, (new + 2) % 3);
                let (from, to) = (there[t[a]].unwrap_or_default(), there[t[b]].unwrap_or_default());
                // Turned from its own first side to the one that lies there.
                let (own, side) = (one.own[b] - one.own[a], to - from);
                let turn = Vec2::new(own.dot(side), own.perp_dot(side)).normalize_or(Vec2::X);
                there[t[new]] = Some(from + turn.rotate(one.own[new] - one.own[a]));
            }
        }
        self.now = there.into_iter().map(Option::unwrap_or_default).collect();
    }

    fn pull(&self, of: &[Vec2]) -> Vec<Vec2> {
        let mut out = vec![Vec2::ZERO; of.len()];
        for (t, one) in self.tris.iter().zip(&self.triangles) {
            for k in 0..3 {
                let (i, j) = (t[k], t[(k + 1) % 3]);
                let d = (of[i] - of[j]) * one.weights[k];
                out[i] += d;
                out[j] -= d;
            }
        }
        out
    }

    fn round(&mut self) {
        let mut wanted = vec![Vec2::ZERO; self.now.len()];
        for (t, one) in self.tris.iter().zip(&mut self.triangles) {
            let mut sum = Vec2::ZERO;
            for k in 0..3 {
                let (d, own) = (self.now[t[k]] - self.now[t[(k + 1) % 3]], one.own[k] - one.own[(k + 1) % 3]);
                sum += Vec2::new(own.dot(d), own.perp_dot(d)) * one.weights[k];
            }
            one.turn = sum.normalize_or(Vec2::X);
            for k in 0..3 {
                let d = one.turn.rotate(one.own[k] - one.own[(k + 1) % 3]) * one.weights[k];
                wanted[t[k]] += d;
                wanted[t[(k + 1) % 3]] -= d;
            }
        }
        // Conjugate gradients from where it is. Moving all of it changes nothing, and it never asks for that.
        let mut rest: Vec<Vec2> = wanted.iter().zip(self.pull(&self.now)).map(|(a, b)| *a - b).collect();
        let mut way = rest.clone();
        let sum = |it: &[Vec2]| it.iter().map(|it| f64::from(it.length_squared())).sum::<f64>();
        let mut size = sum(&rest);
        // Beyond this only rounding is left, and following that takes all of it far away.
        let enough = sum(&wanted) * 1e-11;
        for _ in 0..200 {
            if size <= enough {
                break;
            }
            let pulled = self.pull(&way);
            let step = (size / way.iter().zip(&pulled).map(|(a, b)| f64::from(a.dot(*b))).sum::<f64>().max(1e-30)) as f32;
            self.now.iter_mut().zip(&way).for_each(|(it, way)| *it += *way * step);
            rest.iter_mut().zip(&pulled).for_each(|(it, pulled)| *it -= *pulled * step);
            let next = sum(&rest);
            let share = (next / size) as f32;
            way.iter_mut().zip(&rest).for_each(|(way, rest)| *way = *rest + *way * share);
            size = next;
        }
        let middle = self.now.iter().sum::<Vec2>() / self.now.len() as f32;
        self.now.iter_mut().for_each(|it| *it -= middle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_barrel_lies_flat_without_stretching() {
        // Half a barrel of 14 cm, seen from the front, is 44 cm of cloth.
        let (wide, high) = (21, 11);
        let at = |k: usize| {
            let (i, j) = (k % wide, k / wide);
            let turn = (i as f32 / 20.0 - 0.5) * 2.4;
            Vec3::new(turn.sin() * 0.14, -turn.cos() * 0.14, j as f32 * 0.03)
        };
        let mut tris = Vec::new();
        for j in 0..high - 1 {
            for i in 0..wide - 1 {
                let k = j * wide + i;
                tris.extend([[k, k + 1, k + wide], [k + 1, k + wide + 1, k + wide]]);
            }
        }
        let mut flat = Unfolded::new(&tris, &at);
        flat.unroll(Vec2::X, wide * high);
        (0..ROUNDS).for_each(|_| flat.round());
        for t in &tris {
            for [a, b] in [[t[0], t[1]], [t[1], t[2]]] {
                let (there, here) = (at(a).distance(at(b)), flat.now[a].distance(flat.now[b]));
                assert!((there / here - 1.0).abs() < 0.01, "{there} became {here}");
            }
        }
        let whole = flat.now[wide * 5 + 20] - flat.now[wide * 5];
        assert!((whole.x - 0.336).abs() < 0.003 && whole.y.abs() < 0.003, "{whole}");
    }

    #[test]
    fn a_spot_keeps_its_place_in_four_bytes() {
        let [a, b, c, d] = Flat::bytes(Vec2::new(0.1234, -0.3)).map(f32::from);
        assert!(((a + b * 256.0) / 65535.0 - 0.5 - 0.1234).abs() < 1e-5 && ((c + d * 256.0) / 65535.0 - 0.5 + 0.3).abs() < 1e-5);
    }
}
