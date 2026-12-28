//! What goes into soft ground while somebody plays: his footsteps, the tracks of the runners that he glides on, and the holes of his poles.
//! [`crate::plan::Plan`] knows nothing of those, because nobody staged them. It does not work out what the runners and poles of a staging leave
//! either, nor the feet of somebody whom a vehicle carries, so those go in here as well.
//!
//! What counts is a list of [`Marks`]: where something pressed, how deep and when. It is short enough for a saved game. The ground itself is
//! worked out from it with [`Bed::press`], block by block and only around whoever looks. So a place that he comes back to, or that a kept game
//! has, lies as he left it, however he got there.
//!
//! Nothing ever fills or melts by itself. A game says with [`Settles`] what the weather does.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::Path,
    sync::Arc,
};

use anyhow::Result;
use glam::{Affine3A, IVec2, Quat, Vec2, Vec3, Vec3Swizzles, ivec2, vec2, vec3};
use heaven_anim::{
    Place as Stands,
    bed::{Bed, Limit},
};
use heaven_asset::{Contact, Dents, Grounds, Print, TILE, Tile};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    prints::{CELL, FAR, Gives, LEAST, SOLES, UNDER, material},
    snow::{Point, Points, Runner, Under, rests, shape, shapes},
    solid::Solids,
};

/// So many marks in one place. The oldest go first, some at a time.
pub const MOST: usize = 6000;
const FEWER: usize = 256;
/// Tiles along a side of a block, and its metres.
const TILES: i32 = 16;
const BLOCK: f32 = TILES as f32 * TILE as f32 * CELL;
/// A mark changes the ground no further from its edge than this, with everything that slides there. In metres.
const RIM: f32 = 0.35;
/// The longest half of a runner. With [`RIM`] it never reaches past the next block.
pub(crate) const LONG: f32 = 2.0;
/// A mark under this depth is gone, in metres.
const GONE: f32 = 0.002;
/// Marks are pressed anew when one of them is this much shallower than it lies, and somebody looks whether that is so this often.
const STEP: f32 = 0.002;
const LOOKS: f64 = 0.5;
/// Pressing one mark takes a processor a millisecond or two. So for one picture only a share of the new ones goes into the ground, and when there
/// are none so many of a block that somebody comes near. It goes by numbers and never by the clock, so a film is the same every time.
const NEW: usize = 4;
const OLD: usize = 2;
/// So many tiles of one kind of ground at most in a picture, the nearest ones.
const SHOWN: usize = 1024;
/// A runner leaves its next mark after this share of its own length, so nobody sees where one ends.
const APART: f32 = 0.7;
/// A track begins when its runner is drawn no further than the first over the ground, so nothing gives way under one that somebody is still
/// putting down. It goes on until its runner is drawn the second over it. In metres.
const TOUCHES: f32 = 0.004;
const OFF: f32 = 0.02;
/// The most that a runner leans over in its print, in metres for each metre, and how far to both sides somebody looks how the ground slopes there.
const LEANS: f32 = 0.3;
const BESIDE: f32 = 0.04;
/// The tip of a pole goes into the ground where it is slower than this, in metres a second and for a picture that takes no time. In passing it
/// does not catch.
const HELD: f32 = 1.2;
const STILL: f32 = 0.004;
/// It leaves another mark when it is this much deeper than its last one, and slower than this it came to rest and leaves its last.
const DEEPER: f32 = 0.008;
const COMES: f32 = 0.01;
/// Faster than this nothing glides, in metres a second. It was put there.
const PUT: f32 = 60.0;
/// More marks than this one runner never leaves at once.
const AT_ONCE: f32 = 64.0;
/// There is a roof when most of the ways up are closed within so many metres.
const ROOF: f32 = 12.0;

/// What the weather does to soft ground, in metres for each hour that somebody plays. All of it is nothing unless a game says otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settles {
    /// Fresh snow, or sand, that comes to lie under the open sky. Marks fill by as much, and new ones go deeper.
    pub snow: f32,
    /// What the wind blows into marks under the open sky, without any more lying around them.
    pub drift: f32,
    /// What thaws or washes away. Marks get shallower, under a roof as well, and fresh snow goes first.
    pub melt: f32,
}

impl Settles {
    pub fn is_dry(&self) -> bool {
        *self == Self::default()
    }

    fn is_sound(&self) -> bool {
        [self.snow, self.drift, self.melt].iter().all(|it| it.is_finite() && *it >= 0.0)
    }
}

/// What the weather did since the game began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sky {
    /// Metres of fresh snow that lie under the open sky now.
    pub fresh: f32,
    /// Metres that marks under the open sky were filled so far, and metres that all of them melted.
    pub filled: f64,
    pub melted: f64,
    /// Seconds that went by since somebody left the first mark, for ground that comes back by itself.
    pub second: f64,
}

impl Sky {
    pub fn pass(&mut self, weather: &Settles, seconds: f32) {
        if !weather.is_sound() || !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let share = f64::from(seconds) / 3600.0;
        self.filled += f64::from(weather.snow + weather.drift) * share;
        self.melted += f64::from(weather.melt) * share;
        self.fresh = (self.fresh + (weather.snow - weather.melt) * share as f32).max(0.0);
    }

    pub fn is_sound(&self) -> bool {
        self.fresh.is_finite() && self.fresh >= 0.0 && [self.filled, self.melted, self.second].iter().all(|it| it.is_finite() && *it >= 0.0)
    }
}

/// Something that pressed into the ground once. In whole numbers, so that a kept game has exactly the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    /// Which kind of ground of its place.
    kind: u8,
    /// Under the open sky.
    open: bool,
    /// Millimetres, and thousandths of a radian from +Y towards -X.
    at: [i32; 3],
    yaw: i32,
    /// Half its size in millimetres for a runner, half of how wide it is and nothing for something round, and nothing at all for a foot.
    half: [i32; 2],
    /// How far it leans over to its own +X against the ground, in millimetres for each metre. A runner on its edge cuts in deeper there.
    lean: i32,
    /// Tenths of a millimetre: how deep it was, and how much had filled or melted here by then.
    deep: i32,
    lost: i64,
    /// The second of [`Sky::second`] at which it was made.
    since: i64,
}

const TENTHS: f64 = 1e4;

impl Mark {
    fn at(&self) -> Vec3 {
        Vec3::from_array(self.at.map(|it| it as f32 / 1000.0))
    }

    fn lost(open: bool, sky: &Sky) -> f64 {
        if open { sky.filled + sky.melted } else { sky.melted }
    }

    /// How deep it is by now. `returns` are the seconds in which half of it comes back by itself.
    fn left(&self, sky: &Sky, returns: Option<f32>) -> f32 {
        let gone = (Self::lost(self.open, sky) * TENTHS - self.lost as f64).max(0.0);
        let back = returns.map_or(1.0, |half| (-(sky.second - self.since as f64).max(0.0) / f64::from(half)).exp2());
        ((f64::from(self.deep) - gone).max(0.0) / TENTHS * back) as f32
    }

    /// Half the size of whatever is no foot.
    fn half(&self) -> Vec2 {
        let [wide, long] = self.half.map(|it| it as f32 / 1000.0);
        vec2(wide, if self.half[1] == 0 { wide } else { long })
    }

    /// How far it goes from its middle, along X and Y.
    fn reach(&self) -> Vec2 {
        let half = if self.half == [0; 2] { vec2(0.05, 0.16) } else { self.half() };
        let across = Vec2::from_angle(self.yaw as f32 / 1000.0);
        across.abs() * half.x + across.perp().abs() * half.y
    }

    /// The blocks whose ground it changes. The first one has its middle.
    fn blocks(&self) -> impl Iterator<Item = IVec2> {
        let (at, reach) = (self.at().xy(), self.reach() + RIM);
        let home = block(at);
        let around = (-1..=1).flat_map(move |y| (-1..=1).map(move |x| home + ivec2(x, y))).filter(move |it| *it != home);
        std::iter::once(home).chain(around.filter(move |it| away(*it, at).cmplt(reach).all()))
    }

    /// What it does to the ground when it is this deep, as [`Bed::press`] takes it. `second` only says what came first.
    fn presses(&self, deep: f32, second: f32) -> impl Iterator<Item = Contact> {
        let (at, yaw) = (self.at(), self.yaw as f32 / 1000.0);
        // What filled by half leans over half as much.
        let lean = self.lean as f32 / 1000.0 * (deep * TENTHS as f32 / self.deep as f32).min(1.0);
        let normal = (Vec2::from_angle(yaw) * lean).extend(1.0).normalize();
        let press = move |ahead: f32, half: Vec2, oval: bool| Contact {
            from: second,
            seconds: 0.0,
            at: at + Quat::from_rotation_z(yaw) * Vec3::Y * ahead,
            normal,
            impulse: Vec3::NEG_Z,
            print: Print { half, yaw, oval },
            slip: Vec3::NEG_Z * deep,
            comes: Some(1.0),
            source: 0,
        };
        let foot = self.half == [0; 2];
        // The parts of a sole count from the ankle, and a mark from the middle of the sole.
        let soles = SOLES.into_iter().filter(move |_| foot).map(move |(ahead, half)| press(ahead - 0.07, half, true));
        soles.chain((!foot).then(|| press(0.0, self.half(), self.half[1] == 0)))
    }

    fn write(&self) -> String {
        let Self { kind, open, at: [x, y, z], yaw, half: [wide, long], lean, deep, lost, since } = self;
        // Most of them stand upright, and those have a number less.
        let lean = if *lean == 0 { String::new() } else { format!(" {lean}") };
        format!("{kind} {} {x} {y} {z} {yaw} {wide} {long} {deep} {lost} {since}{lean}", u8::from(*open))
    }

    fn read(text: &str) -> Option<Self> {
        let all: Vec<i64> = text.split_whitespace().map(|it| it.parse().ok()).collect::<Option<_>>()?;
        let (&[kind, open, x, y, z, yaw, wide, long, deep, lost, since], rest) = all.split_first_chunk()?;
        let lean = match rest {
            [] => 0,
            [lean] => *lean,
            _ => return None,
        };
        let within = |it: i64, most: i64| i32::try_from(it).ok().filter(|_| it.abs() <= most);
        let size = (LONG * 1000.0) as i64;
        let other = (1..=size).contains(&wide) && (0..=size).contains(&long);
        let sound = (other || [wide, long] == [0; 2]) && deep > 0 && lost >= 0 && since >= 0;
        // Nothing is further from the middle of a map, nor deeper.
        let at = [within(x, 100_000_000)?, within(y, 100_000_000)?, within(z, 100_000_000)?];
        let [yaw, wide, long, deep] = [within(yaw, 7000)?, within(wide, size)?, within(long, size)?, within(deep, 100_000)?];
        let lean = within(lean, (LEANS * 1000.0) as i64)?;
        sound.then_some(Self { kind: kind.try_into().ok()?, open: open != 0, at, yaw, half: [wide, long], lean, deep, lost, since })
    }
}

/// Everything that pressed into the ground of a place, the oldest first. It is written down as one line of numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Marks(Vec<Mark>);

impl From<Marks> for String {
    fn from(marks: Marks) -> Self {
        marks.0.iter().map(Mark::write).collect::<Vec<_>>().join(";")
    }
}

impl From<String> for Marks {
    /// What makes no sense is left out, and so are the oldest of too many.
    fn from(text: String) -> Self {
        let mut made = Self(text.split(';').filter_map(Mark::read).collect());
        made.only(MOST);
        made
    }
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Lets go of the oldest, so that no more than so many stay.
    pub fn only(&mut self, most: usize) {
        self.0.drain(..self.0.len().saturating_sub(most));
    }
}

/// A foot that comes down: the middle of its sole on the ground, and which way it points, from +Y to the left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footfall {
    pub at: Vec3,
    pub yaw: f32,
}

/// How something of one kind of ground lies now, around whoever looks.
#[derive(Clone, Debug)]
pub(crate) struct Laid {
    pub dents: Vec<Tile>,
    /// Nothing over this height is ground.
    pub below: f32,
}

/// One kind of ground, as in BuildData/Soft.json.
struct Kind {
    gives: Gives,
    ground: heaven_asset::Ground,
    /// Seconds in which half of a mark comes back.
    returns: Option<f32>,
}

/// The ground of a block, for each kind of it.
struct Pressed {
    beds: Vec<Option<Bed>>,
    tiles: Vec<Vec<Tile>>,
    /// The highest mark of each kind.
    high: Vec<f32>,
    /// What lies in it, and how deep.
    marks: Vec<(u64, f32)>,
    /// So many contacts, for their order.
    count: u32,
}

impl Pressed {
    fn new(kinds: usize) -> Self {
        Self { beds: (0..kinds).map(|_| None).collect(), tiles: vec![Vec::new(); kinds], high: vec![f32::NEG_INFINITY; kinds], marks: Vec::new(), count: 0 }
    }

    fn press(&mut self, kinds: &[Kind], number: u64, mark: &Mark, deep: f32) {
        let kind = usize::from(mark.kind);
        // Nobody sees what flies up from these, so nothing of that stays.
        let limit = Limit { lies: 0.0, sinks: 0.0, most: 1 };
        let bed = self.beds[kind].get_or_insert_with(|| Bed::new(kinds[kind].ground, CELL).limited(limit));
        for contact in mark.presses(deep, self.count as f32) {
            bed.press(contact);
            self.count += 1;
        }
        self.high[kind] = self.high[kind].max(mark.at().z);
        self.marks.push((number, deep));
    }

    /// Presses the next so many of these marks that are not in it yet.
    fn goes_on(&mut self, own: IVec2, kinds: &[Kind], sky: &Sky, marks: &VecDeque<(u64, Mark)>, most: usize) {
        let from = marks.len() - self.lacks(marks);
        for (number, mark) in marks.range(from..).take(most) {
            self.press(kinds, *number, mark, mark.left(sky, kinds[usize::from(mark.kind)].returns));
        }
        (0..kinds.len()).for_each(|kind| self.settle(own, kind));
    }

    /// How many of the marks are not in it yet. Those are the last ones.
    fn lacks(&self, marks: &VecDeque<(u64, Mark)>) -> usize {
        self.marks.last().map_or(marks.len(), |last| marks.len() - marks.partition_point(|it| it.0 <= last.0))
    }

    /// Works out the ground after everything that was pressed.
    fn settle(&mut self, own: IVec2, kind: usize) {
        let Some(bed) = &mut self.beds[kind] else { return };
        let second = self.count as f32;
        let side = TILES * TILE as i32;
        let inside = |it: &&Tile| it.first.div_euclid(IVec2::splat(side)) == own;
        self.tiles[kind] = bed.at(second).tiles.iter().filter(inside).cloned().collect();
        bed.forget(second);
    }
}

/// A block that is worked out anew beside the ground that lies there meanwhile.
struct Work {
    block: IVec2,
    made: Pressed,
}

#[derive(Clone, Copy, Debug)]
struct Pose {
    at: Vec3,
    yaw: f32,
    /// See [`Mark::lean`], in metres.
    lean: f32,
}

/// The track that one runner is making.
struct Track {
    /// Where it left its last mark, and where it was a moment ago.
    marked: Pose,
    last: Pose,
    half: Vec2,
    kind: usize,
}

/// Whose things a track is from: what he drives, and what the staging moves.
const HIS: usize = 0;
const STAGED: usize = 1;
/// The part of a thing, by the name of that and its number.
type Part = (String, usize);

/// The tip of a pole in the ground.
struct Tip {
    at: Vec3,
    /// Where it was when it left its last mark.
    marked: Option<Vec3>,
}

/// Everything that one of both has on the ground now.
#[derive(Default)]
struct Gliding {
    runners: BTreeMap<Part, Track>,
    tips: BTreeMap<Part, Tip>,
}

/// The ground of one place with everything that somebody left in it while he played.
pub struct Tracks {
    pub place: String,
    kinds: Vec<Kind>,
    shapes: BTreeMap<String, Under>,
    /// Which kind each piece of a ground is, and of which ground that says something. The one that was asked for last comes first. There are two:
    /// that which he walks on, and that which is drawn with all that the scene brings along.
    which: Vec<(u32, Vec<Option<usize>>)>,
    sky: Sky,
    /// By the block whose ground they change, so one can be in several. The oldest first, with a number for each.
    blocks: HashMap<IVec2, VecDeque<(u64, Mark)>>,
    next: u64,
    count: usize,
    pressed: HashMap<IVec2, Pressed>,
    /// Blocks that lie otherwise by now than they are drawn.
    stale: Vec<IVec2>,
    work: Option<Work>,
    looked: Option<Sky>,
    gliding: [Gliding; 2],
}

/// Which block has a spot.
fn block(at: Vec2) -> IVec2 {
    // The middle of a square lies on its number, so it begins half a square before that.
    (at / CELL + 0.5).floor().as_ivec2().div_euclid(IVec2::splat(TILES * TILE as i32))
}

/// How far a spot is from a block, along X and Y and at all.
fn away(block: IVec2, at: Vec2) -> Vec2 {
    let low = block.as_vec2() * BLOCK;
    (at - at.clamp(low, low + BLOCK)).abs()
}

fn off(block: IVec2, at: Vec2) -> f32 {
    away(block, at).length()
}

fn turned(from: f32, to: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    (to - from + whole / 2.0).rem_euclid(whole) - whole / 2.0
}

fn is_open(solids: &Solids, at: Vec3) -> bool {
    let from = at + Vec3::Z * 0.4;
    let ways = [Vec2::ZERO, Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y].map(|it| (it * 1.5).extend(ROOF));
    ways.into_iter().filter(|way| solids.ray(from, from + *way, &|it| !solids.is_here(it)).is_none()).count() >= 3
}

impl Pose {
    fn of(lies: &Stands, runner: &Runner) -> Self {
        let ahead = lies.turn * Vec3::Y;
        Self { at: lies.point(vec3(0.0, runner.middle(), 0.0)), yaw: (-ahead.x).atan2(ahead.y), lean: 0.0 }
    }

    fn toward(&self, to: &Self, share: f32) -> Self {
        Self { at: self.at.lerp(to.at, share), yaw: self.yaw + turned(self.yaw, to.yaw) * share, lean: self.lean + (to.lean - self.lean) * share }
    }

    /// How many marks lead from here to there. A runner that goes ahead needs few of them, and one that turns or skids aside more, because
    /// its whole length sweeps over the ground.
    fn marks(&self, to: &Self, half: Vec2) -> f32 {
        let way = Vec2::from_angle(-self.yaw).rotate((to.at - self.at).xy());
        let sweeps = way.x.abs() + turned(self.yaw, to.yaw).abs() * half.y;
        (way.y.abs() / (2.0 * half.y * APART)).max(sweeps / half.x)
    }
}

impl Tracks {
    /// The ground of a place with these marks in it. Without anything soft in BuildData/Soft.json nobody leaves any there.
    pub fn open(data: &Path, place: &str, marks: &Marks, sky: Sky) -> Result<Self> {
        let grounds = Grounds::read(include_str!("../../../assets/grounds.json"))?;
        let kinds = Gives::open(data, place)?.into_iter().map(|gives| {
            let ground = material(&grounds, &gives)?;
            // How a mark comes back goes by the clock of the game, and this one only counts marks.
            Ok(Kind { returns: ground.returns, ground: heaven_asset::Ground { returns: None, ..ground }, gives })
        });
        let kinds = kinds.collect::<Result<Vec<_>>>()?;
        let shapes = if kinds.is_empty() { BTreeMap::new() } else { shapes(data)? };
        let mut made = Self {
            place: place.into(),
            kinds,
            shapes,
            which: Vec::new(),
            sky,
            blocks: HashMap::new(),
            next: 0,
            count: 0,
            pressed: HashMap::new(),
            stale: Vec::new(),
            work: None,
            looked: None,
            gliding: Default::default(),
        };
        // The place can have fewer kinds than when this was kept.
        marks.0.iter().filter(|it| usize::from(it.kind) < made.kinds.len()).copied().collect::<Vec<_>>().into_iter().for_each(|it| made.put(it));
        Ok(made)
    }

    /// Whether anything gives way here.
    pub fn is_soft(&self) -> bool {
        !self.kinds.is_empty()
    }

    /// Everything to keep of it.
    pub fn marks(&self) -> Marks {
        let mut all: Vec<(u64, Mark)> = self.blocks.iter().flat_map(|(own, marks)| marks.iter().filter(|it| block(it.1.at().xy()) == *own)).copied().collect();
        all.sort_unstable_by_key(|it| it.0);
        Marks(all.into_iter().map(|it| it.1).collect())
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn put(&mut self, mark: Mark) {
        let number = self.next;
        self.next += 1;
        self.count += 1;
        mark.blocks().for_each(|it| self.blocks.entry(it).or_default().push_back((number, mark)));
    }

    /// Lets go of the oldest marks once there are too many.
    fn crowd(&mut self) {
        if self.count <= MOST {
            return;
        }
        let homes = self.blocks.iter().flat_map(|(own, marks)| marks.iter().filter(|it| block(it.1.at().xy()) == *own));
        let mut numbers: Vec<u64> = homes.map(|it| it.0).collect();
        let (_, last, _) = numbers.select_nth_unstable(self.count - MOST + FEWER);
        let first = *last;
        self.only(|it, _| it >= first);
    }

    /// Lets go of all marks that are not to stay.
    fn only(&mut self, stays: impl Fn(u64, &Mark) -> bool) {
        let mut gone = 0;
        self.blocks.retain(|own, marks| {
            let before = marks.len();
            marks.retain(|(number, mark)| {
                let stays = stays(*number, mark);
                gone += usize::from(!stays && block(mark.at().xy()) == *own);
                stays
            });
            if marks.len() != before && !self.stale.contains(own) {
                self.stale.push(*own);
            }
            !marks.is_empty()
        });
        self.count -= gone;
        // What is half worked out has some of them already.
        self.work = self.work.take().filter(|it| !self.stale.contains(&it.block));
    }

    /// The kind of ground that somebody at a spot stands on, and its height. None where nothing gives way, where something else lies on top, and
    /// on whatever can move: marks lie in the world and would not go along.
    fn under(&self, solids: &Solids, at: Vec3) -> Option<(f32, usize)> {
        let (high, piece) = crate::prints::high(solids, at)?;
        let kind = self.which.first()?.1.get(piece).copied().flatten()?;
        (self.kinds[kind].gives.fixed || !solids.moves(piece)).then_some((high, kind))
    }

    /// Finds what gives way among the pieces of the ground that somebody asks with now.
    fn finds(&mut self, solids: &Solids) {
        match self.which.iter().position(|it| it.0 == solids.id && it.1.len() == solids.len()) {
            Some(at) => self.which.swap(0, at),
            None => {
                let kind = |piece: usize| self.kinds.iter().position(|it| it.gives.has(shape(solids.name(piece))));
                self.which.insert(0, (solids.id, (0..solids.len()).map(kind).collect()));
                self.which.truncate(2);
            }
        }
    }

    /// How much deeper than usual a runner lies at a spot, because of the snow that fell on it. In metres.
    pub(crate) fn deeper(&self, solids: &Solids, at: Vec3) -> f32 {
        if self.sky.fresh == 0.0 || !is_open(solids, at) {
            return 0.0;
        }
        let gives = crate::prints::high(solids, at).and_then(|it| self.kinds.iter().find(|kind| kind.gives.has(shape(solids.name(it.1)))));
        gives.map_or(0.0, |it| self.sky.fresh.min(it.gives.deepest - it.gives.runners).max(0.0))
    }

    /// Leaves a mark on the ground right there, if that gives way. `sinks` says how deep on each kind, for ground that is this high.
    fn press(&mut self, solids: &Solids, pose: Pose, half: Vec2, least: f32, sinks: impl Fn(&Gives, f32) -> f32) {
        let Some((high, kind)) = self.under(solids, pose.at) else { return };
        let gives = &self.kinds[kind].gives;
        let usual = sinks(gives, high);
        if usual <= 0.0 {
            return;
        }
        let open = is_open(solids, pose.at);
        let deep = (usual + if open { self.sky.fresh } else { 0.0 }).min(gives.deepest);
        if deep < least {
            return;
        }
        let whole = |it: f32| (it * 1000.0).round() as i32;
        let mark = Mark {
            kind: kind as u8,
            open,
            at: pose.at.with_z(high).to_array().map(whole),
            yaw: whole(turned(0.0, pose.yaw)),
            half: half.to_array().map(whole),
            lean: whole(pose.lean),
            deep: (f64::from(deep) * TENTHS).round() as i32,
            lost: (Mark::lost(open, &self.sky) * TENTHS).round() as i64,
            since: self.sky.second.round() as i64,
        };
        // Whoever stands where he stood before, as after a game that was kept, leaves nothing new.
        let returns = self.kinds[kind].returns;
        let same = |it: &Mark| {
            it.half == mark.half
                && it.at().distance(mark.at()) < 0.02
                && turned(it.yaw as f32 / 1000.0, pose.yaw).abs() < 0.05
                && it.left(&self.sky, returns) > deep - STEP
        };
        if self.blocks.get(&block(mark.at().xy())).is_some_and(|marks| marks.iter().any(|it| it.1.kind == mark.kind && same(&it.1))) {
            return;
        }
        // Where nothing lay before there is nothing to work out, so everybody sees this one at once.
        for own in mark.blocks().filter(|it| !self.blocks.contains_key(it)) {
            self.pressed.insert(own, Pressed::new(self.kinds.len()));
        }
        self.put(mark);
        self.crowd();
    }

    /// Somebody puts a foot down.
    pub fn steps(&mut self, solids: &Solids, foot: &Footfall) {
        if !self.is_soft() || !foot.at.is_finite() || !foot.yaw.is_finite() {
            return;
        }
        self.finds(solids);
        self.press(solids, Pose { at: foot.at, yaw: foot.yaw, lean: 0.0 }, Vec2::ZERO, LEAST, |it, _| it.sinks);
    }

    /// Takes the tracks on to where everything is now that he glides on or puts into the ground, `seconds` after the last time. `parts` are meshes
    /// with where they are, always in the same order. Only shapes in BuildData/Runners.json leave anything, and only where they lie on the ground
    /// or stand in it. One that lifts off or that was put elsewhere begins another track there.
    pub fn glides<'a>(&mut self, solids: &Solids, parts: impl Iterator<Item = (&'a str, Affine3A)>, seconds: f32) {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let named = parts.map(|(mesh, place)| {
            let number = seen.entry(shape(mesh)).or_default();
            *number += 1;
            (format!("{} {number}", shape(mesh)), mesh, place)
        });
        self.follows(HIS, solids, named, seconds);
    }

    /// The same for what the staging moves: the name of each thing, its mesh and where it is. `seconds` is none after a cut, because nothing went
    /// from where it was to where it is then.
    pub(crate) fn staged<'a>(&mut self, solids: &Solids, things: impl Iterator<Item = (&'a str, &'a str, Affine3A)>, seconds: Option<f32>) {
        if seconds.is_none() {
            self.gliding[STAGED] = Gliding::default();
        }
        self.follows(STAGED, solids, things.map(|it| (it.0.to_owned(), it.1, it.2)), seconds.unwrap_or(0.0));
    }

    fn follows<'a>(&mut self, whose: usize, solids: &Solids, things: impl Iterator<Item = (String, &'a str, Affine3A)>, seconds: f32) {
        if self.shapes.is_empty() {
            return;
        }
        self.finds(solids);
        let mut before = std::mem::take(&mut self.gliding[whose]);
        let mut now = Gliding::default();
        for (name, mesh, place) in things {
            match self.shapes.get(shape(mesh)).cloned().filter(|_| place.is_finite()) {
                Some(Under::Runner(runner)) => {
                    let track = before.runners.remove(&(name.clone(), 0));
                    now.runners.extend(self.glide(solids, &runner, place, track, seconds).map(|it| ((name, 0), it)));
                }
                Some(Under::Points(Points { points })) => {
                    for (piece, point) in points.iter().enumerate() {
                        let part = (name.clone(), piece);
                        let tip = before.tips.remove(&part);
                        now.tips.extend(self.sticks(solids, point, place, tip, seconds).map(|it| (part, it)));
                    }
                }
                None => {}
            }
        }
        before.runners.into_values().for_each(|it| self.ends(solids, &it));
        self.gliding[whose] = now;
    }

    /// Something thin and round goes in as deep as it is, where it is held still.
    fn sticks(&mut self, solids: &Solids, point: &Point, place: Affine3A, before: Option<Tip>, seconds: f32) -> Option<Tip> {
        let at = place.transform_point3(point.at);
        solids.fetch(at, 2.0);
        let (high, _) = self.under(solids, at).filter(|it| it.0 - at.z >= LEAST)?;
        let Some(Tip { at: last, mut marked }) = before else { return Some(Tip { at, marked: None }) };
        let (went, seconds) = (last.distance(at), seconds.max(0.0));
        if went <= HELD * seconds + STILL {
            let deeper = if went <= COMES * seconds + 1e-4 { STEP } else { DEEPER };
            if marked.is_none_or(|it| it.xy().distance(at.xy()) > point.half / 2.0 || it.z - at.z > deeper) {
                self.press(solids, Pose { at: at.with_z(high), yaw: 0.0, lean: 0.0 }, vec2(point.half, 0.0), LEAST, |_, high| high - at.z);
                marked = Some(at);
            }
        }
        Some(Tip { at, marked })
    }

    fn glide(&mut self, solids: &Solids, runner: &Runner, place: Affine3A, track: Option<Track>, seconds: f32) -> Option<Track> {
        let (scale, turn, at) = place.to_scale_rotation_translation();
        let (which, kinds) = (&self.which.first()?.1, &self.kinds);
        let deep = |piece: usize| which.get(piece).copied().flatten().map(|it| kinds[it].gives.runners);
        let lies = rests(solids, &deep, runner, Stands { at, turn, scale });
        // Its kind is that of the ground under its middle. Over a bare spot there is none, and the track goes on behind it.
        let found = lies.and_then(|(lies, over)| {
            let mut pose = Pose::of(&lies, runner);
            let kind = self.under(solids, pose.at)?.1;
            pose.lean = self.leans(solids, &lies, &pose);
            // Where it rests it is pressed in, so it is drawn that much less over the ground.
            let over = over - kinds[kind].gives.runners;
            (over <= TOUCHES || track.is_some() && over < OFF).then_some((pose, kind))
        });
        let Some((now, kind)) = found else {
            track.iter().for_each(|it| self.ends(solids, it));
            return None;
        };
        let half = vec2(runner.half, ((runner.until - runner.from) / 2.0).min(LONG));
        let went = track.as_ref().map_or(0.0, |it| it.last.at.distance(now.at));
        let goes_on = |it: &Track| it.kind == kind && went <= PUT * seconds.max(0.0) + 0.05;
        let Some(track) = track.as_ref().filter(|it| goes_on(it)) else {
            track.iter().for_each(|it| self.ends(solids, it));
            self.leaves(solids, now, half);
            return Some(Track { marked: now, last: now, half, kind });
        };
        let need = track.marked.marks(&now, half);
        let mut marked = track.marked;
        if need >= 1.0 {
            let count = need.min(AT_ONCE).floor();
            // Where so many would be too many they lie further apart.
            let step = (1.0 / need).max(1.0 / AT_ONCE);
            for it in 1..=count as usize {
                marked = track.marked.toward(&now, it as f32 * step);
                self.leaves(solids, marked, half);
            }
        } else if went < 0.001 && need > 0.02 {
            // It came to rest, so its tip lies a little further than its last mark.
            marked = now;
            self.leaves(solids, now, half);
        }
        Some(Track { marked, last: now, half, kind })
    }

    /// How far a runner leans over sideways against the ground under its middle.
    fn leans(&self, solids: &Solids, lies: &Stands, pose: &Pose) -> f32 {
        let (up, beside) = (lies.turn * Vec3::Z, Vec2::from_angle(pose.yaw));
        let high = |off: f32| self.under(solids, pose.at + (beside * off).extend(0.0)).map(|it| it.0);
        let slope = high(BESIDE).zip(high(-BESIDE)).map_or(0.0, |(right, left)| (right - left) / (2.0 * BESIDE));
        (up.xy().dot(beside) / up.z.max(0.1) + slope).clamp(-LEANS, LEANS)
    }

    fn leaves(&mut self, solids: &Solids, pose: Pose, half: Vec2) {
        self.press(solids, pose, half, GONE, |it, _| it.runners);
    }

    /// A track ends where its runner lay last.
    fn ends(&mut self, solids: &Solids, track: &Track) {
        if track.marked.marks(&track.last, track.half) > 0.02 {
            self.leaves(solids, track.last, track.half);
        }
    }

    /// Whatever he glides on is somewhere else from now on, however near that is, so nothing leads there from where it was.
    pub fn lifts(&mut self) {
        self.gliding[HIS] = Gliding::default();
    }

    /// What the weather did by now. Marks get as shallow as that makes them, and are gone in the end.
    pub fn weathers(&mut self, sky: &Sky) {
        self.sky = *sky;
        let returns = self.kinds.iter().any(|it| it.returns.is_some());
        let due = |was: &Sky| {
            // Every so often is enough where only time goes by, and otherwise when it could make a difference that one sees.
            let lost = (sky.filled - was.filled + sky.melted - was.melted) as f32;
            lost.abs() > STEP / 4.0 || returns && (sky.second - was.second).abs() > LOOKS
        };
        if self.count == 0 || !self.looked.as_ref().is_none_or(due) {
            return;
        }
        self.looked = Some(*sky);
        let returns: Vec<Option<f32>> = self.kinds.iter().map(|it| it.returns).collect();
        self.only(|_, mark| mark.left(sky, returns[usize::from(mark.kind)]) >= GONE);
        for (own, pressed) in &self.pressed {
            let Some(marks) = self.blocks.get(own).filter(|_| !self.stale.contains(own)) else { continue };
            let mut lie = pressed.marks.iter();
            let other = marks.iter().any(|(number, mark)| {
                let left = mark.left(sky, returns[usize::from(mark.kind)]);
                lie.find(|it| it.0 == *number).is_some_and(|it| (it.1 - left).abs() > STEP)
            });
            if other {
                self.stale.push(*own);
            }
        }
    }

    /// Works out the ground around an eye. `all` of it for a picture that begins anew, and otherwise a little for each picture: a share of what is
    /// new, and some of the nearest that nobody saw yet. Neither waits for the other, because somebody can leave new marks in every picture.
    fn settle(&mut self, eye: Vec2, all: bool) {
        self.pressed.retain(|own, _| off(*own, eye) < FAR + BLOCK && self.blocks.contains_key(own));
        // What nobody has on the card needs no other version of it.
        self.stale.retain(|own| self.pressed.contains_key(own));
        self.work = self.work.take().filter(|it| !all && self.blocks.contains_key(&it.block) && off(it.block, eye) < FAR + BLOCK);
        if all {
            let near = self.blocks.keys().filter(|own| off(**own, eye) < FAR);
            let due: Vec<(IVec2, Pressed)> = near
                .map(|own| {
                    let known = self.pressed.remove(own).filter(|_| !self.stale.contains(own));
                    (*own, known.unwrap_or_else(|| Pressed::new(self.kinds.len())))
                })
                .collect();
            self.stale.retain(|own| self.pressed.contains_key(own));
            let (kinds, sky, blocks) = (&self.kinds, &self.sky, &self.blocks);
            let made = due.into_par_iter().map(|(own, mut it)| {
                if it.lacks(&blocks[&own]) > 0 {
                    it.goes_on(own, kinds, sky, &blocks[&own], usize::MAX);
                }
                (own, it)
            });
            self.pressed.extend(made.collect::<Vec<_>>());
            return;
        }
        let next = |(own, pressed): (&IVec2, &Pressed)| {
            let (marks, own) = (&self.blocks[own], *own);
            let lacks = pressed.lacks(marks);
            (lacks > 0).then(|| (marks[marks.len() - lacks].0, own.to_array(), lacks))
        };
        let mut behind: Vec<_> = self.pressed.iter().filter_map(next).collect();
        if !behind.is_empty() {
            // The more there is the more of it goes, so it never falls far behind.
            let mut left = behind.iter().map(|it| it.2).sum::<usize>().div_ceil(NEW);
            behind.sort_unstable();
            for (_, own, lacks) in behind {
                let own = IVec2::from_array(own);
                let Some(pressed) = self.pressed.get_mut(&own).filter(|_| left > 0) else { break };
                pressed.goes_on(own, &self.kinds, &self.sky, &self.blocks[&own], left);
                left -= left.min(lacks);
            }
        }
        let Some(mut work) = self.work.take().or_else(|| self.next_work(eye)) else { return };
        let marks = &self.blocks[&work.block];
        work.made.goes_on(work.block, &self.kinds, &self.sky, marks, OLD);
        if work.made.lacks(marks) > 0 {
            self.work = Some(work);
        } else {
            self.pressed.insert(work.block, work.made);
        }
    }

    /// The nearest block that nobody worked out yet, or that lies otherwise by now.
    fn next_work(&mut self, eye: Vec2) -> Option<Work> {
        let due = self.blocks.keys().filter(|own| off(**own, eye) < FAR && (!self.pressed.contains_key(own) || self.stale.contains(own)));
        let block = *due.min_by(|a, b| off(**a, eye).total_cmp(&off(**b, eye)).then_with(|| a.to_array().cmp(&b.to_array())))?;
        self.stale.retain(|it| *it != block);
        Some(Work { block, made: Pressed::new(self.kinds.len()) })
    }

    /// How the ground lies now, as far as `eye` can see a print. One for each kind of ground, in the order of BuildData/Soft.json.
    pub(crate) fn lay(&mut self, eye: Vec3, all: bool) -> Vec<Laid> {
        self.settle(eye.xy(), all);
        let far = |it: &Tile| (it.first.as_vec2() * CELL + TILE as f32 * CELL / 2.0).distance(eye.xy());
        let kind = |kind: usize| {
            let mut dents: Vec<Tile> = self.pressed.values().flat_map(|it| &it.tiles[kind]).filter(|it| far(it) < FAR).cloned().collect();
            if dents.len() > SHOWN {
                dents.sort_unstable_by(|a, b| far(a).total_cmp(&far(b)));
                dents.truncate(SHOWN);
            }
            dents.sort_unstable_by_key(|it| (it.first.y, it.first.x));
            Laid { dents, below: self.pressed.values().map(|it| it.high[kind]).fold(f32::NEG_INFINITY, f32::max) + UNDER }
        };
        (0..self.kinds.len()).map(kind).collect()
    }

    /// Metres over untouched ground at a spot, for whoever stands or sets a foot in what lies there. Only near where somebody looked last.
    pub fn high(&self, at: Vec2) -> f32 {
        let Some(pressed) = self.pressed.get(&block(at)) else { return 0.0 };
        pressed.beds.iter().flatten().map(|it| it.high(at)).max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0)
    }
}

/// Lays what somebody left while he played over what the staging has him and others leave, so that both are one ground. What went down stays
/// down, whoever did it.
#[derive(Default)]
pub(crate) struct Over(HashMap<IVec2, ([u32; 2], Tile)>);

impl Over {
    pub(crate) fn lay(&mut self, staged: Dents, own: &[Tile]) -> Dents {
        let mut before = std::mem::take(&mut self.0);
        if own.is_empty() {
            return staged;
        }
        let mut tiles = staged.tiles;
        for it in own {
            match tiles.binary_search_by_key(&(it.first.y, it.first.x), |it| (it.first.y, it.first.x)) {
                Err(at) => tiles.insert(at, it.clone()),
                Ok(at) => {
                    let versions = [tiles[at].version, it.version];
                    let known = before.remove(&it.first).filter(|known| known.0 == versions);
                    let made = known.map_or_else(|| both(&tiles[at], it), |known| known.1);
                    self.0.insert(it.first, (versions, made.clone()));
                    tiles[at] = made;
                }
            }
        }
        Dents { tiles, ..staged }
    }
}

fn both(a: &Tile, b: &Tile) -> Tile {
    let one = |(a, b): (&heaven_asset::Dent, &heaven_asset::Dent)| heaven_asset::Dent {
        // Nobody's rim fills the print of somebody else.
        high: if a.high.min(b.high) < 0.0 { a.high.min(b.high) } else { a.high.max(b.high) },
        packed: a.packed.max(b.packed),
    };
    let dents: Arc<[heaven_asset::Dent]> = a.dents.iter().zip(b.dents.iter()).map(one).collect();
    Tile { first: a.first, dents, version: (a.version ^ b.version.rotate_left(16)).wrapping_mul(0x0100_0193) ^ 0x811c_9dc5 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNER: &str = "/Game/Gear/Meshes/Runner";

    /// Snow all around, with a bare road across it at Y 6 to 9, a roof over X 20 and on, and a raft of snow that moves.
    fn field(gives: &str) -> (Tracks, Solids) {
        let kinds: Vec<Gives> = serde_json::from_str(gives).unwrap();
        let grounds = Grounds::read(include_str!("../../../assets/grounds.json")).unwrap();
        let folder = std::env::temp_dir().join("heaven-no-such-place");
        let mut tracks = Tracks::open(&folder, "Hill", &Marks::default(), Sky::default()).unwrap();
        assert!(!tracks.is_soft());
        tracks.kinds = kinds
            .into_iter()
            .map(|gives| {
                let ground = material(&grounds, &gives).unwrap();
                Kind { returns: ground.returns, ground: heaven_asset::Ground { returns: None, ..ground }, gives }
            })
            .collect();
        let pole = Point { at: vec3(0.0, 0.0, -0.02), half: 0.036 };
        tracks.shapes = BTreeMap::from([
            ("Runner".into(), Under::Runner(Runner { from: -0.6, until: 0.7, half: 0.04 })),
            ("Pole".into(), Under::Points(Points { points: vec![pole] })),
        ]);
        let flat = |mesh: &str| {
            let (low, high) = match shape(mesh) {
                "Road" => (vec3(-300.0, 6.0, 0.01), vec3(300.0, 9.0, 0.01)),
                "Roof" => (vec3(20.0, -10.0, 4.0), vec3(40.0, 5.0, 4.0)),
                "Raft" => (vec3(-12.0, -2.0, 0.2), vec3(-8.0, 2.0, 0.2)),
                _ => (vec3(-300.0, -300.0, 0.0), vec3(300.0, 300.0, 0.0)),
            };
            let corner = |x: f32, y: f32| vec3(x, y, low.z);
            Some(vec![[low, corner(high.x, low.y), high], [low, high, corner(low.x, high.y)]])
        };
        let mut solids = Solids::new(Arc::new(flat));
        for name in ["Snow", "Road", "Roof", "Raft"] {
            solids.stand(&format!("/Game/Hill/Meshes/{name}"), Affine3A::IDENTITY, (Vec3::splat(-300.0), Vec3::splat(300.0)), name == "Raft");
        }
        solids.ready();
        solids.fetch(Vec3::ZERO, 50.0);
        (tracks, solids)
    }

    const POWDER: &str = r#"[{"ground": "powder_snow", "on": ["Snow", "Raft"], "sinks": 0.05, "deepest": 0.12, "runners": 0.03}]"#;

    fn at(x: f32, y: f32, z: f32, yaw: f32) -> Affine3A {
        Affine3A::from_rotation_translation(Quat::from_rotation_z(yaw), vec3(x, y, z))
    }

    fn again(tracks: &Tracks, sky: Sky) -> Tracks {
        let text = serde_json::to_string(&tracks.marks()).unwrap();
        let (mut made, _) = field(POWDER);
        made.sky = sky;
        serde_json::from_str::<Marks>(&text).unwrap().0.into_iter().for_each(|it| made.put(it));
        made
    }

    /// The squares of the first kind, without the versions of the tiles.
    fn lies(tracks: &mut Tracks, eye: Vec3) -> Vec<(IVec2, Arc<[heaven_asset::Dent]>)> {
        tracks.lay(eye, true)[0].dents.iter().map(|it| (it.first, it.dents.clone())).collect()
    }

    fn high(tracks: &mut Tracks, x: f32, y: f32) -> f32 {
        tracks.lay(vec3(x, y, 1.5), true);
        tracks.high(vec2(x, y))
    }

    /// Lets one runner go along a way, in pictures of a thirtieth of a second.
    fn rides(tracks: &mut Tracks, solids: &Solids, way: impl Iterator<Item = Affine3A>) {
        way.for_each(|it| tracks.glides(solids, [(RUNNER, it)].into_iter(), 1.0 / 30.0));
    }

    #[test]
    fn feet_and_runners_leave_marks_on_ground_exported_as_movable_for_deformation() {
        let (mut tracks, solids) = field(r#"[{"ground":"powder_snow","on":["Raft"],"fixed":true,"sinks":0.05,"deepest":0.12,"runners":0.03}]"#);
        tracks.steps(&solids, &Footfall { at: vec3(-10.0, 0.0, 0.2), yaw: 0.0 });
        assert_eq!(tracks.len(), 1);
        rides(&mut tracks, &solids, [at(-9.0, 0.0, 0.2, 0.0)].into_iter());
        assert_eq!(tracks.len(), 2);
        assert!(high(&mut tracks, -10.0, 0.09) < -0.02);
        assert!(high(&mut tracks, -9.0, 0.0) < -0.01);
    }

    #[test]
    fn a_foot_leaves_its_print_only_where_the_ground_gives_way() {
        let (mut tracks, solids) = field(POWDER);
        for (x, y, z) in [(0.0, 0.0, 0.0), (0.0, 7.5, 0.01), (-10.0, 0.0, 0.2), (0.0, 2.0, 1.0)] {
            tracks.steps(&solids, &Footfall { at: vec3(x, y, z), yaw: 0.0 });
        }
        assert_eq!(tracks.len(), 1, "a road is firm, what moves takes no print along, and a foot in the air leaves none");
        assert!((high(&mut tracks, 0.0, 0.09) + 0.05).abs() < 0.012, "{}", high(&mut tracks, 0.0, 0.09));
        assert_eq!(high(&mut tracks, 0.0, 1.0), 0.0);
        tracks.steps(&solids, &Footfall { at: vec3(0.003, 0.0, 0.0), yaw: 0.0 });
        assert_eq!(tracks.len(), 1, "whoever stands there again leaves nothing new");
        let laid = &tracks.lay(Vec3::ZERO, true)[0];
        assert!((laid.below - UNDER).abs() < 1e-3 && !laid.dents.is_empty());
        assert!(tracks.lay(Vec3::X * 200.0, true)[0].dents.is_empty(), "nobody sees it from there");
    }

    #[test]
    fn a_runner_leaves_one_track_along_its_way_also_through_a_turn() {
        let (mut tracks, solids) = field(POWDER);
        // Straight on with 15 m/s, and then round a corner of 6 m.
        let bend = |it: f32| (it / 40.0 * std::f32::consts::FRAC_PI_2).sin_cos();
        let straight = (0..=20).map(|it| at(0.0, -20.0 + it as f32 * 0.5, 0.0, 0.0));
        let turns = (1..=40).map(|it| (bend(it as f32), it)).map(|((sin, cos), it)| {
            let yaw = it as f32 / 40.0 * std::f32::consts::FRAC_PI_2;
            at(-6.0 + 6.0 * cos, -10.0 + 6.0 * sin, 0.0, yaw)
        });
        rides(&mut tracks, &solids, straight.chain(turns));
        tracks.lay(vec3(0.0, -12.0, 0.0), true);
        for it in 0..=1000 {
            let y = -20.0 + it as f32 * 0.01;
            assert!(tracks.high(vec2(0.0, y)) < -0.02, "a gap at {y}: {}", tracks.high(vec2(0.0, y)));
        }
        for it in 0..=390 {
            let (sin, cos) = bend(it as f32 / 10.0);
            let spot = vec2(-6.0 + 6.0 * cos, -10.0 + 6.0 * sin);
            assert!(tracks.high(spot) < -0.02, "a gap in the turn at {spot}: {}", tracks.high(spot));
        }
        assert!(tracks.high(vec2(0.3, -15.0)).abs() < 0.01, "and nothing beside it");
        assert!(tracks.len() < 120, "{} marks for 20 m", tracks.len());
    }

    #[test]
    fn a_slow_picture_leaves_the_same_track_as_many_fast_ones() {
        let track = |parts: usize| {
            let (mut tracks, solids) = field(POWDER);
            for it in 0..=parts {
                let y = -12.0 + 12.0 * it as f32 / parts as f32;
                tracks.glides(&solids, [(RUNNER, at(1.0, y, 0.0, 0.0))].into_iter(), 1.2 / parts as f32);
            }
            tracks.lay(vec3(1.0, -6.0, 0.0), true);
            (0..=1200).map(|it| tracks.high(vec2(1.0, -12.0 + it as f32 * 0.01))).fold(f32::NEG_INFINITY, f32::max)
        };
        for parts in [3, 36, 1000] {
            assert!(track(parts) < -0.02, "{parts} pictures: {}", track(parts));
        }
    }

    #[test]
    fn whoever_waits_leaves_nothing_more_and_goes_on_from_there() {
        let (mut tracks, solids) = field(POWDER);
        rides(&mut tracks, &solids, (0..=10).map(|it| at(0.0, it as f32 * 0.1, 0.0, 0.0)));
        rides(&mut tracks, &solids, (0..3).map(|_| at(0.0, 1.0, 0.0, 0.0)));
        let count = tracks.len();
        // The clock stands still behind a page, and he stands still after it.
        for seconds in [0.0, 0.0, 1.0 / 30.0, 1.0 / 30.0] {
            (0..50).for_each(|_| tracks.glides(&solids, [(RUNNER, at(0.0, 1.0, 0.0, 0.0))].into_iter(), seconds));
        }
        assert_eq!(tracks.len(), count);
        assert!(high(&mut tracks, 0.0, 1.6) < -0.02, "its tip lies there as well");
        rides(&mut tracks, &solids, (0..=20).map(|it| at(0.0, 1.0 + it as f32 * 0.1, 0.0, 0.0)));
        assert!((10..25).all(|it| high(&mut tracks, 0.0, it as f32 * 0.1) < -0.02));
    }

    #[test]
    fn a_runner_that_lifts_off_or_is_put_elsewhere_leaves_nothing_between() {
        let (mut tracks, solids) = field(POWDER);
        // He leaves the ground at Y -8 and comes down at -4. Then somebody puts him 10 m aside.
        let jump = |y: f32| if (-8.0..-4.0).contains(&y) { 0.5 } else { 0.0 };
        rides(&mut tracks, &solids, (0..=40).map(|it| -12.0 + it as f32 * 0.3).map(|y| at(0.0, y, jump(y), 0.0)));
        rides(&mut tracks, &solids, (0..=5).map(|it| at(10.0, it as f32 * 0.3, 0.0, 0.0)));
        assert!([-10.0, -8.5, -3.0, -1.0].into_iter().all(|y| high(&mut tracks, 0.0, y) < -0.02), "a track before it and after it");
        assert!((-70..-49).all(|it| high(&mut tracks, 0.0, it as f32 * 0.1).abs() < 0.01), "and none below him");
        assert!((15..90).all(|it| high(&mut tracks, it as f32 * 0.1, 0.0).abs() < 0.01), "and none to where he was put");
        assert!(high(&mut tracks, 10.0, 1.0) < -0.02);
        // The same when it is so near that it could have slid there, and somebody says that it did not.
        tracks.lifts();
        rides(&mut tracks, &solids, [at(11.0, 1.5, 0.0, 0.0)].into_iter());
        assert!(high(&mut tracks, 10.5, 1.5).abs() < 0.01 && high(&mut tracks, 11.0, 1.5) < -0.02);
    }

    #[test]
    fn a_track_stops_at_a_firm_road_and_goes_on_behind_it() {
        let (mut tracks, solids) = field(POWDER);
        rides(&mut tracks, &solids, (0..=100).map(|it| at(3.0, it as f32 * 0.15, 0.01, 0.0)));
        assert!(high(&mut tracks, 3.0, 4.0) < -0.02 && high(&mut tracks, 3.0, 12.0) < -0.02);
        assert_eq!(high(&mut tracks, 3.0, 7.5), 0.0, "nothing in the middle of it");
    }

    #[test]
    fn two_runners_and_whatever_is_no_runner_are_told_apart() {
        let (mut tracks, solids) = field(POWDER);
        for it in 0..=30 {
            let y = it as f32 * 0.15;
            let parts = [("/Game/Gear/Meshes/Seat", at(2.0, y, 0.0, 0.0)), (RUNNER, at(-0.3, y, 0.0, 0.0)), (RUNNER, at(0.3, y, 0.0, 0.0))];
            tracks.glides(&solids, parts.into_iter(), 1.0 / 30.0);
        }
        assert!(high(&mut tracks, -0.3, 2.0) < -0.02 && high(&mut tracks, 0.3, 2.0) < -0.02);
        assert!(high(&mut tracks, 0.0, 2.0) > -0.01 && high(&mut tracks, 2.0, 2.0) == 0.0);
    }

    const POLE: &str = "/Game/Gear/Meshes/Pole";

    #[test]
    fn a_pole_makes_a_round_hole_where_it_stands_and_none_in_passing() {
        for pictures in [30.0, 60.0, 144.0] {
            let (mut tracks, solids) = field(POWDER);
            let mut goes = |x: f32| tracks.glides(&solids, [(POLE, at(x, 0.0, -0.02, 0.0))].into_iter(), 1.0 / pictures);
            // Two and a half metres a second, however many pictures that is, and then it stands.
            (0..8).for_each(|it| goes(it as f32 * 2.5 / pictures));
            let there = 7.0 * 2.5 / pictures;
            (0..50).for_each(|_| goes(there));
            assert_eq!(tracks.len(), 1, "one hole, at {pictures}");
            assert!((high(&mut tracks, there, 0.0) + 0.04).abs() < 0.01, "as deep as its tip: {}", high(&mut tracks, there, 0.0));
            let around =
                |far: f32| [0, 1, 2, 3, 4, 5, 6, 7].map(|it| tracks.high(vec2(there, 0.0) + Vec2::from_angle(it as f32 * std::f32::consts::FRAC_PI_4) * far));
            let [near, rim] = [around(0.065), around(0.1)];
            let differ = |all: [f32; 8]| all.into_iter().fold(f32::NEG_INFINITY, f32::max) - all.into_iter().fold(f32::INFINITY, f32::min);
            assert!(differ(near) < 0.015 && rim.iter().all(|it| *it > -0.004), "and round: {near:?} {rim:?}");
            let mut kept = again(&tracks, Sky::default());
            assert!(kept.marks() == tracks.marks() && lies(&mut kept, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO), "a kept game has it as well");
        }
    }

    #[test]
    fn a_pole_over_the_ground_leaves_nothing_and_one_that_goes_in_makes_its_hole_deeper() {
        let (mut tracks, solids) = field(POWDER);
        let mut goes = |z: f32| tracks.glides(&solids, [(POLE, at(0.0, 0.0, z, 0.0))].into_iter(), 1.0 / 60.0);
        (0..20).for_each(|_| goes(0.03));
        (0..=20).for_each(|it| goes(0.03 - it as f32 * 0.004));
        (0..20).for_each(|_| goes(-0.05));
        assert!((2..=12).contains(&tracks.len()), "{} marks", tracks.len());
        assert!((high(&mut tracks, 0.0, 0.0) + 0.07).abs() < 0.012, "{}", high(&mut tracks, 0.0, 0.0));
    }

    #[test]
    fn nothing_gives_way_under_a_runner_before_it_is_down() {
        for (runners, over) in [(0.004, 0.051), (0.03, 0.038), (0.05, 0.025)] {
            let gives = format!(r#"[{{"ground": "powder_snow", "on": ["Snow"], "sinks": 0.05, "deepest": 0.12, "runners": {runners}}}]"#);
            let (mut tracks, solids) = field(&gives);
            let at = |x: f32, z: f32| at(x, 0.0, z, 0.0);
            // Somebody lays it down from the side, and holds it a little over the ground for a while.
            rides(&mut tracks, &solids, (0..=10).map(|it| at(0.5 - it as f32 * 0.05, 0.3 - it as f32 * (0.3 - over) / 10.0)));
            rides(&mut tracks, &solids, (0..10).map(|_| at(0.0, over)));
            assert!(tracks.is_empty(), "it is still in the air over {runners}");
            rides(&mut tracks, &solids, (0..=10).map(|it| at(0.0, over * (1.0 - it as f32 / 10.0))));
            assert_eq!(tracks.len(), 1, "{runners}");
            // One that hovers as far over the ground while it glides does not lose its track, and one that lifts does.
            rides(&mut tracks, &solids, (1..=10).map(|it| at(it as f32 * 0.05, over)));
            let glided = tracks.len();
            assert!(glided > 5, "{glided} marks over {runners}");
            rides(&mut tracks, &solids, (11..=20).map(|it| at(it as f32 * 0.05, 0.1)));
            assert!(tracks.len() <= glided + 1, "{runners}");
        }
        // Pressed in deep, it is still in the ground when it is a little higher than where it would rest.
        let (mut tracks, solids) = field(r#"[{"ground": "powder_snow", "on": ["Snow"], "sinks": 0.05, "deepest": 0.12, "runners": 0.05}]"#);
        rides(&mut tracks, &solids, [at(0.0, 0.0, 0.01, 0.0)].into_iter());
        assert_eq!(tracks.len(), 1);
    }

    #[test]
    fn everybody_sees_a_new_track_at_once_and_an_old_one_while_new_ones_come() {
        let (mut tracks, solids) = field(POWDER);
        for it in 0..60 {
            tracks.steps(&solids, &Footfall { at: vec3(12.0, it as f32 * 0.4 - 24.0, 0.0), yaw: 0.0 });
        }
        let mut tracks = again(&tracks, Sky::default());
        tracks.lay(Vec3::X * -100.0, true);
        // Four of them skid with 9 m/s, so each leaves marks in every picture.
        for it in 0..60 {
            let y = it as f32 * 0.3 - 20.0;
            let skids = [-3.0, -2.0, 2.0, 3.0].map(|x| (RUNNER, at(x, y, 0.0, 0.5)));
            tracks.glides(&solids, skids.into_iter(), 1.0 / 30.0);
            tracks.lay(vec3(0.0, y, 1.5), false);
            let behind = vec2(-3.0, y - 1.5);
            assert!(it < 10 || tracks.high(behind) < -0.02, "nothing lies behind them at {y}");
        }
        assert!(tracks.high(vec2(12.0, -3.91)) < -0.02, "the steps of another day are there as well");
    }

    #[test]
    fn a_runner_on_its_edge_cuts_in_on_that_side_also_on_a_slope_and_in_a_kept_game() {
        let (mut tracks, solids) = field(POWDER);
        // It leans to its own right by a quarter, and goes on along Y and then along X.
        let leans = |x: f32, y: f32, yaw: f32| at(x, y, 0.01, yaw) * Affine3A::from_rotation_y(0.25);
        rides(&mut tracks, &solids, (0..=20).map(|it| leans(0.0, it as f32 * 0.2 - 4.0, 0.0)));
        rides(&mut tracks, &solids, (0..=20).map(|it| leans(it as f32 * 0.2 - 12.0, -12.0, -std::f32::consts::FRAC_PI_2)));
        let mut kept = again(&tracks, Sky::default());
        assert_eq!(kept.marks(), tracks.marks());
        for tracks in [&mut tracks, &mut kept] {
            let [right, left] = [0.03, -0.03].map(|x| high(tracks, x, -2.0));
            assert!(right < left - 0.008, "{right} on the right and {left} on the left");
            let [right, left] = [-12.03, -11.97].map(|y| high(tracks, -10.0, y));
            assert!(right < left - 0.008, "{right} on the right and {left} on the left");
        }
        // Whatever lies flat on a slope does not lean.
        let slope = |x: f32| x * 0.2;
        let flat = move |_: &str| {
            let corner = |x: f32, y: f32| vec3(x, y, slope(x));
            Some(vec![[corner(-9.0, -9.0), corner(9.0, -9.0), corner(9.0, 9.0)], [corner(-9.0, -9.0), corner(9.0, 9.0), corner(-9.0, 9.0)]])
        };
        let mut hill = Solids::new(Arc::new(flat));
        hill.stand("/Game/Hill/Meshes/Snow", Affine3A::IDENTITY, (Vec3::splat(-9.0), Vec3::splat(9.0)), false);
        hill.ready();
        let (mut tracks, _) = field(POWDER);
        for (y, lean) in [(-4.0, 0.0), (4.0, 0.15)] {
            rides(&mut tracks, &hill, [at(1.0, y, slope(1.0), 0.0) * Affine3A::from_rotation_y(lean - 0.2_f32.atan())].into_iter());
        }
        assert_eq!(tracks.len(), 2);
        assert!(tracks.marks().0.iter().map(|it| it.lean).zip([0, 150]).all(|(it, right)| (it - right).abs() < 12), "{:?}", tracks.marks());
    }

    #[test]
    fn each_thing_of_a_staging_goes_on_with_its_own_track_whatever_else_comes_or_goes() {
        let (mut tracks, solids) = field(POWDER);
        for it in 0..=60 {
            let y = it as f32 * 0.1;
            let left = ("Left", RUNNER, at(-1.0, y - 8.0, 0.0, 0.0));
            let right = ("Right", RUNNER, at(1.0, y - 8.0, 0.0, 0.0));
            // The first one is gone after a while, and meanwhile he glides somewhere else with the same shape and is put elsewhere.
            tracks.staged(&solids, [left, right].into_iter().skip(usize::from(it > 30)), Some(1.0 / 30.0));
            rides(&mut tracks, &solids, [at(3.0, y - 8.0, 0.0, 0.0)].into_iter());
            if it == 40 {
                tracks.lifts();
            }
        }
        assert!((0..60).all(|it| high(&mut tracks, 1.0, it as f32 * 0.1 - 8.0) < -0.02), "the right one goes on");
        assert!(high(&mut tracks, -1.0, -5.5) < -0.02 && high(&mut tracks, -1.0, -3.0) == 0.0, "the left one stopped");
        assert!((-90..90).all(|it| high(&mut tracks, it as f32 * 0.01, -4.0).abs() < 0.01), "and nothing leads from one to the other");
        // After a cut it is a little further, and nobody sees it go there.
        tracks.staged(&solids, [("Right", RUNNER, at(1.0, 0.5, 0.0, 0.0))].into_iter(), None);
        assert!(high(&mut tracks, 1.0, -0.7).abs() < 0.01 && high(&mut tracks, 1.0, 0.5) < -0.02);
    }

    #[test]
    fn two_grounds_of_one_place_never_take_the_kinds_of_each_other() {
        let (mut tracks, solids) = field(POWDER);
        // The ground that one sees has something else first.
        let flat = |mesh: &str| {
            let z = if mesh.ends_with("Sign") { 5.0 } else { 0.0 };
            Some(vec![[vec3(-50.0, -50.0, z), vec3(50.0, -50.0, z), vec3(0.0, 90.0, z)]])
        };
        let mut drawn = Solids::new(Arc::new(flat));
        for name in ["Sign", "Snow"] {
            drawn.stand(&format!("/Game/Hill/Meshes/{name}"), Affine3A::IDENTITY, (Vec3::splat(-50.0), Vec3::splat(90.0)), false);
        }
        drawn.ready();
        drawn.fetch(Vec3::ZERO, 20.0);
        for it in 0..4 {
            let foot = |x: f32| Footfall { at: vec3(x, it as f32, 0.0), yaw: 0.0 };
            tracks.steps(&solids, &foot(0.0));
            tracks.steps(&drawn, &foot(1.0));
        }
        assert_eq!((tracks.len(), tracks.which.len()), (8, 2));
    }

    #[test]
    fn ground_that_was_kept_lies_as_he_left_it() {
        let (mut tracks, solids) = field(POWDER);
        for it in 0..60 {
            let turn = it as f32 * 0.37;
            tracks.steps(&solids, &Footfall { at: vec3(turn.sin() * 4.0, turn.cos() * 3.0, 0.0), yaw: turn });
            rides(&mut tracks, &solids, [at(it as f32 * 0.2 - 6.0, -3.0, 0.0, -1.57)].into_iter());
            // Somebody looks meanwhile, so each mark goes into ground that lies there already.
            tracks.lay(Vec3::ZERO, it % 7 == 0);
        }
        let mut kept = again(&tracks, Sky::default());
        assert_eq!(kept.marks(), tracks.marks());
        assert!(tracks.len() > 65 && lies(&mut kept, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO));
        // Whoever comes near later sees it piece by piece, and in the end all of it.
        let mut slow = again(&tracks, Sky::default());
        (0..400).for_each(|_| drop(slow.lay(Vec3::ZERO, false)));
        assert!(lies(&mut slow, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO));
    }

    #[test]
    fn marks_that_make_no_sense_are_left_out() {
        let good = "0 1 100 200 0 1571 0 0 500 0 0";
        let bad = [
            "0 1 1 1 1 1 40 50 50 0 0 900",
            "0 1 1 1 1 1 40 50 50 0 0 1 1",
            "",
            "x",
            "0 1 2",
            "0 1 1 1 1 1 0 0 -5 0 0",
            "0 1 1 1 1 1 9000 40 50 0 0",
            "300 1 1 1 1 1 0 0 50 0 0",
            "0 1 999999999999 1 1 1 0 0 50 0 0",
        ];
        let marks = Marks::from(bad.join(";") + ";" + good);
        assert_eq!((marks.len(), String::from(marks)), (1, good.to_owned()));
        assert_eq!(Marks::from(vec![good; MOST + 50].join(";")).len(), MOST);
    }

    #[test]
    fn a_place_keeps_no_more_than_so_many_marks_and_the_newest_of_them() {
        let (mut tracks, _) = field(POWDER);
        let mark = |it: i32| Mark {
            kind: 0,
            open: true,
            at: [it % 200 * 900 - 90_000, it / 200 * 900, 0],
            yaw: 0,
            half: [0; 2],
            lean: 0,
            deep: 500,
            lost: 0,
            since: 0,
        };
        for it in 0..MOST as i32 * 3 {
            tracks.put(mark(it));
            tracks.crowd();
            assert!(tracks.len() <= MOST);
        }
        let marks = tracks.marks();
        assert!(marks.len() == tracks.len() && marks.len() > MOST - 2 * FEWER);
        assert_eq!(marks.0.last(), Some(&mark(MOST as i32 * 3 - 1)));
        assert_eq!(marks.0[0], mark(MOST as i32 * 3 - marks.len() as i32));
        assert!(String::from(marks).len() < 400_000);
        assert!(tracks.lay(vec3(0.0, 40.0, 0.0), true)[0].dents.len() <= SHOWN);
        assert!(tracks.pressed.len() < 400, "only what is near is worked out");
    }

    #[test]
    fn nothing_fills_by_itself_and_all_of_it_with_snow() {
        let (mut tracks, solids) = field(POWDER);
        tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
        tracks.steps(&solids, &Footfall { at: vec3(30.0, 0.0, 0.0), yaw: 0.0 });
        let (before, roof) = (high(&mut tracks, 0.0, 0.09), high(&mut tracks, 30.0, 0.09));
        let mut sky = Sky::default();
        sky.pass(&Settles::default(), 36_000.0);
        assert_eq!(sky, Sky::default(), "dry");
        sky.second = 36_000.0;
        tracks.weathers(&sky);
        assert_eq!(high(&mut tracks, 0.0, 0.09), before, "ten hours later");
        // Two centimetres of snow in an hour.
        let snows = Settles { snow: 0.02, ..Default::default() };
        let mut was = before;
        for _ in 0..6 {
            (0..60).for_each(|_| {
                sky.pass(&snows, 15.0);
                tracks.weathers(&sky);
            });
            let now = high(&mut tracks, 0.0, 0.09);
            assert!(now > was, "{now} after {was}");
            was = now;
        }
        assert!((was - before - 0.03).abs() < 0.01, "half of it is full: {was}");
        assert_eq!(high(&mut tracks, 30.0, 0.09), roof, "no snow comes under a roof");
        assert!((sky.fresh - 0.03).abs() < 1e-3);
        // Who treads there now goes in deeper, and no deeper than the ground goes.
        tracks.steps(&solids, &Footfall { at: Vec3::X * 2.0, yaw: 0.0 });
        assert!((high(&mut tracks, 2.0, 0.09) + 0.08).abs() < 0.015, "{}", high(&mut tracks, 2.0, 0.09));
        assert!((tracks.deeper(&solids, Vec3::X * 2.0) - 0.03).abs() < 1e-3 && tracks.deeper(&solids, Vec3::X * 30.0) == 0.0);
        (0..200).for_each(|_| sky.pass(&snows, 90.0));
        tracks.weathers(&sky);
        assert_eq!((tracks.len(), high(&mut tracks, 0.0, 0.09)), (1, 0.0), "only the one under the roof is left");
        assert!(tracks.deeper(&solids, Vec3::X * 2.0) <= 0.09 + 1e-6);
    }

    #[test]
    fn a_thaw_takes_the_fresh_snow_and_what_lies_under_a_roof() {
        let (mut tracks, solids) = field(POWDER);
        let mut sky = Sky::default();
        sky.pass(&Settles { snow: 0.02, ..Default::default() }, 3600.0);
        tracks.weathers(&sky);
        tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
        tracks.steps(&solids, &Footfall { at: vec3(30.0, 0.0, 0.0), yaw: 0.0 });
        sky.pass(&Settles { melt: 0.03, ..Default::default() }, 3600.0);
        tracks.weathers(&sky);
        assert_eq!(sky.fresh, 0.0);
        let [open, roof] = [0.0, 30.0].map(|x| high(&mut tracks, x, 0.09));
        assert!((open + 0.04).abs() < 0.012 && (roof + 0.02).abs() < 0.012, "{open} {roof}");
        // Wind fills without anything to sink into.
        sky.pass(&Settles { drift: 0.05, ..Default::default() }, 3600.0);
        tracks.weathers(&sky);
        assert_eq!((sky.fresh, tracks.len()), (0.0, 1));
        // A number that is none changes nothing.
        let before = sky;
        sky.pass(&Settles { snow: f32::NAN, ..Default::default() }, 3600.0);
        sky.pass(&Settles { melt: -1.0, ..Default::default() }, 3600.0);
        assert_eq!(sky, before);
    }

    #[test]
    fn ground_that_comes_back_does_so_by_the_clock_of_the_game() {
        let (mut tracks, solids) = field(r#"[{"ground": "turf", "on": ["Snow"], "sinks": 0.02, "deepest": 0.03}]"#);
        tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
        let before = high(&mut tracks, 0.0, 0.09);
        tracks.weathers(&Sky { second: 40.0, ..Default::default() });
        let half = high(&mut tracks, 0.0, 0.09);
        assert!(before < -0.012 && (half / before - 0.5).abs() < 0.2, "{before} {half}");
        tracks.weathers(&Sky { second: 400.0, ..Default::default() });
        assert!(tracks.is_empty());
    }

    #[test]
    fn what_he_left_lies_in_one_ground_with_what_was_staged() {
        let (mut tracks, solids) = field(POWDER);
        tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
        let own = tracks.lay(Vec3::ZERO, true).remove(0).dents;
        let (mut others, _) = field(POWDER);
        others.steps(&solids, &Footfall { at: vec3(0.12, 0.0, 0.0), yaw: 0.0 });
        others.steps(&solids, &Footfall { at: vec3(-6.0, 0.0, 0.0), yaw: 0.0 });
        let staged = Dents { cell: CELL, tiles: others.lay(Vec3::ZERO, true).remove(0).dents };
        let mut over = Over::default();
        let both = over.lay(staged.clone(), &own);
        let keys: Vec<_> = both.tiles.iter().map(|it| (it.first.y, it.first.x)).collect();
        assert!(keys.is_sorted() && keys.windows(2).all(|it| it[0] != it[1]), "no tile is there twice: {keys:?}");
        let deep = |dents: &[Tile], at: Vec2| {
            let square = (at / CELL).round().as_ivec2();
            let first = square.div_euclid(IVec2::splat(TILE as i32)) * TILE as i32;
            let tile = dents.iter().find(|it| it.first == first).unwrap();
            tile.dents[((square.y - first.y) * TILE as i32 + square.x - first.x) as usize].high
        };
        for at in [vec2(0.0, 0.09), vec2(0.12, 0.09), vec2(-6.0, 0.09)] {
            assert!(deep(&both.tiles, at) < -0.03, "the print at {at} is there");
        }
        let versions = |dents: &Dents| dents.tiles.iter().map(|it| it.version).collect::<Vec<_>>();
        assert_eq!(versions(&over.lay(staged.clone(), &own)), versions(&both), "nothing goes to the card again");
        assert_eq!(over.lay(staged.clone(), &[]), staged, "and without him it is as it was");
    }

    #[test]
    fn a_block_ends_where_its_tiles_do() {
        for (at, own) in
            [(vec2(0.0, 0.0), ivec2(0, 0)), (vec2(-0.0049, 10.2), ivec2(0, 0)), (vec2(-0.0051, 10.24), ivec2(-1, 1)), (vec2(24.0, -12.0), ivec2(2, -2))]
        {
            assert_eq!(block(at), own, "{at}");
        }
        assert_eq!((off(ivec2(0, 0), vec2(1.0, 1.0)), off(ivec2(1, 0), vec2(9.24, 1.0))), (0.0, 1.0));
    }
}
