//! What goes into soft ground while somebody plays. A staging knows beforehand where everybody comes, so [`crate::prints`] works that out from
//! the plan. Where a player goes nobody knows, and neither does the plan know a vehicle or whoever drives along. So whatever they have on the
//! ground is pressed in as it comes, and lies there for good.

use std::{collections::HashMap, sync::Arc};

use glam::{IVec2, Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use heaven_anim::{
    Place as Stands,
    bed::{Bed, Limit},
};
use heaven_asset::{Contact, Dent, Dents, Ground, Print, TILE, Tile};
use heaven_render::Soft;

use crate::{
    prints::{CELL, FAR, LEAST, UNDER},
    snow::{Snow, Under},
};

/// A runner bends along with the ground, so it goes in piece by piece.
const PIECES: usize = 5;
/// Metres past the flat part of a runner over which it still presses.
const ENDS: f32 = 0.06;
/// A piece of a runner no further than this over the ground still lies on it.
const RESTS: f32 = 0.012;
/// Whatever went further than this since the last picture did not slide there.
const SLIDES: f32 = 2.5;
/// Whatever only goes in where it is held still does so while it moves less than this from one picture to the next.
const HELD: f32 = 0.03;
/// Ground that lies this near to how deep something goes has nothing left to give.
const GIVEN: f32 = 0.0015;
/// The clock of this ground only counts what pressed.
const TICK: f32 = 1.0 / 128.0;

/// One flat piece that presses: where on the ground that nobody touched, how deep, and which kind of ground that is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pressed {
    pub at: Vec3,
    pub deep: f32,
    pub kind: usize,
    pub half: Vec2,
    pub yaw: f32,
    pub normal: Vec3,
    pub oval: bool,
    /// It only goes in where it is held still, such as the tip of a pole. In passing it does not catch.
    pub sticks: bool,
}

impl Pressed {
    /// Its axes over the ground: beside it and ahead.
    fn axes(&self) -> [Vec2; 2] {
        let (sin, cos) = self.yaw.sin_cos();
        [vec2(cos, sin), vec2(-sin, cos)]
    }

    /// Everything between where it was and where it is, close enough to each other to leave one furrow.
    fn slides(self, from: Option<&Self>) -> impl Iterator<Item = Self> {
        let from = *from.filter(|it| it.kind == self.kind && it.at.distance(self.at) < SLIDES).unwrap_or(&self);
        let (way, [beside, ahead]) = (self.at.xy() - from.at.xy(), self.axes());
        let count = (way.dot(beside).abs() / self.half.x).max(way.dot(ahead).abs() / self.half.y).ceil().max(1.0) as usize;
        (1..=count).map(move |it| {
            let share = it as f32 / count as f32;
            Self { at: from.at.lerp(self.at, share), deep: from.deep + (self.deep - from.deep) * share, ..self }
        })
    }
}

/// How one kind of ground lies after everything that somebody did to it.
struct Trail {
    bed: Bed,
    count: u32,
    highest: f32,
    /// Tiles that the staging pressed as well, with the versions of both that they were made of.
    both: HashMap<IVec2, (u32, u32, Tile)>,
}

impl Trail {
    fn new(ground: Ground) -> Self {
        Self { bed: Bed::new(ground, CELL).limited(Limit::default()), count: 0, highest: f32::NEG_INFINITY, both: HashMap::new() }
    }

    fn press(&mut self, it: &Pressed) {
        self.count += 1;
        self.highest = self.highest.max(it.at.z);
        self.bed.press(Contact {
            from: self.count as f32 * TICK,
            seconds: 0.0,
            at: it.at,
            normal: it.normal,
            impulse: Vec3::NEG_Z * 0.1,
            print: Print { half: it.half, yaw: it.yaw, oval: it.oval },
            slip: Vec3::NEG_Z * it.deep,
            comes: Some(0.1),
            source: 0,
        });
    }

    /// Whether the ground went this far already under all of a piece.
    fn gave(&self, it: &Pressed) -> bool {
        let [beside, ahead] = it.axes();
        // How far a tilted piece goes in differs from one side to the other.
        let deep = |off: Vec2| it.deep - (it.normal.xy() / it.normal.z).dot(off);
        [vec2(0.0, 0.0), vec2(0.6, 0.7), vec2(-0.6, 0.7), vec2(0.6, -0.7), vec2(-0.6, -0.7)].into_iter().all(|spot| {
            let off = beside * spot.x * it.half.x + ahead * spot.y * it.half.y;
            self.bed.high(it.at.xy() + off) < GIVEN - deep(off)
        })
    }

    /// The ground as it lies now, with what the staging pressed into it as well.
    fn over(&mut self, staged: &Dents, eye: Vec3) -> Dents {
        let now = self.count as f32 * TICK;
        self.bed.forget(now);
        let side = CELL * TILE as f32;
        let own = self.bed.at(now + TICK).tiles.iter().filter(|it| (it.first.as_vec2() * CELL + side / 2.0).distance(eye.xy()) < FAR);
        let (mut own, mut other) = (own.peekable(), staged.tiles.iter().peekable());
        let key = |it: &Tile| (it.first.y, it.first.x);
        let mut tiles = Vec::with_capacity(staged.tiles.len());
        loop {
            let order = match (own.peek(), other.peek()) {
                (Some(one), Some(two)) => key(one).cmp(&key(two)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => return Dents { cell: CELL, tiles },
            };
            let one = order.is_le().then(|| own.next()).flatten();
            let two = order.is_ge().then(|| other.next()).flatten();
            tiles.extend(match (one, two) {
                (Some(one), Some(two)) => {
                    let known = self.both.get(&one.first).filter(|it| (it.0, it.1) == (one.version, two.version)).map(|it| it.2.clone());
                    Some(known.unwrap_or_else(|| {
                        let made = both(one, two);
                        self.both.insert(one.first, (one.version, two.version, made.clone()));
                        made
                    }))
                }
                (one, two) => one.or(two).cloned(),
            });
        }
    }
}

/// Ground that two of them pressed: the deepest print stays, and a rim only where the other one did not tread it down.
fn both(one: &Tile, two: &Tile) -> Tile {
    let dent = |(a, b): (&Dent, &Dent)| {
        let low = a.high.min(b.high);
        Dent { high: if low < 0.0 { low } else { a.high.max(b.high) }, packed: a.packed.max(b.packed) }
    };
    let version = one.version.rotate_left(9) ^ two.version.wrapping_mul(0x9e37_79b9);
    Tile { first: one.first, dents: one.dents.iter().zip(two.dents.iter()).map(dent).collect(), version }
}

/// All ground of a scene that gave way while somebody played.
#[derive(Default)]
pub(crate) struct Treads {
    /// By the place and which kind of its ground it is.
    trails: HashMap<(String, usize), Trail>,
    /// Where each piece of each thing pressed in the last picture.
    last: HashMap<(String, usize), Pressed>,
}

impl Treads {
    /// Nothing slid here from where it was.
    pub fn cut(&mut self) {
        self.last.clear();
    }

    /// Presses a piece of a thing into the ground, through all that it slid over since the last picture. None for one that is off the ground.
    pub fn press(&mut self, place: &str, thing: &str, piece: usize, it: Option<Pressed>, made_of: impl Fn(usize) -> Ground) {
        let name = (thing.to_owned(), piece);
        let Some(it) = it.filter(|it| it.deep >= LEAST / 2.0) else {
            self.last.remove(&name);
            return;
        };
        if it.sticks && self.last.insert(name.clone(), it).is_none_or(|was| was.at.xy().distance(it.at.xy()) > HELD) {
            return;
        }
        let trail = self.trails.entry((place.to_owned(), it.kind)).or_insert_with(|| Trail::new(made_of(it.kind)));
        for it in it.slides(self.last.get(&name)) {
            if !trail.gave(&it) {
                trail.press(&it);
            }
        }
        self.last.insert(name, it);
    }

    /// Puts it over the ground of the staging, one for each kind of a place.
    pub fn lay(&mut self, place: &str, kind: usize, eye: Vec3, soft: &mut Soft) {
        if let Some(trail) = self.trails.get_mut(&(place.to_owned(), kind)) {
            soft.dents = Arc::new(trail.over(&soft.dents, eye));
            soft.below = soft.below.max(trail.highest + UNDER);
        }
    }
}

/// How a flat piece with this side up lies on ground that may slope as well.
pub(crate) fn tilted(snow: &Snow, at: Vec3, up: Vec3) -> Vec3 {
    let slope = |way: Vec3| snow.gives(at + way * 0.04).map_or(0.0, |it| (it.0 - at.z) / 0.04);
    let tilt = up.xy() / up.z.max(0.1) + vec2(slope(Vec3::X), slope(Vec3::Y));
    tilt.clamp_length_max(0.3).extend(1.0).normalize()
}

/// Each piece of a shape that can press, as it lies now, and none for a piece that is off the ground.
pub(crate) fn under(snow: &Snow, mesh: &str, place: &Stands) -> Vec<Option<Pressed>> {
    let ahead = place.turn * Vec3::Y;
    match snow.under(mesh) {
        None => Vec::new(),
        Some(Under::Points { points }) => points
            .iter()
            .map(|it| {
                let at = place.point(it.at);
                let (high, soft) = snow.gives(at)?;
                let deep = (high - at.z).min(soft.deepest);
                Some(Pressed { at: at.with_z(high), deep, kind: soft.kind, half: Vec2::splat(it.half), yaw: 0.0, normal: Vec3::Z, oval: true, sticks: true })
            })
            .collect(),
        Some(Under::Runner(runner)) => {
            // What comes up at both ends lies under the curve there, and not on it.
            let (from, until) = (runner.from - ENDS, runner.until + ENDS);
            let (long, up) = ((until - from) / PIECES as f32, place.turn * Vec3::Z);
            (0..PIECES)
                .map(|it| {
                    let at = place.point(vec3(0.0, from + (it as f32 + 0.5) * long, 0.0));
                    let (high, soft) = snow.gives(at).filter(|_| up.z > 0.7)?;
                    let deep = (at.z - high < RESTS).then(|| (high - at.z).clamp(soft.runners, soft.deepest))?;
                    let at = at.with_z(high);
                    // Neighbours lie over each other a little, so nothing stays up between them.
                    let half = vec2(runner.half, 0.55 * long);
                    Some(Pressed { at, deep, kind: soft.kind, half, yaw: (-ahead.x).atan2(ahead.y), normal: tilted(snow, at, up), oval: false, sticks: false })
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use heaven_asset::Grounds;

    use super::*;

    fn packed(_: usize) -> Ground {
        Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find("packed_snow").unwrap()
    }

    fn piece(at: Vec3, deep: f32) -> Pressed {
        Pressed { at, deep, kind: 0, half: vec2(0.042, 0.15), yaw: 0.0, normal: Vec3::Z, oval: false, sticks: false }
    }

    /// How the ground lies in a picture, without anything of a staging.
    fn lies(treads: &mut Treads, at: Vec2) -> f32 {
        let mut soft = Soft::new(1, Arc::new(Dents { cell: CELL, tiles: Vec::new() }), Vec::new());
        treads.lay("Hill", 0, Vec3::ZERO, &mut soft);
        let square = (at / CELL).round().as_ivec2();
        let first = square.div_euclid(IVec2::splat(TILE as i32)) * TILE as i32;
        let off = square - first;
        soft.dents.tiles.iter().find(|it| it.first == first).map_or(0.0, |it| it.dents[off.y as usize * TILE + off.x as usize].high)
    }

    #[test]
    fn a_runner_that_glides_leaves_one_track_that_stays() {
        let mut treads = Treads::default();
        for step in 0..12 {
            treads.press("Hill", "Runner 0", 0, Some(piece(Vec3::Y * step as f32 * 0.25, 0.01)), packed);
            lies(&mut treads, Vec2::ZERO);
        }
        treads.press("Hill", "Runner 0", 0, None, packed);
        for step in 0..=27 {
            let deep = lies(&mut treads, vec2(0.0, step as f32 * 0.1));
            assert!((-0.0125..-0.0075).contains(&deep), "{deep} at {step}");
        }
        assert_eq!(lies(&mut treads, vec2(0.6, 1.0)), 0.0, "beside it nothing happened");
    }

    #[test]
    fn what_stands_still_presses_once_and_a_jump_is_no_track() {
        let mut treads = Treads::default();
        for _ in 0..200 {
            treads.press("Hill", "Runner 0", 0, Some(piece(Vec3::ZERO, 0.01)), packed);
            lies(&mut treads, Vec2::ZERO);
        }
        let count = treads.trails.values().next().unwrap().count;
        assert!(count <= 3, "{count} prints for something that stood still");
        treads.press("Hill", "Runner 0", 0, Some(piece(Vec3::Y * 6.0, 0.01)), packed);
        assert_eq!(lies(&mut treads, vec2(0.0, 3.0)), 0.0);
        assert!(lies(&mut treads, vec2(0.0, 6.0)) < -0.007);
        treads.press("Hill", "Runner 0", 0, Some(piece(Vec3::ZERO, 0.01)), packed);
        treads.cut();
        treads.press("Hill", "Runner 0", 0, Some(piece(Vec3::Y * 1.0, 0.01)), packed);
        assert_eq!(lies(&mut treads, vec2(0.0, 0.5)), 0.0, "nothing slid through a cut");
    }

    #[test]
    fn a_pole_makes_a_hole_where_it_stands_and_none_in_passing() {
        let mut treads = Treads::default();
        let mut tip = |x: f32| {
            let it = Pressed { half: Vec2::splat(0.03), oval: true, sticks: true, ..piece(Vec3::X * x, 0.015) };
            treads.press("Hill", "Pole 0", 0, Some(it), packed);
            lies(&mut treads, vec2(x, 0.0))
        };
        assert!((0..8).all(|it| tip(it as f32 * 0.16) == 0.0), "it only came by");
        assert!(tip(1.12) < -0.01, "there it stands");
    }

    #[test]
    fn a_print_of_the_staging_and_one_of_the_player_are_both_there() {
        let tile = |high: f32, version: u32| {
            let mut dents = vec![Dent::default(); TILE * TILE];
            (dents[0].high, dents[1].high) = (high, 0.004);
            Tile { first: IVec2::ZERO, dents: dents.into(), version }
        };
        let made = both(&tile(-0.01, 3), &tile(0.003, 4));
        assert_eq!((made.dents[0].high, made.dents[1].high, made.dents[2].high), (-0.01, 0.004, 0.0));
        assert_ne!(made.version, both(&tile(-0.01, 3), &tile(0.003, 5)).version);
    }
}
