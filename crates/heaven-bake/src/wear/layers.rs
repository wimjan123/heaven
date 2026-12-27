//! Cloth on somebody: first each piece by itself on her skin, and then all of them over each other.

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use anyhow::Result;
use glam::Vec3;
use rayon::prelude::*;

use super::{
    Wears,
    near::{Hit, Near, ways},
    piece::Piece,
    skin::{Base, Wearer},
};

/// Metres. No cloth comes closer to the skin than the first, and what lay closer than the second on the base lies as close on her.
const SKIN: f32 = 0.0016;
const CLOSE: f32 = 0.006;
/// Air between two layers besides their own thickness.
const AIR: f32 = 0.0012;
/// And over a skirt that swings, because its pleats come and go.
const PLEATS: f32 = 0.004;

/// Two layers carried by the cage have to clear the folds between its points as well.
fn pleats(outer: &Laid, inner: &Laid) -> f32 {
    if inner.piece.cage.is_none() {
        0.0
    } else if outer.piece.about.kind_of == "top" && outer.piece.cage.is_some() {
        3.0 * PLEATS
    } else {
        PLEATS
    }
}
/// Cloth further inside a lower layer than this is not under it, but somewhere else.
const DEEP: f32 = 0.07;
const DEEPER: f32 = 0.20;

/// A piece on somebody.
pub struct Laid {
    pub piece: Arc<Piece>,
    pub wears: Wears,
    pub points: Vec<Vec3>,
    pub ways: Vec<Vec3>,
    pub near: Near,
    /// Of the cloth itself, in metres.
    pub thick: f32,
    /// Nothing changes the shape of a shoe.
    pub firm: bool,
    pub sleeves: bool,
    /// Whether one can look through each triangle of the shell.
    pub clear: bool,
}

/// How a shoe goes over to another foot: one scale along it, one across and one upwards, so that it stays straight and flat.
struct Foot {
    from: Vec3,
    to: Vec3,
    turn: [Vec3; 2],
    there: [Vec3; 2],
    scale: Vec3,
}

impl Foot {
    fn new(base: &Base, wearer: &Wearer, side: usize) -> Self {
        // Skin that goes with the foot itself, below the ankle.
        let mine: Vec<usize> = (0..base.body).filter(|i| base.limbs[*i][2 + side] > 0.95 && base.points[*i].z < 0.075).collect();
        let measure = |points: &[Vec3]| {
            let middle = mine.iter().map(|i| points[*i]).sum::<Vec3>() / mine.len() as f32;
            // Along the foot: the way in which it is the longest.
            let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
            for i in &mine {
                let d = points[*i] - middle;
                (xx, xy, yy) = (xx + d.x * d.x, xy + d.x * d.y, yy + d.y * d.y);
            }
            let angle = 0.5 * f32::atan2(2.0 * xy, xx - yy);
            let mut along = Vec3::new(angle.cos(), angle.sin(), 0.0);
            // Toes point to the front, which is -Y.
            if along.y > 0.0 {
                along = -along;
            }
            let across = Vec3::Z.cross(along);
            let reach =
                |way: Vec3| mine.iter().map(|i| (points[*i] - middle).dot(way)).fold((f32::MAX, f32::MIN), |(low, high), it| (low.min(it), high.max(it)));
            let (x, y) = (reach(along), reach(across));
            let high = mine.iter().map(|i| points[*i].z).fold(0.0, f32::max);
            ((middle + along * (x.0 + x.1) / 2.0 + across * (y.0 + y.1) / 2.0).with_z(0.0), [along, across], Vec3::new(x.1 - x.0, y.1 - y.0, high))
        };
        let ((from, turn, was), (to, there, now)) = (measure(&base.points), measure(&wearer.points));
        // Up to the ankle all feet are nearly as high, and the slice above is cut level on both.
        Self { from, to, turn, there, scale: Vec3::new(now.x / was.x, now.y / was.y, 1.0) }
    }

    fn carry(&self, at: Vec3) -> Vec3 {
        let d = at - self.from;
        let (x, y) = (d.dot(self.turn[0]) * self.scale.x, d.dot(self.turn[1]) * self.scale.y);
        self.to + self.there[0] * x + self.there[1] * y + Vec3::Z * d.z
    }
}

impl Laid {
    pub fn new(base: &Base, wearer: &Wearer, piece: Arc<Piece>, wears: &Wears, known: Option<&Vec<Vec3>>) -> Result<Self> {
        let firm = piece.about.kind_of == "shoe";
        let main = wears.stuff.first();
        let (thick, stretch) = main.map_or((0.001, 0.2), |it| (it.thick, it.stretch));
        let points = known.cloned().unwrap_or_else(|| Self::fit(base, wearer, &piece, firm, stretch));
        let ways = ways(&points, &piece.shell.triangles);
        Ok(Self {
            near: Near::new(&points, &ways, &piece.shell.triangles),
            ways,
            points,
            thick,
            firm,
            sleeves: piece.shell.arm.contains(&true),
            clear: main.is_some_and(|it| it.clear),
            wears: wears.clone(),
            piece,
        })
    }

    /// Its cloth on her with nothing under it.
    fn fit(base: &Base, wearer: &Wearer, piece: &Piece, firm: bool, stretch: f32) -> Vec<Vec3> {
        let shell = &piece.shell;
        let mut points = piece.carry.to(base, wearer, &shell.points);
        if firm {
            let feet = [0, 1].map(|side| Foot::new(base, wearer, side));
            points.par_iter_mut().zip(&shell.points).for_each(|(now, at)| {
                let stiff = feet[usize::from(at.x < 0.0)].carry(*at);
                let share = ((at.z - 0.085) / 0.07).clamp(0.0, 1.0);
                *now = stiff.lerp(*now, share * share * (3.0 - 2.0 * share));
            });
        } else if piece.about.kind_of != "hose" {
            span(piece, &mut points, (1.0 - stretch).clamp(0.0, 1.0));
        }
        if piece.cage.is_some() {
            wearer.beside_her_hands(base, &mut points, |k| shell.arm[k]);
            super::fall::spread(piece, &mut points);
            if let Some(vent) = super::fall::Vent::of(piece) {
                vent.lap(piece, &mut points);
            }
        }
        if !firm {
            let room: Vec<f32> = shell.clear.iter().map(|it| if piece.about.kind_of == "hose" { it.max(0.0006) } else { it.clamp(SKIN, CLOSE) }).collect();
            let before = points.clone();
            push(piece, &before, &mut points, 10, |index, at| {
                let hit = wearer.near.closest(at, 0.09)?;
                (hit.front < room[index]).then(|| hit.way * (room[index] - hit.front))
            });
        }
        points
    }

    /// Whether a point of it has nothing to do with a triangle of another piece, because one is on a sleeve and the other beside it.
    /// The sleeve of a shirt begins right at the side of a waistcoat: neither presses the other, lifts it or moves with it. A
    /// cardigan has sleeves of its own, and all of it lies over the shirt.
    pub fn apart(&self, point: usize, other: &Self, triangle: u32) -> bool {
        (!self.sleeves || !other.sleeves) && self.piece.shell.arm[point] != other.is_sleeve(triangle)
    }

    fn is_sleeve(&self, triangle: u32) -> bool {
        self.piece.shell.triangles[triangle as usize].iter().any(|k| self.piece.shell.arm[*k as usize])
    }

    fn settle(&mut self) {
        self.ways = ways(&self.points, &self.piece.shell.triangles);
        self.near = Near::new(&self.points, &self.ways, &self.piece.shell.triangles);
    }

    /// Whether a spot of its surface is at a side where it ends.
    pub fn at_rim(&self, hit: &Hit) -> bool {
        let t = self.piece.shell.triangles[hit.triangle as usize];
        // On a side between two points of the rim, and not inside the triangle.
        let gone = hit.share.to_array().map(|it| it < 1e-3);
        (0..3).any(|k| {
            gone[k]
                && !gone[(k + 1) % 3]
                && !gone[(k + 2) % 3]
                && self.piece.shell.rim[t[(k + 1) % 3] as usize]
                && self.piece.shell.rim[t[(k + 2) % 3] as usize]
        }) || (0..3).any(|k| !gone[k] && gone[(k + 1) % 3] && gone[(k + 2) % 3] && self.piece.shell.rim[t[k] as usize])
    }
}

/// Woven cloth hangs from the highest points and spans what is hollow between them, whichever way that runs: down from the bust,
/// or across the small of the back. Where it became hollower than it was on the base it moves outwards, until it is as hollow as
/// it was. Cloth that stretches does that less.
fn span(piece: &Piece, points: &mut [Vec3], stiff: f32) {
    let shell = &piece.shell;
    // How far a point lies under the middle between two others.
    let under = |of: &[Vec3], index: usize, [a, b]: [u32; 2], out: Vec3| ((of[a as usize] + of[b as usize]) * 0.5 - of[index]).dot(out);
    let was: Vec<[f32; 3]> =
        shell.across.iter().enumerate().map(|(index, pairs)| pairs.map(|it| under(&shell.points, index, it, shell.ways[index]).max(0.0))).collect();
    let start = points.to_vec();
    for _ in 0..6 {
        let out = ways(points, &shell.triangles);
        for _ in 0..25 {
            // One after the other, so that each point already knows what the last one did.
            for index in (0..points.len()).filter(|it| !shell.rim[*it]) {
                let more = (0..3).map(|k| under(points, index, shell.across[index][k], out[index]) - was[index][k]).fold(0.0, f32::max);
                points[index] += out[index] * more * 0.85;
            }
        }
    }
    // As a whole it only comes out, and evenly.
    let mut far: Vec<Vec3> = points.iter().zip(&start).map(|(now, was)| (*now - *was) * stiff).collect();
    (0..4).for_each(|_| shell.even(&mut far, 0.5));
    points.iter_mut().zip(&start).zip(far).for_each(|((now, was), far)| *now = *was + far);
}

/// Moves each point as `way` says, evens that out over the cloth, and does it again. The last time counts as it is. Only the first
/// round asks for every point, and the rest for what moved.
fn push(piece: &Piece, start: &[Vec3], points: &mut [Vec3], rounds: usize, way: impl Fn(usize, Vec3) -> Option<Vec3> + Sync) {
    let shell = &piece.shell;
    let mut some: Vec<u32> = (0..points.len() as u32).collect();
    let mut far: Vec<Vec3> = points.iter().zip(start).map(|(now, was)| *now - *was).collect();
    for round in 0..rounds {
        let moves: Vec<(u32, Vec3)> = some.par_iter().with_min_len(128).filter_map(|k| way(*k as usize, points[*k as usize]).map(|it| (*k, it))).collect();
        if moves.is_empty() {
            return;
        }
        for (k, more) in &moves {
            points[*k as usize] += *more;
            far[*k as usize] += *more;
        }
        // Less than a tenth of a millimetre is nothing that anybody sees.
        if round + 1 == rounds || moves.iter().all(|it| it.1.length_squared() < 1e-8) {
            return;
        }
        // What moved, and the cloth around it that goes along a little.
        let mut on = vec![false; points.len()];
        some =
            moves.iter().map(|it| it.0).chain(some.iter().copied().filter(|_| round > 0)).filter(|k| !std::mem::replace(&mut on[*k as usize], true)).collect();
        let mut last = some.clone();
        for _ in 0..3 {
            last = last.iter().flat_map(|k| shell.around(*k as usize)).copied().filter(|k| !std::mem::replace(&mut on[*k as usize], true)).collect();
            some.extend(&last);
        }
        for _ in 0..3 {
            let next: Vec<Vec3> = some
                .iter()
                .map(|k| {
                    let near = shell.around(*k as usize);
                    far[*k as usize].lerp(near.iter().map(|it| far[*it as usize]).sum::<Vec3>() / near.len().max(1) as f32, 0.55)
                })
                .collect();
            some.iter().zip(next).for_each(|(k, it)| far[*k as usize] = it);
        }
        some.iter().for_each(|k| points[*k as usize] = start[*k as usize] + far[*k as usize]);
    }
}

/// Gives every piece its place over what lies below it. Loose cloth gives way first, as far as what is under it lets it, and only
/// what is left pushes the upper piece out.
pub fn sort(wearer: &Wearer, laid: &mut [Laid]) {
    let start = std::time::Instant::now();
    let mut order: Vec<usize> = (0..laid.len()).collect();
    order.sort_by_key(|i| laid[*i].wears.layer);
    for (place, below) in order.iter().enumerate().rev() {
        if laid[*below].firm || laid[*below].piece.about.kind_of == "hose" {
            continue;
        }
        for above in &order[place + 1..] {
            if !laid[*above].wears.close {
                continue;
            }
            // How much lies between this cloth and the skin.
            let under: f32 = order[..place].iter().map(|i| &laid[*i]).filter(|it| !it.firm).map(|it| it.thick).sum::<f32>() + SKIN;
            let (over, it) = (&laid[*above], &laid[*below]);
            let gap = (over.thick + it.thick) / 2.0 + AIR;
            let mut points = it.points.clone();
            push(&it.piece, &it.points, &mut points, 8, |index, at| {
                let hit = over.near.closest(at, DEEP)?;
                if hit.front < -gap || hit.way.dot(it.ways[index]) < 0.2 || over.at_rim(&hit) || it.apart(index, over, hit.triangle) {
                    return None;
                }
                let room = wearer.near.closest(at, 0.2).map_or(0.0, |skin| (skin.front - under).max(0.0));
                Some(hit.way * -(hit.front + gap).min(room))
            });
            laid[*below].points = points;
            laid[*below].settle();
        }
    }
    if std::env::var_os("HEAVEN_WEAR").is_some() {
        println!("  pressed in after {:.0} ms", start.elapsed().as_secs_f32() * 1e3);
    }
    for (place, above) in order.iter().enumerate() {
        let it = &laid[*above];
        if it.piece.about.kind_of == "hose" {
            continue;
        }
        let lower: Vec<&Laid> = order[..place].iter().map(|i| &laid[*i]).collect();
        // Something that hangs over a wide skirt was sewn over nothing, so it lies deep in there.
        let deep = if it.wears.close { DEEP } else { DEEPER };
        let mut points = it.points.clone();
        // Which of them each point is close to, a bit for each. It does not come close to others while it moves a few millimetres.
        let close: Vec<AtomicU32> = points.iter().map(|_| AtomicU32::new(u32::MAX)).collect();
        push(&it.piece, &it.points, &mut points, 10, |index, at| {
            let mut out = Vec3::ZERO;
            // What pressed it in may have pressed it into her, and evening out does so as well.
            if !it.firm {
                if let Some(skin) = wearer.near.closest(at, 0.05).filter(|skin| skin.front < SKIN) {
                    out += skin.way * (SKIN - skin.front);
                }
            }
            for (bit, under) in lower.iter().enumerate() {
                if close[index].load(Ordering::Relaxed) >> (bit & 31) & 1 == 0 {
                    continue;
                }
                if it.firm && !under.firm && under.piece.about.kind_of != "hose" {
                    continue;
                }
                let hit = under.near.closest(at + out, deep);
                if hit.is_none_or(|hit| hit.front > 0.025) {
                    close[index].fetch_and(!(1 << (bit & 31)), Ordering::Relaxed);
                }
                let Some(hit) = hit else { continue };
                if it.apart(index, under, hit.triangle) {
                    continue;
                }
                let gap = (under.thick + it.thick) / 2.0 + AIR + under.piece.height[hit.triangle as usize] + pleats(it, under);
                if hit.front >= gap || under.at_rim(&hit) && hit.far > gap || hit.way.dot(it.ways[index]) < -0.3 {
                    continue;
                }
                out += hit.way * (gap - hit.front);
            }
            if out == Vec3::ZERO { None } else { Some(out) }
        });
        lift(it, &lower, &mut points);
        laid[*above].points = points;
        laid[*above].settle();
    }
}

/// A fold below can stand out between the points of what lies over it. Then the triangle above it comes up as a whole.
fn lift(it: &Laid, lower: &[&Laid], points: &mut [Vec3]) {
    let shell = &it.piece.shell;
    for _ in 0..4 {
        let out = ways(points, &shell.triangles);
        let near = Near::new(points, &out, &shell.triangles);
        let mut more = vec![0.0f32; points.len()];
        for under in lower.iter().filter(|under| under.piece.about.kind_of != "hose" && !(it.firm && !under.firm)) {
            let found: Vec<(u32, f32)> = under
                .points
                .par_iter()
                .zip(&under.ways)
                .enumerate()
                .with_min_len(128)
                .filter_map(|(k, (at, way))| {
                    let hit = near.closest(*at, 0.04)?;
                    if under.apart(k, it, hit.triangle) {
                        return None;
                    }
                    let gap = (under.thick + it.thick) / 2.0 + AIR / 2.0 + pleats(it, under);
                    (hit.front > -gap && hit.way.dot(*way) > 0.3 && !it.at_rim(&hit)).then_some((hit.triangle, hit.front + gap))
                })
                .collect();
            for (triangle, far) in found {
                shell.triangles[triangle as usize].iter().for_each(|k| more[*k as usize] = more[*k as usize].max(far));
            }
        }
        if more.iter().all(|it| *it < 1e-4) {
            return;
        }
        // The cloth around it comes along a little, and nothing sinks back.
        for _ in 0..2 {
            let soft: Vec<f32> = (0..more.len())
                .map(|k| {
                    let near = shell.around(k);
                    near.iter().map(|it| more[*it as usize]).sum::<f32>() / near.len().max(1) as f32
                })
                .collect();
            more.iter_mut().zip(soft).for_each(|(own, soft)| *own = own.max(soft * 0.7));
        }
        points.iter_mut().zip(&out).zip(more).for_each(|((at, way), more)| *at += *way * more);
    }
}
