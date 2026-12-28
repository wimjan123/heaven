//! What goes into soft ground while somebody plays. A staging knows beforehand where everybody comes, so [`crate::prints`] works that out from
//! the plan. Where a player goes nobody knows, and neither does the plan know a vehicle or whoever drives along. So whatever they have on the
//! ground is pressed in as it comes, and lies there for good.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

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
/// Metres a second. Whatever went faster than the first did not slide there, and what only goes in where it is held still is slower than the
/// second.
const SLIDES: f32 = 45.0;
const HELD: f32 = 1.2;
/// The same for a picture that takes no time at all.
const NEAR: f32 = 0.004;
/// Ground that lies this near to how deep something goes has nothing left to give.
const GIVEN: f32 = 0.0015;
/// Metres that something may move, and how much deeper it may go, before it counts as anything new.
const STILL: [f32; 2] = [0.002, 0.0005];
/// After so many prints an area settles, also when nobody is near enough to see it.
const SETTLES: u32 = 64;
/// Metres along a side of what is kept apart, so that a long way does not make every picture on it slower.
const AREA: f32 = 32.0;
/// Whoever looks has to go this far before other tiles come into sight.
const LOOKS: f32 = 4.0;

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
    fn slides(self, from: Option<Self>) -> impl Iterator<Item = Self> {
        let from = from.unwrap_or(self);
        let (way, [beside, ahead]) = (self.at.xy() - from.at.xy(), self.axes());
        let count = (way.dot(beside).abs() / self.half.x).max(way.dot(ahead).abs() / self.half.y).ceil().clamp(1.0, 200.0) as usize;
        (1..=count).map(move |it| {
            let share = it as f32 / count as f32;
            Self { at: from.at.lerp(self.at, share), deep: from.deep + (self.deep - from.deep) * share, ..self }
        })
    }
}

/// How the ground of one [`AREA`] lies after everything that somebody did to it.
struct Trail {
    bed: Bed,
    count: u32,
}

/// One kind of ground of one place.
struct Trod {
    ground: Ground,
    /// By the area that a piece had its middle in. A tile at a border can be in more than one of them.
    trails: BTreeMap<[i32; 2], Trail>,
    highest: f32,
    /// Seconds that went by. Only ground that comes back asks for them. For all other ground the clock counts what pressed.
    seconds: f32,
    /// Tiles that several pressed, with the versions of all that they were made of.
    mixed: HashMap<IVec2, (u64, Tile)>,
    /// What came out of all this last, and out of what.
    shown: Option<(u64, Arc<Dents>)>,
}

/// One number out of many.
fn hash(from: u64, more: u64) -> u64 {
    (from ^ more).wrapping_mul(0x0100_0000_01b3).rotate_left(23)
}

impl Trod {
    fn new(ground: Ground) -> Self {
        // Nobody draws what flies up here, and a bed that only has dust forgets that soonest.
        let ground = Ground { dust: 1.0, ..ground };
        Self { ground, trails: BTreeMap::new(), highest: f32::NEG_INFINITY, seconds: 0.0, mixed: HashMap::new(), shown: None }
    }

    fn area(at: Vec2) -> [i32; 2] {
        (at / AREA).floor().as_ivec2().into()
    }

    fn press(&mut self, it: &Pressed) {
        let (ground, seconds) = (self.ground, self.seconds);
        let trail = self
            .trails
            .entry(Self::area(it.at.xy()))
            .or_insert_with(|| Trail { bed: Bed::new(ground, CELL).limited(Limit { lies: 0.0, sinks: 0.0, most: 1 }), count: 0 });
        if trail.gave(it, ground.loose) {
            return;
        }
        trail.count += 1;
        self.highest = self.highest.max(it.at.z);
        trail.bed.press(Contact {
            from: if ground.returns.is_some() { seconds } else { trail.count as f32 },
            seconds: 0.0,
            at: it.at,
            normal: it.normal,
            impulse: Vec3::NEG_Z * 0.1,
            print: Print { half: it.half, yaw: it.yaw, oval: it.oval },
            slip: Vec3::NEG_Z * it.deep,
            comes: Some(0.1),
            source: 0,
        });
        if trail.count.is_multiple_of(SETTLES) {
            trail.settles(&ground, seconds);
        }
    }

    /// The ground as it lies now around whoever looks, with what the staging pressed into it as well.
    fn over(&mut self, staged: &Arc<Dents>, eye: Vec3) -> Arc<Dents> {
        let middle = (eye.xy() / LOOKS).round() * LOOKS;
        let far = FAR + LOOKS;
        let (ground, seconds) = (self.ground, self.seconds);
        let near: Vec<&mut Trail> =
            self.trails.iter_mut().filter(|(area, _)| ((IVec2::from(**area).as_vec2() + 0.5) * AREA).distance(middle) < far + AREA).map(|it| it.1).collect();
        if near.is_empty() {
            return staged.clone();
        }
        let mut made_of = hash(u64::from(middle.x.to_bits()) << 32 | u64::from(middle.y.to_bits()), near.len() as u64);
        near.iter().for_each(|it| made_of = hash(made_of, u64::from(it.count)));
        staged.tiles.iter().for_each(|it| made_of = hash(made_of, u64::from(it.version) ^ (it.first.x as u64) << 32 ^ (it.first.y as u64) << 40));
        if ground.returns.is_some() {
            made_of = hash(made_of, u64::from(seconds.to_bits()));
        }
        if let Some((_, dents)) = self.shown.as_ref().filter(|it| it.0 == made_of) {
            return dents.clone();
        }
        let side = CELL * TILE as f32;
        let mut all: BTreeMap<(i32, i32), Vec<Tile>> = BTreeMap::new();
        for tile in &staged.tiles {
            all.entry((tile.first.y, tile.first.x)).or_default().push(tile.clone());
        }
        for trail in near {
            for tile in trail.settles(&ground, seconds).tiles.iter().filter(|it| (it.first.as_vec2() * CELL + side / 2.0).distance(middle) < far) {
                all.entry((tile.first.y, tile.first.x)).or_default().push(tile.clone());
            }
        }
        let tiles = all.into_values().map(|mut same| {
            let first = same.remove(0);
            if same.is_empty() {
                return first;
            }
            let versions = same.iter().fold(u64::from(first.version), |made, it| hash(made, u64::from(it.version)));
            if let Some((_, known)) = self.mixed.get(&first.first).filter(|it| it.0 == versions) {
                return known.clone();
            }
            let made = Tile { version: (versions ^ versions >> 32) as u32, ..same.iter().fold(first, |a, b| both(&a, b)) };
            self.mixed.insert(made.first, (versions, made.clone()));
            made
        });
        let dents = Arc::new(Dents { cell: CELL, tiles: tiles.collect() });
        self.shown = Some((made_of, dents.clone()));
        dents
    }
}

impl Trail {
    /// The ground now, without anything that it still knew of how it came to lie so.
    fn settles(&mut self, ground: &Ground, seconds: f32) -> &Dents {
        let now = if ground.returns.is_some() { seconds } else { self.count as f32 + 1.0 };
        self.bed.forget(now);
        self.bed.at(now)
    }

    /// Whether the ground went this far already under all of a piece.
    fn gave(&self, it: &Pressed, loose: f32) -> bool {
        let [beside, ahead] = it.axes();
        // How far a tilted piece goes in differs from one side to the other, and it never goes deeper than the ground is loose.
        // What is smaller than a square goes in less deep, so that it moves no more ground than it has.
        let share = (it.half / it.half.max(Vec2::splat(CELL))).element_product();
        let deep = |off: Vec2| (it.deep.min(loose) * share + (it.normal.xy() / it.normal.z).dot(off)).clamp(0.0, loose);
        [vec2(0.0, 0.0), vec2(0.6, 0.7), vec2(-0.6, 0.7), vec2(0.6, -0.7), vec2(-0.6, -0.7)].into_iter().all(|spot| {
            let off = beside * spot.x * it.half.x + ahead * spot.y * it.half.y;
            self.bed.high(it.at.xy() + off) < GIVEN - deep(off)
        })
    }
}

/// Ground that two of them pressed: the deepest print stays, and a rim only where the other one did not tread it down.
fn both(one: &Tile, two: &Tile) -> Tile {
    let dent = |(a, b): (&Dent, &Dent)| {
        let low = a.high.min(b.high);
        Dent { high: if low < 0.0 { low } else { a.high.max(b.high) }, packed: a.packed.max(b.packed) }
    };
    Tile { first: one.first, dents: one.dents.iter().zip(two.dents.iter()).map(dent).collect(), version: one.version }
}

/// All ground of a scene that gave way while somebody played.
#[derive(Default)]
pub(crate) struct Treads {
    /// By the place and which kind of its ground it is.
    trod: HashMap<(String, usize), Trod>,
    /// Where each piece of each thing pressed in the last picture, and in this one.
    was: HashMap<(String, usize), Pressed>,
    is: HashMap<(String, usize), Pressed>,
    passed: f32,
}

impl Treads {
    /// Another picture begins, so many seconds after the last one. None for a cut: nothing slid here from where it was.
    pub fn begins(&mut self, passed: Option<f32>) {
        self.was = std::mem::take(&mut self.is);
        if passed.is_none() {
            self.was.clear();
        }
        self.passed = passed.unwrap_or_default();
        self.trod.values_mut().for_each(|it| it.seconds += self.passed);
    }

    /// Presses a piece of a thing into the ground, through all that it slid over since the last picture. None for one that is off the ground.
    /// `thing` stays the same for the same thing, whatever else comes or goes.
    pub fn press(&mut self, place: &str, thing: &str, piece: usize, it: Option<Pressed>, made_of: impl Fn(usize) -> Ground) {
        let Some(it) = it.filter(|it| it.deep >= LEAST / 2.0) else { return };
        let name = (thing.to_owned(), piece);
        let went = |was: &Pressed, speed: f32| was.at.distance(it.at) < speed * self.passed + NEAR;
        let was = self.was.get(&name).copied().filter(|was| was.kind == it.kind && went(was, SLIDES));
        let held = was.as_ref().is_some_and(|was| went(was, HELD));
        let comes_back = made_of(it.kind).returns.is_some();
        // What stands still did its work when it came. It stays where it was then, so that a slow drift adds up.
        let same = |was: &Pressed| was.at.distance(it.at) < STILL[0] && it.deep < was.deep + STILL[1] && was.normal.distance(it.normal) < 0.01;
        if !it.sticks && !comes_back && was.as_ref().is_some_and(same) {
            self.is.extend(was.map(|was| (name, was)));
            return;
        }
        self.is.insert(name, it);
        if it.sticks && !held {
            return;
        }
        let trod = self.trod.entry((place.to_owned(), it.kind)).or_insert_with(|| Trod::new(made_of(it.kind)));
        it.slides(was).for_each(|it| trod.press(&it));
    }

    /// Puts it over the ground of the staging, one for each kind of a place.
    pub fn lay(&mut self, place: &str, kind: usize, eye: Vec3, soft: &mut Soft) {
        if let Some(trod) = self.trod.get_mut(&(place.to_owned(), kind)) {
            soft.dents = trod.over(&soft.dents, eye);
            soft.below = soft.below.max(trod.highest + UNDER);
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

    const PICTURE: f32 = 1.0 / 60.0;

    fn made_of(name: &str) -> Ground {
        Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find(name).unwrap()
    }

    fn packed(_: usize) -> Ground {
        made_of("packed_snow")
    }

    fn piece(at: Vec3, deep: f32) -> Pressed {
        Pressed { at, deep, kind: 0, half: vec2(0.042, 0.15), yaw: 0.0, normal: Vec3::Z, oval: false, sticks: false }
    }

    fn goes(treads: &mut Treads, name: &str, it: Option<Pressed>) {
        treads.begins(Some(PICTURE));
        treads.press("Hill", name, 0, it, packed);
    }

    fn dents(treads: &mut Treads, staged: Vec<Tile>, eye: Vec3) -> Arc<Dents> {
        let mut soft = Soft::new(1, Arc::new(Dents { cell: CELL, tiles: staged }), Vec::new());
        treads.lay("Hill", 0, eye, &mut soft);
        soft.dents
    }

    fn square(dents: &Dents, at: Vec2) -> f32 {
        let square = (at / CELL).round().as_ivec2();
        let first = square.div_euclid(IVec2::splat(TILE as i32)) * TILE as i32;
        let off = square - first;
        dents.tiles.iter().find(|it| it.first == first).map_or(0.0, |it| it.dents[off.y as usize * TILE + off.x as usize].high)
    }

    /// How the ground lies in a picture for whoever stands there, without anything of a staging.
    fn lies(treads: &mut Treads, at: Vec2) -> f32 {
        square(&dents(treads, Vec::new(), at.extend(0.0)), at)
    }

    fn count(treads: &Treads) -> u32 {
        treads.trod.values().flat_map(|it| it.trails.values()).map(|it| it.count).sum()
    }

    #[test]
    fn a_runner_that_glides_leaves_one_track_that_stays() {
        let mut treads = Treads::default();
        for step in 0..12 {
            goes(&mut treads, "Runner", Some(piece(Vec3::Y * step as f32 * 0.25, 0.01)));
            lies(&mut treads, Vec2::ZERO);
        }
        goes(&mut treads, "Runner", None);
        for step in 0..=27 {
            let deep = lies(&mut treads, vec2(0.0, step as f32 * 0.1));
            assert!((-0.0125..-0.0075).contains(&deep), "{deep} at {step}");
        }
        assert_eq!(lies(&mut treads, vec2(0.6, 1.0)), 0.0, "beside it nothing happened");
    }

    #[test]
    fn what_stands_still_presses_once_also_when_it_is_tilted_or_as_deep_as_the_ground_goes() {
        for (normal, deep) in [(Vec3::Z, 0.01), (vec3(0.0, 0.035, 1.0), 0.01), (vec3(0.2, -0.1, 1.0), 0.02), (vec3(-0.1, 0.25, 1.0), 0.05)] {
            let mut treads = Treads::default();
            for _ in 0..200 {
                goes(&mut treads, "Runner", Some(Pressed { normal: normal.normalize(), ..piece(Vec3::ZERO, deep) }));
                lies(&mut treads, Vec2::ZERO);
            }
            assert!(count(&treads) <= 4, "{} prints for something that stood still, tilted {normal}, {deep} m deep", count(&treads));
        }
    }

    #[test]
    fn what_stands_far_from_everybody_presses_no_more_than_what_one_sees() {
        let mut treads = Treads::default();
        for step in 0..3000 {
            treads.begins(Some(PICTURE));
            treads.press("Hill", "Runner", 0, Some(piece(Vec3::Y * 300.0, 0.01)), packed);
            let tip = Pressed { half: Vec2::splat(0.005), oval: true, sticks: true, ..piece(vec3(1.0, 300.0, 0.0), 0.02) };
            treads.press("Hill", "Pole", 0, Some(tip), packed);
            treads.press("Hill", "Rider", 0, Some(piece(vec3(9.0, 300.0 + step as f32 * 0.003, 0.0), 0.01)), packed);
            if step % 500 == 0 {
                dents(&mut treads, Vec::new(), Vec3::ZERO);
            }
        }
        let kept = treads.trod.values().flat_map(|it| it.trails.values()).map(|it| it.bed.keeps()[0]).max().unwrap();
        assert!(kept < 2 * SETTLES as usize, "{kept} contacts wait for whoever comes there");
        assert!(lies(&mut treads, vec2(0.0, 300.0)) < -0.007 && lies(&mut treads, vec2(1.0, 300.0)) < -0.003);
    }

    #[test]
    fn a_thin_point_that_stands_still_leaves_the_picture_as_it_is() {
        let tip = Pressed { half: Vec2::splat(0.005), oval: true, sticks: true, ..piece(Vec3::ZERO, 0.02) };
        let mut treads = Treads::default();
        (0..10).for_each(|_| {
            goes(&mut treads, "Pole", Some(tip));
            lies(&mut treads, Vec2::ZERO);
        });
        let shown = dents(&mut treads, Vec::new(), Vec3::ZERO);
        goes(&mut treads, "Pole", Some(tip));
        assert!(Arc::ptr_eq(&shown, &dents(&mut treads, Vec::new(), Vec3::ZERO)), "{} prints", count(&treads));
    }

    #[test]
    fn nothing_slides_through_a_jump_a_cut_or_the_air() {
        let mut treads = Treads::default();
        goes(&mut treads, "Runner", Some(piece(Vec3::ZERO, 0.01)));
        goes(&mut treads, "Runner", Some(piece(Vec3::Y * 6.0, 0.01)));
        assert_eq!(lies(&mut treads, vec2(0.0, 3.0)), 0.0, "a jump");
        assert!(lies(&mut treads, vec2(0.0, 6.0)) < -0.007);
        treads.begins(None);
        treads.press("Hill", "Runner", 0, Some(piece(Vec3::Y * 6.6, 0.01)), packed);
        assert_eq!(lies(&mut treads, vec2(0.0, 6.3)), 0.0, "a cut");
        goes(&mut treads, "Runner", None);
        goes(&mut treads, "Runner", Some(piece(Vec3::Y * 7.2, 0.01)));
        assert_eq!(lies(&mut treads, vec2(0.0, 6.9)), 0.0, "it was off the ground, or away");
    }

    #[test]
    fn two_things_of_one_shape_never_leave_a_furrow_between_them() {
        let mut treads = Treads::default();
        treads.begins(Some(PICTURE));
        treads.press("Hill", "Left", 0, Some(piece(Vec3::ZERO, 0.01)), packed);
        treads.press("Hill", "Right", 0, Some(piece(Vec3::X * 0.6, 0.01)), packed);
        goes(&mut treads, "Right", Some(piece(Vec3::X * 0.6, 0.01)));
        assert_eq!(lies(&mut treads, vec2(0.3, 0.0)), 0.0);
    }

    #[test]
    fn a_pole_makes_a_hole_where_it_stands_and_none_in_passing() {
        let tip = |x: f32| Pressed { half: Vec2::splat(0.03), oval: true, sticks: true, ..piece(Vec3::X * x, 0.015) };
        for pictures in [30.0, 60.0, 144.0] {
            let mut treads = Treads::default();
            let mut goes = |x: f32| {
                treads.begins(Some(1.0 / pictures));
                treads.press("Hill", "Pole", 0, Some(tip(x)), packed);
                lies(&mut treads, vec2(x, 0.0))
            };
            // Two and a half metres a second, however many pictures that is.
            assert!((0..8).all(|it| goes(it as f32 * 2.5 / pictures) == 0.0), "it only came by, at {pictures}");
            assert!(goes(7.0 * 2.5 / pictures) < -0.01, "there it stands");
        }
    }

    #[test]
    fn the_ground_of_the_staging_and_that_of_the_player_are_both_there() {
        let tile = |first: IVec2, high: f32, version: u32| {
            let mut dents = vec![Dent::default(); TILE * TILE];
            (dents[0].high, dents[1].high) = (high, 0.004);
            Tile { first, dents: dents.into(), version }
        };
        let made = both(&tile(IVec2::ZERO, -0.01, 3), &tile(IVec2::ZERO, 0.003, 4));
        assert_eq!((made.dents[0].high, made.dents[1].high, made.dents[2].high), (-0.01, 0.004, 0.0));

        // Tiles beside each other, some of them of both, far from the middle of the world.
        let (far, size) = (vec3(300.0, -200.0, 0.0), TILE as i32);
        let first = (far.xy() / CELL).round().as_ivec2().div_euclid(IVec2::splat(size)) * size;
        let staged: Vec<Tile> = [ivec(0, -1), ivec(0, 0), ivec(2, 0), ivec(-3, 1)].into_iter().map(|it| tile(first + it * size, -0.013, 7)).collect();
        let mut treads = Treads::default();
        goes(&mut treads, "Runner", Some(piece(far, 0.01)));
        let shown = dents(&mut treads, staged.clone(), far);
        assert!(shown.tiles.windows(2).all(|it| (it[0].first.y, it[0].first.x) < (it[1].first.y, it[1].first.x)), "in order, and each only once");
        assert!(staged.iter().all(|it| square(&shown, it.first.as_vec2() * CELL) == -0.013), "the prints of the staging are there");
        assert!(square(&shown, far.xy()) < -0.007, "and so is the track");
        assert!(Arc::ptr_eq(&shown, &dents(&mut treads, staged.clone(), far)), "nothing changed, so it is the same");
        let mut later = staged;
        later[1].version = 8;
        assert!(!Arc::ptr_eq(&shown, &dents(&mut treads, later, far)));
    }

    fn ivec(x: i32, y: i32) -> IVec2 {
        IVec2::new(x, y)
    }

    #[test]
    fn a_track_goes_on_over_the_border_of_an_area_and_lies_there_when_one_comes_back() {
        let mut treads = Treads::default();
        for step in 0..260 {
            goes(&mut treads, "Runner", Some(piece(vec3(0.0, 27.0 + step as f32 * 0.25, 0.0), 0.01)));
        }
        for y in [27.5, 31.9, 32.0, 32.1, 50.0, 63.98, 64.02, 90.0] {
            let deep = lies(&mut treads, vec2(0.0, y));
            assert!((-0.0125..-0.0075).contains(&deep), "{deep} at {y}");
        }
        let there = dents(&mut treads, Vec::new(), vec3(0.0, 90.0, 0.0));
        assert_eq!(square(&there, vec2(0.0, 28.0)), 0.0, "nobody sees that far");
    }

    #[test]
    fn a_long_ride_stays_cheap() {
        let mut treads = Treads::default();
        let mut most = 0;
        for step in 0..6000 {
            let at = vec3(0.0, step as f32 * 0.25, 0.0);
            goes(&mut treads, "Runner", Some(piece(at, 0.01)));
            let shown = dents(&mut treads, Vec::new(), at);
            if step % 100 == 0 {
                most = most.max(shown.tiles.len());
                let kept = treads.trod.values().flat_map(|it| it.trails.values()).map(|it| it.bed.keeps()[0]).max().unwrap();
                assert!(kept < 64, "{kept} contacts kept after {} m", at.y);
            }
        }
        assert!(most < 300, "{most} tiles in one picture");
    }

    #[test]
    fn ground_that_comes_back_does_so_with_the_time_and_not_with_what_presses() {
        let turf = |_: usize| made_of("turf");
        let mut treads = Treads::default();
        treads.begins(Some(PICTURE));
        treads.press("Hill", "Runner", 0, Some(piece(Vec3::ZERO, 0.02)), turf);
        let deep = lies(&mut treads, Vec2::ZERO);
        for step in 0..120 {
            treads.begins(Some(PICTURE));
            treads.press("Hill", "Other", 0, Some(piece(vec3(5.0, step as f32 * 0.1, 0.0), 0.02)), turf);
        }
        let soon = lies(&mut treads, Vec2::ZERO);
        assert!(deep < -0.015 && (soon - deep).abs() < 0.002, "{deep} and two seconds later {soon}");
        for _ in 0..400 {
            treads.begins(Some(0.2));
        }
        assert!(lies(&mut treads, Vec2::ZERO) > deep * 0.35, "two halves of it are back after eighty seconds");
    }
}
