//! Smoke, steam and breath. Each one is a volume: where it hangs comes with the [`Frame`], and only the light in it is remembered,
//! in the world. It is drawn over the settled picture, so it leaves no trail and does not boil. Nothing of this is loaded or
//! done as long as nobody asks for smoke. shaders/smoke.slang holds the same structs.

use std::{collections::HashMap, sync::Arc};

use anyhow::Result;
use ash::vk;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use heaven_gpu::{Cmd, Compute, Gpu, Image, ImageKind, Mips, Shaders};

use crate::{Frame, shared};

/// Balls in a plume at most.
pub const NODES: usize = 8;
/// So many in one picture. The furthest ones stay away.
pub const MOST: usize = 64;
const BEAMS: usize = 8;
const CASTS: usize = 8;
/// Further away than this nobody sees its shadow, in metres.
const THROWN: f32 = 22.0;
/// Pixels of the halved picture along a side of a tile.
const TILE: u32 = 16;
/// Rays along each side of a beam.
const BEAM: u32 = 64;
const CLOUDS: u32 = 64;
/// The picture of light: 128 small boxes for plumes, and above them 16 large ones for rooms.
const ATLAS: [u32; 3] = [256, 192, 24];
const SMALL: ([u32; 3], usize) = ([16, 16, 24], 128);
const LARGE: ([u32; 3], usize) = ([32, 32, 24], 16);
/// Answers for each spot of smoke that was not there in the last picture.
const FIRST: u32 = 12;

/// A ball of a plume, with the air that left its source at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ball {
    pub at: Vec3,
    pub radius: f32,
    /// How much light it takes away in a metre.
    pub thick: f32,
    /// Seconds since it left.
    pub gone: f32,
    /// Which share of its life is over.
    pub age: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Billow {
    /// From the source to where nothing is left, [`NODES`] at most.
    Plume(Vec<Ball>),
    /// A box full of it that fades at its sides. `yaw` turns it around Z, and `drift` is how far its billows went.
    Room { middle: Vec3, half: Vec3, yaw: f32, edge: f32, thick: f32, drift: Vec3 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Smoke {
    /// The same number for the same smoke in every picture. Its light is remembered by it.
    pub id: u64,
    pub billow: Billow,
    pub color: Vec3,
    /// How much more light goes on than comes back, from 0 to 1.
    pub forward: f32,
    /// Metres of the largest billows in a room, and how many fit in the width of a plume.
    pub grain: f32,
    /// From an even veil to loose rags, 0 to 1.
    pub torn: f32,
    pub turns: f32,
    /// How fast its pattern leaves the source, in patterns a second, and how many of them left by now, without whole rounds of 100.
    pub quick: f32,
    pub phase: f32,
    pub seed: f32,
    /// How much of the lamps around it and of a beam is seen in it. 1 is what they give.
    pub lamps: f32,
    pub beams: f32,
    /// It is thick enough to take light away from what stands behind it.
    pub casts: bool,
    /// Only for a room: metres around the eye in which the air is clear. 0 fills all of it.
    pub near: f32,
}

impl Smoke {
    /// Everything it can touch.
    fn bounds(&self) -> (Vec3, Vec3) {
        match &self.billow {
            Billow::Plume(balls) => balls
                .iter()
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(it.at - it.radius * 1.35), high.max(it.at + it.radius * 1.35))),
            Billow::Room { middle, half, yaw, .. } => {
                let (s, c) = yaw.sin_cos();
                let wide = Vec3::new(half.x * c.abs() + half.y * s.abs(), half.x * s.abs() + half.y * c.abs(), half.z);
                (middle - wide, middle + wide)
            }
        }
    }

    fn is_sound(&self) -> bool {
        let (low, high) = self.bounds();
        let numbers = match &self.billow {
            Billow::Plume(balls) => {
                (2..=NODES).contains(&balls.len()) && balls.iter().all(|it| it.radius > 1e-4 && it.thick.is_finite() && it.gone.is_finite())
            }
            Billow::Room { half, edge, thick, drift, .. } => half.min_element() > 0.0 && *edge > 0.0 && thick.is_finite() && drift.is_finite(),
        };
        numbers
            && low.is_finite()
            && high.is_finite()
            && self.color.is_finite()
            && [self.forward, self.grain, self.torn, self.turns, self.quick, self.phase, self.seed, self.lamps, self.beams].iter().all(|it| it.is_finite())
            && self.grain > 1e-3
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Plume {
    low: [f32; 3],
    flags: u32,
    high: [f32; 3],
    count: u32,
    balls: [[f32; 4]; NODES],
    lives: [[f32; 4]; NODES],
    color: [f32; 3],
    forward: f32,
    light_low: [f32; 3],
    grain: f32,
    light_size: [f32; 3],
    torn: f32,
    light_at: [f32; 3],
    turns: f32,
    light_cells: [f32; 3],
    seed: f32,
    middle: [f32; 3],
    thick: f32,
    half: [f32; 3],
    edge: f32,
    turned: [f32; 2],
    drift: [f32; 3],
    quick: f32,
    lamps: f32,
    beams: f32,
    phase: f32,
    near: f32,
    old_low: [f32; 3],
    old_size: [f32; 3],
    old_at: [f32; 3],
}

const ROOM: u32 = 1;
const THROWS: u32 = 2;
const MOVED: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Table {
    plumes: u64,
    tiles: u64,
    beams: u64,
    count: u32,
    beam_count: u32,
    tile_count: [u32; 2],
    noise: u32,
    light: u32,
    light_out: u32,
    way: u32,
    way_out: u32,
    reach: u32,
    reach_out: u32,
    near: u32,
    near_out: u32,
    far: u32,
    far_out: u32,
    depth: u32,
    depth_out: u32,
    size: [u32; 2],
    casts: [u32; CASTS],
    cast_count: u32,
}

struct Passes {
    beams: Arc<Compute>,
    light: Arc<Compute>,
    march: Arc<Compute>,
    lay: Arc<Compute>,
}

struct Pictures {
    /// Light, and where it comes from.
    light: Image,
    way: Image,
    reach: Image,
}

pub(crate) struct Half {
    size: [u32; 2],
    near: Image,
    far: Image,
    depth: Image,
}

impl Half {
    /// Image kinds for the transient half-resolution smoke intermediates, which can alias with earlier frame images.
    pub fn transient_kinds(full: [u32; 2]) -> [(&'static str, ImageKind); 3] {
        use vk::Format as F;
        let [w, h] = full.map(|it| it.div_ceil(2));
        [
            ("smoke before what is near", ImageKind::work(F::R16G16B16A16_SFLOAT, w, h)),
            ("smoke before what is far", ImageKind::work(F::R16G16B16A16_SFLOAT, w, h)),
            ("ends of smoke", ImageKind::work(F::R32G32_SFLOAT, w, h)),
        ]
    }

    pub fn from_aliased(full: [u32; 2], [near, far, depth]: [Image; 3]) -> Self {
        Self { size: full.map(|it| it.div_ceil(2)), near, far, depth }
    }
}

/// The box in which the light of one smoke is remembered.
struct Memory {
    slot: usize,
    large: bool,
    low: Vec3,
    high: Vec3,
    last: u64,
}

/// Round and soft patterns that repeat in every direction. Smoke is made of them, and so are the clouds in the sky.
#[derive(Default)]
pub(crate) struct Billows {
    made: Option<(Arc<Compute>, Image)>,
}

impl Billows {
    /// Its number, once somebody needs it.
    pub fn ready(&mut self, cmd: &mut Cmd, shaders: &mut Shaders) -> Result<u32> {
        if let Some((_, image)) = &self.made {
            return Ok(image.sampled);
        }
        let pass = shaders.compute(cmd.gpu, "smoke_make.slang", "clouds", &[])?;
        let image = cmd.image("billows", ImageKind { format: vk::Format::R8G8B8A8_UNORM, size: [CLOUDS; 3], mips: Mips::One, written: true, drawn: false })?;
        cmd.compute(&pass, &Push { out: image.storage[0], side: CLOUDS, ..Default::default() }, [CLOUDS / 4; 3]);
        cmd.after();
        let number = image.sampled;
        self.made = Some((pass, image));
        Ok(number)
    }

    pub fn pack(&mut self, gpu: &mut Gpu, shaders: &mut Shaders) -> Result<()> {
        gpu.once(|cmd| self.ready(cmd, shaders).map(drop))
    }
}

#[derive(Default)]
pub(crate) struct Smokes {
    passes: Option<Passes>,
    pictures: Option<Pictures>,
    known: HashMap<u64, Memory>,
}

/// Smoke that is ready for one picture.
pub(crate) struct Ready {
    /// Address of the [`Table`].
    pub at: u64,
    /// For each one: how many answers it asks, for one of how many spots, and its cells.
    asks: Vec<(u32, u32, [u32; 3])>,
    beams: u32,
    size: [u32; 2],
}

/// The edges of a box in parts of the picture, or nothing when it is behind the eye.
fn seen(view: &shared::View, low: Vec3, high: Vec3) -> Option<(Vec2, Vec2)> {
    let (eye, right, up, ahead) = (Vec3::from(view.eye), Vec3::from(view.right), Vec3::from(view.up), Vec3::from(view.ahead));
    let (mut a, mut b, mut behind) = (Vec2::INFINITY, Vec2::NEG_INFINITY, 0u32);
    for corner in 0..8 {
        let at =
            Vec3::new(if corner & 1 == 0 { low.x } else { high.x }, if corner & 2 == 0 { low.y } else { high.y }, if corner & 4 == 0 { low.z } else { high.z })
                - eye;
        let depth = at.dot(ahead);
        if depth < 0.05 {
            behind += 1;
            continue;
        }
        let there = Vec2::new(at.dot(right) / right.length_squared(), at.dot(up) / up.length_squared()) / depth;
        let there = Vec2::new(there.x * 0.5 + 0.5, 0.5 - there.y * 0.5);
        (a, b) = (a.min(there), b.max(there));
    }
    match behind {
        8 => None,
        // Part of it is beside the eye, so it can be anywhere.
        1.. => Some((Vec2::ZERO, Vec2::ONE)),
        0 => (b.min_element() > 0.0 && a.max_element() < 1.0).then(|| (a.max(Vec2::ZERO), b.min(Vec2::ONE))),
    }
}

impl Smokes {
    /// One that nobody uses, nor `left` in this picture.
    fn slot(&self, large: bool, number: u64, left: &[(bool, usize)]) -> Option<usize> {
        let used = self.known.values().filter(|it| it.last + 1 >= number).map(|it| (it.large, it.slot));
        let taken: Vec<usize> = used.chain(left.iter().copied()).filter(|it| it.0 == large).map(|it| it.1).collect();
        (0..if large { LARGE.1 } else { SMALL.1 }).find(|it| !taken.contains(it))
    }

    /// Everything that this picture shows, or nothing when there is none.
    #[allow(clippy::too_many_arguments)]
    pub fn ready(
        &mut self,
        cmd: &mut Cmd,
        shaders: &mut Shaders,
        frame: &Frame,
        view: &shared::View,
        half: &Half,
        number: u64,
        cut: bool,
        billows: u32,
    ) -> Result<Option<Ready>> {
        if frame.smoke.is_empty() {
            return Ok(None);
        }
        let eye = Vec3::from(view.eye);
        let far = |it: &Smoke| {
            let (low, high) = it.bounds();
            eye.distance(eye.clamp(low, high))
        };
        let mut shown: Vec<(&Smoke, f32, Option<(Vec2, Vec2)>)> = frame
            .smoke
            .iter()
            .filter(|it| it.is_sound())
            .map(|it| {
                let (low, high) = it.bounds();
                (it, far(it), seen(view, low, high))
            })
            .collect();
        // What is behind the eye still throws a shadow.
        shown.retain(|(it, far, seen)| seen.is_some() || it.casts && *far < 12.0);
        shown.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)));
        shown.truncate(MOST);
        if shown.is_empty() {
            return Ok(None);
        }
        self.load(cmd, shaders)?;
        self.known.retain(|_, it| it.last + 1 >= number);
        let size = half.size;
        let tiles = size.map(|it| it.div_ceil(TILE));
        let mut masks = vec![[0u32; 2]; (tiles[0] * tiles[1]) as usize];
        let (mut plumes, mut asks, mut casts, mut left) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (smoke, away, rect) in shown {
            let (low, high) = smoke.bounds();
            let large = matches!(smoke.billow, Billow::Room { .. });
            let cells = if large { LARGE.0 } else { SMALL.0 };
            // The box stays while the smoke stays in it, so that its light can. A new one is a little wider than it has to be.
            let fits = |it: &Memory| {
                it.large == large && low.cmpge(it.low).all() && high.cmple(it.high).all() && (high - low).length() * 2.5 > (it.high - it.low).length()
            };
            let place_of = |slot: usize| {
                let place = slot as u32;
                if large { [place % 8 * 32, 128 + place / 8 * 32, 0] } else { [place % 16 * 16, place / 16 * 16, 0] }.map(|it| it as f32)
            };
            let stays = self.known.get(&smoke.id).is_some_and(fits);
            // The box went on. Its light goes along, as far as the two overlap.
            let before = if stays { None } else { self.known.remove(&smoke.id).filter(|it| it.large == large) };
            if !stays {
                left.extend(before.iter().map(|it| (it.large, it.slot)));
                let Some(slot) = self.slot(large, number, &left) else { continue };
                let wider = if large { Vec3::ZERO } else { (high - low) * 0.12 };
                self.known.insert(smoke.id, Memory { slot, large, low: low - wider, high: high + wider, last: number });
            }
            let memory = self.known.get_mut(&smoke.id).expect("it is there now");
            memory.last = number;
            let index = plumes.len();
            let mut it = Plume {
                low: low.to_array(),
                high: high.to_array(),
                color: smoke.color.to_array(),
                forward: smoke.forward,
                light_low: memory.low.to_array(),
                light_size: (memory.high - memory.low).to_array(),
                light_at: place_of(memory.slot),
                light_cells: cells.map(|it| it as f32),
                grain: smoke.grain,
                torn: smoke.torn,
                turns: smoke.turns,
                quick: smoke.quick,
                phase: smoke.phase,
                lamps: smoke.lamps,
                beams: smoke.beams,
                seed: smoke.seed,
                turned: [1.0, 0.0],
                ..Default::default()
            };
            match &smoke.billow {
                Billow::Plume(balls) => {
                    it.count = balls.len() as u32;
                    for (index, ball) in balls.iter().enumerate() {
                        it.balls[index] = ball.at.extend(ball.radius).to_array();
                        it.lives[index] = [ball.thick, ball.gone, ball.age, 0.0];
                    }
                }
                Billow::Room { middle, half, yaw, edge, thick, drift } => {
                    it.near = smoke.near;
                    (it.flags, it.middle, it.half, it.edge, it.thick, it.drift, it.turned) =
                        (ROOM, middle.to_array(), half.to_array(), *edge, *thick, drift.to_array(), [yaw.cos(), yaw.sin()]);
                }
            }
            if smoke.casts && away < THROWN && casts.len() < CASTS {
                it.flags |= THROWS;
                casts.push(index as u32);
            }
            asks.push(match &before {
                Some(old) if !cut => {
                    it.flags |= MOVED;
                    (it.old_low, it.old_size, it.old_at) = (old.low.to_array(), (old.high - old.low).to_array(), place_of(old.slot));
                    (FIRST, 1, cells)
                }
                _ if stays && !cut => (1, if large { 8 } else { 4 }, cells),
                _ => (FIRST, 1, cells),
            });
            plumes.push(it);
            if let Some((a, b)) = rect {
                let most = Vec2::new(tiles[0] as f32, tiles[1] as f32) - 1.0;
                let scale = Vec2::new(size[0] as f32, size[1] as f32) / TILE as f32;
                let (a, b) = ((a * scale).floor().clamp(Vec2::ZERO, most).as_uvec2(), (b * scale).floor().clamp(Vec2::ZERO, most).as_uvec2());
                for y in a.y..=b.y {
                    for x in a.x..=b.x {
                        masks[(x + y * tiles[0]) as usize][index / 32] |= 1 << (index % 32);
                    }
                }
            }
        }
        if plumes.is_empty() {
            return Ok(None);
        }
        let beams: Vec<u32> = frame.beams.iter().copied().filter(|it| (*it as usize) < frame.lamps.len()).take(BEAMS).collect();
        let pictures = self.pictures.as_ref().expect("just loaded");
        let mut table = Table {
            plumes: cmd.give(&plumes)?,
            tiles: cmd.give(&masks)?,
            beams: if beams.is_empty() { 0 } else { cmd.give(&beams)? },
            count: plumes.len() as u32,
            beam_count: beams.len() as u32,
            tile_count: tiles,
            noise: billows,
            light: pictures.light.sampled,
            light_out: pictures.light.storage[0],
            way: pictures.way.sampled,
            way_out: pictures.way.storage[0],
            reach: pictures.reach.sampled,
            reach_out: pictures.reach.storage[0],
            near: half.near.sampled,
            near_out: half.near.storage[0],
            far: half.far.sampled,
            far_out: half.far.storage[0],
            depth: half.depth.sampled,
            depth_out: half.depth.storage[0],
            size,
            cast_count: casts.len() as u32,
            ..Default::default()
        };
        table.casts[..casts.len()].copy_from_slice(&casts);
        Ok(Some(Ready { at: cmd.give(&[table])?, asks, beams: beams.len() as u32, size }))
    }

    fn load(&mut self, cmd: &mut Cmd, shaders: &mut Shaders) -> Result<()> {
        use vk::Format as F;
        self.prepare_passes(cmd.gpu, shaders)?;
        if self.pictures.is_none() {
            let volume = |format, size| ImageKind { format, size, mips: Mips::One, written: true, drawn: false };
            self.pictures = Some(Pictures {
                light: cmd.image("light in smoke", volume(F::R16G16B16A16_SFLOAT, ATLAS))?,
                way: cmd.image("ways of light in smoke", volume(F::R16G16B16A16_SFLOAT, ATLAS))?,
                reach: cmd.image("reach of beams", ImageKind::work(F::R32G32_SFLOAT, BEAM * BEAMS as u32, BEAM))?,
            });
        }
        Ok(())
    }

    /// What light reaches it. Before the picture is laid over with [`Smokes::draw`].
    pub fn light(&self, cmd: &mut Cmd, frame: u64, ready: &Ready) {
        let Some(passes) = &self.passes else { return };
        if ready.beams > 0 {
            cmd.pixels(&passes.beams, &Push { frame, ..Default::default() }, BEAM * ready.beams, BEAM);
        }
        for (which, &(asks, every, cells)) in ready.asks.iter().enumerate() {
            let push = Push { frame, which: which as u32, asks, cells, every, ..Default::default() };
            cmd.compute(&passes.light, &push, [1, 1, (cells.iter().product::<u32>() / every).div_ceil(64)]);
        }
        cmd.after();
    }

    pub fn draw(&self, cmd: &mut Cmd, frame: u64, ready: &Ready, half: &Half, over: &Image) {
        let Some(passes) = &self.passes else { return };
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Draw {
            frame: u64,
            picture: u32,
            size: [u32; 2],
            spare: u32,
        }
        let push = Draw { frame, picture: over.storage[0], size: [over.width(), over.height()], spare: 0 };
        cmd.layout(&[&half.near, &half.far, &half.depth], vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL);
        cmd.pixels(&passes.march, &push, ready.size[0], ready.size[1]);
        cmd.after();
        cmd.pixels(&passes.lay, &push, over.width(), over.height());
        cmd.after();
    }

    /// Nobody saw smoke in a long time, so its pictures may go.
    pub fn rest(&mut self) {
        self.pictures = None;
        self.known.clear();
    }

    pub fn register_lazy(&mut self, gpu: &Gpu, shaders: &mut Shaders) -> Result<()> {
        if self.passes.is_none() {
            self.passes = Some(Passes {
                beams: shaders.compute_lazy(gpu, "smoke_make.slang", "beams", &[])?,
                light: shaders.compute_lazy(gpu, "smoke_make.slang", "light", &[])?,
                march: shaders.compute_lazy(gpu, "smoke_draw.slang", "march", &[])?,
                lay: shaders.compute_lazy(gpu, "smoke_draw.slang", "lay_smoke", &[])?,
            });
        }
        Ok(())
    }

    pub fn pass_refs(&self) -> Vec<&Compute> {
        match &self.passes {
            Some(p) => vec![&p.beams, &p.light, &p.march, &p.lay],
            None => Vec::new(),
        }
    }

    pub fn prepare_passes(&mut self, gpu: &Gpu, shaders: &mut Shaders) -> Result<()> {
        self.register_lazy(gpu, shaders)?;
        let refs = self.pass_refs();
        Shaders::ensure_all(gpu, &refs, &[])
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Push {
    frame: u64,
    which: u32,
    asks: u32,
    cells: [u32; 3],
    every: u32,
    out: u32,
    side: u32,
}
