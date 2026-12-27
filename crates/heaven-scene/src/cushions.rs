//! Cushions that give way under whoever sits, leans or kneels on them. BuildData/Cushions.json says which meshes do.
//!
//! The cover goes as deep as the body lies in the cushion at rest, and slopes back up around that, because it is one skin over the filling. Who
//! gets up leaves a hollow. Most of that is gone in a moment, and the rest fills up slowly. All of it follows from the plan before the first
//! picture, as with [`crate::prints`], so a second of the strip always shows the same cushion. It moves and turns with the thing that it is.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{Context, Result};
use glam::{Affine3A, IVec2, Quat, Vec2, Vec3, Vec3Swizzles};
use heaven_anim::{
    Human, Posed,
    clear::{BodyPart, BodyShape, Pill},
    prop::Marks,
};
use heaven_asset::{Dent, Dents, TILE, Tile, trail};
use heaven_render::Soft;
use rayon::prelude::*;
use serde::Deserialize;

use crate::{
    plan::{Moment, Plan, reach::Built},
    solid::Triangle,
};

/// What gives way of one mesh.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gives {
    /// The way that it looks from its filling, on the axes of its mesh: up for a seat, and ahead for the back of a chair.
    up: Vec3,
    /// The most that it gives way, in metres.
    deepest: f32,
    /// Metres of clothes and flesh between the bones of somebody and the cover, on top of what the body has by itself.
    #[serde(default)]
    padded: f32,
    /// Seconds in which half of a hollow is gone, once nobody lies in it.
    #[serde(default = "springs")]
    springs: f32,
    /// Metres that stay for longer, and seconds in which half of those are gone.
    #[serde(default = "keeps")]
    keeps: f32,
    #[serde(default = "fills")]
    fills: f32,
}

fn springs() -> f32 {
    0.12
}

fn keeps() -> f32 {
    0.012
}

fn fills() -> f32 {
    4.0
}

/// Metres of one square.
const CELL: f32 = 0.01;
/// Metres from its edge over which a cushion gets as soft as it is. A seam holds the cover there.
const SEAM: f32 = 0.07;
/// How strongly the filling pulls the cover back beside a body. With this it takes about five squares to come up again.
const PULLS: f32 = 0.01;
/// Rounds over all squares until the cover lies still.
const ROUNDS: usize = 40;
/// Metres between two places along a limb that press.
const STEP: f32 = 0.015;
/// Less than this nobody sees, in metres.
const LEAST: f32 = 3e-4;
/// The number of the first cushion in a picture. Those of the grounds of a place lie under it.
const NUMBER: u64 = 1 << 30;

struct Cushion {
    /// Its number among the things of the plan, and its mesh.
    thing: usize,
    mesh: String,
    /// From the axes of its mesh to those of its squares, where up is out of the cushion.
    lies: Quat,
    first: IVec2,
    size: [usize; 2],
    /// Nothing over this height is cushion.
    below: f32,
    /// The hollows, and for each frame of the strip which of them it has.
    hollows: Vec<Arc<[f32]>>,
    frames: Vec<Option<u32>>,
    /// What gives way in a picture.
    on: Vec<u64>,
    shown: Option<([Option<u32>; 2], f32, Arc<Dents>)>,
}

/// A cushion as nobody touched it.
struct Cover {
    first: IVec2,
    size: [usize; 2],
    /// How high it is, and how far it can give way. Nothing where there is no cushion.
    high: Vec<f32>,
    most: Vec<f32>,
}

impl Cover {
    /// Out of triangles on the axes of the squares.
    fn new(triangles: &[Triangle], deepest: f32) -> Option<Self> {
        let up = |[a, b, c]: &Triangle| (*b - *a).cross(*c - *a).normalize_or_zero().z > 0.15;
        let top: Vec<&Triangle> = triangles.iter().filter(|it| up(it)).collect();
        let (low, most) =
            top.iter().flat_map(|it| it.iter()).fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(low, high), it| (low.min(it.xy()), high.max(it.xy())));
        if top.is_empty() {
            return None;
        }
        let first = (low / CELL).floor().as_ivec2() - 1;
        let size = ((most / CELL).ceil().as_ivec2() - first + 2).as_uvec2();
        let size = [size.x as usize, size.y as usize];
        let mut high = vec![f32::NEG_INFINITY; size[0] * size[1]];
        for [a, b, c] in top {
            let (ab, ac) = (b.xy() - a.xy(), c.xy() - a.xy());
            let whole = ab.perp_dot(ac);
            if whole.abs() < 1e-12 {
                continue;
            }
            let from = (a.xy().min(b.xy()).min(c.xy()) / CELL).ceil().as_ivec2() - first;
            let to = (a.xy().max(b.xy()).max(c.xy()) / CELL).floor().as_ivec2() - first;
            for y in from.y..=to.y {
                for x in from.x..=to.x {
                    let at = (IVec2::new(x, y) + first).as_vec2() * CELL - a.xy();
                    let (u, v) = (at.perp_dot(ac) / whole, ab.perp_dot(at) / whole);
                    if u >= -1e-4 && v >= -1e-4 && u + v <= 1.0002 {
                        let cell = &mut high[y as usize * size[0] + x as usize];
                        *cell = cell.max(a.z + (b.z - a.z) * u + (c.z - a.z) * v);
                    }
                }
            }
        }
        // How far every square is from the edge, there and back.
        let mut far: Vec<f32> = high.iter().map(|it| if it.is_finite() { f32::INFINITY } else { 0.0 }).collect();
        let mut near = |at: usize, others: [(isize, f32); 4]| {
            for (off, more) in others {
                let other = at.checked_add_signed(off).and_then(|it| far.get(it)).copied().unwrap_or(0.0);
                far[at] = far[at].min(other + more);
            }
        };
        let (row, aside) = (size[0] as isize, std::f32::consts::SQRT_2);
        (0..high.len()).for_each(|at| near(at, [(-1, 1.0), (-row, 1.0), (-row - 1, aside), (-row + 1, aside)]));
        (0..high.len()).rev().for_each(|at| near(at, [(1, 1.0), (row, 1.0), (row + 1, aside), (row - 1, aside)]));
        let most = far.iter().map(|it| (it * CELL / SEAM).min(1.0)).map(|it| deepest * it * it * (3.0 - 2.0 * it)).collect();
        Some(Self { first, size, high, most })
    }

    /// The hollow under limbs that lie on the axes of the squares. None when nobody touches it.
    fn under(&self, limbs: &[Pill]) -> Option<Vec<f32>> {
        let mut deep = vec![0.0f32; self.high.len()];
        for limb in limbs {
            let count = (limb.from.distance(limb.to) / STEP).ceil().max(1.0) as usize;
            for at in (0..=count).map(|it| limb.from.lerp(limb.to, it as f32 / count as f32)) {
                let from = (((at.xy() - limb.radius) / CELL).ceil().as_ivec2() - self.first).max(IVec2::ZERO);
                let to = (((at.xy() + limb.radius) / CELL).floor().as_ivec2() - self.first).min(IVec2::new(self.size[0] as i32, self.size[1] as i32) - 1);
                for y in from.y..=to.y {
                    for x in from.x..=to.x {
                        let off = ((IVec2::new(x, y) + self.first).as_vec2() * CELL).distance_squared(at.xy());
                        let cell = y as usize * self.size[0] + x as usize;
                        let low = at.z - (limb.radius * limb.radius - off).max(0.0).sqrt();
                        deep[cell] = deep[cell].max((self.high[cell] - low).min(self.most[cell]));
                    }
                }
            }
        }
        if deep.iter().all(|it| *it < LEAST) {
            return None;
        }
        // The cover is one skin: beside a body it comes up as slowly as the filling lets it.
        let held = deep.clone();
        let row = self.size[0];
        let mut ease = |at: usize| {
            if self.most[at] > 0.0 {
                let around = deep[at - 1] + deep[at + 1] + deep[at - row] + deep[at + row];
                deep[at] = (around / (4.0 + 4.0 * PULLS)).clamp(held[at], self.most[at].max(held[at]));
            }
        };
        // The outermost squares are never cushion, so everything else has neighbours.
        let inside = row..held.len() - row;
        for _ in 0..ROUNDS {
            inside.clone().for_each(&mut ease);
            inside.clone().rev().for_each(&mut ease);
        }
        Some(deep)
    }
}

/// How a hollow comes up again after `passed` seconds that nobody holds it down.
fn rises(deep: f32, gives: &Gives, passed: f32) -> f32 {
    let half = |seconds: f32| (-passed / seconds.max(1e-3)).exp2();
    let stays = deep.min(gives.keeps);
    stays * half(gives.fills) + (deep - stays) * half(gives.springs)
}

/// What of somebody presses: everything but the hands and the feet. They are too small to tell.
fn limbs(human: &Human, posed: &Posed, padded: f32) -> Vec<Pill> {
    let body = BodyShape::of(human, posed, Marks::default());
    let presses = body.pills().iter().filter(|it| !matches!(it.0, BodyPart::Foot(_) | BodyPart::Forearm(_)));
    presses.map(|(_, it)| Pill::new(it.from, it.to, it.radius + padded)).collect()
}

/// The frame that each frame of the strip comes after. The first of a beat comes after the beat that the story comes from.
fn before(plan: &Plan) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = (0..=plan.frames() as usize).map(|it| it.checked_sub(1)).collect();
    let beats = plan.beats();
    let mut runs_on = false;
    for beat in beats {
        if !runs_on && let Some(first) = out.get_mut(beat.from as usize) {
            *first = beat.before.and_then(|it| beats.get(it as usize)).map(|it| it.until as usize);
        }
        runs_on = beat.runs_on;
    }
    for bridge in plan.bridges() {
        if let (Some(first), Some(beat)) = (out.get_mut(bridge.start as usize), beats.get(bridge.from)) {
            *first = Some(beat.until as usize);
        }
    }
    out
}

/// All cushions of a scene.
#[derive(Default)]
pub struct Cushions {
    all: Vec<Cushion>,
    fps: f64,
}

impl Cushions {
    /// `people` has how each of the cast is built, and `mesh` gives the triangles of a mesh on its own axes.
    pub(crate) fn open(data: &Path, plan: &Plan, people: &[Option<&Built>], mesh: impl Fn(&str) -> Result<Vec<Triangle>>) -> Result<Self> {
        let path = data.join("Cushions.json");
        if !trail::exists(&path) {
            return Ok(Self::default());
        }
        let gives: BTreeMap<String, Gives> = serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())?;
        let found: Vec<(usize, &str, &Gives)> =
            plan.things().enumerate().filter_map(|(thing, (_, mesh, _))| Some((thing, mesh, gives.get(crate::snow::shape(mesh))?))).collect();
        if found.is_empty() {
            return Ok(Self::default());
        }
        let count = plan.frames() as usize + 1;
        // Everybody at every frame, once for all cushions.
        let moments: Vec<Moment> = (0..count).into_par_iter().map(|it| plan.at(it as f64 / plan.fps())).collect();
        let pressing = |moment: &Moment, padded: f32, near: Vec3| -> Vec<Pill> {
            let there = moment.people.iter().zip(people).filter(|(person, _)| person.present && !person.body.is_empty());
            let near = there.filter_map(|(person, built)| {
                let built = (*built)?;
                let posed = built.human.place(&built.pose(&person.body));
                (posed.bone(built.human.pelvis).at.distance(near) < 1.6).then(|| limbs(&built.human, &posed, padded))
            });
            near.flatten().collect()
        };
        let before = before(plan);
        let mut all = Vec::new();
        for (thing, name, gives) in found {
            let scale = moments[0].things[thing].place.scale;
            let lies = Quat::from_rotation_arc(gives.up.normalize_or(Vec3::Z), Vec3::Z);
            let triangles: Vec<Triangle> = mesh(name)?.into_iter().map(|it| it.map(|at| lies * (at * scale))).collect();
            let Some(cover) = Cover::new(&triangles, gives.deepest) else { continue };
            let held: Vec<Option<Vec<f32>>> = moments
                .par_iter()
                .map(|moment| {
                    let own = &moment.things[thing];
                    if !own.visible {
                        return None;
                    }
                    let back = lies * own.place.turn.conjugate();
                    let limbs: Vec<Pill> = pressing(moment, gives.padded, own.place.at)
                        .iter()
                        .map(|it| Pill::new(back * (it.from - own.place.at), back * (it.to - own.place.at), it.radius))
                        .collect();
                    cover.under(&limbs)
                })
                .collect();
            let (mut hollows, mut frames): (Vec<Arc<[f32]>>, Vec<Option<u32>>) = (Vec::new(), Vec::with_capacity(count));
            let passed = 1.0 / plan.fps() as f32;
            for (frame, held) in held.into_iter().enumerate() {
                let was = before[frame].and_then(|it| frames.get(it).copied().flatten()).map(|it: u32| hollows[it as usize].clone());
                let now: Option<Vec<f32>> = match (was.as_deref(), held) {
                    (None, held) => held,
                    (Some(was), None) => Some(was.iter().map(|it| rises(*it, gives, passed)).collect()),
                    (Some(was), Some(held)) => Some(was.iter().zip(held).map(|(was, held)| rises(*was, gives, passed).max(held)).collect()),
                };
                let now = now.filter(|it| it.iter().any(|it| *it >= LEAST));
                frames.push(now.map(|now| {
                    // Somebody who sits still costs nothing.
                    let same = hollows.last().is_some_and(|last| last.iter().zip(&now).all(|(a, b)| (a - b).abs() < LEAST / 4.0));
                    if !same {
                        hollows.push(now.into());
                    }
                    hollows.len() as u32 - 1
                }));
            }
            let below = cover.high.iter().copied().fold(f32::NEG_INFINITY, f32::max) + 0.02;
            all.push(Cushion { thing, mesh: name.into(), lies, first: cover.first, size: cover.size, below, hollows, frames, on: Vec::new(), shown: None });
        }
        Ok(Self { all, fps: plan.fps() })
    }

    /// Finds them among the things in a picture: by their number in the plan, or by their mesh when they belong to the place.
    pub fn find(&mut self, own: impl Fn(usize) -> Option<u64>, place: impl Fn(&[String]) -> Vec<u64>) {
        for it in &mut self.all {
            it.on = own(it.thing).map_or_else(|| place(&[crate::snow::shape(&it.mesh).to_owned()]), |it| vec![it]);
        }
    }

    /// How they lie at a second of the strip, each where its thing is then.
    pub fn lay(&mut self, second: f64, moment: &Moment) -> impl Iterator<Item = Soft> {
        let at = (second * self.fps).max(0.0);
        self.all.iter_mut().enumerate().filter_map(move |(number, it)| {
            let thing = moment.things.get(it.thing).filter(|it| it.visible)?;
            let dents = it.dents(at)?;
            let place = Affine3A::from_rotation_translation(thing.place.turn * it.lies.conjugate(), thing.place.at);
            Some(Soft { place, below: it.below, ..Soft::new(NUMBER + number as u64, dents, it.on.clone()) })
        })
    }
}

impl Cushion {
    /// Between two frames of the strip it lies between both.
    fn dents(&mut self, at: f64) -> Option<Arc<Dents>> {
        let last = self.frames.len().checked_sub(1)?;
        let frame = (at as usize).min(last);
        let share = if frame == last { 0.0 } else { (at - frame as f64) as f32 };
        let ends = [self.frames[frame], self.frames[(frame + 1).min(last)]];
        // A cut lies between two frames that have nothing to do with each other.
        let share = if ends[0] == ends[1] { 0.0 } else { (share * 64.0).round() / 64.0 };
        if ends[0].is_none() && (share == 0.0 || ends[1].is_none()) {
            return None;
        }
        if let Some((known, much, dents)) = &self.shown
            && *known == ends
            && *much == share
        {
            return Some(dents.clone());
        }
        let [from, to] = ends.map(|it| it.map(|it| &self.hollows[it as usize]));
        let deep = |cell: usize| from.map_or(0.0, |it| it[cell]) * (1.0 - share) + to.map_or(0.0, |it| it[cell]) * share;
        let dents = Arc::new(tiles(self.first, self.size, deep));
        self.shown = Some((ends, share, dents.clone()));
        Some(dents)
    }
}

/// Squares of a cushion as the card wants them.
fn tiles(first: IVec2, size: [usize; 2], deep: impl Fn(usize) -> f32) -> Dents {
    let side = IVec2::splat(TILE as i32);
    let (low, high) = (first.div_euclid(side), (first + IVec2::new(size[0] as i32, size[1] as i32) - 1).div_euclid(side));
    let mut out = Vec::new();
    for y in low.y..=high.y {
        for x in low.x..=high.x {
            let begins = IVec2::new(x, y) * side;
            let square = |index: usize| {
                let at = begins + IVec2::new((index % TILE) as i32, (index / TILE) as i32) - first;
                let there = at.cmpge(IVec2::ZERO).all() && (at.x as usize) < size[0] && (at.y as usize) < size[1];
                Dent { high: if there { -deep(at.y as usize * size[0] + at.x as usize) } else { 0.0 }, packed: 0.0 }
            };
            let dents: Vec<Dent> = (0..TILE * TILE).map(square).collect();
            if dents.iter().any(|it| it.high != 0.0) {
                let version = bytemuck::cast_slice::<Dent, u32>(&dents).iter().fold(0x811c_9dc5u32, |hash, word| (hash ^ word).wrapping_mul(0x0100_0193));
                out.push(Tile { first: begins, dents: dents.into(), version });
            }
        }
    }
    Dents { cell: CELL, tiles: out }
}

#[cfg(test)]
mod tests {
    use glam::{Vec3, vec3};

    use super::*;

    /// A seat of 50 by 50 cm with its middle at zero.
    fn seat() -> Cover {
        let flat = [vec3(-0.25, -0.25, 0.0), vec3(0.25, -0.25, 0.0), vec3(0.25, 0.25, 0.0), vec3(-0.25, 0.25, 0.0)];
        Cover::new(&[[flat[0], flat[1], flat[2]], [flat[0], flat[2], flat[3]]], 0.08).unwrap()
    }

    fn gives() -> Gives {
        serde_json::from_str(r#"{"up": [0, 0, 1], "deepest": 0.08}"#).unwrap()
    }

    fn at(cover: &Cover, deep: &[f32], x: f32, y: f32) -> f32 {
        let cell = (Vec2::new(x, y) / CELL).round().as_ivec2() - cover.first;
        deep[cell.y as usize * cover.size[0] + cell.x as usize]
    }

    #[test]
    fn a_cover_goes_as_deep_as_the_body_and_slopes_up_around_it() {
        let cover = seat();
        let ball = Pill::new(vec3(0.0, -0.03, 0.05), vec3(0.0, 0.03, 0.05), 0.09);
        let deep = cover.under(&[ball]).unwrap();
        assert!((at(&cover, &deep, 0.0, 0.0) - 0.04).abs() < 1e-3, "{}", at(&cover, &deep, 0.0, 0.0));
        let slope: Vec<f32> = (0..26).map(|it| at(&cover, &deep, it as f32 * 0.01, 0.0)).collect();
        assert!(slope.windows(2).all(|it| it[1] <= it[0] + 1e-5), "it only comes up: {slope:?}");
        assert!(slope[11] > 0.004 && slope[25] < LEAST, "the skin goes along beside the body, and the seam holds it: {slope:?}");
        assert!(slope.windows(2).all(|it| it[0] - it[1] < 0.012), "no step: {slope:?}");
        assert!(cover.under(&[Pill::new(Vec3::Z * 0.3, Vec3::Z * 0.3, 0.1)]).is_none(), "nobody touches it");
    }

    #[test]
    fn a_hollow_comes_up_at_once_for_the_most_part_and_then_slowly() {
        let gives = gives();
        let after = |seconds: f32| (0..(seconds * 30.0) as usize).fold(0.05, |deep, _| rises(deep, &gives, 1.0 / 30.0));
        assert!(after(0.5) < 0.016 && after(0.5) > 0.009, "{}", after(0.5));
        assert!((after(4.5) / after(0.5) - 0.5).abs() < 0.12, "{} {}", after(0.5), after(4.5));
        assert!(after(40.0) < LEAST);
    }

    #[test]
    fn squares_lie_where_the_cushion_has_them() {
        let made = tiles(IVec2::new(-3, 60), [8, 8], |cell| cell as f32 * 0.001);
        assert_eq!(made.tiles.iter().map(|it| it.first).collect::<Vec<_>>(), [IVec2::new(-64, 0), IVec2::ZERO, IVec2::new(-64, 64), IVec2::new(0, 64)]);
        let high = |at: IVec2| {
            let side = IVec2::splat(TILE as i32);
            let tile = made.tiles.iter().find(|it| it.first == at.div_euclid(side) * side).unwrap();
            let own = at - tile.first;
            tile.dents[own.y as usize * TILE + own.x as usize].high
        };
        for (at, want) in [(IVec2::new(-1, 61), -0.010), (IVec2::new(4, 67), -0.063), (IVec2::new(5, 67), 0.0)] {
            assert!((high(at) - want).abs() < 1e-6, "{at}: {}", high(at));
        }
    }
}
