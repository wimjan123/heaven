//! Hair on the card. Strands stay packed: every pass that needs one works out where it is from its root and its guides.
//!
//! They are drawn by a compute shader into a buffer with the nearest strand for every pixel, which then joins the triangles.
//! The hair of one head also fills a cloud, and light on its way through that gets dimmer.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

use anyhow::{Context, Result, ensure};
use ash::vk;
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Vec3};
use heaven_asset::pack;
use heaven_gpu::{Buffer, Cmd, Compute, Gpu, Image, ImageKind, Maker, Mips, Raster, RasterState, Reach, Shaders, Target};

use crate::{
    MaterialId, rows,
    shape::Truck,
    shared::{self, HAIR},
    sharpen::REST,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HairId(pub u32);

/// One hairstyle on one head at one moment.
#[derive(Clone, Debug)]
pub struct Hair {
    /// The same number for the same hairstyle on the same head in every picture. Different from every [`crate::Thing`].
    pub id: u64,
    pub shape: HairId,
    /// Where the pack stands: the head bone times how the hair hangs on it.
    pub place: Affine3A,
    /// How each group is drawn, in the order of the pack.
    pub looks: Vec<HairLook>,
    /// One for each point of the guides, or nothing for hair that follows its head stiffly.
    pub guides: Vec<GuidePoint>,
    /// The thing whose skin it grows on, for brows and lashes. It has to be in the same frame.
    pub skin: Option<u64>,
    /// Everything with the same number shares one cloud.
    pub head: u64,
    pub seen: bool,
    pub shadow: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct HairLook {
    pub material: MaterialId,
    /// Metres, and what is left of that at the root and at the tip.
    pub width: f32,
    pub root: f32,
    pub tip: f32,
}

/// A simulated point in the world, and how it turned: a quaternion from the space of the pack to the world.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GuidePoint {
    pub at: [f32; 4],
    pub turn: [f32; 4],
}

/// `Hairdo` of shaders/hairdo.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Hairdo {
    strands: u64,
    points: u64,
    rest: u64,
    now: u64,
    old: u64,
    skin_indices: u64,
    skin_rest: u64,
    skin_frames: u64,
    skin: u32,
    each: u32,
    first: u32,
    count: u32,
    width: f32,
    root_width: f32,
    tip_width: f32,
    head: u32,
    alone: f32,
    spare: u32,
}

impl Hairdo {
    /// How much it counts among the hair of one head.
    fn covers(&self) -> f32 {
        self.count as f32 * self.width
    }
}

/// `Head` of shaders/hairdo.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Head {
    low: [f32; 3],
    cell: f32,
    cells: [u32; 3],
    volume: u32,
    thing: u32,
    spare: [u32; 3],
}

/// How much of a hairstyle to upload to the card at initial load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Initial {
    /// Every strand (for studio and tests).
    Full,
    /// One quarter of each group (enough down to ~0.8 m); grows smoothly if viewed closer.
    Near,
    /// Minimum prefix (`FEWEST` strands/group) for far arrivals; grows smoothly as they approach.
    Far,
}

struct Group {
    first: u32,
    /// Strands currently resident on the card for this group (`<= count`).
    loaded: u32,
    /// Total strands in the full hairstyle (used for width scaling and density).
    count: u32,
    low: Vec3,
    high: Vec3,
}

struct Source {
    name: String,
    strands: Vec<pack::Strand>,
    points: Vec<pack::StrandPoint>,
    guides: Vec<[f32; 3]>,
    groups: Vec<(u32, u32)>,
}

struct Packed {
    buffer: Arc<Buffer>,
    staging: Buffer,
    points: u64,
    rest: u64,
    firsts: Vec<u32>,
    loaded: Vec<u32>,
}

pub(crate) struct Shape {
    /// How many triangles the skin has to have that it grows on, at least.
    grows_on: u32,
    buffer: Arc<Buffer>,
    points: u64,
    rest: u64,
    guides: Vec<Vec3>,
    each: u32,
    groups: Vec<Group>,
    source: Option<Arc<Source>>,
    generation: u64,
    travels: bool,
    asked: u64,
    lately: Vec<u32>,
    seen: u64,
}

struct Cloud {
    volume: Image,
    last: u64,
}

struct Passes {
    draw: Arc<Compute>,
    merge: Arc<Raster>,
    fill: Arc<Compute>,
    settle: Arc<Compute>,
}

/// What the passes of one picture work on.
#[derive(Default)]
pub(crate) struct Ready {
    /// Things that have hair, with the number of strands of each.
    draws: Vec<(u32, u32)>,
    fills: Vec<Fill>,
    /// The cells of every cloud, and where it is written.
    clouds: Vec<([u32; 3], u32)>,
    pub heads: u64,
    pub head_count: u32,
}

struct Fill {
    thing: u32,
    count: u32,
    wider: f32,
    cloud: usize,
}

/// What a hairstyle needs to know about the skin it grows on.
#[derive(Clone, Copy)]
pub(crate) struct Skin {
    pub thing: u32,
    /// How many it has.
    pub triangles: u32,
    pub indices: u64,
    pub rest: u64,
    pub frames: u64,
}

pub(crate) struct Hairs {
    passes: Option<Passes>,
    /// None for one that nobody wears any more.
    shapes: Vec<Option<Shape>>,
    clouds: HashMap<u64, Cloud>,
    /// Where the guides were in the last picture, and which one that was.
    before: HashMap<u64, (Vec<GuidePoint>, u64)>,
    /// Shared scratch for `fill` (one head at a time) and `draw` (strands in pixels), which never run at the same time.
    scratch: Option<Buffer>,
    ask: Sender<(usize, u64, Arc<Source>, Vec<u32>)>,
    come: Receiver<(usize, u64, Result<Packed>)>,
    generation: u64,
    /// The first picture that may ask for more strands again, after the card was full.
    rests: u64,
}

/// Frames before a hairstyle drops back down to the prefix it actually needed.
const HAIR_PATIENCE: u64 = 180;

/// Metres of the finest cell of a cloud, and how many cells it may have.
const CELL: f32 = 0.0022;
const COARSEST: f32 = 0.009;
/// Metres that no hair ever swings from where it grew.
const TORN: f32 = 3.0;
const MOST_CELLS: f32 = 2.0e6;
/// Strands are drawn at least this share of a pixel wide, by drawing fewer of them.
const LEAST: f32 = 0.5;
/// A single hair beside a head is hardly there. At its full width it would be the first thing somebody sees.
const ALONE: f32 = 0.6;
/// Brows and lashes are few. Fewer and wider ones would turn them into splinters.
const FEWEST: u32 = 3200;
/// So many strands of a head are enough to know how thick it lies.
const FILLING: u32 = 2800;
/// The shader has 20 bits for a strand and 10 for a thing.
const MOST_STRANDS: u32 = 1 << 20;
pub(crate) const MOST_HAIRS: usize = 1 << 10;

impl Hairs {
    pub fn prepare(&mut self, gpu: &Gpu, shaders: &mut Shaders) -> Result<()> {
        if self.passes.is_some() {
            return Ok(());
        }
        shaders.warm(&[
            ("hair_draw.slang", "draw", &[]),
            ("hair_merge.slang", "vertex", &[]),
            ("hair_merge.slang", "fragment", &[]),
            ("hair_fill.slang", "fill", &[]),
            ("hair_settle.slang", "settle", &[]),
        ]);
        let passes = Passes {
            draw: shaders.compute(gpu, "hair_draw.slang", "draw", &[])?,
            merge: shaders.raster(
                gpu,
                "hair_merge.slang",
                &[],
                RasterState { colours: vec![vk::Format::R32G32_UINT], depth: Some(vk::Format::D32_SFLOAT), ..Default::default() },
            )?,
            fill: shaders.compute(gpu, "hair_fill.slang", "fill", &[])?,
            settle: shaders.compute(gpu, "hair_settle.slang", "settle", &[])?,
        };
        self.passes = Some(passes);
        Ok(())
    }

    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (ask, asked) = channel::<(usize, u64, Arc<Source>, Vec<u32>)>();
        let (done, come) = channel();
        let maker = gpu.maker();
        std::thread::Builder::new().name("hair".into()).spawn(move || {
            while let Ok((index, generation, source, take)) = asked.recv() {
                let packed = pack_prefix(&maker, &source.name, &source.strands, &source.points, &source.guides, &source.groups, &take);
                if done.send((index, generation, packed)).is_err() {
                    return;
                }
            }
        })?;
        Ok(Self { passes: None, shapes: Vec::new(), clouds: HashMap::new(), before: HashMap::new(), scratch: None, ask, come, generation: 0, rests: 0 })
    }

    pub fn shape(&mut self, truck: &mut Truck, mut shape: Shape, staging: Buffer) -> HairId {
        self.generation += 1;
        shape.generation = self.generation;
        truck.take(staging, shape.buffer.clone());
        if let Some(index) = self.shapes.iter().position(Option::is_none) {
            self.shapes[index] = Some(shape);
            return HairId(index as u32);
        }
        self.shapes.push(Some(shape));
        HairId(self.shapes.len() as u32 - 1)
    }

    pub fn clear(&mut self) {
        self.shapes.clear();
        self.clouds.clear();
        self.before.clear();
        self.scratch = None;
        self.rests = 0;
        while self.come.try_recv().is_ok() {}
    }
}

fn pack_prefix(
    gpu: &Maker,
    name: &str,
    strands: &[pack::Strand],
    points: &[pack::StrandPoint],
    guides: &[[f32; 3]],
    groups: &[(u32, u32)],
    take: &[u32],
) -> Result<Packed> {
    let whole = groups.iter().zip(take).all(|(&(_, count), &n)| n >= count);
    let (out_strands_owned, out_points_owned, firsts, loaded);
    let (s_slice, p_slice): (&[pack::Strand], &[pack::StrandPoint]) = if whole {
        firsts = groups.iter().map(|&(first, _)| first).collect();
        loaded = groups.iter().map(|&(_, count)| count).collect();
        (strands, points)
    } else {
        let cap_strands: usize = groups.iter().zip(take).map(|(&(_, c), &n)| n.min(c) as usize).sum();
        let mut s_vec = Vec::with_capacity(cap_strands);
        let mut p_vec = Vec::with_capacity(cap_strands * 12);
        let mut f_vec = Vec::with_capacity(groups.len());
        let mut l_vec = Vec::with_capacity(groups.len());
        for (&(orig_first, orig_count), &want) in groups.iter().zip(take) {
            let n = want.min(orig_count);
            f_vec.push(s_vec.len() as u32);
            l_vec.push(n);
            for s in &strands[orig_first as usize..(orig_first + n) as usize] {
                let p_start = p_vec.len() as u32;
                p_vec.extend_from_slice(&points[s.first as usize..s.first as usize + usize::from(s.count)]);
                s_vec.push(pack::Strand { first: p_start, ..*s });
            }
        }
        out_strands_owned = s_vec;
        out_points_owned = p_vec;
        firsts = f_vec;
        loaded = l_vec;
        (&out_strands_owned, &out_points_owned)
    };
    let s_bytes: &[u8] = bytemuck::cast_slice(s_slice);
    let p_bytes: &[u8] = bytemuck::cast_slice(p_slice);
    let g_bytes: &[u8] = bytemuck::cast_slice(guides);
    let at = [0, s_bytes.len().next_multiple_of(256), s_bytes.len().next_multiple_of(256) + p_bytes.len().next_multiple_of(256)];
    let size = (at[2] + g_bytes.len()) as u64;
    let mut staging = gpu.buffer("on its way", size, Reach::Travel)?;
    for (at, bytes) in at.into_iter().zip([s_bytes, p_bytes, g_bytes]) {
        staging.write(at, bytes);
    }
    let buffer = Arc::new(gpu.buffer(&format!("hair: {name}"), size, Reach::Card)?);
    Ok(Packed { points: buffer.address + at[1] as u64, rest: buffer.address + at[2] as u64, buffer, staging, firsts, loaded })
}

impl Shape {
    /// A hairstyle with its arrays in memory that travels. Any thread can do this.
    pub fn pack(gpu: &Maker, name: &str, hair: &pack::Hair, initial: Initial) -> Result<(Self, Buffer)> {
        ensure!(hair.groups.iter().all(|it| it.count <= MOST_STRANDS), "{name} has more than {MOST_STRANDS} strands in a group");
        let group_spans: Vec<(u32, u32)> = hair.groups.iter().map(|it| (it.first, it.count)).collect();
        let take: Vec<u32> = hair
            .groups
            .iter()
            .map(|g| match initial {
                Initial::Full => g.count,
                Initial::Near => (g.count / 4).max(FEWEST).min(g.count),
                Initial::Far => FEWEST.min(g.count),
            })
            .collect();
        let packed = pack_prefix(gpu, name, &hair.strands, &hair.points, &hair.guides.points, &group_spans, &take)?;
        let groups: Vec<Group> = hair
            .groups
            .iter()
            .zip(packed.firsts.into_iter().zip(packed.loaded))
            .map(|(group, (first, loaded))| {
                let (low, high) =
                    hair.strands[group.first as usize..][..group.count as usize].iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), strand| {
                        let root = Vec3::from(strand.root);
                        hair.points[strand.first as usize..][..strand.count as usize].iter().fold((low, high), |(low, high), point| {
                            let at = root + Vec3::from(point.step.map(f32::from)) * (strand.span / 32767.0);
                            (low.min(at), high.max(at))
                        })
                    });
                Group { first, loaded, count: group.count, low, high }
            })
            .collect();
        let grows_on = hair.strands.iter().filter(|it| it.triangle != u32::MAX).map(|it| it.triangle.saturating_add(1)).max().unwrap_or(0);
        let streamable = initial != Initial::Full && hair.groups.iter().any(|g| g.count > FEWEST);
        let source = streamable.then(|| {
            Arc::new(Source {
                name: name.into(),
                strands: hair.strands.clone(),
                points: hair.points.clone(),
                guides: hair.guides.points.clone(),
                groups: group_spans,
            })
        });
        let group_count = groups.len();
        Ok((
            Self {
                grows_on,
                points: packed.points,
                rest: packed.rest,
                guides: hair.guides.points.iter().map(|it| Vec3::from(*it)).collect(),
                each: hair.guides.each as u32,
                groups,
                buffer: packed.buffer,
                source,
                generation: 0,
                travels: false,
                asked: 0,
                lately: vec![0; group_count],
                seen: 0,
            },
            packed.staging,
        ))
    }
}

impl Hairs {
    pub fn counts(&self) -> (usize, usize) {
        (self.shapes.iter().filter(|it| it.is_some()).count(), self.clouds.len())
    }

    pub fn forget(&mut self, id: HairId) {
        self.shapes[id.0 as usize] = None;
    }

    /// How many things the hair of a frame takes. They come first in the list, because the picture has few bits for them.
    pub fn count(&self, all: &[Hair]) -> usize {
        all.iter().map(|hair| hair.looks.len()).sum()
    }

    /// Note where every hairstyle is. `skin` finds the thing something grows on, and `old` where a hairstyle stood before.
    #[expect(clippy::too_many_arguments, reason = "all of it belongs to one picture")]
    pub fn stand(
        &mut self,
        cmd: &mut Cmd,
        all: &[Hair],
        number: u64,
        cut: bool,
        eye: Vec3,
        spread: f32,
        things: &mut [shared::Thing],
        parts: &mut Vec<shared::Part>,
        skin: impl Fn(u64) -> Option<Skin>,
        mut old: impl FnMut(u64, Affine3A) -> Affine3A,
    ) -> Result<Ready> {
        let mut landed = false;
        while let Ok((idx, generation, packed)) = self.come.try_recv() {
            let Some(Some(shape)) = self.shapes.get_mut(idx) else { continue };
            if shape.generation != generation {
                continue;
            }
            shape.travels = false;
            if let Ok(packed) = packed {
                cmd.copy(&packed.staging, 0, &packed.buffer, 0, packed.buffer.size);
                shape.buffer = packed.buffer;
                shape.points = packed.points;
                shape.rest = packed.rest;
                for (group, (first, loaded)) in shape.groups.iter_mut().zip(packed.firsts.into_iter().zip(packed.loaded)) {
                    group.first = first;
                    group.loaded = loaded;
                }
                shape.asked = number;
                shape.lately.fill(0);
                landed = true;
            } else {
                self.rests = number + REST;
            }
        }
        if landed {
            cmd.after();
        }
        let mut ready = Ready::default();
        let mut heads: Vec<(u64, Vec3, Vec3, Vec<usize>)> = Vec::new();
        let mut hairdos = Vec::new();
        let mut wanted_log: Vec<(usize, usize, u32)> = Vec::new();
        let mut index = 0;
        for hair in all {
            let shape_idx = hair.shape.0 as usize;
            let shape = self.shapes.get(shape_idx).and_then(Option::as_ref).context("a hairstyle that is not loaded")?;
            ensure!(hair.looks.len() == shape.groups.len(), "a hairstyle of {} groups got {} looks", shape.groups.len(), hair.looks.len());
            ensure!(
                hair.guides.is_empty() || hair.guides.len() == shape.guides.len(),
                "a hairstyle has {} points in its guides and got {}",
                shape.guides.len(),
                hair.guides.len()
            );
            // How far the guides went from where they would be on a stiff head. When one of them is nowhere, or further away than hair
            // is long, the hair goes along with the head stiffly. The cloud around it would have no size else.
            let swing = hair
                .guides
                .iter()
                .zip(&shape.guides)
                .map(|(now, rest)| Vec3::new(now.at[0], now.at[1], now.at[2]).distance(hair.place.transform_point3(*rest)))
                .try_fold(0.0, |most: f32, it| (it < TORN).then_some(most.max(it)));
            let loose = swing.is_some() && hair.guides.iter().all(|it| it.turn.iter().all(|it| it.is_finite()));
            let swing = swing.filter(|_| loose).unwrap_or(0.0);
            let (now, before) = if hair.guides.is_empty() || !loose {
                (0, 0)
            } else {
                let now = cmd.give(&hair.guides)?;
                let last = self
                    .before
                    .insert(hair.id, (hair.guides.clone(), number))
                    .filter(|(points, last)| last + 1 == number && !cut && points.len() == hair.guides.len());
                (now, last.map_or(Ok(now), |(points, _)| cmd.give(&points))?)
            };
            // Hair of one face on another one asks for triangles that are not there, and the card would never come back from that. It
            // hangs from the head then, stiffly.
            let grown = hair.skin.and_then(&skin).filter(|it| shape.grows_on <= it.triangles);
            let place = old(hair.id, hair.place);
            for (group_idx, (group, look)) in shape.groups.iter().zip(&hair.looks).enumerate() {
                let corners = (0..8).map(|corner| {
                    hair.place.transform_point3(Vec3::select(glam::BVec3::new(corner & 1 != 0, corner & 2 != 0, corner & 4 != 0), group.high, group.low))
                });
                let (low, high) = corners.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
                let (low, high) = (low - swing, high + swing);
                let far = eye.distance(eye.clamp(low, high)).max(0.05);
                let width = look.width.max(1e-6);
                let share = (width / (far * spread * LEAST)).clamp(0.02, 1.0);
                let wanted = ((group.count as f32 * share).ceil() as u32).max(FEWEST).min(group.count);
                wanted_log.push((shape_idx, group_idx, wanted));
                let count = wanted.min(group.loaded);
                parts.push(shared::Part { first: 0, material: look.material.0, rays: 0, previous: 0 });
                things[index] = shared::Thing {
                    place: rows(&hair.place),
                    before: rows(&place),
                    parts: parts.len() as u64 - 1,
                    flags: HAIR | crate::shared::PERSON,
                    id: hair.id as u32,
                    ..Default::default()
                };
                hairdos.push(Hairdo {
                    strands: shape.buffer.address,
                    points: shape.points,
                    rest: shape.rest,
                    now,
                    old: before,
                    skin_indices: grown.map_or(0, |it| it.indices),
                    skin_rest: grown.map_or(0, |it| it.rest),
                    skin_frames: grown.map_or(0, |it| it.frames),
                    skin: grown.map_or(u32::MAX, |it| it.thing),
                    each: shape.each,
                    first: group.first,
                    count,
                    width: width * group.count as f32 / count.max(1) as f32,
                    root_width: look.root,
                    tip_width: look.tip,
                    head: u32::MAX,
                    alone: count as f32 / group.count.max(1) as f32 * ALONE,
                    spare: 0,
                });
                if hair.seen {
                    ready.draws.push((index as u32, count));
                }
                if hair.shadow {
                    let at = heads.iter().position(|it| it.0 == hair.head).unwrap_or_else(|| {
                        heads.push((hair.head, Vec3::INFINITY, Vec3::NEG_INFINITY, Vec::new()));
                        heads.len() - 1
                    });
                    let head = &mut heads[at];
                    (head.1, head.2) = (head.1.min(low), head.2.max(high));
                    head.3.push(index);
                }
                index += 1;
            }
        }

        let mut list = Vec::new();
        for (cloud, (id, low, high, members)) in heads.iter().enumerate() {
            let size = *high - *low;
            // Far away nobody sees a shadow that is finer than a pixel, and neither does whoever wears the hair and looks out from under it.
            let far = if members.iter().any(|index| ready.draws.iter().any(|(thing, _)| *thing == *index as u32)) {
                eye.distance(eye.clamp(*low, *high))
            } else {
                f32::INFINITY
            };
            let cell = (far * spread * 0.9).clamp(CELL, COARSEST).max((size.element_product() / MOST_CELLS).cbrt());
            // On a grid that stands still in the world, so that the cloud does not shimmer when a head moves a little.
            let low = (*low / cell).floor() * cell - cell;
            let cells = ((*high - low) / cell).ceil().as_uvec3() + 2;
            let volume = &self.cloud(cmd, *id, cells.to_array().map(|it| it.next_multiple_of(8)), number)?.volume;
            let whole: f32 = members.iter().map(|index| hairdos[*index].covers()).sum();
            let kind = volume.kind.size;
            let thing = members.iter().copied().max_by(|a, b| hairdos[*a].covers().total_cmp(&hairdos[*b].covers())).unwrap_or_default() as u32;
            list.push(Head { low: low.into(), cell, cells: kind, volume: volume.sampled, thing, spare: [0; 3] });
            ready.clouds.push((kind, volume.storage[0]));
            for index in members {
                hairdos[*index].head = cloud as u32;
                let count = ((FILLING as f32 * hairdos[*index].covers() / whole.max(1e-9)).ceil() as u32).clamp(1, hairdos[*index].count.max(1));
                ready.fills.push(Fill { thing: *index as u32, count, wider: hairdos[*index].count as f32 / count as f32, cloud });
            }
        }
        if !list.is_empty() {
            ready.heads = cmd.give(&list)?;
            ready.head_count = list.len() as u32;
        }
        if !hairdos.is_empty() {
            let at = cmd.give(&hairdos)?;
            for (index, thing) in things.iter_mut().enumerate().take(hairdos.len()) {
                thing.hair = at + (index * size_of::<Hairdo>()) as u64;
            }
        }
        for (shape_idx, group_idx, wanted) in wanted_log {
            if let Some(Some(shape)) = self.shapes.get_mut(shape_idx) {
                shape.lately[group_idx] = shape.lately[group_idx].max(wanted);
                shape.seen = number;
            }
        }
        // Proactively upgrade approaching hair before `wanted` reaches `loaded`, and shrink distant/unseen hair after `HAIR_PATIENCE`.
        for (idx, slot) in self.shapes.iter_mut().enumerate() {
            let Some(shape) = slot.as_mut() else { continue };
            let Some(source) = shape.source.clone() else { continue };
            if shape.travels {
                continue;
            }
            if shape.asked == 0 {
                shape.asked = number;
            }
            let needs_more = number >= self.rests && shape.groups.iter().zip(&shape.lately).any(|(g, &w)| g.loaded < g.count && w > g.loaded * 3 / 4);
            let target = if needs_more {
                Some(
                    shape
                        .groups
                        .iter()
                        .zip(&shape.lately)
                        .map(|(g, &w)| {
                            let t = (w.max(g.loaded) * 2).max(FEWEST).min(g.count);
                            if t * 3 / 2 >= g.count { g.count } else { t }
                        })
                        .collect::<Vec<_>>(),
                )
            } else if shape.asked + HAIR_PATIENCE < number {
                shape.asked = number;
                let unseen = shape.seen + 30 < number;
                let t: Vec<u32> =
                    shape.groups.iter().zip(&shape.lately).map(|(g, &w)| if unseen { FEWEST.min(g.count) } else { (w * 2).max(FEWEST).min(g.count) }).collect();
                shape.lately.fill(0);
                let cur: u64 = shape.groups.iter().map(|g| u64::from(g.loaded)).sum();
                let next: u64 = t.iter().map(|&n| u64::from(n)).sum();
                (next < cur * 2 / 3).then_some(t)
            } else {
                None
            };
            if let Some(target) = target {
                shape.travels = true;
                let _ = self.ask.send((idx, shape.generation, source, target));
            }
        }
        if number % 32 == 0 {
            self.before.retain(|_, (_, last)| *last + 60 > number);
            self.clouds.retain(|_, it| it.last + 60 > number);
        }
        Ok(ready)
    }

    fn cloud(&mut self, cmd: &mut Cmd, id: u64, cells: [u32; 3], number: u64) -> Result<&Cloud> {
        let fits = |old: &[u32; 3]| old.iter().zip(&cells).all(|(old, new)| old >= new && *old <= new * 2);
        if !self.clouds.get(&id).is_some_and(|it| fits(&it.volume.kind.size)) {
            let kind = |size| ImageKind { format: vk::Format::R16_SFLOAT, size, mips: Mips::One, written: true, drawn: false };
            let volume = cmd.image("a cloud of hair", kind(cells))?;
            self.clouds.insert(id, Cloud { volume, last: number });
        }
        let cloud = self.clouds.get_mut(&id).context("a cloud")?;
        cloud.last = number;
        Ok(cloud)
    }

    /// Fill the cloud of every head. `frame` is the address of the frame on the card.
    pub fn fill(&mut self, cmd: &mut Cmd, frame: u64, ready: &Ready) -> Result<()> {
        let passes = self.passes.as_ref().context("missing hair shaders")?;
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Push {
            frame: u64,
            sums: u64,
            thing: u32,
            count: u32,
            wider: f32,
            spare: u32,
        }
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Settle {
            sums: u64,
            cells: [u32; 3],
            out: u32,
        }
        if ready.clouds.is_empty() {
            return Ok(());
        }
        let size = ready.clouds.iter().map(|(cells, _)| cells.iter().map(|it| u64::from(*it)).product::<u64>() * 4).max().unwrap_or(0);
        if self.scratch.as_ref().is_none_or(|it| it.size < size) {
            self.scratch = Some(cmd.gpu.buffer("strands scratch", size.next_multiple_of(1 << 20), Reach::Card)?);
        }
        let scratch = self.scratch.as_ref().context("room to count")?;
        cmd.fill(scratch, 0);
        cmd.after();
        let sums = scratch.address;
        for (cloud, (cells, out)) in ready.clouds.iter().enumerate() {
            for it in ready.fills.iter().filter(|it| it.cloud == cloud) {
                cmd.compute(&passes.fill, &Push { frame, sums, thing: it.thing, count: it.count, wider: it.wider, spare: 0 }, [it.count.div_ceil(64), 1, 1]);
            }
            cmd.after();
            // `settle` zeroes every cell it reads, leaving `scratch` clean for the next head.
            cmd.compute(&passes.settle, &Settle { sums, cells: *cells, out: *out }, [cells[0].div_ceil(8), cells[1].div_ceil(8), cells[2].div_ceil(2)]);
            cmd.after();
        }
        Ok(())
    }

    /// Draw every strand that is in front of the triangles.
    pub fn draw(&mut self, cmd: &mut Cmd, frame: u64, ready: &Ready, visible: &Image, depth: &Image) -> Result<()> {
        let passes = self.passes.as_ref().context("missing hair shaders")?;
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Draw {
            frame: u64,
            pixels: u64,
            thing: u32,
            spare: u32,
        }
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Merge {
            pixels: u64,
            width: u32,
            spare: u32,
        }
        if ready.draws.is_empty() {
            return Ok(());
        }
        let (width, height) = (visible.width(), visible.height());
        let size = u64::from(width) * u64::from(height) * 8;
        if self.scratch.as_ref().is_none_or(|it| it.size < size) {
            self.scratch = Some(cmd.gpu.buffer("strands scratch", size.next_multiple_of(1 << 20), Reach::Card)?);
        }
        let pixels = self.scratch.as_ref().context("room for strands")?;
        cmd.fill(pixels, 0);
        cmd.after();
        for (thing, count) in &ready.draws {
            cmd.compute(&passes.draw, &Draw { frame, pixels: pixels.address, thing: *thing, spare: 0 }, [count.div_ceil(64), 1, 1]);
        }
        cmd.after();
        let push = Merge { pixels: pixels.address, width, spare: 0 };
        cmd.draw(width, height, &[Target { image: visible, clear: None }], Some(heaven_gpu::Depth { image: depth, clear: None }), |drawing| {
            drawing.with(&passes.merge, &push).vertices(3, 1, 0);
        });
        cmd.after();
        Ok(())
    }
}
