//! What people leave in soft ground. A place says in BuildData/Soft.json which of its pieces give way. Whoever stands, kneels or lies on those
//! sinks in and leaves a print. All of it follows from the plan before the first picture, so a second of the strip always shows the same
//! ground, whichever way somebody got there.

use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3, Vec3Swizzles, vec2};
use heaven_anim::{
    Human, Place as Stands, Posed,
    bed::{Bed, Limit},
};
use heaven_asset::{Contact, Dents, Grounds, Print, TILE, trail};
use heaven_render::Soft;
use rayon::prelude::*;
use serde::Deserialize;

use crate::{
    Ground,
    plan::{Moment, Plan, reach::Built},
    snow::shape,
    solid::Solids,
    tracks::{Laid, Over},
};

/// One kind of ground of a place that gives way.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gives {
    /// One of the grounds in assets/grounds.json.
    pub ground: String,
    /// The pieces of the place that give way, by the names of their meshes. A `*` at the end stands for anything, for drifts with a number.
    pub on: Vec<String>,
    /// The surface stays at its place in the world even if exported as movable to let its shape change.
    #[serde(default)]
    pub(crate) fixed: bool,
    /// Metres that somebody sinks who stands on it, and the most that it gives way under anything.
    pub sinks: f32,
    pub deepest: f32,
    /// Metres that a runner is pressed in under its highest point.
    #[serde(default)]
    pub runners: f32,
}

/// Whether the mesh of a piece is one of these names.
pub(crate) fn is_one(names: &[String], mesh: &str) -> bool {
    names.iter().any(|it| it.strip_suffix('*').map_or(it == mesh, |begins| mesh.starts_with(begins)))
}

impl Gives {
    pub fn has(&self, mesh: &str) -> bool {
        is_one(&self.on, mesh)
    }

    /// What gives way in a place: one kind of ground, or a list of them, such as a trodden street between deep drifts. Empty where nothing does.
    pub fn open(data: &Path, place: &str) -> Result<Vec<Self>> {
        let path = data.join("Soft.json");
        if !trail::exists(&path) {
            return Ok(Vec::new());
        }
        let mut all: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())?;
        let kinds = match all.remove(place) {
            None => return Ok(Vec::new()),
            Some(serde_json::Value::Array(kinds)) => kinds,
            Some(one) => vec![one],
        };
        let kinds = kinds.into_iter().map(|it| serde_json::from_value(it).with_context(|| format!("{place} in {}", path.display())));
        let kinds: Vec<Self> = kinds.collect::<Result<_>>()?;
        for it in &kinds {
            let on = it.on.join(", ");
            ensure!(it.deepest > 0.0, "`deepest` has to be more than 0, on {on} of {place} in {}", path.display());
            ensure!((0.0..=it.deepest).contains(&it.runners), "`runners` has to be from 0 to `deepest`, on {on} of {place} in {}", path.display());
        }
        Ok(kinds)
    }
}

/// Metres of one square.
pub(crate) const CELL: f32 = 0.01;
/// Every so many frames of the strip somebody looks where everybody is.
const EVERY: usize = 2;
/// Whoever has a part of the body this near to the ground is carried by it.
const NEAR: f32 = 0.035;
/// The same for a sole. A staging can have somebody stand this far over the snow that one sees, or under it, and then she goes to it.
const STANDS: f32 = 0.07;
/// Seconds in which somebody sinks in or comes out.
const TAKES: f32 = 0.3;
/// Whoever has her hips this far over her feet lies or kneels on nothing.
const UPRIGHT: f32 = 0.6;
/// A print under this depth is none.
pub(crate) const LEAST: f32 = 0.006;
/// Whatever went further than this between two looks did not slide there.
const SLIDES: f32 = 0.8;
/// Degrees at which the edge of a print crumbles. Somebody looks at it from close by, and an upright wall looks cut out.
const CRUMBLES: f32 = 58.0;
/// Metres over the highest print at which snow is no ground any more, such as the cap on a sign that a print lies under.
pub(crate) const UNDER: f32 = 1.0;
/// From this far on nobody sees a print, and it costs nothing.
pub(crate) const FAR: f32 = 40.0;
/// The number of the first kind of ground of the first place in a picture. The others count on, and no place has more than so many kinds.
const NUMBER: u64 = 1 << 20;
const KINDS: u64 = 16;
/// The parts of a sole that press: how far ahead of the ankle, and half their size.
pub(crate) const SOLES: [(f32, Vec2); 3] = [(-0.035, vec2(0.040, 0.045)), (0.045, vec2(0.038, 0.060)), (0.150, vec2(0.050, 0.075))];

/// What a ground is made of, as it gives way in a place.
pub(crate) fn material(grounds: &Grounds, gives: &Gives) -> Result<heaven_asset::Ground> {
    let kind = grounds.find(&gives.ground)?;
    Ok(heaven_asset::Ground { loose: gives.deepest, crumbles: Some(CRUMBLES.max(kind.slope)), ..kind })
}

/// Something that a scene brings along and that people walk on while it is there, such as the fresh snow of a storm.
pub struct Brought {
    /// Its number among the things of the plan, and among the solids of the place.
    pub thing: usize,
    pub piece: usize,
}

/// Lets the ground at a second have what the scene brought by then, and nothing else of that. `way` has the beats that somebody came through.
pub(crate) fn bring(ground: &mut Ground, brought: &[Brought], plan: &Plan, moment: &Moment, way: &[usize], second: f64) {
    if brought.is_empty() {
        return;
    }
    let worn = plan.worn(way, second);
    for it in brought {
        let name = plan.things().nth(it.thing).map_or("", |it| it.0);
        let kept = worn.iter().any(|row| row.who.strip_prefix("Prop_") == Some(name) && row.switch == "there" && row.state != Some("yes"));
        let thing = &moment.things[it.thing];
        let there = thing.visible && !kept;
        if there && ground.solids.place(it.piece) != thing.place.matrix() {
            ground.solids.shift(it.piece, thing.place.matrix());
        }
        ground.solids.hide(it.piece, !there);
    }
}

/// A part of the body that can press.
pub(crate) struct Pad {
    /// The bones between which it lies, and how far along.
    bones: [u16; 2],
    share: f32,
    /// For a sole: where it is and what is up, seen from its ankle.
    pub sole: Option<(Vec3, Vec3)>,
    /// From the middle of the limb down to its skin.
    radius: f32,
    half: Vec2,
}

/// Three under each foot come first of each side, and the left side comes before the right one.
pub(crate) fn pads(human: &Human, sole: f32) -> Vec<Pad> {
    let mut out = Vec::new();
    for side in 0..2 {
        let (ankle, ball) = (human.leg[side].end, human.ball[side]);
        let still = human.still.bone(ankle);
        let ahead = (human.still.bone(ball).at - still.at).with_z(0.0).normalize_or(Vec3::Y);
        let up = still.turn.conjugate() * Vec3::Z;
        for (along, half) in SOLES {
            let spot = (still.at + ahead * along).with_z(-sole);
            let off = Stands::new(spot, Quat::IDENTITY).against(still).at;
            out.push(Pad { bones: [ankle, ball], share: 0.0, sole: Some((off, up)), radius: 0.0, half });
        }
        let mut limb = |bones, share, radius, half| out.push(Pad { bones, share, sole: None, radius, half });
        let (leg, arm) = (&human.leg[side], &human.arm[side]);
        limb([leg.middle, leg.end], 0.0, 0.070, vec2(0.060, 0.075));
        limb([leg.middle, leg.end], 0.5, 0.060, vec2(0.050, 0.150));
        limb([leg.root, leg.middle], 0.55, 0.085, vec2(0.075, 0.160));
        limb([arm.middle, arm.end], 0.0, 0.050, vec2(0.045, 0.060));
        limb([arm.middle, arm.end], 1.0, 0.035, vec2(0.045, 0.080));
    }
    let back = [human.pelvis, human.spine.last().copied().unwrap_or(human.pelvis)];
    for (share, radius, half) in [(0.0, 0.120, vec2(0.160, 0.130)), (0.5, 0.115, vec2(0.150, 0.150)), (1.0, 0.115, vec2(0.170, 0.130))] {
        out.push(Pad { bones: back, share, sole: None, radius, half });
    }
    out
}

/// How a pad lies: its lowest point, which way it goes, and what is up for a sole that is flat enough to press as a whole.
#[derive(Clone, Copy)]
pub(crate) struct Lying {
    pub at: Vec3,
    yaw: f32,
    up: Option<Vec3>,
}

impl Pad {
    pub fn lies(&self, posed: &Posed) -> Lying {
        let [from, to] = self.bones.map(|it| *posed.bone(it));
        let along = to.at - from.at;
        let yaw = (-along.x).atan2(along.y);
        match self.sole {
            Some((off, up)) => Lying { at: from.point(off), yaw, up: Some(from.turn * up).filter(|it| it.z > 0.7) },
            None => Lying { at: from.at.lerp(to.at, self.share) - Vec3::Z * self.radius, yaw, up: None },
        }
    }
}

/// How high the ground is at a foot, and which piece that is.
pub(crate) fn high(solids: &Solids, at: Vec3) -> Option<(f32, usize)> {
    // Branches hang over the snow a little higher than this.
    let (up, down) = (0.3, 0.5);
    let hit = solids.ray(at + Vec3::Z * up, at - Vec3::Z * down, &|_| false)?;
    Some((at.z + up - hit.share * (up + down), hit.piece))
}

/// How high the soft ground is and which kind it is, and none where something else lies on top of it.
fn soft(ground: &Ground, kinds: &[Gives], at: Vec3) -> Option<(f32, usize)> {
    let (high, piece) = high(&ground.solids, at)?;
    let name = shape(ground.solids.name(piece));
    Some((high, kinds.iter().position(|it| it.has(name))?))
}

/// What of it is there while the player walks by himself: nothing of what is `his`.
fn without_his(contacts: &[(Option<usize>, Contact)], his: &[bool]) -> Vec<(Option<usize>, Contact)> {
    contacts.iter().zip(his).filter(|it| !it.1).map(|it| *it.0).collect()
}

/// How far somebody is over the ground that carries her, out of what her soles and all other parts of her are over it. None for somebody
/// in the air. Only a sole is known so well that it can say it.
fn over(soles: f32, rest: f32) -> Option<f32> {
    if soles < STANDS && soles <= rest { Some(soles.max(-STANDS)) } else { (rest < NEAR).then_some(0.0) }
}

/// Where something presses that slid on to a point and a depth, no further apart than `apart`, with the share of the way for each. Without
/// something to slide from, or from too far to have slid, that is only where it is.
fn furrow(from: Option<(Vec3, f32)>, to: (Vec3, f32), apart: f32) -> impl Iterator<Item = (f32, Vec3, f32)> {
    let way = from.map_or(0.0, |it| it.0.xy().distance(to.0.xy()));
    let count = if way > SLIDES { 1 } else { (way / apart).ceil().max(1.0) as usize };
    let (at, deep) = from.unwrap_or(to);
    (1..=count).map(move |it| {
        let share = it as f32 / count as f32;
        (share, at.lerp(to.0, share), deep + (to.1 - deep) * share)
    })
}

/// The height of the highest print. Without any that is under everything.
fn highest(contacts: &[(Option<usize>, Contact)]) -> f32 {
    contacts.iter().map(|it| it.1.at.z).fold(f32::NEG_INFINITY, f32::max)
}

/// Everything that presses into the ground of one place in one scene.
pub struct Prints {
    /// The place whose ground this is.
    pub place: String,
    kinds: Vec<Kind>,
    /// How deep each of the cast has sunk, along the strip.
    sinks: Vec<Vec<f32>>,
    fps: f64,
}

/// One kind of its ground, with what presses into that.
struct Kind {
    /// The things in a picture that give way.
    on: Vec<u64>,
    kind: heaven_asset::Ground,
    /// What presses, and in which beat of the strip.
    contacts: Vec<(Option<usize>, Contact)>,
    /// Which of them the staging has the player leave while he walks by himself, and the others for as long as he does.
    his: Vec<bool>,
    others: Option<Vec<(Option<usize>, Contact)>>,
    /// The names of what gives way, for its numbers after the place changed on disk.
    names: Vec<String>,
    /// The numbers of what the scene brought along of it.
    brought: Vec<u64>,
    /// The number of this ground in a picture.
    number: u64,
    /// Nothing over this height is ground.
    below: f32,
    trod: Option<Trod>,
    /// What he left himself, over all that.
    over: Over,
}

/// The ground after the beats that somebody came through.
struct Trod {
    way: Vec<usize>,
    bed: Bed,
    /// Nobody can go back to before this second without starting anew.
    since: f32,
}

impl Trod {
    /// Everything that pressed on these beats, and what belongs to none.
    fn new(kind: heaven_asset::Ground, contacts: &[(Option<usize>, Contact)], way: &[usize]) -> Self {
        let pressed: Vec<Contact> = contacts.iter().filter(|it| it.0.is_none_or(|beat| way.contains(&beat))).map(|it| it.1).collect();
        Self { way: way.to_vec(), bed: Bed::new(kind, CELL).limited(Limit::default()).with(&pressed), since: f32::NEG_INFINITY }
    }

    /// Whether somebody who came this far goes on so, at a second that this ground still knows.
    fn leads_to(&self, way: &[usize], second: f32) -> bool {
        second >= self.since && self.way.iter().all(|beat| way.contains(beat))
    }

    /// Presses only what the new beats bring, and says how much that was. What was before `since` stays as it lies, for
    /// good.
    fn go_on(&mut self, contacts: &[(Option<usize>, Contact)], way: &[usize], since: Option<f32>) -> usize {
        let mut count = 0;
        if self.way.len() != way.len() {
            let new = contacts.iter().filter(|it| it.0.is_some_and(|beat| way.contains(&beat) && !self.way.contains(&beat)));
            for (_, contact) in new {
                self.bed.press(*contact);
                count += 1;
            }
            self.way = way.to_vec();
        }
        if let Some(since) = since.filter(|it| *it > self.since) {
            self.bed.forget(since);
            self.since = since;
        }
        count
    }
}

/// Somebody at one look along the strip.
struct Look {
    /// Each part of her that can press: how it lies, how far over the ground, and over which kind.
    pads: Vec<(Lying, f32, usize)>,
    /// How far she has to go down from there to stand in the ground that carries her. None when that is a runner or a sledge, or nothing.
    down: Option<f32>,
}

enum GroundArg<'a> {
    Ref(&'a Ground),
    Mut(&'a mut Ground),
}

impl GroundArg<'_> {
    fn as_ref(&self) -> &Ground {
        match self {
            Self::Ref(g) => g,
            Self::Mut(g) => g,
        }
    }

    fn as_mut(&mut self) -> Option<&mut Ground> {
        match self {
            Self::Ref(_) => None,
            Self::Mut(g) => Some(g),
        }
    }
}

const PRINTS_CACHE_MAGIC: &[u8; 8] = b"HPRINTS5";

fn prints_cache_path(key: u64) -> PathBuf {
    crate::derived_cache_root().join(format!("prints/{key:016x}.bin"))
}

fn prints_cache_key(gives: &[Gives], plan: &Plan, ground: &Ground, brought: &[Brought], lies: Option<&Stands>, cast_sig: u64, grounds_src: &str) -> u64 {
    let mut h = DefaultHasher::new();
    PRINTS_CACHE_MAGIC.hash(&mut h);
    plan.key().hash(&mut h);
    plan.frames().hash(&mut h);
    plan.fps().to_bits().hash(&mut h);
    ground.name.hash(&mut h);
    ground.solids.fingerprint().hash(&mut h);
    grounds_src.hash(&mut h);
    cast_sig.hash(&mut h);
    for g in gives {
        g.ground.hash(&mut h);
        g.on.hash(&mut h);
        g.fixed.hash(&mut h);
        g.sinks.to_bits().hash(&mut h);
        g.deepest.to_bits().hash(&mut h);
        g.runners.to_bits().hash(&mut h);
    }
    for b in brought {
        b.thing.hash(&mut h);
        b.piece.hash(&mut h);
    }
    if let Some(lies) = lies {
        for f in [lies.at.x, lies.at.y, lies.at.z, lies.turn.x, lies.turn.y, lies.turn.z, lies.turn.w] {
            f.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_vec3(out: &mut Vec<u8>, v: Vec3) {
    put_f32(out, v.x);
    put_f32(out, v.y);
    put_f32(out, v.z);
}
fn get_u32(cur: &mut &[u8]) -> Option<u32> {
    if cur.len() < 4 {
        return None;
    }
    let v = u32::from_le_bytes(cur[..4].try_into().ok()?);
    *cur = &cur[4..];
    Some(v)
}
fn get_f32(cur: &mut &[u8]) -> Option<f32> {
    Some(f32::from_bits(get_u32(cur)?))
}
fn get_vec3(cur: &mut &[u8]) -> Option<Vec3> {
    Some(Vec3::new(get_f32(cur)?, get_f32(cur)?, get_f32(cur)?))
}
fn get_u8(cur: &mut &[u8]) -> Option<u8> {
    let (&b, rest) = cur.split_first()?;
    *cur = rest;
    Some(b)
}

fn save_prints_cache(path: &Path, sinks: &[Vec<f32>], kinds: &[Kind]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut buf = Vec::with_capacity(64 * 1024);
    buf.extend_from_slice(PRINTS_CACHE_MAGIC);
    put_u32(&mut buf, sinks.len() as u32);
    for row in sinks {
        put_u32(&mut buf, row.len() as u32);
        for &v in row {
            put_f32(&mut buf, v);
        }
    }
    put_u32(&mut buf, kinds.len() as u32);
    for k in kinds {
        put_u32(&mut buf, k.contacts.len() as u32);
        for ((beat, c), &his) in k.contacts.iter().zip(&k.his) {
            put_u32(&mut buf, beat.map_or(u32::MAX, |b| b as u32));
            buf.push(u8::from(his));
            put_f32(&mut buf, c.from);
            put_f32(&mut buf, c.seconds);
            put_vec3(&mut buf, c.at);
            put_vec3(&mut buf, c.normal);
            put_vec3(&mut buf, c.impulse);
            put_f32(&mut buf, c.print.half.x);
            put_f32(&mut buf, c.print.half.y);
            put_f32(&mut buf, c.print.yaw);
            buf.push(u8::from(c.print.oval));
            put_vec3(&mut buf, c.slip);
            match c.comes {
                Some(v) => {
                    buf.push(1);
                    put_f32(&mut buf, v);
                }
                None => buf.push(0),
            }
            put_u32(&mut buf, c.source);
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

type CachedKinds = (Vec<Vec<f32>>, Vec<(Vec<(Option<usize>, Contact)>, Vec<bool>)>);

fn load_prints_cache(path: &Path, expected_kinds: usize) -> Option<CachedKinds> {
    let bytes = std::fs::read(path).ok()?;
    let mut cur = bytes.as_slice();
    if cur.len() < 8 || &cur[..8] != PRINTS_CACHE_MAGIC {
        return None;
    }
    cur = &cur[8..];
    let n_sinks = get_u32(&mut cur)? as usize;
    if n_sinks > cur.len() / 4 {
        return None;
    }
    let mut sinks = Vec::with_capacity(n_sinks);
    for _ in 0..n_sinks {
        let len = get_u32(&mut cur)? as usize;
        if len > cur.len() / 4 {
            return None;
        }
        let mut row = Vec::with_capacity(len);
        for _ in 0..len {
            row.push(get_f32(&mut cur)?);
        }
        sinks.push(row);
    }
    let n_kinds = get_u32(&mut cur)? as usize;
    if n_kinds != expected_kinds || n_kinds > cur.len() / 4 {
        return None;
    }
    let mut kinds = Vec::with_capacity(n_kinds);
    for _ in 0..n_kinds {
        let n = get_u32(&mut cur)? as usize;
        // Minimum serialized size per contact: 4+1+4+4+12+12+12+8+4+1+12+1+4 = 79 bytes.
        if n > cur.len() / 79 {
            return None;
        }
        let mut contacts = Vec::with_capacity(n);
        let mut his = Vec::with_capacity(n);
        for _ in 0..n {
            let b = get_u32(&mut cur)?;
            let beat = (b != u32::MAX).then_some(b as usize);
            let is_his = get_u8(&mut cur)? != 0;
            let from = get_f32(&mut cur)?;
            let seconds = get_f32(&mut cur)?;
            let at = get_vec3(&mut cur)?;
            let normal = get_vec3(&mut cur)?;
            let impulse = get_vec3(&mut cur)?;
            let half = vec2(get_f32(&mut cur)?, get_f32(&mut cur)?);
            let yaw = get_f32(&mut cur)?;
            let oval = get_u8(&mut cur)? != 0;
            let slip = get_vec3(&mut cur)?;
            let comes = if get_u8(&mut cur)? != 0 { Some(get_f32(&mut cur)?) } else { None };
            let source = get_u32(&mut cur)?;
            contacts.push((beat, Contact { from, seconds, at, normal, impulse, print: Print { half, yaw, oval }, slip, comes, source }));
            his.push(is_his);
        }
        kinds.push((contacts, his));
    }
    if !cur.is_empty() {
        return None;
    }
    Some((sinks, kinds))
}

impl Prints {
    /// `people` has how each of the cast is built and how far what she stands on is under her bare soles. `lies` is how the place of the plan
    /// lies in this one, for a place that a scene goes on to. `brought` is hidden again afterwards.
    #[allow(dead_code)]
    pub fn new(gives: &[Gives], plan: &Plan, ground: &mut Ground, brought: &[Brought], lies: Option<&Stands>, people: &[Option<(Built, f32)>]) -> Result<Self> {
        Self::build(gives, plan, GroundArg::Mut(ground), brought, lies, None, || people.iter().collect())
    }

    /// Same as [`Self::new`] with a content-hashed disk cache under `heaven_asset::home()/cache/prints`
    /// and lazy `Built` construction so cache hits skip both skeleton building and solid raycasting.
    /// `build_people` returns `(people, cacheable)`; persistence is suppressed when `cacheable` is `false`.
    pub fn open_cached(
        gives: &[Gives],
        plan: &Plan,
        ground: &mut Ground,
        brought: &[Brought],
        lies: Option<&Stands>,
        cast_sig: Option<u64>,
        build_people: impl FnOnce() -> (Vec<Option<(Built, f32)>>, bool),
    ) -> Result<Self> {
        Self::build_lazy(gives, plan, GroundArg::Mut(ground), brought, lies, cast_sig, build_people)
    }

    /// Same as [`Self::open_cached`] when no scene-brought soft props mutate `ground`.
    pub fn open_shared_cached(
        gives: &[Gives],
        plan: &Plan,
        ground: &Ground,
        lies: Option<&Stands>,
        cast_sig: Option<u64>,
        build_people: impl FnOnce() -> (Vec<Option<(Built, f32)>>, bool),
    ) -> Result<Self> {
        Self::build_lazy(gives, plan, GroundArg::Ref(ground), &[], lies, cast_sig, build_people)
    }

    fn build_lazy(
        gives: &[Gives],
        plan: &Plan,
        ground_arg: GroundArg<'_>,
        brought: &[Brought],
        lies: Option<&Stands>,
        cast_sig: Option<u64>,
        build_people: impl FnOnce() -> (Vec<Option<(Built, f32)>>, bool),
    ) -> Result<Self> {
        let grounds_src = include_str!("../../../assets/grounds.json");
        let cache_file = cast_sig.filter(|_| crate::derived_cache_enabled() && ground_arg.as_ref().solids.cache_stable()).map(|sig| {
            let key = prints_cache_key(gives, plan, ground_arg.as_ref(), brought, lies, sig, grounds_src);
            prints_cache_path(key)
        });
        if let Some(path) = &cache_file
            && let Some((sinks, cached_kinds)) = load_prints_cache(path, gives.len())
        {
            let _s = heaven_asset::trace::span("stage", "prints.cache_hit");
            heaven_asset::disk_cache::touch(path);
            let grounds = Grounds::read(grounds_src)?;
            let ground_final = ground_arg.as_ref();
            let place = &ground_final.name;
            let first = NUMBER + plan.places().iter().position(|it| it == place).unwrap_or_default() as u64 * KINDS;
            let kind = |(number, (gives, (contacts, his))): (u64, (&Gives, (Vec<_>, Vec<_>)))| {
                let kind = material(&grounds, gives)?;
                let brought_ids =
                    brought.iter().filter(|it| gives.has(shape(ground_final.solids.name(it.piece)))).map(|it| crate::stage::number(it.thing)).collect();
                let below = highest(&contacts) + UNDER;
                Ok(Kind {
                    on: Vec::new(),
                    kind,
                    contacts,
                    his,
                    others: None,
                    names: gives.on.clone(),
                    brought: brought_ids,
                    number,
                    below,
                    trod: None,
                    over: Over::default(),
                })
            };
            let kinds = (first..).zip(gives.iter().zip(cached_kinds)).map(kind).collect::<Result<_>>()?;
            return Ok(Self { place: place.into(), kinds, sinks, fps: plan.fps() / EVERY as f64 });
        }
        let (people_owned, people_ok) = build_people();
        let save_path = cache_file.as_deref().filter(|_| people_ok);
        let made = Self::build(gives, plan, ground_arg, brought, lies, save_path, || people_owned.iter().collect())?;
        Ok(made)
    }

    fn build<'p>(
        gives: &[Gives],
        plan: &Plan,
        mut ground_arg: GroundArg<'_>,
        brought: &[Brought],
        lies: Option<&Stands>,
        cache_file: Option<&Path>,
        get_people: impl FnOnce() -> Vec<&'p Option<(Built, f32)>>,
    ) -> Result<Self> {
        let people = get_people();
        let place = &ground_arg.as_ref().name.clone();
        let grounds = Grounds::read(include_str!("../../../assets/grounds.json"))?;
        let parts: Vec<Vec<Pad>> = people.iter().map(|it| it.as_ref().map_or_else(Vec::new, |(built, lift)| pads(&built.human, *lift))).collect();
        let frames: Vec<usize> = (0..=plan.frames() as usize).step_by(EVERY).collect();
        let second = |frame: usize| frame as f64 / plan.fps();
        // For each look what of the things that the scene brings is not there.
        let mut away: Vec<Vec<bool>> = Vec::with_capacity(frames.len());
        let mut looks: Vec<Vec<Option<Look>>> = people.iter().map(|_| Vec::with_capacity(frames.len())).collect();
        let eval_people = |moment: &Moment, ground: &Ground| -> Vec<Option<Look>> {
            (0..people.len())
                .map(|who| {
                    let person = &moment.people[who];
                    let (built, _) = people[who].as_ref().filter(|_| person.present && !person.body.is_empty())?;
                    let posed = built.human.place(&built.pose(&person.body));
                    ground.solids.fetch(posed.bone(built.human.pelvis).at, 2.0);
                    // A binding has the ankle right over the middle of its runner.
                    let rides = built.human.leg.iter().any(|leg| {
                        let ankle = posed.bone(leg.end).at;
                        moment
                            .things
                            .iter()
                            .any(|it| it.visible && it.place.at.xy().distance(ankle.xy()) < 0.1 && (0.0..0.25).contains(&(ankle.z - it.place.at.z)))
                    });
                    let feet = built.human.leg.iter().map(|it| posed.bone(it.end).at.z).fold(f32::INFINITY, f32::min);
                    let upright = built.human.hips(&posed).z - feet > UPRIGHT;
                    let pads: Vec<(Lying, f32, usize)> = parts[who]
                        .iter()
                        .map(|pad| {
                            let lies = pad.lies(&posed);
                            // Only what can reach the ground asks where that is, because a long scene asks it a million times.
                            let near = !rides && (pad.sole.is_some() || !upright);
                            let under = near.then_some(lies.at).and_then(|at| soft(ground, gives, at));
                            under.map_or((lies, f32::INFINITY, 0), |(high, kind)| (lies, lies.at.z - high, kind))
                        })
                        .collect();
                    let low = |sole: bool| pads.iter().zip(&parts[who]).filter(|it| it.1.sole.is_some() == sole).map(|it| it.0.1).fold(f32::INFINITY, f32::min);
                    // The kind of ground under the lowest part of her says how deep.
                    let sinks = pads.iter().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0.0, |it| gives[it.2].sinks);
                    Some(Look { down: over(low(true), low(false)).map(|over| over + sinks), pads })
                })
                .collect()
        };
        if brought.is_empty() {
            let ground_ref = ground_arg.as_ref();
            let per_frame: Vec<Option<Vec<Option<Look>>>> = frames
                .par_iter()
                .map_init(Moment::default, |moment, &frame| {
                    if plan.place_at(second(frame)) != place {
                        return None;
                    }
                    plan.fill_for_prints(second(frame), moment);
                    if let Some(lies) = lies {
                        moment.go(lies);
                    }
                    Some(eval_people(moment, ground_ref))
                })
                .collect();
            for row in per_frame {
                away.push(Vec::new());
                match row {
                    Some(row) => {
                        for (who, item) in row.into_iter().enumerate() {
                            looks[who].push(item);
                        }
                    }
                    None => looks.iter_mut().for_each(|it| it.push(None)),
                }
            }
        } else {
            let ground = ground_arg.as_mut().context("brought soft ground needs mutable Ground")?;
            let mut moment = Moment::default();
            for frame in &frames {
                if plan.place_at(second(*frame)) != place {
                    looks.iter_mut().for_each(|it| it.push(None));
                    away.push(vec![true; brought.len()]);
                    continue;
                }
                plan.fill_for_prints(second(*frame), &mut moment);
                if let Some(lies) = lies {
                    moment.go(lies);
                }
                let way = plan.beat_at(second(*frame)).map(|beat| plan.way(beat)).unwrap_or_default();
                bring(ground, brought, plan, &moment, &way, second(*frame));
                away.push(brought.iter().map(|it| ground.solids.is_away(it.piece)).collect());
                for (who, item) in eval_people(&moment, ground).into_iter().enumerate() {
                    looks[who].push(item);
                }
            }
        }
        let step = EVERY as f32 / plan.fps() as f32;
        let around = (TAKES / 2.0 / step).round() as usize;
        let sinks: Vec<Vec<f32>> = looks
            .iter()
            .map(|looks| {
                (0..looks.len())
                    .map(|at| {
                        let near = &looks[at.saturating_sub(around)..(at + around + 1).min(looks.len())];
                        near.iter().filter_map(|it| it.as_ref()?.down).sum::<f32>() / near.len() as f32
                    })
                    .collect()
            })
            .collect();
        let mut contacts: Vec<Vec<(Option<usize>, Contact)>> = vec![Vec::new(); gives.len()];
        let mut his: Vec<Vec<bool>> = vec![Vec::new(); gives.len()];
        let viewer = plan.cast().position(|it| it.viewer);
        for (who, looks) in looks.iter().enumerate() {
            let mut last: Vec<Option<(Vec3, f32)>> = vec![None; parts[who].len()];
            let mut was: Option<(Option<usize>, &Look)> = None;
            for (index, look) in looks.iter().enumerate() {
                let now = second(frames[index]);
                let beat = plan.beat_at(now);
                let walks = viewer == Some(who) && !plan.directs(now);
                let Some(look) = look else {
                    (last, was) = (vec![None; parts[who].len()], None);
                    continue;
                };
                // Each beat can be the first one that somebody sees, so whoever is in the snow there presses again.
                let before = was.filter(|it| it.0 == beat).map(|it| it.1);
                if before.is_none() {
                    last.fill(None);
                }
                was = Some((beat, look));
                if let Some(ground) = ground_arg.as_mut() {
                    brought.iter().zip(&away[index]).for_each(|(it, away)| ground.solids.hide(it.piece, *away));
                }
                let ground_now: &Ground = ground_arg.as_ref();
                for (number, (lies, gap, kind)) in look.pads.iter().enumerate() {
                    let deep = (sinks[who][index] - gap).min(gives[*kind].deepest);
                    if deep < LEAST {
                        last[number] = None;
                        continue;
                    }
                    let half = parts[who][number].half;
                    let at = lies.at.with_z(lies.at.z - gap);
                    let half_a_print = 0.5 * half.min_element();
                    let went = last[number];
                    if went.is_some_and(|(was, went)| was.xy().distance(at.xy()) < 0.7 * half_a_print && deep < went + 0.006) {
                        continue;
                    }
                    last[number] = Some((at, deep));
                    // A sole lies as the foot does, seen from ground that may slope as well.
                    let normal = lies.up.map_or(Vec3::Z, |up| {
                        let slope = |way: Vec3| soft(ground_now, gives, at + way * 0.04).map_or(0.0, |(high, _)| (high - at.z) / 0.04);
                        let tilt = up.xy() / up.z + vec2(slope(Vec3::X), slope(Vec3::Y));
                        tilt.clamp_length_max(0.3).extend(1.0).normalize()
                    });
                    let speed = before.map_or(0.02, |it| (it.pads[number].0.at.distance(lies.at) / step).clamp(0.02, 4.0));
                    let from = if index == 0 { -1.0 } else { now as f32 - step };
                    // What did not leave the ground since the last look slid here, through all that lies between.
                    for (share, at, deep) in furrow(went, (at, deep), half_a_print) {
                        let contact = Contact {
                            from: from + step * (share - 1.0),
                            seconds: step,
                            at,
                            normal,
                            impulse: Vec3::NEG_Z * speed,
                            print: Print { half, yaw: lies.yaw, oval: true },
                            slip: Vec3::NEG_Z * deep,
                            comes: Some(speed),
                            source: (who * 64 + number) as u32,
                        };
                        contacts[*kind].push((beat, contact));
                        his[*kind].push(walks);
                    }
                }
            }
        }
        if let Some(ground) = ground_arg.as_mut() {
            brought.iter().for_each(|it| ground.solids.hide(it.piece, true));
        }
        let ground_final: &Ground = ground_arg.as_ref();
        let first = NUMBER + plan.places().iter().position(|it| it == place).unwrap_or_default() as u64 * KINDS;
        let kind = |(number, (gives, (contacts, his))): (u64, (&Gives, (Vec<_>, Vec<_>)))| {
            let kind = material(&grounds, gives)?;
            let brought = brought.iter().filter(|it| gives.has(shape(ground_final.solids.name(it.piece)))).map(|it| crate::stage::number(it.thing)).collect();
            let below = highest(&contacts) + UNDER;
            Ok(Kind { on: Vec::new(), kind, contacts, his, others: None, names: gives.on.clone(), brought, number, below, trod: None, over: Over::default() })
        };
        let kinds: Vec<Kind> = (first..).zip(gives.iter().zip(contacts.into_iter().zip(his))).map(kind).collect::<Result<_>>()?;
        if let Some(path) = cache_file
            && ground_final.solids.cache_stable()
            && save_prints_cache(path, &sinks, &kinds).is_ok()
        {
            crate::prune_derived_cache();
        }
        Ok(Self { place: place.into(), kinds, sinks, fps: plan.fps() / EVERY as f64 })
    }

    /// How deep somebody of the cast has sunk at a second of the strip.
    pub fn sinks(&self, who: usize, second: f64) -> f32 {
        let Some(row) = self.sinks.get(who).filter(|it| !it.is_empty()) else { return 0.0 };
        let (first, next, share) = heaven_anim::between(second * self.fps, row.len());
        row[first] + (row[next] - row[first]) * share
    }

    /// Finds what gives way in the place as it stands now. Call it again when that changed on disk.
    pub fn find(&mut self, numbers: impl Fn(&[String]) -> Vec<u64>) {
        self.kinds.iter_mut().for_each(|it| it.on = [numbers(&it.names), it.brought.clone()].concat());
    }

    /// The ground at a second of the strip for somebody who came through these beats, as far as `eye` can see a print. The beat of this second
    /// began at `since`, and as long as that goes on it can come back to any second of it. None on a bridge, see [`Plan::behind`]. One for each
    /// kind of ground. `own` is what he left himself on each of them. `walks` says that he does that by himself in this scene, and then
    /// nobody sees the prints that the staging has of him there.
    pub fn lay(&mut self, way: &[usize], since: Option<f64>, second: f64, eye: Vec3, own: &[Laid], walks: bool) -> impl Iterator<Item = Soft> {
        self.kinds.iter_mut().enumerate().map(move |(number, it)| it.lay(way, since, second, eye, own.get(number), walks))
    }
}

impl Kind {
    fn lay(&mut self, way: &[usize], since: Option<f64>, second: f64, eye: Vec3, own: Option<&Laid>, walks: bool) -> Soft {
        if self.others.is_some() != walks {
            self.trod = None;
            self.others = walks.then(|| without_his(&self.contacts, &self.his));
        }
        let contacts = self.others.as_ref().unwrap_or(&self.contacts);
        let trod = match &mut self.trod {
            Some(trod) if trod.leads_to(way, second as f32) => trod,
            trod => trod.insert(Trod::new(self.kind, contacts, way)),
        };
        trod.go_on(contacts, way, since.map(|it| it as f32));
        let dents = trod.bed.at(second as f32).clone();
        let side = CELL * TILE as f32;
        let near = |first: glam::IVec2| (first.as_vec2() * CELL + side / 2.0).distance(eye.xy()) < FAR;
        let staged = Dents { cell: CELL, tiles: dents.tiles.into_iter().filter(|it| near(it.first)).collect() };
        // Two grounds in one spot would hide each other, so what he left goes into the same one.
        let dents = self.over.lay(staged, own.map_or(&[], |it| &it.dents));
        let below = own.map_or(self.below, |it| self.below.max(it.below));
        Soft { below, ..Soft::new(self.number, Arc::new(dents), self.on.clone()) }
    }
}

#[cfg(test)]
mod tests {
    use glam::vec3;
    use heaven_anim::mannequin;

    use super::*;

    #[test]
    fn whoever_stands_goes_to_the_ground_that_one_sees() {
        assert_eq!(over(0.041, 0.4), Some(0.041), "still at the height of runners that are off");
        assert_eq!(over(-0.02, 0.4), Some(-0.02));
        assert_eq!(over(0.2, 0.01), Some(0.0), "she kneels");
        assert_eq!(over(0.2, 0.3), None, "she jumps");
    }

    #[test]
    fn a_body_at_rest_has_its_soles_on_the_ground() {
        let human = mannequin::human();
        let pads = pads(&human, 0.0);
        let soles: Vec<Lying> = pads.iter().filter(|it| it.sole.is_some()).map(|it| it.lies(&human.still)).collect();
        assert_eq!(soles.len(), 6);
        assert!(soles.iter().all(|it| it.at.z.abs() < 1e-3 && it.up.is_some_and(|up| up.z > 0.99)));
        assert!(pads.iter().filter(|it| it.sole.is_none()).all(|it| it.lies(&human.still).at.z > 0.02), "nothing else is near it");
    }

    #[test]
    fn what_slides_leaves_one_furrow() {
        let half = vec2(0.045, 0.06);
        let press = |at: Vec3, deep: f32| {
            let print = Print { half, yaw: 0.0, oval: true };
            Contact { from: 0.0, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z, print, slip: Vec3::NEG_Z * deep, comes: Some(1.0), source: 0 }
        };
        let looks = [0.0, 0.3, 0.6].map(|x| (Vec3::X * x, 0.05));
        let floor = |contacts: &[Contact]| {
            let mut bed = Bed::new(powder(), CELL).with(contacts);
            bed.at(1.0);
            (0..=60).map(|it| bed.high(vec2(it as f32 * 0.01, 0.0))).fold(f32::NEG_INFINITY, f32::max)
        };
        let apart: Vec<Contact> = looks.iter().map(|it| press(it.0, it.1)).collect();
        assert!(floor(&apart) > -0.01, "three prints have snow between them");
        let slid: Vec<Contact> =
            (0..3).flat_map(|it| furrow((it > 0).then(|| looks[it - 1]), looks[it], 0.5 * half.min_element())).map(|(_, at, deep)| press(at, deep)).collect();
        assert!(floor(&slid) < -0.04, "{}", floor(&slid));
        assert_eq!(furrow(Some((Vec3::X * -3.0, 0.05)), looks[0], 0.02).count(), 1, "a cut to another spot is no slide");
    }

    #[test]
    fn snow_that_a_scene_brings_is_ground_while_it_is_there() {
        let folder = std::env::temp_dir().join(format!("heaven-brought-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // Two pictures in which it waits far below, and two in which it lies on the road.
        let rows = [-90000.0, -90000.0, 0.0, 0.0].map(|high: f32| [0.0, 0.0, high, 0.0, 0.0, 0.0, 1.0]);
        std::fs::write(folder.join("Prop.bin"), rows.as_flattened().iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let plan = serde_json::json!({
            "scene": "Lane", "key": "", "fps": 30, "frames": 3, "place": "Lane", "origin": [0, 0, 0], "yaw": 0, "beats": [], "cast": [], "sounds": [],
            "lamps": [], "props": [{"name": "Fresh_0", "mesh": "/Game/Lane/Meshes/Fresh", "material": "", "size": [1, 1, 1], "file": "Prop.bin", "frames": 4}]
        });
        std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
        let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();

        let flat = |mesh: &str| {
            let high = if mesh.ends_with("Fresh") { 0.04 } else { 0.0 };
            Some(vec![[vec3(-2.0, -2.0, high), vec3(2.0, -2.0, high), vec3(0.0, 2.0, high)]])
        };
        let mut solids = Solids::new(Arc::new(flat));
        let bounds = (Vec3::splat(-2.0), Vec3::splat(2.0));
        solids.stand("/Game/Lane/Meshes/Road", glam::Affine3A::IDENTITY, bounds, false);
        let piece = solids.stand("/Game/Lane/Meshes/Fresh", glam::Affine3A::IDENTITY, bounds, true);
        solids.ready();
        let mut ground = Ground { name: "Lane".into(), solids, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let kinds =
            ["Road", "Fresh"].map(|name| Gives { ground: "packed_snow".into(), on: vec![name.into()], fixed: false, sinks: 0.01, deepest: 0.02, runners: 0.0 });
        let mut foot = |frame: usize| {
            let second = frame as f64 / 30.0;
            bring(&mut ground, &[Brought { thing: 0, piece }], &plan, &plan.at(second), &[], second);
            soft(&ground, &kinds, vec3(0.0, 0.0, 0.02)).map(|(high, kind)| ((high * 100.0).round(), kind))
        };
        assert_eq!([0, 1, 2, 3, 0].map(&mut foot), [Some((0.0, 0)), Some((0.0, 0)), Some((4.0, 1)), Some((4.0, 1)), Some((0.0, 0))]);
    }

    #[test]
    fn a_print_lies_under_the_cap_of_a_sign() {
        let contacts: Vec<_> = [-4.0, -3.9].map(|z| (None, Contact { at: Vec3::Z * z, ..trodden(1)[0].1 })).into();
        let below = highest(&contacts) + UNDER;
        assert!(-3.5 < below && below < -1.0, "the snow beside it is ground, and the cap three metres up is not: {below}");
        assert!(highest(&[]) + UNDER < -1e9, "without a print nothing is");
    }

    /// Two people who tread around for so many beats of three seconds, ten times a second.
    fn trodden(beats: usize) -> Vec<(Option<usize>, Contact)> {
        let step = |i: usize| {
            let (from, turn) = (i as f32 * 0.1, i as f32 * 0.37);
            let at = Vec3::new(turn.sin() * 1.5, turn.cos() * 0.9, 0.0);
            let print = Print { half: vec2(0.045, 0.06), yaw: turn, oval: true };
            let slip = Vec3::NEG_Z * 0.05;
            let contact =
                Contact { from, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z * 0.5, print, slip, comes: Some(0.5), source: (i % 2) as u32 };
            (Some(i / 30), contact)
        };
        (0..beats * 30).map(step).collect()
    }

    /// Each tile has a number of its own whenever it is made, and that says nothing about how it lies.
    fn squares(dents: &Dents) -> Vec<(glam::IVec2, Arc<[heaven_asset::Dent]>)> {
        dents.tiles.iter().map(|it| (it.first, it.dents.clone())).collect()
    }

    fn powder() -> heaven_asset::Ground {
        Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find("powder_snow").unwrap()
    }

    #[test]
    fn whoever_walks_by_himself_leaves_his_own_prints_and_not_the_staged_ones() {
        let press = |x: f32, source: u32| {
            let print = Print { half: vec2(0.045, 0.06), yaw: 0.0, oval: true };
            let (at, slip) = (vec3(x, 0.3, -2.0), Vec3::NEG_Z * 0.05);
            let contact = Contact { from: 0.0, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z, print, slip, comes: Some(1.0), source: source * 64 };
            (Some(0), contact)
        };
        // Somebody else at X 0, the player where the staging has him walk at 1, and where its camera has him at 2.
        let contacts = vec![press(0.0, 1), press(1.0, 0), press(2.0, 0)];
        let mut kind = Kind {
            on: vec![7],
            kind: powder(),
            below: highest(&contacts) + UNDER,
            contacts,
            his: vec![false, true, false],
            others: None,
            names: Vec::new(),
            brought: Vec::new(),
            number: 1,
            trod: None,
            over: Over::default(),
        };
        // His own print at X 0.1, in the same tile as that of the other one, and one that is far from both.
        let mut own = Bed::new(powder(), CELL).with(&[press(0.1, 0).1, press(-3.0, 0).1]);
        let own = Laid { dents: own.at(1.0).tiles.clone(), below: 1.5 };
        let mut deep = |own: Option<&Laid>, walks: bool| {
            let soft = kind.lay(&[0], None, 1.0, Vec3::ZERO, own, walks);
            let high = |x: f32| {
                let square = (vec2(x, 0.3) / CELL).round().as_ivec2();
                let first = square.div_euclid(glam::IVec2::splat(TILE as i32)) * TILE as i32;
                let tiles: Vec<_> = soft.dents.tiles.iter().filter(|it| it.first == first).collect();
                assert!(tiles.len() < 2, "two patches would lie in one spot");
                tiles.first().map_or(0.0, |it| it.dents[((square.y - first.y) * TILE as i32 + square.x - first.x) as usize].high)
            };
            ([-3.0, 0.0, 0.1, 1.0, 2.0].map(|x| high(x) < -0.03), soft.below, soft.id, soft.on)
        };
        let staged = ([false, true, false, true, true], -1.0, 1, vec![7]);
        assert_eq!(deep(None, false), staged, "a film of the staging has all of its prints");
        assert_eq!(deep(Some(&own), true), ([true, true, true, false, true], 1.5, 1, vec![7]));
        assert_eq!(deep(None, false), staged, "and the next film has them again");
    }

    #[test]
    fn a_new_beat_presses_only_what_it_brings_and_the_ground_lies_as_if_it_came_at_once() {
        let contacts = trodden(12);
        let mut trod = Trod::new(powder(), &contacts, &[0]);
        for beat in 0..12 {
            let way: Vec<usize> = (0..=beat).collect();
            let since = beat as f32 * 3.0;
            assert!(trod.leads_to(&way, since));
            assert_eq!(trod.go_on(&contacts, &way, Some(since)), if beat == 0 { 0 } else { 30 }, "beat {beat}");
            assert_eq!(trod.go_on(&contacts, &way, Some(since)), 0, "the next picture brings nothing");
            // A beat that waits for an answer goes back to its start.
            for second in [since + 0.5, since + 2.9, since + 0.1, since + 2.9] {
                assert!(trod.leads_to(&way, second));
                let mut once = Trod::new(powder(), &contacts, &way);
                assert!(squares(trod.bed.at(second)) == squares(once.bed.at(second)), "other prints at second {second}");
            }
        }
        assert!(!trod.leads_to(&(0..12).collect::<Vec<_>>(), 5.0), "what is forgotten has to be pressed anew");
        assert!(!trod.leads_to(&[0, 1, 5], 35.0), "another way leaves other prints");
    }

    #[test]
    fn a_bridge_behind_all_beats_does_not_press_everything_again() {
        // Somebody leaves out two beats of twelve, over a bridge at the end of the strip on which she treads as well.
        let mut contacts = trodden(12);
        let bridge = trodden(13).split_off(360).into_iter().map(|it| (None, it.1));
        contacts.extend(bridge);
        let mut trod = Trod::new(powder(), &contacts, &[0]);
        for beat in 0..7 {
            trod.go_on(&contacts, &(0..=beat).collect::<Vec<_>>(), Some(beat as f32 * 3.0));
        }
        let mut way: Vec<usize> = (0..7).collect();
        for second in [36.0, 36.4] {
            assert!(trod.leads_to(&way, second));
            assert_eq!(trod.go_on(&contacts, &way, None), 0);
            trod.bed.at(second);
        }
        way.push(9);
        assert!(trod.leads_to(&way, 27.0), "the beat after the bridge lies in front of it");
        assert_eq!(trod.go_on(&contacts, &way, Some(27.0)), 30);
        for second in [27.0, 29.9] {
            let mut once = Trod::new(powder(), &contacts, &way);
            assert!(squares(trod.bed.at(second)) == squares(once.bed.at(second)), "other prints at second {second}");
        }
    }

    #[test]
    fn the_ground_of_a_long_scene_stays_small() {
        let contacts = trodden(400);
        let mut trod = Trod::new(powder(), &contacts, &[0]);
        let mut way = Vec::new();
        let mut most = [[0; 2]; 2];
        for beat in 0..400 {
            way.push(beat);
            trod.go_on(&contacts, &way, Some(beat as f32 * 3.0));
            trod.bed.at(beat as f32 * 3.0 + 2.9);
            let half = &mut most[beat / 200];
            *half = std::array::from_fn(|it| half[it].max(trod.bed.keeps()[it]));
        }
        println!("contacts and snapshots in the first half and in the second: {most:?}");
        assert!(most[1][0] <= most[0][0] + 32 && most[1][1] <= 5, "{most:?}");
    }

    #[test]
    fn a_place_says_what_gives_way() {
        let folder = std::env::temp_dir().join(format!("heaven-soft-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(Gives::open(&folder, "Hill").unwrap().is_empty());
        let powder = r#"{"ground": "powder_snow", "on": ["Ground"], "sinks": 0.05, "deepest": 0.08}"#;
        let trodden = r#"{"ground": "packed_snow", "on": ["Lane"], "sinks": 0.01, "deepest": 0.02}"#;
        std::fs::write(folder.join("Soft.json"), format!(r#"{{"Hill": {powder}, "Street": [{trodden}, {powder}]}}"#)).unwrap();
        let hill = Gives::open(&folder, "Hill").unwrap();
        assert_eq!((hill.len(), &hill[0].on, hill[0].deepest, hill[0].runners), (1, &vec!["Ground".to_owned()], 0.08, 0.0));
        let street: Vec<f32> = Gives::open(&folder, "Street").unwrap().iter().map(|it| it.sinks).collect();
        assert_eq!(street, [0.01, 0.05], "a place can have more than one kind");
        assert!(Gives::open(&folder, "Lake").unwrap().is_empty());
        let drifts = Gives { on: vec!["Drift*".into(), "Lane".into()], ..hill[0].clone() };
        assert_eq!(["Drift12", "Lane", "Lane2", "Roof"].map(|it| drifts.has(it)), [true, true, false, false]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn prints_cache_roundtrip_is_exact() {
        let path = std::env::temp_dir().join(format!("heaven-prints-cache-{}.bin", std::process::id()));
        let sinks = vec![vec![0.0, 0.03, 0.05], vec![0.01]];
        let contacts = trodden(3);
        let his: Vec<bool> = (0..contacts.len()).map(|i| i % 2 == 0).collect();
        let kinds = vec![Kind {
            on: Vec::new(),
            kind: powder(),
            contacts: contacts.clone(),
            his: his.clone(),
            others: None,
            names: vec!["Ground".into()],
            brought: Vec::new(),
            number: NUMBER,
            below: 1.0,
            trod: None,
            over: Over::default(),
        }];
        save_prints_cache(&path, &sinks, &kinds).unwrap();
        let (got_sinks, got_kinds) = load_prints_cache(&path, 1).unwrap();
        assert_eq!(got_sinks, sinks);
        assert_eq!(got_kinds.len(), 1);
        assert_eq!(got_kinds[0].1, his);
        assert_eq!(got_kinds[0].0.len(), contacts.len());
        for ((wb, wc), (gb, gc)) in contacts.iter().zip(&got_kinds[0].0) {
            assert_eq!(wb, gb);
            assert_eq!(
                (wc.from, wc.seconds, wc.at, wc.normal, wc.impulse, wc.slip, wc.comes, wc.source),
                (gc.from, gc.seconds, gc.at, gc.normal, gc.impulse, gc.slip, gc.comes, gc.source)
            );
            assert_eq!((wc.print.half, wc.print.yaw, wc.print.oval), (gc.print.half, gc.print.yaw, gc.print.oval));
        }
        assert!(load_prints_cache(&path, 2).is_none());
        // Corrupt header with absurd counts must return None without attempting huge allocations.
        let mut corrupt = Vec::from(*PRINTS_CACHE_MAGIC);
        corrupt.extend_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&path, &corrupt).unwrap();
        assert!(load_prints_cache(&path, 1).is_none());
        let _ = std::fs::remove_file(&path);
    }
}
