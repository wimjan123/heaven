//! Ground that gives way, really displaced, so light, shadows, mirrors and motion all find it where it is.
//!
//! What bends already, or has triangles hardly larger than the squares of its [`Dents`], goes down itself, in shaders/deform.slang. All other
//! ground gets patches: one for each tile that something touched, with its own shape for rays. A patch is laid over the ground below it with
//! rays (shaders/press.slang), so it has the height, the paint and the direction of that ground at each of its points. The squares at the border
//! of all patches are untouched, so there both are the same surface. Below the patches the ground is neither drawn nor met by rays
//! (`pressed` in shaders/corner.slang), so a print may go deeper than the ground around it.
//!
//! Up is the Z of the bed for every point, and not where the ground faces: that is how `Dents` counts, and a print on a slope stays under the
//! foot that made it.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, IVec2, Vec2, Vec3};
use heaven_asset::{
    Dent, Dents, Grain, Puff, TILE,
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::{Accel, Buffer, Cmd, Compute, Gpu, Part, Reach, Scale, Shaders, Shape as Triangles, Top, instance};

use crate::{Ball, Billow, Frame, NODES, ShapeId, Smoke, Thing, blocks::Eye, inside, rows, shared};

/// Ground that gives way, as it lies in this picture.
#[derive(Clone, Debug)]
pub struct Soft {
    /// The same number for the same ground in every picture.
    pub id: u64,
    /// Shared, so nobody copies it, and only tiles with another version go to the card.
    pub dents: Arc<Dents>,
    /// Where its squares lie: the identity for the ground of the world, and where the seat is for a cushion. It may turn and move, and may not
    /// stretch.
    pub place: Affine3A,
    /// The [`crate::Thing`]s that give way, by their numbers.
    pub on: Vec<u64>,
    /// Only what lies under this height of `place` gives way, for ground with a bridge or a roof in the same shape.
    pub below: f32,
}

impl Soft {
    /// For ground of the world.
    pub fn new(id: u64, dents: Arc<Dents>, on: Vec<u64>) -> Self {
        Self { id, dents, place: Affine3A::IDENTITY, on, below: f32::INFINITY }
    }
}

/// What ground that gives way took in the last picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pressed {
    /// Tiles that are there, with the ones around them that only make a border, and the triangles of their patches.
    pub tiles: u64,
    pub triangles: u64,
    /// Tiles whose squares went to the card, patches that were laid over the ground again, and patches that went up or down.
    pub sent: u64,
    pub laid: u64,
    pub pressed: u64,
    /// Bytes on the card for squares, patches and what rays meet of them.
    pub bytes: u64,
}

/// Ground with triangles up to so many squares long goes down itself. Anything coarser gets patches.
const FINE: f32 = 2.5;
/// Shapes and blocks of ground under all patches of a picture.
const GROUNDS: usize = 4096;
/// So many beds in one picture.
const MOST: usize = 32;
/// Squares of a tile on the card, along one side. `SOFT_ROW` in shaders/bed.slang.
const ROW: usize = TILE + 3;
const DENTS: u64 = (ROW * ROW * 4) as u64;
/// A patch has [`TILE`] triangles along a side at level 0, half as many at 1, and so on down to a single pair.
const LEVELS: usize = 7;
/// Pixels along a side of a triangle. Light follows the squares for every pixel, so only the outline of a print tells.
const PIXELS: f32 = 3.0;
/// A patch changes its level when it is this far, in levels, past the middle between two of them. It would else go to and fro.
const HOLDS: f32 = 0.65;
/// Triangles that may change their level in one picture. A cut does all at once.
const A_PICTURE: u64 = 48_000;
/// No neighbour. `SOFT_ENDS` in shaders/bed.slang.
const ENDS: u32 = 255;
/// Spare memory of a patch goes when so much of its level waits already, or when nobody pressed anything for so many pictures.
const SPARE: usize = 24;
const QUIET: u64 = 30;
/// Rays get less memory for a patch that lies still for so many pictures, and the card has answered how little after so many more.
const STILL: u64 = 2;
const ANSWERS: u64 = 4;
/// So many patches at once ask how small they can be, and so many get small in one picture.
const PLACES: u32 = 1024;
const SHRINKS: usize = 32;
/// Bits for a part of a patch in the list of what to draw. shaders/patch.slang has the same.
const PIECE: u32 = 26;

/// `Soft` in shaders/bed.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Bed {
    place: [[f32; 4]; 3],
    back: [[f32; 4]; 3],
    cell: f32,
    mask: u32,
    low: [i32; 2],
    high: [i32; 2],
    slots: u64,
    below: f32,
    spare: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Slot {
    first: [i32; 2],
    dents: u64,
}

/// `Patch` in shaders/bed.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Patch {
    soft: u64,
    grounds: u64,
    /// The place, the frame, both pictures, the colour and where they are from.
    rest: [u64; 6],
    points: u64,
    frames: u64,
    first: [i32; 2],
    level: u32,
    sides: u32,
    corners: u32,
    top: f32,
    deep: f32,
    mask: u32,
    ground: u32,
    grounds_count: u32,
}

/// `Over` in shaders/deform.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Over {
    to: [[f32; 4]; 3],
    back: [[f32; 4]; 3],
    soft: u64,
    /// Room for a number for each point.
    takes: u64,
}

struct Passes {
    drape: Arc<Compute>,
    press: Arc<Compute>,
}

/// A patch on the card.
struct Body {
    /// The ground as it was before anybody touched it.
    rest: Buffer,
    /// Points and frames as they are now.
    points: Buffer,
    accel: Accel,
    size: Size,
    /// The ground has a second place in textures, or colours.
    painted: bool,
}

/// How much memory rays have for a patch.
#[derive(Clone, Copy)]
enum Size {
    /// As much as the largest could need, since it was built in this picture.
    Loose(u64),
    /// The card was asked in this picture how little it takes, and answers at this place.
    Asked(u32, u64),
    /// No more than it takes. It cannot be built again.
    Tight,
}

struct Tile {
    /// Of the squares in it and in the tiles around it.
    print: u64,
    squares: Buffer,
    level: u32,
    /// Of everything that says how it lies on the ground, and of the squares that it was pressed with.
    laid: u64,
    pressed: u64,
    body: Option<Body>,
    /// Its points in the last picture, while it moves.
    old: Option<Buffer>,
}

/// What lies under a bed: a shape or a block of one.
struct Piece {
    /// Its place among the things of the picture.
    thing: usize,
    accel: u64,
    /// Its box in the space of the bed.
    low: Vec3,
    high: Vec3,
    key: u64,
    ground: u32,
}

struct State {
    dents: Arc<Dents>,
    /// Which of the eight tiles around a tile something in it nearly touches, so that those have to be there too.
    reach: HashMap<IVec2, (u32, u8)>,
    /// By Y and then by X.
    tiles: BTreeMap<(i32, i32), Tile>,
    /// Those that have to go to the card.
    stale: Vec<IVec2>,
    place: Affine3A,
    before: Affine3A,
    last: u64,
    bounds: [IVec2; 2],
    below: f32,
    on: Vec<u64>,
    pieces: Vec<Piece>,
    /// Changes whenever any square does.
    print: u64,
    /// Tiles came or went, so the ones around them meet somebody else.
    moved: bool,
}

/// Memory that waits for the next patch, by its level.
#[derive(Default)]
struct Spare {
    rest: [Vec<(bool, Buffer)>; LEVELS],
    points: [Vec<Buffer>; LEVELS],
    rays: [Vec<Accel>; LEVELS],
}

impl Spare {
    fn put<T>(of: &mut [Vec<T>; LEVELS], level: u32, it: Option<T>) {
        if let Some(all) = of.get_mut(level as usize).filter(|all| all.len() < SPARE) {
            all.extend(it);
        }
    }

    /// One less of everything.
    fn shrink(&mut self) {
        self.rest.iter_mut().for_each(|it| drop(it.pop()));
        self.points.iter_mut().for_each(|it| drop(it.pop()));
        self.rays.iter_mut().for_each(|it| drop(it.pop()));
    }

    fn bytes(&self) -> u64 {
        self.rest.iter().flatten().map(|it| it.1.size).sum::<u64>()
            + self.points.iter().flatten().map(|it| it.size).sum::<u64>()
            + self.rays.iter().flatten().map(Accel::bytes).sum::<u64>()
    }
}

struct Job {
    patch: usize,
    points: u32,
    drapes: bool,
    bed: usize,
    tile: (i32, i32),
}

#[derive(Default)]
pub(crate) struct Beds {
    passes: Option<Passes>,
    states: HashMap<u64, State>,
    /// The beds of this picture, in the order that the card has them.
    order: Vec<u64>,
    grids: Vec<Buffer>,
    spare: Spare,
    /// What rays still look at in this picture, and may be built anew in the next.
    leaving: Vec<(u32, Accel)>,
    scale: Option<Scale>,
    places: Vec<u32>,
    number: u64,
    /// The last picture in which somebody pressed something.
    pressed: u64,
    top: Option<Top>,
    at: u64,
    patches: Vec<Patch>,
    patches_first: usize,
    jobs: Vec<Job>,
    draws: Vec<u32>,
    told: Pressed,
}

fn many(level: u32) -> u32 {
    TILE as u32 >> level
}

fn points(level: u32) -> u32 {
    (many(level) + 1).pow(2)
}

fn triangles(level: u32) -> u32 {
    many(level).pow(2) * 2
}

/// FNV-1a, so that the same ground gives the same number in every build.
fn hash(words: impl IntoIterator<Item = u64>) -> u64 {
    words.into_iter().fold(0xcbf2_9ce4_8422_2325, |sum, word| (sum ^ word).wrapping_mul(0x100_0000_01b3).rotate_left(23))
}

pub(crate) fn hash_of(rows: &[[f32; 4]]) -> u64 {
    hash(rows.as_flattened().iter().map(|it| u64::from(it.to_bits())))
}

/// Two triangles for each square, with their long side the other way in every second one. shaders/patch.slang draws the same ones.
fn grid(level: u32) -> Vec<u32> {
    let many = many(level);
    let mut out = Vec::with_capacity(triangles(level) as usize * 3);
    for y in 0..many {
        for x in 0..many {
            let a = y * (many + 1) + x;
            let (b, c, d) = (a + 1, a + many + 2, a + many + 1);
            out.extend(if (x + y) & 1 == 0 { [a, b, c, a, c, d] } else { [a, b, d, b, c, d] });
        }
    }
    out
}

/// Where each array of the ground below a patch begins, and how long all of them are.
fn layout(level: u32, painted: bool) -> ([Option<u64>; 6], u64) {
    let mut at = 0u64;
    let begins = [4, 8, 8, if painted { 8 } else { 0 }, if painted { 4 } else { 0 }, 4].map(|bytes| {
        let here = at;
        at = (at + u64::from(points(level)) * bytes).next_multiple_of(16);
        (bytes > 0).then_some(here)
    });
    (begins, at)
}

/// How high and how firm, in one number: 22 bits of a millionth of a metre and 10 bits.
fn word(it: &Dent) -> u32 {
    let high = (it.high.clamp(-1.99, 1.99) * (1 << 20) as f32).round() as i32;
    (high << 10) as u32 | (it.packed.clamp(0.0, 1.0) * 1023.0).round() as u32
}

const AROUND: [IVec2; 8] =
    [IVec2::new(-1, -1), IVec2::new(0, -1), IVec2::new(1, -1), IVec2::new(-1, 0), IVec2::new(1, 0), IVec2::new(-1, 1), IVec2::new(0, 1), IVec2::new(1, 1)];

/// Which tiles around it a smooth curve through its squares would still reach.
fn reach(dents: &[Dent]) -> u8 {
    const NEAR: usize = 3;
    let mut out = 0;
    for (y, row) in dents.chunks_exact(TILE).enumerate() {
        let front = y < NEAR;
        let back = y >= TILE - NEAR;
        for (x, dent) in row.iter().enumerate() {
            let (left, right) = (x < NEAR, x >= TILE - NEAR);
            if !(front || back || left || right) || *dent == Dent::default() {
                continue;
            }
            for (bit, way) in AROUND.iter().enumerate() {
                let along = |it: i32, low: bool, high: bool| it == 0 || it < 0 && low || it > 0 && high;
                if along(way.x, left, right) && along(way.y, front, back) {
                    out |= 1 << bit;
                }
            }
        }
    }
    out
}

fn at(dents: &Dents, tile: IVec2) -> Option<&heaven_asset::Tile> {
    let first = tile * TILE as i32;
    dents.tiles.binary_search_by_key(&(first.y, first.x), |it| (it.first.y, it.first.x)).ok().map(|it| &dents.tiles[it])
}

/// The squares of a tile with one row of its neighbours before it and two behind.
fn squares(dents: &Dents, tile: IVec2) -> Vec<u32> {
    let mut out = vec![0; ROW * ROW];
    let side = TILE as i32;
    for y in -1..=1 {
        for x in -1..=1 {
            let way = IVec2::new(x, y);
            let Some(from) = at(dents, tile + way) else { continue };
            // What of it lies in the rows that this tile keeps.
            let low = (way * side).max(IVec2::NEG_ONE);
            let high = (way * side + side).min(IVec2::splat(side + 2));
            for row in low.y..high.y {
                let first = ((row - y * side) * side + low.x - x * side) as usize;
                let to = ((row + 1) as usize) * ROW + (low.x + 1) as usize;
                let many = (high.x - low.x) as usize;
                for (to, from) in out[to..to + many].iter_mut().zip(&from.dents[first..first + many]) {
                    *to = word(from);
                }
            }
        }
    }
    out
}

impl State {
    fn new(soft: &Soft) -> Self {
        Self {
            dents: Arc::new(Dents { cell: soft.dents.cell, tiles: Vec::new() }),
            reach: HashMap::new(),
            tiles: BTreeMap::new(),
            stale: Vec::new(),
            place: soft.place,
            before: soft.place,
            last: 0,
            bounds: [IVec2::ZERO; 2],
            below: soft.below,
            on: Vec::new(),
            pieces: Vec::new(),
            print: 0,
            moved: false,
        }
    }

    /// Take in how it lies now. Only what changed is looked at.
    fn take(&mut self, gpu: &Gpu, dents: &Arc<Dents>, gone: &mut Vec<Tile>) -> Result<()> {
        if Arc::ptr_eq(&self.dents, dents) {
            return Ok(());
        }
        if self.dents.cell != dents.cell {
            gone.extend(std::mem::take(&mut self.tiles).into_values());
            self.reach.clear();
            self.dents = Arc::new(Dents { cell: dents.cell, tiles: Vec::new() });
        }
        // Both lists stand in the same order.
        let key = |it: &heaven_asset::Tile| (it.first.y, it.first.x);
        let (mut old, mut new) = (self.dents.tiles.iter().peekable(), dents.tiles.iter().peekable());
        let mut changed = Vec::new();
        loop {
            let which = match (old.peek(), new.peek()) {
                (None, None) => break,
                (Some(a), Some(b)) if key(a) == key(b) => {
                    let same = a.version == b.version;
                    let first = b.first;
                    (old.next(), new.next());
                    if same {
                        continue;
                    }
                    first
                }
                (Some(a), b) if b.is_none_or(|b| key(a) < key(b)) => {
                    let first = a.first;
                    old.next();
                    first
                }
                (_, Some(b)) => {
                    let first = b.first;
                    new.next();
                    first
                }
                (Some(_), None) => unreachable!("the row above takes it"),
            };
            changed.push(which.div_euclid(IVec2::splat(TILE as i32)));
        }
        self.dents = dents.clone();
        for tile in &changed {
            match at(dents, *tile) {
                Some(it) => {
                    ensure!(it.dents.len() == TILE * TILE, "a tile of {} squares is not {TILE} by {TILE}", it.dents.len());
                    self.reach.insert(*tile, (it.version, reach(&it.dents)));
                }
                None => {
                    self.reach.remove(tile);
                }
            }
        }
        let mut near: Vec<IVec2> = changed.iter().flat_map(|it| AROUND.iter().map(move |way| *it + *way).chain([*it])).collect();
        near.sort_unstable_by_key(|it| (it.y, it.x));
        near.dedup();
        for tile in near {
            let version = |at: IVec2| self.reach.get(&at).map_or(0, |it| u64::from(it.0) | 1 << 32);
            // What a tile in the way `bit` reaches back to is this one.
            let wanted = self.reach.contains_key(&tile)
                || AROUND.iter().enumerate().any(|(bit, way)| self.reach.get(&(tile + *way)).is_some_and(|it| it.1 >> (7 - bit) & 1 != 0));
            if !wanted {
                if let Some(it) = self.tiles.remove(&(tile.y, tile.x)) {
                    gone.push(it);
                    self.moved = true;
                }
                continue;
            }
            let print = hash([version(tile)].into_iter().chain(AROUND.iter().map(|way| version(tile + *way))));
            match self.tiles.get_mut(&(tile.y, tile.x)) {
                Some(it) if it.print == print => continue,
                Some(it) => it.print = print,
                None => {
                    let squares = match gone.iter().position(|it| it.body.is_none()) {
                        Some(index) => gone.swap_remove(index).squares,
                        None => gpu.buffer("squares of soft ground", DENTS, Reach::Card)?,
                    };
                    self.tiles.insert((tile.y, tile.x), Tile { print, squares, level: u32::MAX, laid: 0, pressed: 0, body: None, old: None });
                    self.moved = true;
                }
            }
            self.stale.push(tile);
        }
        let (low, high) =
            self.tiles.keys().fold((IVec2::MAX, IVec2::MIN), |(low, high), (y, x)| (low.min(IVec2::new(*x, *y)), high.max(IVec2::new(*x + 1, *y + 1))));
        self.bounds = if self.tiles.is_empty() { [IVec2::ZERO; 2] } else { [low, high] };
        self.print = hash(self.tiles.values().map(|it| it.print));
        Ok(())
    }

    fn tile_size(&self) -> f32 {
        self.dents.cell * TILE as f32
    }
}

/// A box somewhere else, as a box again.
fn boxed(place: &Affine3A, min: Vec3, max: Vec3) -> (Vec3, Vec3) {
    let middle = place.transform_point3((min + max) / 2.0);
    let half = (max - min) / 2.0;
    let m = place.matrix3;
    let wide = Vec3::from(m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z);
    (middle - wide, middle + wide)
}

/// Where pieces of ground that give way stand, for the renderer while it goes through all things.
pub(crate) struct Giving {
    /// The number of the bed in shaders.
    pub bed: u32,
    /// Changes whenever the bed does.
    pub print: u64,
    /// `Over` in shaders/deform.slang, but for where `takes` is.
    over: Over,
}

impl Giving {
    /// Its address on the card, with room for a number for each point of the thing at `takes`.
    pub fn over(&self, cmd: &mut Cmd, takes: u64) -> Result<u64> {
        cmd.give(&[Over { takes, ..self.over }])
    }
}

impl Beds {
    /// Nobody compiles these before ground gives way for the first time, or somebody packs a game.
    pub fn prepare_passes(&mut self, gpu: &Gpu, shaders: &mut Shaders) -> Result<()> {
        if self.passes.is_none() {
            let drape = shaders.compute(gpu, "press.slang", "drape", &[])?;
            self.passes = Some(Passes { drape, press: shaders.compute(gpu, "press.slang", "press", &[])? });
        }
        Ok(())
    }

    /// Take in the beds of a picture. Says how many patches there will be at most.
    pub fn take(&mut self, gpu: &Gpu, shaders: &mut Shaders, softs: &[Soft], number: u64, follows: bool) -> Result<usize> {
        self.order.clear();
        self.told = Pressed::default();
        self.number = number;
        for (level, accel) in std::mem::take(&mut self.leaving) {
            Spare::put(&mut self.spare.rays, level, Some(accel));
        }
        if self.pressed + QUIET < number {
            self.spare.shrink();
        }
        (self.patches.clear(), self.jobs.clear(), self.draws.clear());
        if softs.is_empty() && self.states.is_empty() {
            return Ok(0);
        }
        ensure!(softs.len() <= MOST, "{} beds are more than {MOST}", softs.len());
        if !softs.is_empty() {
            self.prepare_passes(gpu, shaders)?;
        }
        if self.top.is_none() {
            self.top = Some(gpu.top(GROUNDS as u32, 1)?);
        }
        let mut gone = Vec::new();
        for soft in softs {
            ensure!(!self.order.contains(&soft.id), "two beds have the number {}", soft.id);
            ensure!(soft.place.is_finite() && soft.dents.cell.is_finite() && soft.dents.cell > 0.0, "a bed lies nowhere");
            let state = self.states.entry(soft.id).or_insert_with(|| State::new(soft));
            state.before = if follows && state.last + 1 == number { state.place } else { soft.place };
            (state.place, state.below, state.last) = (soft.place, soft.below, number);
            state.on.clone_from(&soft.on);
            state.pieces.clear();
            state.take(gpu, &soft.dents, &mut gone)?;
            self.order.push(soft.id);
        }
        // Whoever is not in the picture for a while gives its memory back.
        self.states.retain(|_, it| {
            let stays = it.last + 60 > number;
            if !stays {
                gone.extend(std::mem::take(&mut it.tiles).into_values());
            }
            stays
        });
        for tile in gone {
            self.give_back(tile.level, tile.body, tile.old);
        }
        if self.states.is_empty() {
            (self.spare, self.top, self.scale, self.places) = Default::default();
        }
        Ok(self.order.iter().map(|id| self.states[id].tiles.len()).sum())
    }

    fn give_back(&mut self, level: u32, body: Option<Body>, old: Option<Buffer>) {
        Spare::put(&mut self.spare.points, level, old);
        if let Some(Body { rest, points, accel, size, painted }) = body {
            Spare::put(&mut self.spare.rest, level, Some((painted, rest)));
            Spare::put(&mut self.spare.points, level, Some(points));
            self.let_go(level, accel, size);
        }
    }

    /// What rays had for a patch, unless it is too small to be built again.
    fn let_go(&mut self, level: u32, accel: Accel, size: Size) {
        if let Size::Asked(place, _) = size {
            self.places.push(place);
        }
        if !matches!(size, Size::Tight) {
            Spare::put(&mut self.spare.rays, level, Some(accel));
        }
    }

    fn points(&mut self, cmd: &Cmd, level: u32) -> Result<Buffer> {
        match self.spare.points[level as usize].pop() {
            Some(points) => Ok(points),
            None => cmd.gpu.buffer("points of a patch", u64::from(points(level)) * 20, Reach::Card),
        }
    }

    fn room(&mut self, cmd: &mut Cmd, level: u32, points: &Buffer) -> Result<Accel> {
        match self.spare.rays[level as usize].pop() {
            Some(accel) => Ok(accel),
            None => cmd.accel_seldom("rays of a patch", &[(shape_of(points, level, &self.grids), true)]),
        }
    }

    /// Give a patch that lies still no more memory than it takes.
    fn tighten(&mut self, cmd: &mut Cmd, level: u32, body: &mut Body, shrinks: &mut usize) -> Result<()> {
        match body.size {
            Size::Loose(since) if since + STILL < self.number => {
                if self.scale.is_none() {
                    self.scale = Some(cmd.gpu.scale(PLACES)?);
                    self.places = (0..PLACES).collect();
                }
                if let Some((scale, place)) = self.scale.as_ref().zip(self.places.pop()) {
                    cmd.weigh(&body.accel, scale, place);
                    body.size = Size::Asked(place, self.number);
                }
            }
            Size::Asked(place, asked) if asked + ANSWERS < self.number && *shrinks > 0 => {
                let Some(size) = self.scale.as_ref().and_then(|it| it.read(cmd.gpu, place)) else { return Ok(()) };
                *shrinks -= 1;
                self.places.push(place);
                body.size = Size::Tight;
                // Without room for the smaller one it stays as it is.
                match cmd.shrink(&body.accel, size) {
                    Ok(small) if size < body.accel.bytes() => self.leaving.push((level, std::mem::replace(&mut body.accel, small))),
                    // Never asked again.
                    _ => body.size = Size::Loose(u64::MAX - STILL),
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Bring what changed to the card.
    pub fn send(&mut self, cmd: &mut Cmd) -> Result<()> {
        self.at = 0;
        if self.order.is_empty() {
            return Ok(());
        }
        let stale: usize = self.order.iter().map(|id| self.states[id].stale.len()).sum();
        if stale > 0 {
            let mut staging = cmd.gpu.buffer("on its way", stale as u64 * DENTS, Reach::Travel)?;
            let mut at = 0;
            for id in &self.order {
                let Some(state) = self.states.get_mut(id) else { continue };
                for tile in std::mem::take(&mut state.stale) {
                    let Some(to) = state.tiles.get(&(tile.y, tile.x)) else { continue };
                    staging.write(at, &squares(&state.dents, tile));
                    cmd.copy(&staging, at as u64, &to.squares, 0, DENTS);
                    at += DENTS as usize;
                    self.told.sent += 1;
                }
            }
            cmd.after();
        }
        let mut beds = Vec::with_capacity(self.order.len());
        for id in &self.order {
            let state = &self.states[id];
            let mut slots = vec![Slot::default(); (state.tiles.len() * 2).next_power_of_two()];
            let mask = slots.len() as u32 - 1;
            for ((y, x), tile) in &state.tiles {
                let mut at = (*x as u32).wrapping_mul(0x9e37_79b9) ^ (*y as u32).wrapping_mul(0x85eb_ca6b);
                at ^= at >> 15;
                while slots[(at & mask) as usize].dents != 0 {
                    at = at.wrapping_add(1);
                }
                slots[(at & mask) as usize] = Slot { first: [*x * TILE as i32, *y * TILE as i32], dents: tile.squares.address };
            }
            beds.push(Bed {
                place: rows(&state.place),
                back: rows(&state.place.inverse()),
                cell: state.dents.cell,
                mask,
                low: state.bounds[0].to_array(),
                high: state.bounds[1].to_array(),
                slots: cmd.give(&slots)?,
                below: state.below,
                spare: 0,
            });
        }
        self.at = cmd.give(&beds)?;
        Ok(())
    }

    /// Where the beds of this picture are on the card, or nothing.
    pub fn address(&self) -> u64 {
        self.at
    }

    pub fn told(&self) -> Pressed {
        self.told
    }

    fn lies_on(&self, thing: u64) -> impl Iterator<Item = (usize, &State)> {
        self.order.iter().enumerate().map(|(index, id)| (index, &self.states[id])).filter(move |(_, it)| it.on.contains(&thing))
    }

    /// Whether this thing is part of a bed.
    pub fn has(&self, thing: u64) -> bool {
        self.lies_on(thing).next().is_some()
    }

    /// Whether something pressed on this thing, whose triangles are about so many metres long in the world, and they are fine enough to go
    /// down themselves.
    pub fn is_fine(&self, thing: u64, edge: f32) -> bool {
        self.lies_on(thing).next().is_some_and(|(_, it)| !it.tiles.is_empty() && edge <= it.dents.cell * FINE)
    }

    /// For a thing that goes down itself. `place` is where its bent points stand.
    pub fn gives(&self, thing: u64, place: &Affine3A) -> Option<Giving> {
        let (bed, state) = self.lies_on(thing).next().filter(|(_, it)| !it.tiles.is_empty())?;
        let to = state.place.inverse() * *place;
        let over = Over { to: rows(&to), back: rows(&to.inverse()), soft: self.at + (bed * size_of::<Bed>()) as u64, takes: 0 };
        Some(Giving { bed: bed as u32, print: hash([state.print, hash_of(&over.to), u64::from(state.below.to_bits())]), over })
    }

    /// Which beds have patches over a box of a thing, a bit for each.
    pub fn over(&self, thing: u64, place: &Affine3A, min: Vec3, max: Vec3) -> u32 {
        self.lies_on(thing).filter(|(_, it)| lies_over(it, place, min, max)).fold(0, |sum, (index, _)| sum | 1 << index)
    }

    /// The same, for whoever asks before the picture has begun.
    pub fn is_over(softs: &[Soft], thing: u64, place: &Affine3A, min: Vec3, max: Vec3) -> bool {
        softs.iter().filter(|it| it.on.contains(&thing) && !it.dents.tiles.is_empty()).any(|it| {
            let (low, high) = boxed(&(it.place.inverse() * *place), min, max);
            let side = TILE as f32 * it.dents.cell;
            it.dents.tiles.iter().any(|tile| {
                let first = tile.first.as_vec2() * it.dents.cell;
                (first + 2.0 * side).cmpge(low.truncate()).all() && (first - side).cmple(high.truncate()).all()
            })
        })
    }

    /// A piece of ground stands at `thing` in the list of all things. `key` changes when its triangles or its materials do.
    pub fn under(&mut self, beds: u32, thing: usize, accel: u64, place: &Affine3A, (min, max): (Vec3, Vec3), key: u64) {
        for (index, id) in self.order.iter().enumerate().filter(|(index, _)| beds >> index & 1 != 0) {
            let Some(state) = self.states.get_mut(id) else { continue };
            let to = state.place.inverse() * *place;
            let (low, high) = boxed(&to, min, max);
            state.pieces.push(Piece { thing, accel, low, high, key: hash([key, hash_of(&rows(&to)), index as u64]), ground: 0 });
        }
    }

    /// Pick how fine every patch is, and put them all in the picture. `patient` does everything at once, however long that takes.
    #[allow(clippy::too_many_arguments)]
    pub fn stand(
        &mut self,
        cmd: &mut Cmd,
        eye: &Eye,
        view: &shared::View,
        patient: bool,
        follows: bool,
        things: &mut Vec<shared::Thing>,
        parts: &mut Vec<shared::Part>,
        standing: &mut Vec<ash::vk::AccelerationStructureInstanceKHR>,
        mask: u8,
    ) -> Result<()> {
        if self.order.iter().all(|id| self.states[id].pieces.is_empty()) {
            return Ok(());
        }
        while self.grids.len() < LEVELS {
            let rows = grid(self.grids.len() as u32);
            let bytes = size_of_val(&rows[..]) as u64;
            let mut staging = cmd.gpu.buffer("on its way", bytes, Reach::Travel)?;
            staging.write(0, &rows);
            let to = cmd.gpu.buffer("triangles of a patch", bytes, Reach::Card)?;
            cmd.copy(&staging, 0, &to, 0, bytes);
            self.grids.push(to);
        }
        let part = parts.len() as u64;
        parts.push(shared::Part::default());
        let mut grounds = 0;
        let mut left = if patient { u64::MAX } else { A_PICTURE };
        self.patches_first = things.len();
        for (bed, id) in self.order.clone().into_iter().enumerate() {
            let Some(mut state) = self.states.remove(&id) else { continue };
            let done = self.stand_one(cmd, bed, &mut state, eye, view, &mut left, follows, &mut grounds, part, things, standing, mask);
            self.states.insert(id, state);
            done?;
        }
        self.told.bytes += self.spare.bytes() + self.leaving.iter().map(|it| it.1.bytes()).sum::<u64>();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn stand_one(
        &mut self,
        cmd: &mut Cmd,
        bed: usize,
        state: &mut State,
        eye: &Eye,
        view: &shared::View,
        left: &mut u64,
        follows: bool,
        grounds: &mut u32,
        part: u64,
        things: &mut Vec<shared::Thing>,
        standing: &mut Vec<ash::vk::AccelerationStructureInstanceKHR>,
        mask: u8,
    ) -> Result<()> {
        if state.pieces.is_empty() {
            return Ok(());
        }
        for piece in &mut state.pieces {
            piece.ground = *grounds;
            *grounds += 1;
        }
        let side = state.tile_size();
        let here = state.place.inverse().transform_point3(eye.at);
        let around = |(y, x): (i32, i32)| Vec2::new(x as f32, y as f32) * side;
        // How far away the ground of a tile can be at least. Nobody here knows how high it lies, only between which heights.
        let (floor, roof) = state.pieces.iter().fold((f32::MAX, f32::MIN), |(low, high), it| (low.min(it.low.z), high.max(it.high.z)));
        let roof = roof.min(state.below).max(floor);
        // First which level each one has, for all of them, because they meet at their sides.
        let mut wanted: Vec<(f32, (i32, i32), u32)> = Vec::new();
        for (at, tile) in &mut state.tiles {
            let low = around(*at);
            let near = here.truncate().clamp(low, low + side).extend(here.z.clamp(floor, roof));
            let far = near.distance(here).max(0.05);
            let exact = (PIXELS * eye.pixel * far / state.dents.cell).log2();
            let level = exact.round().clamp(0.0, LEVELS as f32 - 1.0) as u32;
            if tile.body.is_none() {
                tile.level = level;
                state.moved = true;
            } else if level != tile.level && (exact - tile.level as f32).abs() > HOLDS {
                wanted.push((far, *at, level));
            }
        }
        wanted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (_, at, level) in wanted {
            // The ones around it have to meet it again.
            let costs = u64::from(triangles(level)) * 2;
            if *left == 0 {
                break;
            }
            *left = left.saturating_sub(costs);
            if let Some(tile) = state.tiles.get_mut(&at) {
                let old = std::mem::replace(&mut tile.level, level);
                let (body, points) = (tile.body.take(), tile.old.take());
                self.give_back(old, body, points);
                state.moved = true;
            }
        }
        state.moved = false;
        let levels: HashMap<(i32, i32), u32> = state.tiles.iter().map(|(at, it)| (*at, it.level)).collect();
        let level = |(y, x): (i32, i32), dy: i32, dx: i32| levels.get(&(y + dy, x + dx)).copied().unwrap_or(ENDS);
        // Its blocks have the same place twice, and that is no second one.
        let painted = state.pieces.iter().map(|it| &things[it.thing]).any(|it| it.colors != 0 || it.uv1 != 0 && it.uv1 != it.uv);
        let mut shrinks = SHRINKS;
        let bed_at = self.at + (bed * size_of::<Bed>()) as u64;
        for (at, tile) in &mut state.tiles {
            let own = tile.level;
            let meet = |ways: &[(i32, i32)]| ways.iter().fold(own, |most, (dy, dx)| most.max(level(*at, *dy, *dx)));
            let four = |of: [u32; 4]| of[0] | of[1] << 8 | of[2] << 16 | of[3] << 24;
            let sides = four([meet(&[(0, -1)]), meet(&[(0, 1)]), meet(&[(-1, 0)]), meet(&[(1, 0)])]);
            let corner = |dy: i32, dx: i32| meet(&[(0, dx), (dy, 0), (dy, dx)]);
            let corners = four([corner(-1, -1), corner(-1, 1), corner(1, -1), corner(1, 1)]);
            let low = around(*at);
            let below = |it: &&Piece| (low + side).cmpge(it.low.truncate()).all() && low.cmple(it.high.truncate()).all();
            let mut found = false;
            let laid = hash([u64::from(own), u64::from(sides), u64::from(corners), u64::from(state.below.to_bits())].into_iter().chain(
                state.pieces.iter().filter(below).flat_map(|it| {
                    found = true;
                    [it.key, u64::from(it.ground)]
                }),
            ));
            if !found {
                let (body, old) = (tile.body.take(), tile.old.take());
                self.give_back(own, body, old);
                continue;
            }
            // Other ground may need other memory.
            if tile.body.as_ref().is_some_and(|it| it.painted != painted) {
                let (body, old) = (tile.body.take(), tile.old.take());
                self.give_back(own, body, old);
            }
            let drapes = tile.body.is_none() || tile.laid != laid;
            let presses = drapes || tile.pressed != tile.print;
            let (bytes, all) = layout(own, painted);
            let count = points(own);
            let mut old = None;
            if tile.body.is_none() {
                let points = self.points(cmd, own)?;
                let accel = self.room(cmd, own, &points)?;
                let spare = &mut self.spare.rest[own as usize];
                let rest = match spare.iter().position(|it| it.0 == painted) {
                    Some(index) => spare.swap_remove(index).1,
                    None => cmd.gpu.buffer("ground below a patch", all, Reach::Card)?,
                };
                tile.body = Some(Body { rest, points, accel, size: Size::Loose(self.number), painted });
            } else if presses && !drapes && follows {
                // It moves, so somebody has to know where it was.
                let next = match tile.old.take() {
                    Some(points) => points,
                    None => self.points(cmd, own)?,
                };
                if let Some(body) = &mut tile.body {
                    let was = std::mem::replace(&mut body.points, next);
                    old = Some(was.address);
                    tile.old = Some(was);
                }
            } else {
                Spare::put(&mut self.spare.points, own, tile.old.take());
            }
            let Some(body) = &mut tile.body else { continue };
            if presses {
                self.pressed = self.number;
                if matches!(body.size, Size::Tight) {
                    body.accel = self.room(cmd, own, &body.points)?;
                } else if let Size::Asked(place, _) = body.size {
                    self.places.push(place);
                }
                body.size = Size::Loose(self.number);
            } else {
                self.tighten(cmd, own, body, &mut shrinks)?;
            }
            (tile.laid, tile.pressed) = (laid, tile.print);
            let now = body.points.address;
            if presses {
                self.jobs.push(Job { patch: self.patches.len(), points: count, drapes, bed, tile: *at });
                self.told.laid += u64::from(drapes);
                self.told.pressed += 1;
            }
            let rest = bytes.map(|it| it.map_or(0, |it| body.rest.address + it));
            self.patches.push(Patch {
                soft: bed_at,
                grounds: 0,
                rest,
                points: now,
                frames: now + u64::from(count) * 12,
                first: [at.1 * TILE as i32, at.0 * TILE as i32],
                level: own,
                sides,
                corners,
                top: roof + 0.01,
                deep: roof - floor + 0.02,
                mask: 1 << (bed % 8),
                ground: state.pieces[0].ground,
                grounds_count: state.pieces.len() as u32,
            });
            let index = things.len() as u32;
            let it = shared::Thing {
                place: rows(&state.place),
                before: rows(&state.before),
                points: now,
                old_points: old.unwrap_or(now),
                frames: now + u64::from(count) * 12,
                rest: rest[0],
                rest_frames: rest[1],
                uv: rest[2],
                uv1: rest[3],
                colors: rest[4],
                indices: self.grids[own as usize].address,
                parts: part,
                flags: shared::BENDS | shared::PATCH,
                id: state.on.first().map_or(0, |it| *it as u32),
                beds: bed as u32,
                ..Default::default()
            };
            standing.push(instance(body.accel.address, it.place, index, mask));
            things.push(it);
            self.told.tiles += 1;
            self.told.triangles += u64::from(triangles(own));
            self.told.bytes += DENTS + body.rest.size + body.points.size + body.accel.bytes() + tile.old.as_ref().map_or(0, |it| it.size);
            let middle = (low + side / 2.0).extend((floor + roof) / 2.0);
            let radius = Vec3::new(side / 2.0, side / 2.0, (roof - floor) / 2.0 + 0.3).length();
            if inside(view, state.place.transform_point3(middle), radius) {
                self.draws.extend((0..(many(own) / 8).max(1).pow(2)).map(|piece| index | piece << PIECE));
            }
        }
        Ok(())
    }

    /// Lay out and press what changed. `things` know where their parts are by now.
    pub fn make(&mut self, cmd: &mut Cmd, things: &mut [shared::Thing]) -> Result<()> {
        if self.patches.is_empty() {
            return Ok(());
        }
        let pieces: Vec<(usize, &Piece)> =
            self.order.iter().enumerate().flat_map(|(bed, id)| self.states[id].pieces.iter().map(move |piece| (bed, piece))).collect();
        ensure!(pieces.len() <= GROUNDS, "{} pieces of ground under patches are more than {GROUNDS}", pieces.len());
        let below: Vec<shared::Thing> = pieces.iter().map(|(_, it)| things[it.thing]).collect();
        let grounds = cmd.give(&below)?;
        for it in &mut self.patches {
            it.grounds = grounds;
        }
        let patches = cmd.give(&self.patches)?;
        for (index, it) in things[self.patches_first..self.patches_first + self.patches.len()].iter_mut().enumerate() {
            it.block = patches + (index * size_of::<Patch>()) as u64;
        }
        if self.jobs.is_empty() {
            return Ok(());
        }
        let Some(passes) = &self.passes else { return Ok(()) };
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Push {
            patches: u64,
            which: u32,
            spare: u32,
        }
        let run = |cmd: &Cmd, pass: &Compute, job: &Job| {
            cmd.compute(pass, &Push { patches, which: job.patch as u32, spare: 0 }, [job.points.div_ceil(64), 1, 1]);
        };
        if self.jobs.iter().any(|it| it.drapes) {
            let instances: Vec<_> =
                pieces.iter().enumerate().map(|(index, (bed, it))| instance(it.accel, things[it.thing].place, index as u32, 1 << (bed % 8))).collect();
            if let Some(top) = &self.top {
                cmd.stand(top, &instances)?;
            }
            cmd.after();
            for job in self.jobs.iter().filter(|it| it.drapes) {
                run(cmd, &passes.drape, job);
            }
            cmd.after();
        }
        for job in &self.jobs {
            run(cmd, &passes.press, job);
        }
        Ok(())
    }

    /// What rays have to learn about after [`Beds::make`].
    pub fn follow(&self) -> impl Iterator<Item = (&Accel, Vec<(Triangles, bool)>, bool)> {
        self.jobs.iter().filter_map(|job| {
            let tile = self.states.get(self.order.get(job.bed)?)?.tiles.get(&job.tile)?;
            let body = tile.body.as_ref()?;
            Some((&body.accel, vec![(shape_of(&body.points, tile.level, &self.grids), true)], true))
        })
    }

    /// What there is to draw, for shaders/patch.slang.
    pub fn draws(&self) -> &[u32] {
        &self.draws
    }
}

fn lies_over(state: &State, place: &Affine3A, min: Vec3, max: Vec3) -> bool {
    if state.tiles.is_empty() {
        return false;
    }
    let (low, high) = boxed(&(state.place.inverse() * *place), min, max);
    let side = state.tile_size();
    let (first, last) = (state.bounds[0].as_vec2() * side, state.bounds[1].as_vec2() * side);
    first.cmple(high.truncate()).all() && last.cmpge(low.truncate()).all() && low.z < state.below
}

fn shape_of(points: &Buffer, level: u32, grids: &[Buffer]) -> Triangles {
    Triangles {
        points: points.address,
        stride: 12,
        point_count: self::points(level),
        indices: grids[level as usize].address,
        parts: Part { first: 0, count: triangles(level) * 3 },
    }
}

/// Numbers of things that nobody else gives out.
const CLODS: u64 = 1 << 63;

/// One clod, about a metre across. Load it once with [`crate::Renderer::shape`] and the paint of the ground, and hand it to [`scatter`].
pub fn clod() -> Result<Blobs> {
    let golden = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut points: Vec<Vec3> = [(-1.0, golden), (1.0, golden), (-1.0, -golden), (1.0, -golden)]
        .into_iter()
        .flat_map(|(a, b)| [Vec3::new(a, b, 0.0), Vec3::new(0.0, a, b), Vec3::new(b, 0.0, a)])
        .map(Vec3::normalize)
        .collect();
    // Twenty sides between those of the twelve corners that are next to each other, and each of them cut in four.
    let near = |a: usize, b: usize| points[a].dot(points[b]) > 0.4;
    let mut sides = Vec::new();
    for a in 0..12 {
        for b in a + 1..12 {
            for c in b + 1..12 {
                if near(a, b) && near(b, c) && near(c, a) {
                    let out = (points[b] - points[a]).cross(points[c] - points[a]).dot(points[a]) > 0.0;
                    sides.push(if out { [a, b, c] } else { [a, c, b] });
                }
            }
        }
    }
    let mut halves = BTreeMap::new();
    let mut half = |points: &mut Vec<Vec3>, a: usize, b: usize| {
        *halves.entry((a.min(b), a.max(b))).or_insert_with(|| {
            points.push((points[a] + points[b]).normalize());
            points.len() - 1
        })
    };
    let mut indices = Vec::new();
    for [a, b, c] in sides {
        let (d, e, f) = (half(&mut points, a, b), half(&mut points, b, c), half(&mut points, c, a));
        indices.extend([a, d, f, d, b, e, f, e, c, d, e, f].map(|it| it as u32));
    }
    // Knocked out of shape, always the same way.
    for (index, at) in points.iter_mut().enumerate() {
        let dent = ((index as f32 * 2.399).sin() * 43.7).fract().abs();
        *at *= Vec3::new(0.52, 0.45, 0.38) * (0.72 + 0.42 * dent);
    }
    let mut normals = vec![Vec3::ZERO; points.len()];
    for corners in indices.chunks_exact(3) {
        let [a, b, c] = [corners[0], corners[1], corners[2]].map(|it| points[it as usize]);
        for it in corners {
            normals[*it as usize] += (b - a).cross(c - a);
        }
    }
    let frames: Vec<_> = normals.iter().map(|it| pack::frame(*it, it.any_orthogonal_vector().normalize_or(Vec3::X).extend(1.0))).collect();
    let uv: Vec<Vec2> = points.iter().map(|it| it.truncate()).collect();
    let (min, max) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let part = pack::MeshPart { slot: "clod".into(), first: 0, count: indices.len() as u32, casts_shadow: true, ..Default::default() };
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", &indices);
    let about = pack::Mesh { stamp: String::new(), parts: vec![part], min: min.into(), max: max.into(), influences: 0, bones: vec![] };
    out.memory("mesh", &about)
}

/// Puts grains and clods into a picture, all of them the same `shape` and all in one go for the card. The camera has to be in `frame` already:
/// what is smaller than a pixel from there stays away, and what is hardly larger throws no shadow. `height` is that of the picture in pixels.
pub fn scatter(frame: &mut Frame, grains: &[Grain], shape: ShapeId, height: u32) {
    let camera = &frame.camera;
    // `Camera::width` goes from side to side, and no picture is much wider than two to one.
    let pixel = 2.0 * (camera.width / 2.0).tan() / (height.max(1) as f32 * 16.0 / 9.0);
    let eye = camera.eye;
    frame.things.extend(grains.iter().filter_map(|it| {
        let wide = it.size / (pixel * it.at.distance(eye).max(0.02));
        (it.size > 0.0 && wide > 0.7).then(|| Thing {
            id: it.id | CLODS,
            shape,
            place: Affine3A::from_scale_rotation_translation(Vec3::splat(it.size), it.turn, it.at),
            materials: Vec::new(),
            bend: None,
            seen: true,
            shadow: wide > 2.0,
            person: false,
        })
    }));
}

/// Puts breaths of dust into a picture, all that came up at one moment as one or two plumes. `color` is that of the ground, and snow is white.
pub fn dust(frame: &mut Frame, puffs: &[Puff], color: Vec3) {
    plumes(frame, puffs, color, false);
}

/// A trail joins successive points in time, even where it bends back on itself.
pub fn trail_dust(frame: &mut Frame, puffs: &[Puff], color: Vec3) {
    plumes(frame, puffs, color, true);
}

fn plumes(frame: &mut Frame, puffs: &[Puff], color: Vec3, trail: bool) {
    // What came off one contact has the same number but for its last bits.
    for one in puffs.chunk_by(|a, b| a.id >> 10 == b.id >> 10) {
        let mut one: Vec<&Puff> = one.iter().filter(|it| it.radius > 1e-4 && it.thick > 0.0).collect();
        if one.is_empty() {
            continue;
        }
        if !trail {
            // A plume goes from each ball to the next, so they stand around the print in a row.
            let middle = one.iter().map(|it| it.at).sum::<Vec3>() / one.len() as f32;
            let around = |it: &Puff| (it.at.y - middle.y).atan2(it.at.x - middle.x);
            one.sort_by(|a, b| around(a).total_cmp(&around(b)).then(a.id.cmp(&b.id)));
        }
        for (index, some) in one.chunks(one.len().div_ceil(one.len().div_ceil(NODES))).enumerate() {
            let mut balls: Vec<Ball> = some.iter().map(|it| Ball { at: it.at, radius: it.radius, thick: it.thick, gone: it.gone, age: it.age }).collect();
            if let [only] = balls[..] {
                balls.push(Ball { at: only.at + Vec3::Z * (only.radius * 0.3), ..only });
            }
            frame.smoke.push(Smoke {
                id: CLODS | some[0].id & !1023 | index as u64,
                billow: Billow::Plume(balls),
                color,
                forward: 0.55,
                grain: 1.6,
                torn: 0.6,
                turns: 0.0,
                quick: 0.0,
                phase: 0.0,
                seed: ((some[0].id >> 10) % 97) as f32,
                lamps: 1.0,
                beams: 0.0,
                casts: false,
                near: 0.0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(first: IVec2, at: IVec2, high: f32) -> heaven_asset::Tile {
        let mut dents = vec![Dent::default(); TILE * TILE];
        dents[(at.y * TILE as i32 + at.x) as usize] = Dent { high, packed: 0.5 };
        heaven_asset::Tile { first: first * TILE as i32, dents: dents.into(), version: 7 }
    }

    #[test]
    fn trails_follow_the_source_around_a_bend() {
        let path = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y];
        let puffs: Vec<_> = path.iter().enumerate().map(|(i, &at)| Puff { id: i as u64, at, radius: 0.1, thick: 1.0, gone: 0.1, age: 0.2 }).collect();
        let mut frame = Frame::default();
        trail_dust(&mut frame, &puffs, Vec3::ONE);
        let Billow::Plume(balls) = &frame.smoke[0].billow else { panic!("expected a plume") };
        assert_eq!(balls.iter().map(|it| it.at).collect::<Vec<_>>(), path);
    }

    #[test]
    fn a_dent_near_a_corner_reaches_the_three_tiles_there() {
        let near = |x, y| reach(&tile(IVec2::ZERO, IVec2::new(x, y), 0.1).dents);
        assert_eq!(near(30, 30), 0);
        assert_eq!(near(3, 30), 0);
        assert_eq!(near(2, 30), 1 << 3);
        assert_eq!(near(61, 61), 1 << 4 | 1 << 6 | 1 << 7);
        // And the tile there finds this one the other way round.
        for (bit, way) in AROUND.iter().enumerate() {
            assert_eq!(AROUND[7 - bit], -*way);
        }
    }

    #[test]
    fn a_tile_brings_the_rows_of_its_neighbours() {
        let dents = Dents { cell: 0.01, tiles: vec![tile(IVec2::ZERO, IVec2::new(63, 5), -0.25), tile(IVec2::X, IVec2::new(1, 5), 0.5)] };
        let (left, right) = (squares(&dents, IVec2::ZERO), squares(&dents, IVec2::X));
        let read = |of: &[u32], x: i32, y: i32| f64::from((of[(y + 1) as usize * ROW + (x + 1) as usize] as i32) >> 10) / f64::from(1 << 20);
        assert_eq!((read(&left, 63, 5), read(&left, 64, 5), read(&left, 65, 5)), (-0.25, 0.0, 0.5));
        assert_eq!((read(&right, -1, 5), read(&right, 1, 5)), (-0.25, 0.5));
        assert_eq!(left.iter().filter(|it| **it != 0).count(), 2);
    }

    #[test]
    fn a_grid_covers_every_square_once_and_all_the_same_way_around() {
        for level in 0..LEVELS as u32 {
            let many = many(level) as f32;
            let rows = grid(level);
            let place = |it: u32| Vec2::new((it % (many as u32 + 1)) as f32, (it / (many as u32 + 1)) as f32);
            let areas: Vec<f32> = rows.chunks_exact(3).map(|it| (place(it[1]) - place(it[0])).perp_dot(place(it[2]) - place(it[0])) / 2.0).collect();
            assert!(areas.iter().all(|it| *it == 0.5), "level {level}");
            assert_eq!(areas.iter().sum::<f32>(), many * many);
        }
    }

    #[test]
    fn a_clod_is_closed_and_looks_outwards() {
        let clod = clod().unwrap();
        let (points, indices) = (clod.get::<[f32; 3]>("points").unwrap(), clod.get::<u32>("indices").unwrap());
        assert_eq!((points.len(), indices.len()), (42, 240));
        let volume: f32 = indices
            .chunks_exact(3)
            .map(|it| Vec3::from(points[it[0] as usize]).dot(Vec3::from(points[it[1] as usize]).cross(points[it[2] as usize].into())) / 6.0)
            .sum();
        assert!((0.1..0.5).contains(&volume), "{volume}");
        assert!(points.iter().all(|it| Vec3::from(*it).length() < 0.6));
    }

    #[test]
    fn dust_of_one_contact_is_one_plume_and_grains_too_small_to_see_stay_away() {
        let puff = |id: u64| Puff { id, at: Vec3::new((id % 7) as f32 * 0.01, 0.0, 0.1), radius: 0.02, thick: 5.0, gone: 0.1, age: 0.2 };
        let mut frame = Frame::default();
        dust(&mut frame, &[puff(1024), puff(1032), puff(1040), puff(4096)], Vec3::ONE);
        assert_eq!(frame.smoke.iter().map(|it| if let Billow::Plume(balls) = &it.billow { balls.len() } else { 0 }).collect::<Vec<_>>(), [3, 2]);
        frame.smoke.clear();
        dust(&mut frame, &(0..12).map(|it| puff(2048 + it * 8)).collect::<Vec<_>>(), Vec3::ONE);
        assert_eq!(frame.smoke.len(), 2);
        assert_ne!(frame.smoke[0].id, frame.smoke[1].id);
        // Its light is remembered by its number, so not even many plumes of one contact share one.
        frame.smoke.clear();
        dust(&mut frame, &(0..40).map(|it| puff(2048 + it * 8)).chain([puff(4096)]).collect::<Vec<_>>(), Vec3::ONE);
        let ids: std::collections::BTreeSet<u64> = frame.smoke.iter().map(|it| it.id).collect();
        assert_eq!((frame.smoke.len(), ids.len()), (6, 6));
        frame.camera = crate::Camera::looking(Vec3::NEG_Y, Vec3::ZERO, 0.9);
        let grain = |id: u64, size: f32| Grain { id, at: Vec3::ZERO, turn: glam::Quat::IDENTITY, size };
        scatter(&mut frame, &[grain(0, 0.004), grain(8, 0.0001), grain(16, 0.0009)], ShapeId(0), 1080);
        assert_eq!(frame.things.iter().map(|it| it.shadow).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn the_structs_are_as_long_as_the_card_reads_them() {
        assert_eq!((size_of::<Bed>(), size_of::<Patch>(), size_of::<Over>(), size_of::<Slot>()), (136, 120, 112, 16));
    }
}
