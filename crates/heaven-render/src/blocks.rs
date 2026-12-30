//! Everything that never bends, at the level of detail that each place in the picture needs.
//!
//! A mesh is cut into blocks, and each block keeps itself at many levels (see [`pack::Blocks`]). The coarsest level of every
//! block is always on the card. Finer ones come and go with the distance: other threads fetch them, and the picture goes on
//! with what is there. What rays meet is a choice of its own, a little coarser than what is drawn.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
};

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Vec3};
use heaven_asset::{
    blob::Blobs,
    pack::{self, BlockPoint, Cluster, Cut, Group, Rows},
};
use heaven_gpu::{Accel, Buffer, Cmd, Gpu, Maker, Reach, Scale, Small};

use crate::{
    MaterialId, shared,
    wishes::{BLOCKS, MET, SAW},
};

/// What a finer level may miss, in pixels of the finished picture. Lit trims and lamps on far roofs are hardly wider than one.
pub(crate) const PIXELS: f32 = 0.5;
/// Bytes on the card for all blocks and their rays. A view that asks for more gets everything a little coarser.
const ROOM: u64 = 700 << 20;
/// What a triangle takes that rays can hit, measured on an RTX 3080.
const RAY_BYTES: u64 = 36;
/// Rays may miss more. Nobody sees more than their shadow.
const RAY_PIXELS: f32 = 8.0;
/// But never less than this many metres, or everything close would need all of its triangles twice.
const RAY_LEAST: f32 = 0.0015;
/// Below patches of ground that gives way it may miss only this share of that. shaders/choose.slang has the same.
const UNDER: f32 = 0.25;
/// What nobody saw lately may miss so many times more. It gets sharp within a few pictures of being seen.
const UNSEEN: f32 = 4.0;
/// And at most this many times more again when there is no room.
const MOST_UNSEEN: f32 = 12.0;
/// One step coarser for everything, when that is not enough.
const COARSER: f32 = 1.15;
/// So many times at most, and then the card has to have room for it.
const COARSEST: f32 = 16.0;
/// After so many pictures the card has told what one of them saw.
const KNOWN: u64 = 8;
/// So many pictures without trying to be sharper after the card was full.
const WAIT: u32 = 180;
/// What travels to the card in one picture, so that none of them waits.
const BYTES_A_PICTURE: u64 = 16 << 20;
/// Triangles for rays in one picture.
const RAYS_A_PICTURE: u32 = 200_000;
/// So many pictures nobody needed a fine level before it goes.
const PATIENCE: u64 = 240;
/// Bytes that travel in one picture to have less on the card.
const SPARE: i64 = 8 << 20;
/// So little on its way holds up nothing.
const SMALL: u64 = 1 << 20;
/// Bytes that blocks may take over [`ROOM`] while something else travels.
const OVER: u64 = 100 << 20;
/// What may be on its way at once.
const FLYING: u64 = 48 << 20;
const THREADS: usize = 4;
/// Clusters that one group of the card looks at.
const BATCH: u32 = 64;

/// `Block` in shaders/corner.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Head {
    origin: [f32; 3],
    step: f32,
    uv_at: [f32; 2],
    uv_step: [f32; 2],
    points: u64,
    clusters: u64,
    groups: u64,
    refs: u64,
    triangles: u64,
}

/// `Batch` in shaders/choose.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Batch {
    thing: u32,
    first: u32,
    count: u32,
    least: f32,
}

struct Rays {
    cut: usize,
    indices: Buffer,
    accel: Accel,
    /// The panes in it, by themselves.
    panes: Option<Accel>,
}

#[derive(Default)]
struct Standing {
    /// The level that is on the card.
    level: usize,
    shape: Option<Buffer>,
    rays: Option<Rays>,
    /// What this picture asks for, the finest of all who show it.
    level_wanted: usize,
    cut_wanted: usize,
    /// The same when everything were one step sharper.
    finer: (usize, usize),
    /// The same if somebody looked straight at it from here. Nothing out of sight gets coarser than this only because nobody looks.
    straight: (usize, usize),
    asked: u64,
    /// The last picture that needed all there is.
    needed: u64,
    /// The last picture in which a straight look would have needed all there is.
    fits: u64,
    /// Its rays got coarser by themselves. Before that its shape could not go at all, so now it goes no further than a straight look
    /// has it, however full the card is.
    eased: bool,
    /// The last picture that it was in, or 0.
    seen: u64,
    /// The last picture in which a ray met it, or 0. Until it is forgotten, its shadow or its mirror image may be in view.
    met: u64,
    shape_travels: bool,
    rays_travel: bool,
}

pub(crate) struct Mesh {
    file: Arc<Blobs>,
    pub about: Arc<pack::Blocks>,
    /// Its first place in the wishes.
    first: usize,
    standing: Vec<Standing>,
    /// Whether rays may meet each part, and need not ask for holes. As the first who wore it.
    solid: Vec<Option<bool>>,
    /// Which parts are glass. Light never asks for those, but rain does.
    panes: Vec<bool>,
    /// Nobody stands it any more, and its place is free for another one with as many blocks.
    gone: bool,
}

/// What a thread has to fetch, by the numbers of the level or the cut.
#[derive(Clone, Copy)]
enum What {
    Shape(usize),
    Rays(usize),
}

#[derive(Clone, Copy)]
struct Order {
    mesh: usize,
    block: usize,
    what: What,
    /// Bytes that travel.
    size: u64,
    /// [`Blocks::coarse`] when it was sent for.
    coarse: f32,
}

struct Parcel {
    order: Order,
    staging: Buffer,
    target: Buffer,
}

type Fetch = (Arc<Blobs>, Arc<pack::Blocks>, Order);

pub(crate) struct Blocks {
    pub meshes: Vec<Mesh>,
    ask: Sender<Fetch>,
    come: Receiver<Result<Parcel, (Order, anyhow::Error)>>,
    travelling: usize,
    /// Bytes on their way.
    flying: u64,
    waiting: VecDeque<Parcel>,
    scale: Option<Scale>,
    free: Vec<u32>,
    /// Structures that can become smaller: where the answer is, whose they are, whether it is panes, and the picture that asked.
    heavy: VecDeque<(u32, usize, usize, bool, u64)>,
    /// Shared scratch for building ray structures while blocks arrive. Dropped once everything is in place.
    scratch: Option<Buffer>,
    /// Counts how often things arrived.
    clock: u64,
    /// 1, or more when there is no room for everything that could be seen.
    pub coarse: f32,
    /// Pictures to wait before asking for more, because somebody else has the card.
    full: u32,
    /// The same for what nobody sees, which pays first: it gets coarser, and counts as seen for a shorter while.
    unseen: f32,
    /// The card had no room for something, so all of it has to be asked again, now a little coarser.
    pub short: bool,
}

fn sizes(rows: &Rows) -> [u64; 5] {
    [u64::from(rows.points) * 20, u64::from(rows.clusters) * 32, u64::from(rows.groups) * 20, u64::from(rows.refs) * 2, u64::from(rows.triangles) * 4]
}

/// Where each array begins behind the head.
fn layout(rows: &Rows) -> ([u64; 5], u64) {
    let mut at = size_of::<Head>() as u64;
    let begins = sizes(rows).map(|size| {
        let here = at.next_multiple_of(16);
        at = here + size;
        here
    });
    (begins, at)
}

fn point(block: &pack::Block, it: &BlockPoint) -> Vec3 {
    let at = u64::from(it.at[0]) | u64::from(it.at[1]) << 32;
    Vec3::from(block.origin) + Vec3::new((at & 0x1fffff) as f32, (at >> 21 & 0x1fffff) as f32, (at >> 42 & 0x1fffff) as f32) * block.step
}

/// Fetch something into memory that travels. This runs beside the pictures.
fn fill(maker: &Maker, file: &Blobs, about: &pack::Blocks, order: Order) -> Result<Parcel> {
    let block = &about.blocks[order.block];
    let first = block.first;
    let part = |all: usize, first: u32| first as usize..first as usize + all;
    let mut staging = maker.buffer("on its way", order.size, Reach::Travel)?;
    let target = match order.what {
        What::Shape(level) => {
            let target = maker.buffer("block", order.size, Reach::Card)?;
            let rows = &block.levels[level].rows;
            let (at, _) = layout(rows);
            let there = at.map(|it| target.address + it);
            let head = Head {
                origin: block.origin,
                step: block.step,
                uv_at: block.uv_at,
                uv_step: block.uv_step,
                points: there[0],
                clusters: there[1],
                groups: there[2],
                refs: there[3],
                triangles: there[4],
            };
            staging.write(0, &[head]);
            staging.write(at[0] as usize, &file.rows::<BlockPoint>("points", part(rows.points as usize, first.points))?);
            staging.write(at[1] as usize, &file.rows::<Cluster>("clusters", part(rows.clusters as usize, first.clusters))?);
            staging.write(at[2] as usize, &file.rows::<Group>("groups", part(rows.groups as usize, first.groups))?);
            staging.write(at[3] as usize, &file.rows::<u16>("refs", part(rows.refs as usize, first.refs))?);
            staging.write(at[4] as usize, &file.rows::<[u8; 4]>("triangles", part(rows.triangles as usize, first.triangles))?);
            target
        }
        What::Rays(cut) => {
            let (points, at) = corners(block, cut);
            let from = &file.rows::<BlockPoint>("points", part(points as usize, first.points))?;
            staging.write(0, &from.iter().map(|it| point(block, it)).collect::<Vec<_>>());
            let (low, count) = span(&block.cuts[cut]);
            staging.write(at as usize, &file.rows::<u16>("rays", part(count as usize, first.rays + low))?);
            maker.buffer("rays of a block", order.size - at, Reach::Card)?
        }
    };
    Ok(Parcel { order, staging, target })
}

/// How many points a cut uses, and where its triangles begin behind them.
fn corners(block: &pack::Block, cut: usize) -> (u32, u64) {
    let points = block.levels[block.cuts[cut].level as usize].rows.points;
    (points, u64::from(points) * 12)
}

/// The rows of a cut lie behind each other.
fn span(cut: &Cut) -> (u32, u32) {
    (cut.parts.first().map_or(0, |it| it[0]), cut.parts.iter().map(|it| it[1]).sum())
}

/// How the eye sees a thing: where it is in the space of the thing, and how much larger the thing is than it was made.
#[derive(Clone, Copy)]
pub(crate) struct Eye {
    pub at: Vec3,
    /// Radians that a pixel is wide.
    pub pixel: f32,
}

pub(crate) fn stretch(place: &Affine3A) -> f32 {
    let m = place.matrix3;
    m.x_axis.length_squared().max(m.y_axis.length_squared()).max(m.z_axis.length_squared()).sqrt()
}

impl Blocks {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (ask, asked) = channel::<Fetch>();
        let (done, come) = channel();
        let asked = Arc::new(Mutex::new(asked));
        for _ in 0..THREADS {
            let (asked, done, maker) = (asked.clone(), done.clone(), gpu.maker());
            std::thread::Builder::new().name("blocks".into()).spawn(move || {
                loop {
                    let next = asked.lock().map(|it| it.recv());
                    let Ok(Ok((file, about, order))) = next else { return };
                    if done.send(fill(&maker, &file, &about, order).map_err(|error| (order, error))).is_err() {
                        return;
                    }
                }
            })?;
        }
        Ok(Self {
            meshes: Vec::new(),
            ask,
            come,
            travelling: 0,
            flying: 0,
            waiting: VecDeque::new(),
            free: Vec::new(),
            scale: None,
            heavy: VecDeque::new(),
            scratch: None,
            clock: 0,
            coarse: 1.0,
            full: 0,
            unseen: 1.0,
            short: false,
        })
    }

    pub fn add(&mut self, file: Blobs, solid: Vec<Option<bool>>, panes: Vec<bool>) -> Result<usize> {
        ensure!(file.kind() == "blocks", "these are no blocks");
        let about: pack::Blocks = file.header()?;
        ensure!(solid.len() == about.parts.len(), "it has {} parts and got {} materials", about.parts.len(), solid.len());
        let standing: Vec<_> = about.blocks.iter().map(|_| Standing::default()).collect();
        // Not while something for the old one is still on its way, because that would arrive here.
        let free = |it: &Mesh| it.gone && it.standing.len() == standing.len() && !it.standing.iter().any(|it| it.shape_travels || it.rays_travel);
        if let Some(index) = self.meshes.iter().position(free) {
            let first = self.meshes[index].first;
            self.meshes[index] = Mesh { file: Arc::new(file), about: Arc::new(about), first, standing, solid, panes, gone: false };
            return Ok(index);
        }
        let first = self.meshes.last().map_or(0, |it| it.first + it.standing.len());
        self.meshes.push(Mesh { file: Arc::new(file), about: Arc::new(about), first, standing, solid, panes, gone: false });
        Ok(self.meshes.len() - 1)
    }

    /// Give back what a mesh has on the card, because a newer one comes in its place.
    pub fn let_go(&mut self, mesh: usize) {
        let mesh = &mut self.meshes[mesh];
        mesh.gone = true;
        for it in &mut mesh.standing {
            *it = Standing { shape_travels: it.shape_travels, rays_travel: it.rays_travel, ..Default::default() };
        }
    }

    /// After a cut nobody saw anything yet.
    pub fn blind(&mut self) {
        self.meshes.iter_mut().flat_map(|it| &mut it.standing).for_each(|it| (it.seen, it.met) = (0, 0));
    }

    /// After a cut nobody looks back to where he was, so what is finer than anybody needs here may go at once.
    pub fn forget_the_last(&mut self) {
        self.meshes.iter_mut().flat_map(|it| &mut it.standing).for_each(|it| it.fits = 0);
    }

    /// Take in which blocks a picture saw.
    pub fn saw(&mut self, number: u64, wishes: &[u32]) {
        for mesh in &mut self.meshes {
            for (it, wish) in mesh.standing.iter_mut().zip(wishes.iter().skip(mesh.first)) {
                if *wish & SAW != 0 {
                    it.seen = number;
                }
                if *wish & MET != 0 {
                    it.met = number;
                }
            }
        }
    }

    /// Note what a thing needs from here. Says whether something of it is not there at all. `under` says whether patches of ground that gives
    /// way lie over a box of it. Those are laid on what rays meet, so there it has to be as fine as the eye can tell, for rays as well.
    pub fn want(&mut self, mesh: usize, place: &Affine3A, eye: &Eye, number: u64, under: impl Fn(Vec3, Vec3) -> bool) -> bool {
        let mesh = &mut self.meshes[mesh];
        let scale = stretch(place).max(1e-9);
        let at = place.inverse().transform_point3(eye.at);
        let mut missing = false;
        let pixel = eye.pixel * self.coarse;
        // The view from before pays first: the less room there is, the sooner it counts as not seen. What is seen now is known
        // only a few pictures later.
        let patience = ((PATIENCE as f32 / (self.unseen * self.unseen)) as u64).max(KNOWN);
        for (index, (block, standing)) in mesh.about.blocks.iter().zip(&mut mesh.standing).enumerate() {
            let far = at.distance(at.clamp(block.min.into(), block.max.into()));
            let under = under(block.min.into(), block.max.into());
            let seen = under || mesh.first + index >= BLOCKS || standing.seen != 0 && standing.seen + patience > number;
            let wants = |pixel: f32, seen: bool| {
                if under {
                    let least = far * pixel * PIXELS * UNDER;
                    return (level_at(block, least), block.cuts.iter().rposition(|it| it.error <= least).unwrap_or(0));
                }
                let least = (far * pixel * if seen { RAY_PIXELS } else { RAY_PIXELS * UNSEEN * self.unseen }).max(RAY_LEAST / scale);
                (
                    level_at(block, far * pixel * if seen { PIXELS } else { PIXELS * UNSEEN * self.unseen }),
                    block.cuts.iter().rposition(|it| it.error <= least).unwrap_or(0),
                )
            };
            let (level, cut) = wants(pixel, seen);
            let finer = if self.coarse > 1.0 { wants(pixel / COARSER, seen) } else { (level, cut) };
            let straight = if seen { (level, cut) } else { wants(pixel, true) };
            if standing.asked != number {
                standing.asked = number;
                (standing.level_wanted, standing.cut_wanted, standing.finer, standing.straight) = (level, cut, finer, straight);
            } else {
                standing.level_wanted = standing.level_wanted.min(level);
                standing.cut_wanted = standing.cut_wanted.min(cut);
                standing.finer = (standing.finer.0.min(finer.0), standing.finer.1.min(finer.1));
                standing.straight = (standing.straight.0.min(straight.0), standing.straight.1.min(straight.1));
            }
            missing |= standing.shape.is_none() || standing.rays.is_none();
        }
        missing
    }

    /// Begin again with what this picture wants.
    pub fn forget(&mut self, number: u64) {
        for it in self.meshes.iter_mut().flat_map(|it| &mut it.standing).filter(|it| it.asked == number) {
            it.asked = 0;
        }
    }

    /// Whether everything that [`Blocks::want`] noted has room. Otherwise it has to be asked again, now a little coarser.
    pub fn fits(&mut self, number: u64) -> bool {
        let (mut sum, mut finer) = (0, 0);
        for mesh in &self.meshes {
            for (block, it) in mesh.about.blocks.iter().zip(&mesh.standing).filter(|(_, it)| it.asked == number) {
                let bytes = |level: usize, cut: usize| {
                    layout(&block.levels[level.min(block.cuts[cut].level as usize)].rows).1 + u64::from(span(&block.cuts[cut]).1 / 3) * RAY_BYTES
                };
                sum += bytes(it.level_wanted, it.cut_wanted);
                finer += bytes(it.finer.0, it.finer.1);
            }
        }
        if sum > ROOM && self.unseen < MOST_UNSEEN {
            self.unseen *= 1.3;
            return false;
        }
        if sum > ROOM && self.coarse < COARSEST {
            self.coarse *= COARSER;
            return false;
        }
        // What is seen gets sharp again as soon as that has room, one step in each picture. It cannot go to and fro, because the
        // step was tried. Only when the card itself was full it waits, or every picture would ask for what is not there.
        self.full = self.full.saturating_sub(1);
        if self.coarse > 1.0 {
            if finer <= ROOM && self.full == 0 {
                self.coarse = (self.coarse / COARSER).max(1.0);
            }
        } else if sum < ROOM * 3 / 4 {
            self.unseen = (self.unseen * 0.99).max(1.0);
        }
        true
    }

    /// Send for what [`Blocks::want`] noted. Says whether there is more than may travel at once.
    pub fn fetch(&mut self, number: u64, patient: bool) -> Result<bool> {
        let [shapes, rays, _] = self.weight();
        // Fine levels stay for a while, because somebody may look back. Not when the room is needed.
        let patience = if shapes + rays > ROOM { 0 } else { PATIENCE };
        // Less on the card is never in a hurry. It waits until what somebody looks at has come, or a quick turn shows houses that still
        // wait for it, unless there is far too much.
        let calm = !patient && (self.waiting.is_empty() && self.flying < SMALL || shapes + rays > ROOM + OVER);
        // As coarse as anything gets and still no room. Asking on would never end, and a cut waits for whatever was asked.
        let given_up = self.coarse >= COARSEST && self.full > 0;
        let mut spare = SPARE;
        for (index, mesh) in self.meshes.iter_mut().enumerate() {
            for (which, (block, standing)) in mesh.about.blocks.iter().zip(&mut mesh.standing).enumerate() {
                if standing.asked != number {
                    continue;
                }
                if self.flying > FLYING {
                    return Ok(true);
                }
                // Rays use the points of the shape.
                let level = standing.level_wanted.min(block.cuts[standing.cut_wanted].level as usize);
                let cut = standing.rays.as_ref().map(|it| it.cut);
                if level <= standing.level && cut.is_none_or(|it| standing.cut_wanted <= it) {
                    standing.needed = number;
                }
                let stale = standing.needed + patience < number;
                let finer = standing.shape.is_none() || level < standing.level && !given_up;
                let forgotten = calm
                    && spare > 0
                    && !standing.eased
                    && level > standing.level
                    && stale
                    && standing.rays.as_ref().is_none_or(|it| block.cuts[it.cut].level as usize >= level);
                // Only together with the shape. While there is room the shadow of what nobody asks for right now stays as it is, or it
                // jumps on a wall that somebody still looks at.
                let unmet = standing.met == 0 || standing.met + PATIENCE < number;
                let rays_forgotten = cut.is_some_and(|it| standing.cut_wanted > it) && forgotten && (unmet || self.full > 0);
                let mut shape = (finer || forgotten).then_some(level);
                if forgotten && !standing.shape_travels {
                    spare -= layout(&block.levels[level].rows).1 as i64;
                }
                let mut rays = (cut.is_none_or(|it| standing.cut_wanted < it && !given_up) || rays_forgotten).then_some(standing.cut_wanted);
                // That alone would keep nearly everything for ever, because rays use the points of the shape, and those stay for the
                // rays. So what no ray in the picture met for a while, neither for a shadow nor in a mirror, goes to coarser rays first.
                let straight_cut = standing.straight.1;
                let straight = standing.straight.0.min(block.cuts[straight_cut].level as usize);
                if straight <= standing.level && cut.is_none_or(|it| straight_cut <= it) {
                    standing.fits = number;
                }
                if calm
                    && spare > 0
                    && shape.is_none()
                    && rays.is_none()
                    && !standing.shape_travels
                    && !standing.rays_travel
                    && (standing.fits == 0 || standing.fits + PATIENCE < number)
                {
                    if straight > standing.level && cut.is_none_or(|it| block.cuts[it].level as usize >= straight) {
                        shape = Some(straight);
                        spare -= layout(&block.levels[straight].rows).1 as i64;
                    } else if unmet && cut.is_some_and(|it| straight_cut > it) {
                        rays = Some(straight_cut);
                        standing.eased = true;
                        spare -= corners(block, straight_cut).1 as i64;
                    }
                }
                if let Some(level) = shape.filter(|_| !standing.shape_travels) {
                    let order = Order { mesh: index, block: which, what: What::Shape(level), size: layout(&block.levels[level].rows).1, coarse: self.coarse };
                    standing.shape_travels = true;
                    self.travelling += 1;
                    self.flying += order.size;
                    self.ask.send((mesh.file.clone(), mesh.about.clone(), order)).ok().context("nobody fetches blocks any more")?;
                }
                if let Some(next) = rays.filter(|_| !standing.rays_travel) {
                    standing.eased &= cut.is_some_and(|it| next > it);
                    let cut = next;
                    let order = Order {
                        mesh: index,
                        block: which,
                        what: What::Rays(cut),
                        size: corners(block, cut).1 + u64::from(span(&block.cuts[cut]).1) * 2,
                        coarse: self.coarse,
                    };
                    standing.rays_travel = true;
                    self.travelling += 1;
                    self.flying += order.size;
                    self.ask.send((mesh.file.clone(), mesh.about.clone(), order)).ok().context("nobody fetches blocks any more")?;
                }
            }
        }
        Ok(false)
    }

    /// One that a thread is done with. Somebody else has the card too, so when there is no room we do with less, as long as less
    /// is possible.
    fn take(&mut self, parcel: Result<Parcel, (Order, anyhow::Error)>) -> Result<()> {
        self.travelling -= 1;
        match parcel {
            Ok(parcel) => self.waiting.push_back(parcel),
            Err((order, error)) => {
                self.flying -= order.size;
                self.crowded(order, error)?;
            }
        }
        Ok(())
    }

    /// There was no room for this one. The rest gets coarser, and it is asked for again.
    fn crowded(&mut self, order: Order, error: anyhow::Error) -> Result<()> {
        let standing = &mut self.meshes[order.mesh].standing[order.block];
        match order.what {
            What::Shape(_) => standing.shape_travels = false,
            What::Rays(_) => standing.rays_travel = false,
        }
        self.full = WAIT;
        if self.coarse >= COARSEST {
            // As coarse as anything gets. Whatever stands there has to do, and without that there is no picture.
            return if standing.shape.is_some() && standing.rays.is_some() { Ok(()) } else { Err(error) };
        }
        // Many are on their way at once, and all that were sent for together say the same thing.
        if order.coarse >= self.coarse {
            self.coarse = (self.coarse * 1.5).min(COARSEST);
        }
        self.short = true;
        Ok(())
    }

    /// Take in what the threads fetched. `patient` waits for everything that is on its way.
    pub fn arrive(&mut self, cmd: &mut Cmd, number: u64, patient: bool) -> Result<bool> {
        self.clock += 1;
        let clock = self.clock;
        if patient && self.waiting.is_empty() && self.travelling > 0 {
            let parcel = self.come.recv()?;
            self.take(parcel)?;
        }
        while let Ok(parcel) = self.come.try_recv() {
            self.take(parcel)?;
        }
        let (mut bytes, mut triangles) = if patient { (32 << 20, 600_000) } else { (BYTES_A_PICTURE, RAYS_A_PICTURE) };
        let mut built = Vec::new();
        let mut later = VecDeque::new();
        while let Some(parcel) = self.waiting.pop_front() {
            let Order { mesh: whose, block: which, what, size, .. } = parcel.order;
            let mesh = &mut self.meshes[whose];
            let block = &mesh.about.blocks[which];
            let standing = &mut mesh.standing[which];
            if mesh.gone {
                self.flying -= size;
                match what {
                    What::Shape(_) => standing.shape_travels = false,
                    What::Rays(_) => standing.rays_travel = false,
                }
                continue;
            }
            // A structure for rays whose points are not there yet waits for them.
            if let What::Rays(cut) = what
                && (standing.shape.is_none() || standing.level > block.cuts[cut].level as usize)
            {
                if standing.shape_travels {
                    later.push_back(parcel);
                } else {
                    // Nobody wants that much any more.
                    self.flying -= size;
                    standing.rays_travel = false;
                }
                continue;
            }
            // Somebody looked at it while a coarser shape was on its way, and the rays that came since use points which that one does not
            // have. They would read what lies behind it, and the card may never end such a picture.
            if let What::Shape(level) = what
                && standing.rays.as_ref().is_some_and(|it| level > block.cuts[it.cut].level as usize)
            {
                self.flying -= size;
                standing.shape_travels = false;
                continue;
            }
            bytes = bytes.saturating_sub(size);
            self.flying -= size;
            let Parcel { staging, target, order } = parcel;
            match what {
                What::Shape(level) => {
                    cmd.copy(&staging, 0, &target, 0, size);
                    standing.shape = Some(target);
                    standing.level = level;
                    standing.needed = number;
                    standing.shape_travels = false;
                }
                What::Rays(cut) => {
                    let (points, at) = corners(block, cut);
                    cmd.copy(&staging, at, &target, 0, size - at);
                    let (first, count) = span(&block.cuts[cut]);
                    let parts: Vec<_> = block.cuts[cut]
                        .parts
                        .iter()
                        .zip(&block.parts)
                        .map(|(it, part)| {
                            let solid = mesh.solid[*part as usize];
                            ([it[0] - first, if solid.is_some() { it[1] } else { 0 }], solid.unwrap_or(true))
                        })
                        .collect();
                    if !built.is_empty() {
                        cmd.after();
                    }
                    let accel = cmd.accel_small_with(
                        &Small { points: staging.address, point_count: points, indices: staging.address + at, parts: &parts },
                        &mut self.scratch,
                    );
                    let glass: Vec<_> = block.cuts[cut]
                        .parts
                        .iter()
                        .zip(&block.parts)
                        .map(|(it, part)| ([it[0] - first, if mesh.panes[*part as usize] { it[1] } else { 0 }], true))
                        .collect();
                    let made = accel.and_then(|accel| {
                        let panes = if glass.iter().any(|it| it.0[1] > 0) {
                            cmd.after();
                            Some(cmd.accel_small_with(
                                &Small { points: staging.address, point_count: points, indices: staging.address + at, parts: &glass },
                                &mut self.scratch,
                            )?)
                        } else {
                            None
                        };
                        Ok((accel, panes))
                    });
                    let (accel, panes) = match made {
                        Ok(made) => made,
                        // What stands there goes on.
                        Err(error) => {
                            self.crowded(order, error)?;
                            break;
                        }
                    };
                    standing.rays = Some(Rays { cut, indices: target, accel, panes });
                    standing.rays_travel = false;
                    built.push((whose, which));
                    triangles = triangles.saturating_sub(count / 3);
                }
            }
            if bytes == 0 || triangles == 0 {
                break;
            }
        }
        self.waiting.extend(later);
        if self.scale.is_none() && !built.is_empty() {
            let scale = cmd.gpu.scale(4096)?;
            self.free.extend(0..scale.places);
            self.scale = Some(scale);
        }
        // What was built the last time can now go into less memory.
        while let Some((place, mesh, block, is_panes, asked)) = self.heavy.front().copied().filter(|it| it.4 + 3 < clock || patient) {
            let Some(size) = self.scale.as_ref().expect("pending queries").read(cmd.gpu, place).filter(|_| asked < clock) else { break };
            self.heavy.pop_front();
            self.free.push(place);
            let rays = &mut self.meshes[mesh].standing[block].rays;
            if let Some(rays) = rays
                && !built.contains(&(mesh, block))
            {
                if is_panes {
                    if let Some(panes) = &mut rays.panes
                        && size < panes.bytes()
                    {
                        // Without room for the smaller one it stays as large as it was.
                        if let Ok(small) = cmd.shrink(panes, size) {
                            *panes = small;
                        }
                    }
                } else if size < rays.accel.bytes()
                    && let Ok(small) = cmd.shrink(&rays.accel, size)
                {
                    rays.accel = small;
                }
            }
        }
        if !built.is_empty() {
            cmd.after();
            for (mesh, block) in built {
                self.heavy.retain(|it| {
                    let same = (it.1, it.2) == (mesh, block);
                    if same {
                        self.free.push(it.0)
                    }
                    !same
                });
                let Some(rays) = &self.meshes[mesh].standing[block].rays else { continue };
                if let Some(place) = self.free.pop() {
                    cmd.weigh(&rays.accel, self.scale.as_ref().expect("available query"), place);
                    self.heavy.push_back((place, mesh, block, false, clock));
                }
                if let Some(panes) = &rays.panes
                    && let Some(place) = self.free.pop()
                {
                    cmd.weigh(panes, self.scale.as_ref().expect("available query"), place);
                    self.heavy.push_back((place, mesh, block, true, clock));
                }
            }
        }
        let more = self.travelling > 0 || !self.waiting.is_empty();
        if !more {
            self.scratch = None;
        }
        Ok(more)
    }

    pub fn has_heavy(&self) -> bool {
        !self.heavy.is_empty()
    }

    pub fn is_busy(&self) -> bool {
        self.travelling > 0 || !self.waiting.is_empty()
    }

    /// Tell `each` about every block of a thing: how it goes to the card, its parts, what rays meet and the panes by themselves, and what may be drawn.
    /// `under` has the beds that lie over each block, or nothing when there are none.
    #[allow(clippy::too_many_arguments)]
    pub fn stand(
        &self,
        mesh: usize,
        place: &Affine3A,
        like: &shared::Thing,
        materials: &[MaterialId],
        under: &[u32],
        kind: impl Fn(MaterialId) -> u32,
        mut each: impl FnMut(shared::Thing, Vec<shared::Part>, [u64; 2], (Vec3, Vec3), &dyn Fn(&Eye) -> (u32, f32)),
    ) {
        let mesh = &self.meshes[mesh];
        let scale = stretch(place);
        let inverse = place.inverse();
        for (index, (block, standing)) in mesh.about.blocks.iter().zip(&mesh.standing).enumerate() {
            let (Some(shape), Some(rays)) = (&standing.shape, &standing.rays) else { continue };
            let cut = &block.cuts[rays.cut];
            debug_assert!(standing.level <= cut.level as usize, "rays of a block use points that are not there");
            let first = span(cut).0;
            let mut it =
                shared::Thing { block: shape.address, indices: rays.indices.address, loose: cut.error * scale, which: (mesh.first + index) as u32, ..*like };
            let parts = block
                .parts
                .iter()
                .zip(&cut.parts)
                .map(|(part, row)| {
                    let id = materials[*part as usize];
                    it.flags |= kind(id);
                    shared::Part { first: row[0] - first, material: id.0, rays: 0, previous: 0 }
                })
                .collect();
            let (min, max) = (Vec3::from(block.min), Vec3::from(block.max));
            let mut finer = 1.0;
            if let Some(beds) = under.get(index).filter(|it| **it != 0) {
                it.flags |= shared::UNDER | shared::HOLES;
                it.beds = *beds;
                finer = UNDER;
            }
            // The clusters that an eye sees, and by how much they may be off.
            let clusters = |eye: &Eye| {
                let at = inverse.transform_point3(eye.at);
                let far = at.distance(at.clamp(min, max));
                let level = level_at(block, far * eye.pixel * self.coarse * PIXELS * finer).max(standing.level);
                (block.levels[level].rows.clusters, block.levels[level].error)
            };
            each(it, parts, [rays.accel.address, rays.panes.as_ref().map_or(0, |it| it.address)], (min, max), &clusters);
        }
    }

    /// How many live block meshes exist, how many blocks have buffers on the card, and how many of those were not seen recently.
    pub fn counts(&self, number: u64) -> (usize, usize, usize) {
        let (mut meshes, mut resident, mut unseen) = (0, 0, 0);
        for mesh in &self.meshes {
            if !mesh.gone {
                meshes += 1;
            }
            for it in &mesh.standing {
                if it.shape.is_some() || it.rays.is_some() {
                    resident += 1;
                    if it.seen == 0 || it.seen + PATIENCE <= number {
                        unseen += 1;
                    }
                }
            }
        }
        (meshes, resident, unseen)
    }

    /// How much of it is on the card: bytes of shapes, bytes for rays, and triangles that rays meet.
    pub fn weight(&self) -> [u64; 3] {
        let mut out = [0; 3];
        for mesh in &self.meshes {
            for (block, it) in mesh.about.blocks.iter().zip(&mesh.standing) {
                out[0] += it.shape.as_ref().map_or(0, |it| it.size);
                if let Some(rays) = &it.rays {
                    out[1] += rays.indices.size + rays.accel.bytes() + rays.panes.as_ref().map_or(0, Accel::bytes);
                    out[2] += u64::from(span(&block.cuts[rays.cut]).1 / 3);
                }
            }
        }
        out
    }
}

/// The coarsest level that misses no more than `least` metres.
fn level_at(block: &pack::Block, least: f32) -> usize {
    block.levels.iter().rposition(|it| it.error <= least).unwrap_or(0)
}

/// So many clusters of one thing, in groups for the card.
pub(crate) fn batches(thing: u32, (count, least): (u32, f32), out: &mut Vec<Batch>) {
    out.extend((0..count).step_by(BATCH as usize).map(|first| Batch { thing, first, count: (count - first).min(BATCH), least }));
}
