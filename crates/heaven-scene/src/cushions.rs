//! Cushions that give way under whoever sits, leans or kneels on them. BuildData/Cushions.json says which meshes do.
//!
//! The cover goes as deep as the body lies in the cushion at rest, and slopes back up around that, because it is one skin over the filling. Who
//! gets up leaves a hollow. Most of that is gone in a moment, and the rest fills up slowly. All of it follows from the plan before the first
//! picture, as with [`crate::prints`], so a second of the strip always shows the same cushion. It moves and turns with the thing that it is.

use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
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
    plan::{Beat, Bridge, Moment, Plan, Thing, reach::Built},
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

impl Gives {
    fn check(&self) -> Result<()> {
        ensure!(self.up.is_finite() && self.up.length() > 0.01, "`up` is no way");
        ensure!(self.deepest < 0.6, "`deepest` is {} metres, and that is no cushion", self.deepest);
        let numbers = [("deepest", self.deepest), ("padded", self.padded), ("springs", self.springs), ("keeps", self.keeps), ("fills", self.fills)];
        for (name, it) in numbers {
            ensure!(it.is_finite() && it >= 0.0, "`{name}` is {it}, and has to be zero or more");
        }
        Ok(())
    }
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

/// How deep every square is, in steps of a [`FINE`]th of a metre. A long scene has thousands of them.
type Hollow = Box<[u16]>;
const FINE: f32 = 100_000.0;

struct Cushion {
    /// Its number among the things of the plan.
    thing: usize,
    /// From the axes of its mesh to those of its squares, where up is out of the cushion.
    lies: Quat,
    first: IVec2,
    size: [usize; 2],
    /// Nothing over this height is cushion.
    below: f32,
    /// The hollows, and for each frame of the strip which of them it has.
    hollows: Vec<Hollow>,
    frames: Vec<Option<u32>>,
    /// How it lay at the last frame that was worked out, to the last digit. A hollow fills up by less than what makes another picture.
    lay: Option<(usize, Vec<f32>)>,
    shown: Option<([Option<u32>; 2], f32, Arc<Dents>)>,
}

/// A cushion as nobody touched it.
struct Cover {
    first: IVec2,
    size: [usize; 2],
    /// How high it is, and how far it can give way. Nothing where there is no cushion.
    high: Vec<f32>,
    most: Vec<f32>,
    /// The most that it gives way anywhere. What lies whole under that is no weight on it, such as the feet of somebody who pulls them in under
    /// his chair.
    deepest: f32,
}

impl Cover {
    /// Out of triangles on the axes of the squares.
    fn new(triangles: &[Triangle], deepest: f32) -> Option<Self> {
        let up = |[a, b, c]: &Triangle| (*b - *a).cross(*c - *a).normalize_or_zero().z > 0.15;
        let top: Vec<&Triangle> = triangles.iter().filter(|it| up(it)).collect();
        let (low, most) =
            top.iter().flat_map(|it| it.iter()).fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(low, high), it| (low.min(it.xy()), high.max(it.xy())));
        if top.is_empty() || !(low.is_finite() && most.is_finite()) {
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
        Some(Self { first, size, high, most, deepest })
    }

    /// The hollow under limbs that lie on the axes of the squares. None when nobody touches it.
    fn pressed(&self, limbs: &[Pill]) -> Option<Vec<f32>> {
        let mut deep = vec![0.0f32; self.high.len()];
        for limb in limbs {
            let count = (limb.from.distance(limb.to) / STEP).ceil().max(1.0) as usize;
            let places = (0..=count).map(|it| limb.from.lerp(limb.to, it as f32 / count as f32));
            for at in places {
                let from = (((at.xy() - limb.radius) / CELL).ceil().as_ivec2() - self.first).max(IVec2::ZERO);
                let to = (((at.xy() + limb.radius) / CELL).floor().as_ivec2() - self.first).min(IVec2::new(self.size[0] as i32, self.size[1] as i32) - 1);
                for y in from.y..=to.y {
                    for x in from.x..=to.x {
                        let off = ((IVec2::new(x, y) + self.first).as_vec2() * CELL).distance_squared(at.xy());
                        let left = limb.radius * limb.radius - off;
                        if left <= 0.0 {
                            continue;
                        }
                        let cell = y as usize * self.size[0] + x as usize;
                        if at.z + limb.radius <= self.high[cell] - self.deepest {
                            continue;
                        }
                        let low = at.z - left.sqrt();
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

/// From the axes of a mesh to those of the squares. `up` is the way that a side of the mesh looks, and that turns the other way round from its
/// corners when the thing is stretched or mirrored.
fn lies(up: Vec3, scale: Vec3) -> Quat {
    Quat::from_rotation_arc((up.normalize() / scale).normalize(), Vec3::Z)
}

/// How a hollow comes up again after `passed` seconds that nobody holds it down.
fn rises(deep: f32, gives: &Gives, passed: f32) -> f32 {
    let half = |seconds: f32| (-passed / seconds.max(1e-3)).exp2();
    let stays = deep.min(gives.keeps);
    stays * half(gives.fills) + (deep - stays) * half(gives.springs)
}

/// What of somebody presses: everything but the hands and the feet. They are too small to tell.
fn limbs(human: &Human, posed: &Posed) -> Vec<Pill> {
    let body = BodyShape::of(human, posed, Marks::default());
    let presses = body.pills().iter().filter(|it| !matches!(it.0, BodyPart::Foot(_) | BodyPart::Forearm(_)));
    presses.map(|(_, it)| *it).collect()
}

/// The frame that each frame of the strip comes after. The first of a beat comes after the last of the beat that the story comes from.
fn before(beats: &[Beat], bridges: &[Bridge], count: usize) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = (0..count).map(|it| it.checked_sub(1)).collect();
    // `until` is where the next one may begin.
    let last = |beat: &Beat| (beat.until > beat.from).then(|| beat.until as usize - 1).filter(|it| *it < count);
    let mut runs_on = false;
    for beat in beats {
        if !runs_on && let Some(first) = out.get_mut(beat.from as usize) {
            *first = beat.before.and_then(|it| beats.get(it as usize)).and_then(last);
        }
        runs_on = beat.runs_on;
    }
    for bridge in bridges {
        if let Some(first) = out.get_mut(bridge.start as usize) {
            *first = beats.get(bridge.from).and_then(last);
        }
    }
    out
}

/// Every frame after the one that it comes after, which can lie further on in the strip. A ring of frames that all come after each other
/// begins at the first of them.
fn order(before: &mut [Option<usize>]) -> Vec<usize> {
    let mut out = Vec::with_capacity(before.len());
    // Not yet, on the way, and done.
    let mut state = vec![0u8; before.len()];
    let mut way = Vec::new();
    for frame in 0..before.len() {
        let mut at = Some(frame);
        while let Some(it) = at.filter(|it| state[*it] == 0) {
            state[it] = 1;
            way.push(it);
            at = before[it];
        }
        if let (Some(it), Some(first)) = (at, way.last())
            && state[it] == 1
        {
            before[*first] = None;
        }
        while let Some(it) = way.pop() {
            state[it] = 2;
            out.push(it);
        }
    }
    out
}

/// All cushions of a scene.
#[derive(Default)]
pub struct Cushions {
    all: Vec<Cushion>,
    /// Whether each frame comes after the one before it in the strip. Between two that do not lies a cut.
    follows: Vec<bool>,
    fps: f64,
}

/// So many frames are worked out side by side. All of a long scene at once would take a gigabyte.
const AT_ONCE: usize = 128;
/// Metres beside a cushion in which the hips of whoever touches it can be.
const REACH: f32 = 1.3;

const CUSHIONS_CACHE_MAGIC: &[u8; 8] = b"HCUSH006";

fn cushions_cache_path(key: u64) -> PathBuf {
    crate::derived_cache_root().join(format!("cushions/{key:016x}.bin"))
}

fn cushions_cache_key(plan: &Plan, raw_json: &[u8], matched: &[(usize, String, Vec3, PathBuf, String)], cast_sig: u64) -> u64 {
    let mut h = DefaultHasher::new();
    CUSHIONS_CACHE_MAGIC.hash(&mut h);
    plan.key().hash(&mut h);
    plan.frames().hash(&mut h);
    plan.fps().to_bits().hash(&mut h);
    raw_json.hash(&mut h);
    cast_sig.hash(&mut h);
    for (thing, mesh, scale, path, stamp) in matched {
        thing.hash(&mut h);
        mesh.hash(&mut h);
        for f in [scale.x, scale.y, scale.z] {
            f.to_bits().hash(&mut h);
        }
        path.hash(&mut h);
        stamp.hash(&mut h);
    }
    h.finish()
}

fn save_cushions_cache(path: &Path, c: &Cushions) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut buf = Vec::with_capacity(64 * 1024);
    buf.extend_from_slice(CUSHIONS_CACHE_MAGIC);
    buf.extend_from_slice(&(c.follows.len() as u32).to_le_bytes());
    for &b in &c.follows {
        buf.push(u8::from(b));
    }
    buf.extend_from_slice(&(c.all.len() as u32).to_le_bytes());
    for item in &c.all {
        buf.extend_from_slice(&(item.thing as u32).to_le_bytes());
        for f in [item.lies.x, item.lies.y, item.lies.z, item.lies.w] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf.extend_from_slice(&item.first.x.to_le_bytes());
        buf.extend_from_slice(&item.first.y.to_le_bytes());
        buf.extend_from_slice(&(item.size[0] as u32).to_le_bytes());
        buf.extend_from_slice(&(item.size[1] as u32).to_le_bytes());
        buf.extend_from_slice(&item.below.to_le_bytes());
        buf.extend_from_slice(&(item.hollows.len() as u32).to_le_bytes());
        for h in &item.hollows {
            buf.extend_from_slice(&(h.len() as u32).to_le_bytes());
            for &v in h.iter() {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        buf.extend_from_slice(&(item.frames.len() as u32).to_le_bytes());
        for &f in &item.frames {
            buf.extend_from_slice(&f.unwrap_or(u32::MAX).to_le_bytes());
        }
    }
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{file_name}.{}.{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let res = std::fs::write(&tmp, &buf).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res?;
    Ok(())
}

fn load_cushions_cache(path: &Path, fps: f64) -> Option<Cushions> {
    let bytes = std::fs::read(path).ok()?;
    let mut cur = bytes.as_slice();
    if cur.len() < 8 || &cur[..8] != CUSHIONS_CACHE_MAGIC {
        return None;
    }
    cur = &cur[8..];
    let read_u32 = |cur: &mut &[u8]| -> Option<u32> {
        let v = u32::from_le_bytes(cur.get(..4)?.try_into().ok()?);
        *cur = &cur[4..];
        Some(v)
    };
    let read_i32 = |cur: &mut &[u8]| -> Option<i32> {
        let v = i32::from_le_bytes(cur.get(..4)?.try_into().ok()?);
        *cur = &cur[4..];
        Some(v)
    };
    let read_f32 = |cur: &mut &[u8]| -> Option<f32> { Some(f32::from_bits(read_u32(cur)?)) };
    let n_follows = read_u32(&mut cur)? as usize;
    if cur.len() < n_follows {
        return None;
    }
    let follows: Vec<bool> = cur[..n_follows].iter().map(|&b| b != 0).collect();
    cur = &cur[n_follows..];
    let n_all = read_u32(&mut cur)? as usize;
    // Minimum serialized size per cushion: 4+16+8+8+4+4+4 = 48 bytes.
    if n_all > cur.len() / 48 {
        return None;
    }
    let mut all = Vec::with_capacity(n_all);
    for _ in 0..n_all {
        let thing = read_u32(&mut cur)? as usize;
        let lies = Quat::from_xyzw(read_f32(&mut cur)?, read_f32(&mut cur)?, read_f32(&mut cur)?, read_f32(&mut cur)?);
        let first = IVec2::new(read_i32(&mut cur)?, read_i32(&mut cur)?);
        let size = [read_u32(&mut cur)? as usize, read_u32(&mut cur)? as usize];
        let cells = size[0].checked_mul(size[1])?;
        let below = read_f32(&mut cur)?;
        let n_hollows = read_u32(&mut cur)? as usize;
        if n_hollows > cur.len() / 4 {
            return None;
        }
        let mut hollows = Vec::with_capacity(n_hollows);
        for _ in 0..n_hollows {
            let len = read_u32(&mut cur)? as usize;
            if len != cells {
                return None;
            }
            let byte_len = len.checked_mul(2)?;
            if cur.len() < byte_len {
                return None;
            }
            let mut v = Vec::with_capacity(len);
            for chunk in cur[..byte_len].chunks_exact(2) {
                v.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            cur = &cur[byte_len..];
            hollows.push(v.into_boxed_slice());
        }
        let n_frames = read_u32(&mut cur)? as usize;
        if n_frames != follows.len() || n_frames > cur.len() / 4 {
            return None;
        }
        let mut frames = Vec::with_capacity(n_frames);
        for _ in 0..n_frames {
            let v = read_u32(&mut cur)?;
            let entry = (v != u32::MAX).then_some(v);
            if entry.is_some_and(|idx| idx as usize >= hollows.len()) {
                return None;
            }
            frames.push(entry);
        }
        all.push(Cushion { thing, lies, first, size, below, hollows, frames, lay: None, shown: None });
    }
    if !cur.is_empty() {
        return None;
    }
    Some(Cushions { all, follows, fps })
}

type MeshOrigin<'a> = &'a dyn Fn(&str) -> Option<(PathBuf, String)>;

impl Cushions {
    /// `people` gives how each of the cast is built, and is only asked when there is a cushion, along with
    /// whether every cast rig loaded cleanly without changing origin. `mesh` gives the triangles of a mesh on its
    /// own axes.
    pub(crate) fn open_cached(
        data: &Path,
        plan: &Plan,
        people: impl FnOnce() -> (Vec<Option<Built>>, bool),
        mesh: impl Fn(&str) -> Result<Vec<Triangle>>,
        cast_sig: Option<u64>,
        origin: impl Fn(&str) -> Option<(PathBuf, String)>,
    ) -> Result<Self> {
        let meta = cast_sig.map(|sig| (sig, &origin as MeshOrigin<'_>));
        Self::open_with_cache(data, plan, people, mesh, meta)
    }

    fn open_with_cache(
        data: &Path,
        plan: &Plan,
        people: impl FnOnce() -> (Vec<Option<Built>>, bool),
        mesh: impl Fn(&str) -> Result<Vec<Triangle>>,
        cache: Option<(u64, MeshOrigin<'_>)>,
    ) -> Result<Self> {
        let path = data.join("Cushions.json");
        if !trail::exists(&path) {
            return Ok(Self::default());
        }
        let raw_json = trail::read(&path)?;
        let gives: BTreeMap<String, Gives> = serde_json::from_slice(&raw_json).with_context(|| path.display().to_string())?;
        for (name, it) in &gives {
            it.check().with_context(|| format!("{name} in {}", path.display()))?;
        }
        let first = plan.at(0.0);
        let mut matched: Vec<(usize, String, Vec3, &Gives)> = Vec::new();
        for (thing, (_, name, _)) in plan.things().enumerate() {
            let Some(gives) = gives.get(crate::snow::shape(name)) else { continue };
            let scale = first.things[thing].place.scale;
            // Something as flat as that is not there, and has no way back from the world.
            if !scale.is_finite() || scale.abs().min_element() < 1e-3 {
                continue;
            }
            matched.push((thing, name.to_owned(), scale, gives));
        }
        if matched.is_empty() {
            return Ok(Self::default());
        }
        let cache_state = cache.filter(|_| crate::derived_cache_enabled()).and_then(|(cast_sig, origin)| {
            let mut sigs = Vec::with_capacity(matched.len());
            let mut before = Vec::with_capacity(matched.len());
            for (t, n, s, _) in &matched {
                let (p, st) = origin(n)?;
                before.push((n.clone(), (p.clone(), st.clone())));
                sigs.push((*t, n.clone(), *s, p, st));
            }
            Some((cushions_cache_path(cushions_cache_key(plan, &raw_json, &sigs, cast_sig)), origin, before))
        });
        if let Some((file, _, _)) = &cache_state
            && let Some(cached) = load_cushions_cache(file, plan.fps())
        {
            let _s = heaven_asset::trace::span("stage", "cushions.cache_hit");
            heaven_asset::disk_cache::touch(file);
            return Ok(cached);
        }
        let mut found = Vec::new();
        for (thing, name, scale, gives) in matched {
            let lies = lies(gives.up, scale);
            let mirrored = scale.x * scale.y * scale.z < 0.0;
            let turned = |[a, b, c]: Triangle| if mirrored { [a, c, b] } else { [a, b, c] };
            let triangles: Vec<Triangle> = mesh(&name)?.into_iter().map(|it| turned(it.map(|at| lies * (at * scale)))).collect();
            if let Some(cover) = Cover::new(&triangles, gives.deepest) {
                found.push((thing, lies, gives, cover));
            }
        }
        // Revalidate every matched mesh's resolved path and stamp after fetching so a checkout-local
        // override or concurrent update cannot persist replacement geometry under an older cache key.
        let cache_file =
            cache_state.and_then(|(file, origin, before)| before.iter().all(|(name, expected)| origin(name).as_ref() == Some(expected)).then_some(file));
        if found.is_empty() {
            return Ok(Self::default());
        }
        let (people, people_ok) = people();
        let cache_file = cache_file.filter(|_| people_ok);
        let count = plan.frames() as usize + 1;
        let mut before = before(plan.beats(), plan.bridges(), count);
        let order = order(&mut before);
        let mut all: Vec<Cushion> = found
            .iter()
            .map(|(thing, lies, _, cover)| {
                let below = cover.high.iter().copied().fold(f32::NEG_INFINITY, f32::max) + 0.02;
                Cushion {
                    thing: *thing,
                    lies: *lies,
                    first: cover.first,
                    size: cover.size,
                    below,
                    hollows: Vec::new(),
                    frames: vec![None; count],
                    lay: None,
                    shown: None,
                }
            })
            .collect();
        for frames in order.chunks(AT_ONCE) {
            let held: Vec<Vec<Option<Vec<f32>>>> = frames
                .par_iter()
                .map(|frame| {
                    let moment = plan.at(*frame as f64 / plan.fps());
                    let bodies = bodies(&moment, &people);
                    found.iter().map(|(thing, lies, gives, cover)| cover.held(&moment.things[*thing], *lies, gives.padded, &bodies)).collect()
                })
                .collect();
            for (frame, held) in frames.iter().zip(held) {
                for ((held, it), (_, _, gives, _)) in held.into_iter().zip(&mut all).zip(&found) {
                    it.next(*frame, before[*frame], held, gives, 1.0 / plan.fps() as f32);
                }
            }
        }
        let follows = (0..count).map(|it| it > 0 && before[it] == Some(it - 1)).collect();
        let made = Self { all, follows, fps: plan.fps() };
        if let Some(file) = &cache_file
            && save_cushions_cache(file, &made).is_ok()
        {
            crate::prune_derived_cache();
        }
        Ok(made)
    }

    /// How they lie at a second of the strip, each where its thing is then. `number` says which thing of the picture that is, and gives none
    /// for one that is not in it.
    pub fn lay(&mut self, second: f64, moment: &Moment, number: impl Fn(usize) -> Option<u64>) -> impl Iterator<Item = Soft> {
        let at = (second * self.fps).max(0.0);
        let follows = &self.follows;
        self.all.iter_mut().enumerate().filter_map(move |(index, it)| {
            let thing = moment.things.get(it.thing).filter(|it| it.visible)?;
            let on = number(it.thing)?;
            let dents = it.dents(at, follows)?;
            let place = Affine3A::from_rotation_translation(thing.place.turn * it.lies.conjugate(), thing.place.at);
            Some(Soft { place, below: it.below, ..Soft::new(NUMBER + index as u64, dents, vec![on]) })
        })
    }
}

/// Everybody who is there, with her hips.
fn bodies(moment: &Moment, people: &[Option<Built>]) -> Vec<(Vec3, Vec<Pill>)> {
    let there = moment.people.iter().zip(people).filter(|(person, _)| person.present && !person.body.is_empty());
    let there = there.filter_map(|(person, built)| {
        let built = built.as_ref()?;
        let posed = built.human.place(&built.pose(&person.body));
        Some((posed.bone(built.human.pelvis).at, limbs(&built.human, &posed)))
    });
    there.collect()
}

impl Cover {
    /// The hollow under everybody who touches it where its thing is now.
    fn held(&self, thing: &Thing, lies: Quat, padded: f32, bodies: &[(Vec3, Vec<Pill>)]) -> Option<Vec<f32>> {
        if !thing.visible {
            return None;
        }
        let back = lies * thing.place.turn.conjugate();
        let own = |at: Vec3| back * (at - thing.place.at);
        let (low, high) = (self.first.as_vec2() * CELL, (self.first + IVec2::new(self.size[0] as i32, self.size[1] as i32)).as_vec2() * CELL);
        let near = bodies.iter().filter(|(hips, _)| {
            let hips = own(*hips);
            hips.xy().clamp(low, high).distance(hips.xy()) < REACH
        });
        let limbs: Vec<Pill> = near.flat_map(|it| &it.1).map(|it| Pill::new(own(it.from), own(it.to), it.radius + padded)).collect();
        self.pressed(&limbs)
    }
}

impl Cushion {
    /// How it lies at a frame that comes after `before`, with somebody who holds it down so far.
    fn next(&mut self, frame: usize, before: Option<usize>, held: Option<Vec<f32>>, gives: &Gives, passed: f32) {
        let number = before.and_then(|it| self.frames[it]);
        // Nearly every frame comes right after the last one that was worked out. A new beat goes on from what is kept.
        let was = match (self.lay.take(), number) {
            (Some((last, lay)), Some(_)) if before == Some(last) => Some(lay),
            (_, number) => number.map(|it| self.hollows[it as usize].iter().map(|it| f32::from(*it) / FINE).collect()),
        };
        let now: Option<Vec<f32>> = match (was, held) {
            (None, held) => held,
            (Some(was), None) => Some(was.iter().map(|it| rises(*it, gives, passed)).collect()),
            (Some(was), Some(held)) => Some(was.iter().zip(held).map(|(was, held)| rises(*was, gives, passed).max(held)).collect()),
        };
        let Some(now) = now.filter(|it| it.iter().any(|it| *it >= LEAST)) else { return };
        // Somebody who sits still costs nothing.
        let close = |last: &Hollow| last.iter().zip(&now).all(|(a, b)| (f32::from(*a) / FINE - b).abs() < LEAST / 4.0);
        self.frames[frame] = number.filter(|it| close(&self.hollows[*it as usize])).or_else(|| {
            self.hollows.push(now.iter().map(|it| (it * FINE).round() as u16).collect());
            Some(self.hollows.len() as u32 - 1)
        });
        self.lay = Some((frame, now));
    }

    /// Between two frames of the strip it lies between both.
    fn dents(&mut self, at: f64, follows: &[bool]) -> Option<Arc<Dents>> {
        let last = self.frames.len().checked_sub(1)?;
        // A second that is a frame is that frame, as it is for the plan.
        let at = if (at - at.round()).abs() < 1e-6 { at.round() } else { at };
        let frame = (at as usize).min(last);
        let next = (frame + 1).min(last);
        // The one before a cut stays until the next begins, as the camera does.
        let share = if next == frame || !follows[next] || self.frames[frame] == self.frames[next] { 0.0 } else { (at - frame as f64) as f32 };
        let share = (share * 64.0).round() / 64.0;
        let (frame, share) = if share == 1.0 { (next, 0.0) } else { (frame, share) };
        let ends = [self.frames[frame], self.frames[if share == 0.0 { frame } else { next }]];
        if ends == [None; 2] {
            return None;
        }
        if let Some((known, much, dents)) = &self.shown
            && *known == ends
            && *much == share
        {
            return Some(dents.clone());
        }
        let [from, to] = ends.map(|it| it.map(|it| &self.hollows[it as usize]));
        let deep = |of: Option<&Hollow>, cell: usize| of.map_or(0.0, |it| f32::from(it[cell]) / FINE);
        let dents = Arc::new(tiles(self.first, self.size, |cell| deep(from, cell) * (1.0 - share) + deep(to, cell) * share));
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
        let deep = cover.pressed(&[ball]).unwrap();
        assert!((at(&cover, &deep, 0.0, 0.0) - 0.04).abs() < 1e-3, "{}", at(&cover, &deep, 0.0, 0.0));
        let slope: Vec<f32> = (0..26).map(|it| at(&cover, &deep, it as f32 * 0.01, 0.0)).collect();
        assert!(slope.windows(2).all(|it| it[1] <= it[0] + 1e-5), "it only comes up: {slope:?}");
        assert!(slope[11] > 0.004 && slope[25] < LEAST, "the skin goes along beside the body, and the seam holds it: {slope:?}");
        assert!(slope.windows(2).all(|it| it[0] - it[1] < 0.012), "no step: {slope:?}");
        assert!(cover.pressed(&[Pill::new(Vec3::Z * 0.3, Vec3::Z * 0.3, 0.1)]).is_none(), "nobody touches it");
    }

    #[test]
    fn what_is_under_a_chair_or_behind_its_back_is_no_weight_on_it() {
        let box_of = |high: f32| [vec3(-0.25, -0.25, high), vec3(0.25, -0.25, high), vec3(0.25, 0.25, high), vec3(-0.25, 0.25, high)];
        let (top, under) = (box_of(0.0), box_of(-0.12));
        let triangles = [[top[0], top[1], top[2]], [top[0], top[2], top[3]], [under[0], under[2], under[1]], [under[0], under[3], under[2]]];
        let cover = Cover::new(&triangles, 0.08).unwrap();
        let shin = Pill::new(vec3(0.0, 0.0, -0.45), vec3(0.0, 0.1, -0.2), 0.05);
        assert!(cover.pressed(&[shin]).is_none(), "feet that she pulls in under her chair");
        // The legs of a chair that is one mesh reach the floor, and a pad is thinner than what lies on it.
        let mut whole = triangles.to_vec();
        whole.extend([0, 1].map(|it| [0, 1, 2].map(|corner| triangles[2 + it][corner] - Vec3::Z * 0.33)));
        assert!(Cover::new(&whole, 0.08).unwrap().pressed(&[shin]).is_none(), "feet that she pulls in between its legs");
        let thigh = Pill::new(vec3(0.0, -0.1, -0.03), vec3(0.0, 0.1, -0.03), 0.07);
        let deep = seat().pressed(&[thigh]).unwrap();
        assert!((at(&seat(), &deep, 0.0, 0.0) - 0.08).abs() < 1e-3, "it gives way as far as it can: {}", at(&seat(), &deep, 0.0, 0.0));
        let deep = cover.pressed(&[Pill::new(vec3(0.0, 0.0, 0.03), vec3(0.0, 0.0, 0.03), 0.06)]).unwrap();
        assert!((at(&cover, &deep, 0.0, 0.0) - 0.03).abs() < 1e-3);
        // A round limb leaves a round hollow, without corners.
        let (beside, corner) = (at(&cover, &deep, 0.06, 0.0), at(&cover, &deep, 0.06, 0.06));
        assert!(corner < beside, "{corner} in the corner and {beside} beside it");
    }

    #[test]
    fn a_cushion_that_is_mirrored_or_stretched_looks_the_way_its_side_does() {
        for (up, scale) in [(Vec3::Y, vec3(1.0, -1.0, 1.0)), (vec3(0.0, -0.9, 0.4), vec3(1.0, 1.0, -2.0)), (vec3(0.3, 0.2, 1.0), vec3(3.0, 1.0, 0.5))] {
            // Two ways along the side, which are still along it once it is stretched.
            let (along, aside) = up.normalize().any_orthonormal_pair();
            let side = (along * scale).cross(aside * scale).normalize() * scale.element_product().signum() * along.cross(aside).dot(up).signum();
            assert!((lies(up, scale) * side).distance(Vec3::Z) < 1e-5, "{up} at {scale}: {}", lies(up, scale) * side);
        }
    }

    fn beat(from: u32, until: u32, before: i64, runs_on: bool) -> Beat {
        let row = serde_json::json!({"id": "", "kind": "Line", "in": from, "out": until, "speak": from, "hush": from, "loop": -1, "runsOn": runs_on, "ends": false, "before": before});
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn a_beat_goes_on_where_the_story_comes_from() {
        // The second one comes right after the first, the third after the first as well, and the fourth runs on after that.
        let beats = [beat(0, 10, -1, false), beat(10, 20, 0, false), beat(20, 30, 0, true), beat(30, 40, 2, false)];
        let bridge: Bridge = serde_json::from_value(serde_json::json!({"from": 1, "to": 3, "in": 40, "out": 45})).unwrap();
        let known = before(&beats, &[bridge], 46);
        assert_eq!([0, 5, 10, 20, 30, 40].map(|it| known[it]), [None, Some(4), Some(9), Some(9), Some(29), Some(19)]);
        // A scene without beats is one strip.
        assert_eq!(before(&[], &[], 3), [None, Some(0), Some(1)]);
    }

    #[test]
    fn every_frame_is_worked_out_after_the_one_that_it_comes_after() {
        let mut later = before(&[beat(0, 10, 1, false), beat(10, 20, -1, false)], &[], 20);
        assert_eq!(later[0], Some(19), "a beat that stands before the one it follows on");
        let mut ring = before(&[beat(0, 10, 1, false), beat(10, 20, 0, false)], &[], 20);
        for known in [&mut later, &mut ring] {
            let order = order(known);
            let when = |frame: usize| order.iter().position(|it| *it == frame).unwrap();
            assert_eq!(order.len(), 20);
            assert!((0..20).all(|it| known[it].is_none_or(|before| when(before) < when(it))), "{order:?}");
        }
        assert_eq!(ring.iter().filter(|it| it.is_none()).count(), 1, "a ring begins somewhere");
    }

    /// A cushion of the seat above, of which the hollow in the middle is so deep at each frame.
    fn cushion(deep: &[f32]) -> Cushion {
        let cover = seat();
        let mut made = Cushion {
            thing: 0,
            lies: Quat::IDENTITY,
            first: cover.first,
            size: cover.size,
            below: 0.02,
            hollows: Vec::new(),
            frames: vec![None; deep.len()],
            lay: None,
            shown: None,
        };
        for (frame, deep) in deep.iter().enumerate() {
            let held = (*deep > 0.0).then(|| vec![*deep; cover.high.len()]);
            made.next(frame, None, held, &gives(), 1.0 / 30.0);
        }
        made
    }

    #[test]
    fn between_two_frames_it_lies_between_both_and_before_a_cut_it_waits() {
        let mut made = cushion(&[0.02, 0.04, 0.0, 0.06]);
        let mut deep = |at: f64| made.dents(at, &[false, true, false, true]).map_or(0.0, |it| -it.tiles[0].dents.iter().map(|it| it.high).fold(0.0, f32::min));
        for (at, want) in [(0.0, 0.02), (0.5, 0.03), (1.0, 0.04), (1.5, 0.04), (2.0, 0.0), (2.5, 0.03), (3.0, 0.06), (9.0, 0.06)] {
            assert!((deep(at) - want).abs() < 2e-4, "{} at {at}, and not {want}", deep(at));
        }
        assert!(cushion(&[]).dents(0.0, &[]).is_none());
        // Frame 123 of a strip begins a hair before itself as a second, and has nothing of the one before the cut.
        let second = 123.0 / 30.0 * 30.0;
        assert!(second < 123.0);
        let mut long = [0.0; 124];
        long[122] = 0.04;
        let mut follows = [true; 124];
        follows[123] = false;
        assert!(cushion(&long).dents(second, &follows).is_none(), "the hollow of the beat before");
        // As good as on the next frame, where nobody lies in it any more.
        assert!(cushion(&[0.04, 0.0]).dents(0.999, &[false, true]).is_none());
    }

    #[test]
    fn somebody_who_sits_still_costs_one_hollow_and_leaves_one_when_she_goes() {
        let cover = seat();
        let mut made = cushion(&[0.0; 40]);
        let mut before = None;
        for frame in 0..40 {
            let held = (frame < 20).then(|| vec![0.05; cover.high.len()]);
            made.next(frame, before, held, &gives(), 1.0 / 30.0);
            before = Some(frame);
        }
        assert!((1..20).all(|it| made.frames[it] == made.frames[0]), "she sits still");
        let left = |frame: usize| f32::from(made.hollows[made.frames[frame].unwrap() as usize][0]) / FINE;
        assert!(left(20) < 0.05 && left(39) < left(20) && left(39) > 0.008, "{} and then {}", left(20), left(39));
    }

    #[test]
    fn what_fills_up_slower_than_one_sees_still_comes_all_the_way_up() {
        let cover = seat();
        let mut made = cushion(&[0.0; 1200]);
        for frame in 0..1200 {
            made.next(frame, frame.checked_sub(1), (frame == 0).then(|| vec![0.05; cover.high.len()]), &gives(), 1.0 / 30.0);
        }
        let left = |second: usize| made.frames[second * 30].map_or(0.0, |it| f32::from(made.hollows[it as usize][0]) / FINE);
        // Half of what stays is gone in each four seconds, whatever makes another picture.
        for (from, to) in [(2, 6), (6, 10), (10, 14)] {
            assert!((left(to) / left(from) - 0.5).abs() < 0.03, "{} at {from} s and {} at {to} s", left(from), left(to));
        }
        assert_eq!(left(39), 0.0);
        assert!(made.hollows.len() < 200, "{} hollows", made.hollows.len());
        // A beat that goes on from another place in the strip begins with what lay there.
        let after = left(2);
        made.next(5, Some(60), None, &gives(), 1.0 / 30.0);
        assert!((f32::from(made.hollows[made.frames[5].unwrap() as usize][0]) / FINE - after).abs() < 2e-4);
    }

    #[test]
    fn numbers_that_mean_nothing_are_refused() {
        for wrong in [r#"{"up": [0, 0, 0], "deepest": 0.08}"#, r#"{"up": [0, 0, 1], "deepest": -0.1}"#, r#"{"up": [0, 0, 1], "deepest": 0.1, "keeps": -1}"#] {
            assert!(serde_json::from_str::<Gives>(wrong).unwrap().check().is_err(), "{wrong}");
        }
        assert!(gives().check().is_ok());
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

    #[test]
    fn cushions_cache_roundtrip_is_exact() {
        let path = std::env::temp_dir().join(format!("heaven-cushions-cache-{}.bin", std::process::id()));
        let item = cushion(&[0.02, 0.04, 0.0, 0.06]);
        let orig = Cushions { all: vec![item], follows: vec![false, true, false, true], fps: 30.0 };
        save_cushions_cache(&path, &orig).unwrap();
        let mut loaded = load_cushions_cache(&path, 30.0).unwrap();
        assert_eq!(loaded.follows, orig.follows);
        assert_eq!(loaded.all.len(), 1);
        assert_eq!(loaded.all[0].hollows, orig.all[0].hollows);
        assert_eq!(loaded.all[0].frames, orig.all[0].frames);
        assert_eq!(loaded.all[0].first, orig.all[0].first);
        assert_eq!(loaded.all[0].size, orig.all[0].size);
        assert!(loaded.all[0].dents(0.5, &loaded.follows).is_some());

        // Reject absurd allocation counts.
        let mut corrupt = Vec::from(*CUSHIONS_CACHE_MAGIC);
        corrupt.extend_from_slice(&0u32.to_le_bytes()); // n_follows = 0
        corrupt.extend_from_slice(&u32::MAX.to_le_bytes()); // absurd n_all
        std::fs::write(&path, &corrupt).unwrap();
        assert!(load_cushions_cache(&path, 30.0).is_none());

        // Reject out-of-range hollow indices, mismatched frame counts, and wrong hollow cell lengths.
        let mut bad_idx = cushion(&[0.02, 0.04, 0.0, 0.06]);
        bad_idx.frames[0] = Some(99);
        save_cushions_cache(&path, &Cushions { all: vec![bad_idx], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
        assert!(load_cushions_cache(&path, 30.0).is_none());

        let bad_frames = cushion(&[0.02, 0.04]);
        save_cushions_cache(&path, &Cushions { all: vec![bad_frames], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
        assert!(load_cushions_cache(&path, 30.0).is_none());

        let mut bad_cells = cushion(&[0.02, 0.04, 0.0, 0.06]);
        bad_cells.hollows[0] = vec![0, 1, 2].into_boxed_slice();
        save_cushions_cache(&path, &Cushions { all: vec![bad_cells], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
        assert!(load_cushions_cache(&path, 30.0).is_none());

        let _ = std::fs::remove_file(&path);
    }
}
