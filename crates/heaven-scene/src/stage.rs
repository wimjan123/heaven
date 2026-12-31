//! A scene: the plan says what everybody does, the place stands around them, and a [`Frame`] comes out.

mod flex;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use glam::{Affine3A, Mat3A, Quat, Vec2, Vec3};
use heaven_anim::{
    Shell,
    mount::{Holds, Mount, hold, standing},
    own::{Beat, Goes},
};
use heaven_asset::{
    live::{self, Live},
    trail,
};
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Lamp, LampKind, Lens, Renderer, ShapeId, Thing};
use rayon::prelude::*;

use crate::{
    Cast, Climate, Library, Mood, Moods, Store,
    air::Breath,
    atlas::Atlas,
    before::{at_lips, brought, follows},
    body::Body,
    climate::{self, Leg, Reel, Sorts},
    companion::{Frees, Reaction, Reacts},
    cushions::Cushions,
    ground::Ground,
    lips::{self, Between},
    location::Location,
    own::{Held, Walks, busy},
    owned::Uses,
    performed::Performed,
    place::{PANEL, Place},
    plan::{Moment, OUTFIT, Plan, Who, reach::Built},
    prints::{Brought, Gives, Prints, bring, pads},
    shelter::Shelter,
    snow::{Snow, shape},
    studio::{Room, Studio},
    tracks::{Footfall, Tracks},
};

/// How wide a player who walks sees, in radians.
const PLAYER: f32 = 74.0 * std::f32::consts::PI / 180.0;

/// A foot that is faster than this on the strip is in the air. Metres a second.
const LIFTS: f32 = 0.9;

/// A thing that a scene moves.
struct Prop {
    flex: Option<flex::Flex>,
    thing: Option<(ShapeId, Vec<heaven_render::MaterialId>)>,
    /// The thing of the place that it moves instead.
    actor: String,
    /// What of it is on the card.
    _uses: Option<Uses>,
}

/// Where somebody stands in a room, for each of these places in turn. None for a place of which nobody knows what is solid, and nothing
/// for a scene without weather or visible breath.
fn sheltered<'a>(
    needed: bool,
    store: &Store,
    own: &Path,
    atlas: &Atlas,
    data: &Path,
    places: impl Iterator<Item = &'a str>,
) -> Vec<Option<(Arc<Ground>, Shelter)>> {
    if !needed {
        return Vec::new();
    }
    let one = |name| match Ground::open(store, data, own, atlas, name) {
        Ok(ground) => {
            let shelter = Shelter::open(data, &ground);
            Some((Arc::new(ground), shelter))
        }
        Err(why) => {
            trail::lost(format!("the weather comes into the rooms of {name}: {why:#}"));
            None
        }
    };
    places.map(one).collect()
}

/// The way to a second of the strip through these beats, with the bridges between them, and how far it is into the last part. The
/// strip has every branch behind the one before, so a second of it says nothing about how long somebody was on his way.
fn route(plan: &Plan, way: &[usize], second: f64) -> (Vec<Leg>, f64) {
    let frame = second * plan.fps();
    let bridge = plan.bridges().iter().find(|it| (f64::from(it.start)..f64::from(it.end)).contains(&frame));
    let mut through = way.to_vec();
    match (plan.beat_at(second), bridge) {
        (Some(here), _) if through.last() != Some(&here) => through.push(here),
        // Somebody who asks for a second on a bridge without a story came the way that it was made for.
        (None, Some(bridge)) if through.is_empty() => through = plan.way(bridge.from).into_iter().chain([bridge.from]).collect(),
        _ => {}
    }
    let mut out: Vec<(Leg, u32)> = plan
        .legs(None, &through)
        .into_iter()
        .map(|it| {
            (
                Leg { name: it.beat.map_or_else(String::new, |beat| plan.beats()[beat].id.clone()), seconds: it.frames.len() as f64 / plan.fps() },
                it.frames.start,
            )
        })
        .collect();
    if let Some(bridge) = bridge.filter(|_| plan.beat_at(second).is_none()) {
        out.push((Leg { name: String::new(), seconds: f64::from(bridge.end - bridge.start) / plan.fps() }, bridge.start));
    }
    let inside = out.last().map_or(0.0, |it| (frame - f64::from(it.1)).max(0.0) / plan.fps());
    (out.into_iter().map(|it| it.0).collect(), inside)
}

/// What somebody has to change into during a scene. Each outfit is a whole body of its own, cut for what goes over it.
struct Closet {
    /// What she comes in, and what she has on.
    first: String,
    on: String,
    others: BTreeMap<String, Option<Body>>,
    /// What her steps sound like in each.
    steps: BTreeMap<String, Option<String>>,
}

/// The one whose eyes the camera is, while something hangs before them that is in a hand.
#[derive(Clone, Debug)]
pub struct Carry {
    /// Where he stands. The turn is that of his body against one at rest, which faces [`heaven_anim::AHEAD`].
    pub feet: heaven_anim::Place,
    pub eyes: Vec3,
    /// How his head is turned, against the same rest.
    pub looks: Quat,
    /// The left hand first.
    pub hands: [Option<Holds>; 2],
    /// His hands do what the staging has them do. Then these are not asked, and his body is the staged one, brought to his eyes.
    /// True when it keeps facing the way it does, because his hands are at something that has its place. Otherwise it turns with him.
    pub staged: Option<bool>,
}

impl Closet {
    /// Another outfit on, or the one she came in. One that could not be made leaves her as she is.
    fn change(&mut self, body: &mut Option<Body>, outfit: Option<&str>) {
        let wanted = outfit.unwrap_or(&self.first);
        if wanted == self.on {
            return;
        }
        if let Some(next) = self.others.remove(wanted) {
            let before = std::mem::replace(body, next);
            self.others.insert(std::mem::replace(&mut self.on, wanted.into()), before);
        }
    }
}

/// What somebody has on, as far as her arms and her feet have to know.
#[derive(Clone, Debug, PartialEq)]
struct Wears {
    /// Her place in the cast.
    who: usize,
    /// How far her shoes go down below her soles.
    lift: f32,
    /// What bends with her, by its file, and whether it is above the collar.
    soft: Vec<(String, bool)>,
    /// What hangs from one bone, by its file, that bone and how it lies on it.
    hard: Vec<(String, String, Affine3A)>,
}

/// Another map in which the scene goes on.
struct LoadedNext {
    place: Place,
    /// What each thing of the scene is called here. Empty for one that this place does not have.
    actors: Vec<String>,
}

struct Next {
    name: String,
    map: String,
    /// How the axes of the place where the scene began lie in this one.
    lies: heaven_anim::Place,
    loaded: Option<LoadedNext>,
}

fn needs_shelter(reel: &Reel, place: &Place, next: &[Next]) -> bool {
    !reel.is_empty() || place.air.has_breath() || next.iter().any(|it| it.loaded.as_ref().is_some_and(|l| l.place.air.has_breath()))
}

fn load_next_place(
    gpu: &mut Gpu,
    renderer: &mut Renderer,
    library: &mut Library,
    plan: &Plan,
    map: &str,
    lies: &heaven_anim::Place,
    data: &Path,
) -> Result<LoadedNext> {
    let place = Place::open(gpu, renderer, library, map, data)?;
    let first = plan.at(0.0);
    let actors = plan
        .things()
        .zip(&first.things)
        .map(|((actor, mesh, _), thing)| {
            let shape = mesh.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default();
            if place.has(actor) { actor.to_owned() } else { place.called(shape, Some(lies.point(thing.place.at))).pop().map(|it| it.0).unwrap_or_default() }
        })
        .collect();
    Ok(LoadedNext { place, actors })
}

pub struct Stage {
    pub plan: Plan,
    pub place: Place,
    next: Vec<Next>,
    /// The place that the last picture was in.
    was: String,
    bodies: Vec<Option<Body>>,
    breaths: Vec<Breath>,
    /// What everybody has on now, and what they change into later, whole and ready.
    closets: Vec<Closet>,
    props: Vec<Prop>,
    moment: Moment,
    /// The second of the last picture.
    last: Option<f64>,
    /// The beats somebody came through, for what is worn. Without a story it is the way the scene was staged.
    pub played: Option<Vec<usize>>,
    /// Seconds since the last picture, when somebody plays it. Then hair and cloth go on through an answer and a loop.
    pub passed: Option<f32>,
    /// The second of the strip that this one still comes from, and how much of it is left.
    pub melts: Option<(f64, f32)>,
    /// The hour and the weather that the staging asks for. Without one it is the approved night.
    reel: Reel,
    moods: Moods,
    sky: Live<(Reel, Moods)>,
    /// How hands take hold of something. Whoever reaches for it follows that.
    grips: Live<heaven_clip::Grips>,
    /// Why nobody holds anything after the newest version of that.
    fails: Option<String>,
    /// Goes up when somebody changed that in the data.
    pub round: u32,
    /// Where somebody stands in a room, for wind, snow and breath.
    shelters: Vec<Option<(Arc<Ground>, Shelter)>>,
    /// Only lamps with one of these in their name burn, to see what each one does. All of them when it is empty.
    pub only: Vec<String>,
    /// The player walks through it himself, so the one whose eyes the camera is has no body here.
    pub alone: bool,
    /// Pieces of the place that somebody moved while he walked, such as a door. What the scene moves goes first.
    pub doors: Vec<(String, Affine3A)>,
    /// Whoever moves along with a vehicle, and where she is instead of on her strip. What she holds goes with her.
    pub moves: Vec<(String, crate::Lies)>,
    /// Whoever a vehicle carries, and where it has her hips, hands and feet. What she holds goes with her. When she is the one whose eyes the
    /// camera is, she has a body here as well, without a head.
    pub mounts: Vec<(String, Mount)>,
    /// How somebody who leads the player heeds him, on top of her strip.
    pub reacts: Option<Reacts>,
    reaction: Reaction,
    /// Somebody who performs right now, instead of the staging.
    pub performed: Option<Performed>,
    /// One of the cast by herself before a plain background instead of the scene. Say it with [`Stage::enter_studio`].
    studio: Option<Studio>,
    room: Option<Room>,
    /// The outside of whoever performs, in what she wore then.
    shell: Option<(Wears, Shell)>,
    /// The recording that somebody plays, worked out for her in what she wears.
    take: Option<(Wears, Arc<heaven_clip::Seen>, heaven_anim::Take)>,
    /// How she who stands in the studio was staged, before she performed.
    staged: Vec<heaven_anim::Place>,
    /// The second of the strip in which she did so last.
    reacted: f64,
    /// What is in his hands. Then he has a body here as well, without a head.
    pub carry: Option<Carry>,
    /// The body that he walks in, for a game that asked for one with [`Stage::embodies`].
    stride: Option<Walks>,
    /// Somebody asked for that, also when it could not be made.
    embodied: bool,
    /// Somebody watches the one whose eyes the camera is from outside, so there she has a head.
    pub whole: bool,
    /// Where the picture is seen from, when that is on its way between the staged camera and his own eyes. Whoever it comes from behind has a head.
    pub lens: Option<Vec3>,
    /// What somebody who plays left in the ground of a place, lent for a picture. It is only there in that place.
    pub tracks: Option<Tracks>,
    /// The eyes that he sees this picture with, when they are his own.
    pub eyes: Option<Vec3>,
    /// He walks by himself in this scene, so where the staging would have had him walk there are no prints.
    pub walks: bool,
    /// How those are built, in the order of the cast, as soon as something carries them.
    built: Vec<Option<Built>>,
    people: Cast,
    /// The light of the last picture.
    pub lit: Mood,
    /// The hour and the weather of the last picture, when the scene asks for any.
    pub climate: Option<Climate>,
    /// What everybody wore in the last picture: who, which switch and how it stands.
    wore: Vec<(String, String, String)>,
    /// Who holds which thing of the scene, by the names of both.
    holds: Vec<Option<String>>,
    /// And who holds which lamp of it, and which part of its light comes and goes as that of a flame.
    shines: Vec<(Option<String>, f32)>,
    /// The ground that gives way under everybody, for a place that has any.
    prints: Vec<Prints>,
    /// The parts of a vehicle that can be on the ground in this picture.
    parts: Vec<Part>,
    /// The feet on the ground of everybody whom a vehicle carries: who, which side, and how it was in the last picture.
    stands: HashMap<(usize, usize), Foot>,
    /// What the scene brings along that is ground as well, for each of `snow`.
    brought: Vec<Vec<Brought>>,
    /// The same ground for runners.
    snow: Vec<Snow>,
    /// What gives way under whoever sits on it.
    cushions: Cushions,
    /// What the staging puts between somebody's lips, with `"lips": true` in the prop.
    between: Vec<Between>,
    /// The cues and lines that show the hands of a player who looks for himself.
    shows_hands: BTreeSet<String>,
    /// Root checkout path, atlas, cast signature (`None` once re-equipped after grip reload), initial sole heights,
    /// and initial cast rig origins for lazy loading of secondary places.
    root: PathBuf,
    atlas: Atlas,
    cast_sig: Option<u64>,
    initial_soles: Vec<f32>,
    rig_origins: Vec<crate::cast::RigOrigin>,
}

fn rigs_match(plan: &Plan, people: &Cast, expected: &[crate::cast::RigOrigin]) -> bool {
    plan.cast().len() == expected.len()
        && plan.cast().zip(expected).all(|(who, exp)| {
            who.stays || {
                let short = who.character.rsplit("BP_").next().unwrap_or_default();
                people.rig_origins(short) == *exp
            }
        })
}

fn build_print_people(plan: &Plan, people: &Cast, soles: &[f32], expected: &[crate::cast::RigOrigin]) -> (Vec<Option<(Built, f32)>>, bool) {
    let _s = heaven_asset::trace::span("stage", "stage.prints_built");
    let mut all_ok = rigs_match(plan, people, expected);
    let built = plan
        .cast()
        .zip(soles)
        .map(|(who, &sole)| {
            if who.stays {
                return None;
            }
            match Built::of(who, people) {
                Ok(built) => Some((built, sole)),
                Err(why) => {
                    all_ok = false;
                    trail::lost(format!("{} leaves no prints: {why:#}", who.name));
                    None
                }
            }
        })
        .collect();
    let cacheable = all_ok && rigs_match(plan, people, expected);
    (built, cacheable)
}

fn build_cushion_people(plan: &Plan, people: &Cast, expected: &[crate::cast::RigOrigin]) -> (Vec<Option<Built>>, bool) {
    let mut all_ok = rigs_match(plan, people, expected);
    let built = plan
        .cast()
        .map(|who| {
            if who.stays {
                return None;
            }
            match Built::of(who, people) {
                Ok(built) => Some(built),
                Err(_) => {
                    all_ok = false;
                    None
                }
            }
        })
        .collect();
    let cacheable = all_ok && rigs_match(plan, people, expected);
    (built, cacheable)
}

/// Where everybody and everything of a scene is, for a player who walks in it.
#[derive(Clone, Debug, Default)]
pub struct Around {
    /// The feet of everybody else, by name.
    pub people: Vec<(String, Vec3)>,
    /// Things that the scene moves, by the name of the prop or of their actor in the place.
    pub things: Vec<(String, Affine3A)>,
    /// What the staging has the player hold before him, and not at his lips.
    pub works: Option<Vec3>,
}

/// Something that can be on the ground: a runner, or what has a point.
struct Part {
    mesh: String,
    place: heaven_anim::Place,
    /// It lies on the ground, and is not in somebody's hand.
    rests: bool,
}

impl Part {
    /// Whether a foot is on it and not on the ground.
    fn holds(&self, snow: &Snow, foot: Vec3) -> bool {
        self.rests && snow.carries(&self.mesh, &self.place, foot, 0.03)
    }
}

/// A foot on the ground of somebody whom a vehicle carries.
struct Foot {
    at: Vec3,
    /// Where it left its last print, and which way that points.
    print: Option<(Vec3, f32)>,
}

impl Foot {
    /// How it goes on when it is here now, and whether it leaves a print there. A foot that slides or still comes down does not, and neither does
    /// one that stands where its last print is.
    fn goes(before: Option<&Self>, to: &Footfall, passed: Option<f32>) -> (Self, bool) {
        let stands = passed.is_none_or(|passed| before.is_some_and(|it| it.at.distance(to.at) <= SLOW * passed + 0.001));
        let print = before.and_then(|it| it.print);
        let turned = |yaw: f32| Quat::from_rotation_z(yaw).angle_between(Quat::from_rotation_z(to.yaw));
        let new = stands && print.is_none_or(|(at, yaw)| at.distance(to.at) > 0.04 || turned(yaw) > 0.2);
        (Self { at: to.at, print: if new { Some((to.at, to.yaw)) } else { print } }, new)
    }
}

/// Whether the strip went on to this second by itself in so many seconds. Somebody can hurry on it a little. A line that the player skips, an
/// answer and a wait that begins again all go on elsewhere, and nothing slides there.
fn goes_on(last: Option<f64>, second: f64, passed: f32) -> bool {
    last.is_some_and(|last| (-1e-6..=f64::from(passed) * 2.0 + 0.01).contains(&(second - last)))
}

/// A foot that is slower than this stands, in metres a second.
const SLOW: f32 = 0.5;
/// Metres over soft ground from which a foot begins to go in, and at which it does so all the way.
const COMES_DOWN: [f32; 2] = [0.035, 0.005];

/// How much lower the feet of somebody have to be who stands in soft ground, and not on it. The vehicle that has her there knows nothing of it.
fn goes_in(snow: &Snow, human: &heaven_anim::Human, posed: &heaven_anim::Posed, sole: f32, parts: &[Part]) -> [f32; 2] {
    let soles: Vec<Vec3> = pads(human, sole).iter().filter(|it| it.sole.is_some()).map(|it| it.lies(posed).at).collect();
    let mut each = soles.chunks_exact(soles.len() / 2).map(|soles| {
        if parts.iter().any(|it| it.holds(snow, soles[0])) {
            return 0.0;
        }
        snow.ground.solids.fetch(soles[0], 2.0);
        let gaps = soles.iter().filter_map(|at| snow.gives(*at).map(|(high, sinks)| (at.z - high, sinks)));
        let Some((gap, sinks)) = gaps.min_by(|a, b| a.0.total_cmp(&b.0)) else { return 0.0 };
        let share = ((COMES_DOWN[0] - gap) / (COMES_DOWN[0] - COMES_DOWN[1])).clamp(0.0, 1.0);
        (gap + sinks).clamp(-0.03, 0.05) * share * share * (3.0 - 2.0 * share)
    });
    std::array::from_fn(|_| each.next().unwrap_or(0.0))
}

impl Stage {
    /// Clears interactive playback overrides (`Table::draw`) so a cached stage returns to pure staged playback.
    pub fn reset_play_state(&mut self) {
        self.last = None;
        self.played = None;
        self.passed = None;
        self.melts = None;
        self.alone = false;
        self.doors.clear();
        self.moves.clear();
        self.mounts.clear();
        self.parts.clear();
        self.stands.clear();
        self.between.iter_mut().for_each(|it| it.hangs.lets_go());
        (self.reacts, self.reaction) = (None, Reaction::default());
        self.performed = None;
        self.studio = None;
        self.carry = None;
        self.stride.iter_mut().for_each(Walks::cut);
        self.whole = false;
        self.lens = None;
        self.tracks = None;
        self.eyes = None;
        self.walks = false;
    }

    /// `root` is the checkout: BuildData beside Saved/Scenes with the plan.
    pub fn open(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, root: &Path, scene: &str) -> Result<Self> {
        Self::open_mode(gpu, renderer, library, root, scene, false)
    }

    /// Like [`Self::open`], deferring loading of secondary places until [`Self::prepare_place`] is called for a frame in them.
    pub fn open_lazy(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, root: &Path, scene: &str) -> Result<Self> {
        Self::open_mode(gpu, renderer, library, root, scene, true)
    }

    fn open_mode(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, root: &Path, scene: &str, lazy_next: bool) -> Result<Self> {
        let _span_stage = heaven_asset::trace::span_detail("stage", "stage.open", || scene.to_owned());
        let path = root.join(format!("Saved/Scenes/{scene}/plan.json"));
        let store = library.store.clone();
        // Capture pre-read stamps for grips and any external clips loaded during `Plan::open` so
        // concurrent rewrites cannot bind derived caches to a newer revision's metadata.
        let grips_about = heaven_asset::seen::About::of(&root.join("BuildData/Motion/grips.json"));
        let mut clip_stamps: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut plan = {
            let _s = heaven_asset::trace::span("stage", "stage.plan_open");
            Plan::open(&path, |line| {
                clip_stamps.entry(line.to_owned()).or_insert_with(|| store.stamp(line).ok());
                store.clip(line).map(Arc::new)
            })
            .with_context(|| format!("{scene} has no plan yet. The command `plan {scene}` makes it"))?
        };
        let people = Cast::new(store.clone(), &root.join("BuildData"));
        let rig_origins: Vec<_> = plan
            .cast()
            .map(|who| {
                let short = who.character.rsplit("BP_").next().unwrap_or_default();
                people.rig_origins(short)
            })
            .collect();
        {
            let _s = heaven_asset::trace::span("stage", "stage.plan_equip");
            plan.equip(&people, &root.join("BuildData"))?;
        }
        let map: serde_json::Value = serde_json::from_slice(&trail::read(&path)?)?;
        library.near(plan.places().iter().flat_map(|it| Location::new(&root.join("BuildData"), it).folders()).collect());
        let place = {
            let _s = heaven_asset::trace::span("stage", "stage.place_primary");
            Place::open(gpu, renderer, library, map["map"].as_str().context("a plan without a map")?, &root.join("BuildData"))?
        };
        let (data, montage) = (root.join("BuildData"), root.join(format!("BuildData/Story/{scene}/montage.json")));
        let (own, told) = (root.join("BuildData"), montage.clone());
        let (_, grips) = {
            let _s = heaven_asset::trace::span("stage", "stage.grips_open");
            Live::open(move || heaven_clip::Grips::open(&own))?
        };
        let ((reel, moods), sky) = {
            let _s = heaven_asset::trace::span("stage", "stage.sky_open");
            Live::open(move || {
                let staged: serde_json::Value = if trail::exists(&montage) {
                    serde_json::from_slice(&trail::read(&montage)?).with_context(|| montage.display().to_string())?
                } else {
                    serde_json::Value::Null
                };
                let made = || -> Result<_> { Ok((Reel::new(Sorts::open(&data)?, climate::asked(&staged)?)?, Moods::read(&staged)?)) };
                made().with_context(|| montage.display().to_string())
            })?
        };
        let mut next = Vec::new();
        let atlas = {
            let _s = heaven_asset::trace::span("stage", "stage.atlas_open");
            Atlas::open(&root.join("BuildData"))?
        };
        {
            let _s = heaven_asset::trace::span("stage", "stage.places_next");
            for name in plan.places().into_iter().skip(1) {
                let (Some(home), Some(lies)) = (atlas.find(&name), atlas.across(&name, plan.place_at(0.0))) else { continue };
                let lies = heaven_anim::Place::new(lies.at, Quat::from_rotation_z(lies.yaw));
                let loaded = if lazy_next { None } else { Some(load_next_place(gpu, renderer, library, &plan, &home.map, &lies, &root.join("BuildData"))?) };
                next.push(Next { name, map: home.map.clone(), lies, loaded });
            }
        }
        let mut shelters = {
            let _s = heaven_asset::trace::span("stage", "stage.shelters");
            if lazy_next {
                let mut out =
                    sheltered(needs_shelter(&reel, &place, &next), &store, &library.own, &atlas, &root.join("BuildData"), std::iter::once(plan.place_at(0.0)));
                if !out.is_empty() {
                    out.resize_with(1 + next.len(), || None);
                }
                out
            } else {
                let maps = std::iter::once(plan.place_at(0.0)).chain(next.iter().map(|it: &Next| it.name.as_str()));
                sheltered(needs_shelter(&reel, &place, &next), &store, &library.own, &atlas, &root.join("BuildData"), maps)
            }
        };
        if !lazy_next && shelters.len() < 1 + next.len() && !shelters.is_empty() {
            shelters.resize_with(1 + next.len(), || None);
        }
        let staged_bytes = if trail::exists(&told) { Some(trail::read(&told)?) } else { None };
        let staged: serde_json::Value = match &staged_bytes {
            Some(bytes) => serde_json::from_slice(bytes).with_context(|| told.display().to_string())?,
            None => serde_json::Value::Null,
        };
        let outfits =
            |who: &str| -> Vec<String> { staged["outfits"][who].as_array().into_iter().flatten().filter_map(|it| it.as_str().map(str::to_owned)).collect() };
        let (count, dresser) = (plan.cast().count() as u64, library.dresser.clone());
        let (mut bodies, mut closets) = (Vec::new(), Vec::new());
        {
            let _s_cast = heaven_asset::trace::span("stage", "stage.cast_total");
            // Collect every cast member and alternate outfit wish up front so CPU dressing/baking/packing runs in parallel.
            struct CastJob {
                person_idx: usize,
                round: u64,
                outfit_key: Option<String>,
                who_name: String,
                bones: Vec<String>,
                ask: Result<(String, crate::Wish)>,
            }
            let mut jobs: Vec<CastJob> = Vec::new();
            for (index, who) in plan.cast().enumerate() {
                let first = outfits(&who.name);
                let char_name = who.character.rsplit("BP_").next().unwrap_or_default().to_owned();
                let make_wish = |outfit: &[String]| if outfit.is_empty() { Ok(crate::Wish::default()) } else { dresser.wish(outfit) };
                jobs.push(CastJob {
                    person_idx: index,
                    round: 0,
                    outfit_key: None,
                    who_name: who.name.clone(),
                    bones: who.bones.clone(),
                    ask: make_wish(&first).map(|w| (char_name.clone(), w)),
                });
                let mut closet = Closet { first: first.join(" "), on: first.join(" "), steps: BTreeMap::new(), others: BTreeMap::new() };
                for (round, name) in plan.outfits(&who.name).into_iter().filter(|it| *it != closet.on).enumerate() {
                    let outfit: Vec<String> = name.split(' ').map(str::to_owned).collect();
                    jobs.push(CastJob {
                        person_idx: index,
                        round: round as u64 + 1,
                        outfit_key: Some(name.to_owned()),
                        who_name: who.name.clone(),
                        bones: who.bones.clone(),
                        ask: make_wish(&outfit).map(|w| (char_name.clone(), w)),
                    });
                    closet.steps.insert(name.into(), dresser.steps(&who.name, &outfit));
                }
                closet.steps.insert(closet.on.clone(), dresser.steps(&who.name, &first));
                closets.push(closet);
            }
            bodies.resize_with(count as usize, || None);
            let ok_indices: Vec<usize> = jobs.iter().enumerate().filter_map(|(i, j)| j.ask.is_ok().then_some(i)).collect();
            let asks: Vec<(String, crate::Wish)> = ok_indices.iter().map(|&i| jobs[i].ask.as_ref().unwrap().clone()).collect();
            let mut results: Vec<Option<Result<crate::Person>>> = (0..jobs.len()).map(|_| None).collect();
            for (slot, res) in ok_indices.into_iter().zip(library.people_in(gpu, renderer, &asks)?) {
                results[slot] = Some(res);
            }
            for (job, res) in jobs.into_iter().zip(results) {
                let person = match (job.ask, res) {
                    (Err(why), _) => Err(why),
                    (Ok(_), Some(res)) => res,
                    (Ok(_), None) => unreachable!(),
                };
                let body = person.and_then(|person| Body::new(person, (job.person_idx as u64 + 1 + job.round * count) << 20, &job.bones, plan.controls()));
                match job.outfit_key {
                    None => bodies[job.person_idx] = body.map_err(|error| trail::lost(format!("{} stays away: {error:#}", job.who_name))).ok(),
                    Some(name) => match body {
                        Ok(body) => drop(closets[job.person_idx].others.insert(name, Some(body))),
                        Err(error) => trail::lost(format!("{} does not change into {name}: {error:#}", job.who_name)),
                    },
                }
            }
        }
        // A shape of several parts has a number behind the name of each.
        let held = |name: &str| {
            let known = &staged["props"];
            known.get(name).or_else(|| known.get(name.rsplit_once('_')?.0))?["held"].as_str()
        };
        let holds: Vec<Option<String>> = plan.things().map(|(name, ..)| Some(held(name)?.split('.').next()?.to_owned())).collect();
        let at_lips = |name: &str| {
            let known = &staged["props"];
            let about = known.get(name).or_else(|| known.get(name.rsplit_once('_')?.0));
            about.is_some_and(|it| it["lips"] == true && it["held"].as_str().is_some_and(|it| it.ends_with(".head")))
        };
        let between = plan
            .cast()
            .enumerate()
            .map(|(who, about)| {
                let hers = plan.things().zip(&holds).enumerate().filter(|(_, ((name, ..), by))| by.as_ref() == Some(&about.name) && at_lips(name));
                Between { who, things: hers.map(|it| it.0).collect(), hangs: Default::default() }
            })
            .filter(|it| !it.things.is_empty())
            .collect();
        let shows_hands = [&staged["cues"], &staged["lines"]]
            .into_iter()
            .flat_map(|it| it.as_object().into_iter().flatten())
            .filter(|(_, it)| it["hands"] == true || it["hands"] == "there")
            .map(|(name, _)| name.clone())
            .collect();
        // A lamp hangs on somebody, or on a thing that somebody holds.
        let shines = plan.lamps().map(|name| {
            let lamp = &staged["lamps"][name];
            let on = lamp["at"].as_str().or_else(|| held(lamp["at"]["prop"].as_str()?));
            (on.and_then(|it| Some(it.split_once('.')?.0.to_owned())), lamp["flickers"].as_f64().unwrap_or(0.0) as f32)
        });
        let shines = shines.collect();
        {
            let _s = heaven_asset::trace::span("stage", "stage.plan_hang");
            plan.hang(held)?;
        }
        let mut props = Vec::new();
        let first = plan.at(0.0);
        {
            let _s_props = heaven_asset::trace::span("stage", "stage.props_total");
            for (index, (name, mesh, material)) in plan.things().enumerate() {
                // A scene that brings a shape that the place already has, such as the cabin of a lift, means that one.
                let shape = mesh.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default();
                let actor = if place.has(name) { Some(name.to_owned()) } else { place.called(shape, Some(first.things[index].place.at)).pop().map(|it| it.0) };
                let own = actor.is_none();
                let (thing, uses) = if own {
                    let materials = if material.is_empty() { vec![] } else { vec![material.to_owned()] };
                    let (mut loaded, uses) = library.load(gpu, renderer, &[(mesh.to_owned(), materials.clone())])?;
                    // Without its shape a thing is not there, and the scene goes on.
                    let thing = loaded.remove(0).and_then(|(shape, _)| {
                        let dressed = library.dress(mesh, &materials);
                        dressed.map_err(|error| trail::lost(format!("{name} is not there: {error:#}"))).ok().map(|it| (shape, it))
                    });
                    (thing, Some(uses))
                } else {
                    (None, None)
                };
                let mut thing = thing;
                let flex = if let Some(file) = map["props"][index]["flex"].as_str() {
                    let (shape, materials) = thing.as_mut().context("a flexible prop needs its own mesh")?;
                    let (id, flex) = flex::Flex::open(&path.with_file_name(file), mesh, materials, library, gpu, renderer)?;
                    *shape = id;
                    Some(flex)
                } else {
                    None
                };
                props.push(Prop { thing, flex, actor: actor.unwrap_or_default(), _uses: uses });
            }
        }
        // Each place of the scene says for itself what gives way there.
        let initial_soles: Vec<f32> = bodies.iter().map(|b| b.as_ref().map_or(0.0, Body::sole)).collect();
        let cast_sig = {
            let mut h = DefaultHasher::new();
            plan.name().hash(&mut h);
            plan.key().hash(&mut h);
            plan.motion_sig().hash(&mut h);
            staged_bytes.hash(&mut h);
            grips_about.hash(&mut h);
            for clip in plan.external_body_clips() {
                clip.hash(&mut h);
                clip_stamps.get(clip).hash(&mut h);
            }
            for ((who, &sole), rig) in plan.cast().zip(&initial_soles).zip(&rig_origins) {
                who.name.hash(&mut h);
                who.character.hash(&mut h);
                rig.hash(&mut h);
                who.bones.hash(&mut h);
                sole.to_bits().hash(&mut h);
            }
            h.finish()
        };
        let (mut prints, mut snow, mut all_brought) = (Vec::new(), Vec::new(), Vec::new());
        let first = (0usize, plan.place_at(0.0).to_owned(), None, &place);
        let gives = std::iter::once(first).chain(
            next.iter()
                .enumerate()
                .filter_map(|(i, it): (usize, &Next)| it.loaded.as_ref().map(|loaded| (i + 1, it.name.clone(), Some(&it.lies), &loaded.place))),
        );
        {
            let _s_prints = heaven_asset::trace::span("stage", "stage.prints_total");
            for (place_idx, name, lies, place) in gives {
                let gives = Gives::open(&root.join("BuildData"), &name)?;
                if gives.is_empty() {
                    continue;
                }
                let place_cast_sig = rigs_match(&plan, &people, &rig_origins).then_some(cast_sig);
                let build_people = || build_print_people(&plan, &people, &initial_soles, &rig_origins);
                // Fresh snow that comes with a scene carries people as well, while it is there.
                let soft = |mesh: &str| gives.iter().any(|it| it.has(shape(mesh)));
                let own_soft: Vec<(usize, String)> =
                    plan.things().enumerate().filter(|(index, it)| props[*index].thing.is_some() && soft(it.1)).map(|(i, it)| (i, it.1.to_owned())).collect();
                let shelter_ground = shelters.get(place_idx).and_then(Option::as_ref).map(|(g, _)| Arc::clone(g));
                let (mut trod, snow_one, brought) = if own_soft.is_empty()
                    && let Some(shared_ground) = shelter_ground
                {
                    let trod = {
                        let _s = heaven_asset::trace::span("stage", "stage.prints_new");
                        Prints::open_shared_cached(&gives, &plan, &shared_ground, lies, place_cast_sig, build_people)?
                    };
                    let snow_one = {
                        let _s = heaven_asset::trace::span("stage", "stage.snow_new");
                        Snow::new_shared(&root.join("BuildData"), &gives, shared_ground)?
                    };
                    (trod, snow_one, Vec::new())
                } else {
                    let mut ground = {
                        let _s = heaven_asset::trace::span("stage", "stage.prints_ground_open");
                        Ground::open(&store, &root.join("BuildData"), &library.own, &atlas, &name)?
                    };
                    let brought =
                        own_soft.iter().map(|(thing, mesh)| Ok(Brought { thing: *thing, piece: ground.bring(&store, mesh)? })).collect::<Result<Vec<_>>>()?;
                    let trod = {
                        let _s = heaven_asset::trace::span("stage", "stage.prints_new");
                        Prints::open_cached(&gives, &plan, &mut ground, &brought, lies, place_cast_sig, build_people)?
                    };
                    let snow_one = {
                        let _s = heaven_asset::trace::span("stage", "stage.snow_new");
                        Snow::new(&root.join("BuildData"), &gives, ground)?
                    };
                    (trod, snow_one, brought)
                };
                trod.find(|names| place.numbers(names));
                prints.push(trod);
                snow.push(snow_one);
                all_brought.push(brought);
            }
        }
        let cushions = {
            let _s = heaven_asset::trace::span("stage", "stage.cushions_open");
            let cushion_cast_sig = rigs_match(&plan, &people, &rig_origins).then_some(cast_sig);
            Cushions::open_cached(
                &root.join("BuildData"),
                &plan,
                || build_cushion_people(&plan, &people, &rig_origins),
                |mesh| crate::ground::triangles(&store, mesh),
                cushion_cast_sig,
                |mesh| Some((store.raw_path(mesh), store.stamp(mesh).ok()?)),
            )?
        };
        Ok(Self {
            plan,
            place,
            next,
            was: String::new(),
            bodies,
            breaths: Vec::new(),
            closets,
            props,
            moment: Moment::default(),
            last: None,
            played: None,
            passed: None,
            melts: None,
            reel,
            moods,
            sky,
            grips,
            fails: None,
            round: 0,
            shelters,
            only: Vec::new(),
            alone: false,
            doors: Vec::new(),
            moves: Vec::new(),
            mounts: Vec::new(),
            reacts: None,
            reaction: Reaction::default(),
            performed: None,
            studio: None,
            staged: Vec::new(),
            room: None,
            shell: None,
            take: None,
            reacted: 0.0,
            carry: None,
            stride: None,
            embodied: false,
            whole: false,
            lens: None,
            tracks: None,
            eyes: None,
            walks: false,
            built: Vec::new(),
            people,
            lit: Mood::default(),
            climate: None,
            wore: Vec::new(),
            holds,
            shines,
            prints,
            parts: Vec::new(),
            stands: HashMap::new(),
            brought: all_brought,
            snow,
            cushions,
            between,
            shows_hands,
            root: root.to_path_buf(),
            atlas,
            cast_sig: Some(cast_sig),
            initial_soles,
            rig_origins,
        })
    }

    /// Ensure the secondary place used at `second` is loaded (when opened with [`Self::open_lazy`]).
    /// Returns `true` if a previously unloaded secondary place was loaded during this call.
    pub fn prepare_place(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, second: f64) -> Result<bool> {
        let here = self.plan.place_at(second);
        let Some(idx) = self.next.iter().position(|it| it.name == here && it.loaded.is_none()) else {
            return Ok(false);
        };
        let _s = heaven_asset::trace::span_detail("stage", "stage.prepare_place", || here.to_owned());
        let data = self.root.join("BuildData");
        let name = self.next[idx].name.clone();
        let map = self.next[idx].map.clone();
        let lies = self.next[idx].lies;
        let loaded = load_next_place(gpu, renderer, library, &self.plan, &map, &lies, &data)?;
        let need_shelter = !self.reel.is_empty() || loaded.place.air.has_breath();
        if need_shelter {
            if self.shelters.len() < 1 + self.next.len() {
                self.shelters.resize_with(1 + self.next.len(), || None);
            }
            if self.shelters[idx + 1].is_none() {
                let mut one = sheltered(true, &library.store, &library.own, &self.atlas, &data, std::iter::once(name.as_str()));
                if let Some(entry) = one.pop() {
                    self.shelters[idx + 1] = entry;
                }
            }
        }
        let gives = Gives::open(&data, &name)?;
        if !gives.is_empty() {
            let place_cast_sig = self.cast_sig.filter(|_| rigs_match(&self.plan, &self.people, &self.rig_origins));
            let build_people = || build_print_people(&self.plan, &self.people, &self.initial_soles, &self.rig_origins);
            let soft = |mesh: &str| gives.iter().any(|it| it.has(shape(mesh)));
            let own_soft: Vec<(usize, String)> = self
                .plan
                .things()
                .enumerate()
                .filter(|(index, it)| self.props[*index].thing.is_some() && soft(it.1))
                .map(|(i, it)| (i, it.1.to_owned()))
                .collect();
            let shelter_ground = self.shelters.get(idx + 1).and_then(Option::as_ref).map(|(g, _)| Arc::clone(g));
            let (mut trod, snow_one, brought) = if own_soft.is_empty()
                && let Some(shared_ground) = shelter_ground
            {
                let trod = Prints::open_shared_cached(&gives, &self.plan, &shared_ground, Some(&lies), place_cast_sig, build_people)?;
                let snow_one = Snow::new_shared(&data, &gives, shared_ground)?;
                (trod, snow_one, Vec::new())
            } else {
                let mut ground = Ground::open(&library.store, &data, &library.own, &self.atlas, &name)?;
                let brought = own_soft
                    .iter()
                    .map(|(thing, mesh)| Ok(Brought { thing: *thing, piece: ground.bring(&library.store, mesh)? }))
                    .collect::<Result<Vec<_>>>()?;
                let trod = Prints::open_cached(&gives, &self.plan, &mut ground, &brought, Some(&lies), place_cast_sig, build_people)?;
                let snow_one = Snow::new(&data, &gives, ground)?;
                (trod, snow_one, brought)
            };
            trod.find(|names| loaded.place.numbers(names));
            self.prints.push(trod);
            self.snow.push(snow_one);
            self.brought.push(brought);
        }
        self.next[idx].loaded = Some(loaded);
        Ok(true)
    }

    /// Everything as it is at a second of the strip.
    pub fn frame(&mut self, second: f64, frame: &mut Frame) {
        // Time that goes back or skips ahead is a cut for everything that swings.
        let last = self.last.replace(second);
        let passed = self.passed.or(last.map(|last| second - last).filter(|passed| (0.0..0.2).contains(passed)).map(|passed| passed as f32));
        frame.shifts.clear();
        frame.wrinkles.clear();
        frame.lamps.clear();
        frame.things.clear();
        frame.bones.clear();
        frame.hazes.clear();
        frame.hair.clear();
        frame.viewers.clear();
        frame.seconds = second as f32;
        // Somebody may come into a scene right in front of the lens.
        frame.hides = 0.0;
        if let Some(live) = &self.performed
            && self.plan.learn(live.curves.iter().flatten().map(|it| it.0.as_str()))
        {
            let worn = self.bodies.iter_mut().chain(self.closets.iter_mut().flat_map(|it| it.others.values_mut()));
            worn.flatten().for_each(|body| body.follows(self.plan.controls()));
        }
        self.plan.fill(second, &mut self.moment);
        if let Some((from, share)) = self.melts {
            let from = self.plan.at(from);
            // An answer that begins with another shot is there at once.
            let cuts = !self.alone && matches!((&self.moment.view, &from.view), (Some(to), Some(from)) if to.cuts(from));
            if !cuts {
                self.moment.melt(&from, share);
            }
        }
        // The other map lies in the same world, so everything goes there as it stands and only the axes are others.
        let here = self.plan.place_at(second).to_owned();
        let next = self.next.iter().position(|it| it.name == here);
        if let Some(next) = next {
            self.moment.go(&self.next[next].lies);
        }
        if !self.was.is_empty() && self.was != here {
            frame.cut = true;
            self.breaths.clear();
        }
        self.was = here;
        for (who, lies) in &self.moves {
            let Some(index) = self.plan.cast().position(|it| it.name == *who) else { continue };
            let Some(root) = self.moment.people[index].body.first().copied() else { continue };
            // Only over the ground and around: how she leans is hers.
            let ahead = root.turn * heaven_anim::AHEAD;
            let turned = Quat::from_rotation_z(lies.yaw - (-ahead.x).atan2(ahead.y));
            let moved = heaven_anim::Place::new(lies.at - turned * root.at, turned);
            self.moment.people[index].body[0] = root.within(&moved);
            for (thing, _) in self.moment.things.iter_mut().zip(&self.holds).filter(|(_, by)| by.as_ref() == Some(who)) {
                thing.place = heaven_anim::Place { scale: thing.place.scale, ..thing.place.within(&moved) };
            }
        }
        let way = self.played.clone().unwrap_or_else(|| self.plan.beat_at(second).map(|beat| self.plan.way(beat)).unwrap_or_default());
        if let Some(at) = self.snow.iter().position(|it| it.place == self.was)
            && let Some(ground) = self.snow[at].ground.as_mut()
        {
            bring(ground, &self.brought[at], &self.plan, &self.moment, &way, second);
        }
        self.sink(second);
        self.strides();
        self.mount();
        self.carries();
        self.melt();
        let lifted = self.rest();
        let passed_here = passed.filter(|_| !frame.cut);
        self.tread(&way, second, passed_here, passed_here.filter(|it| goes_on(last, second, *it)), &lifted);
        self.react(second, passed);
        // What she has on decides which face she has, and what her arms go around when she performs.
        let worn = self.plan.worn(&way, second);
        for ((who, body), closet) in self.plan.cast().zip(&mut self.bodies).zip(&mut self.closets) {
            closet.change(body, worn.iter().find(|it| it.who == who.name && it.switch == OUTFIT).and_then(|it| it.state));
        }
        self.staged.clear();
        if let Some(index) = self.studio.as_ref().and_then(|studio| self.plan.cast().position(|it| it.name == studio.who)) {
            self.staged.clone_from(&self.moment.people[index].body);
        }
        self.perform(&way, second);
        self.hang_from_lips(second, passed.filter(|_| !frame.cut));
        if self.studio.is_some() {
            self.stand_in_studio(&way, second, passed, frame);
            return;
        }
        let climate = self.climate(&way, second);
        self.climate = (!self.reel.is_empty()).then(|| climate.clone());
        let mood = self.mood(&way, second);
        self.lit = mood.clone();
        let moment = &self.moment;
        let worn = self.plan.worn(&way, second);
        self.wore = worn.iter().filter_map(|it| Some((it.who.to_string(), it.switch.to_string(), it.state?.to_string()))).collect();

        let names: Vec<&str> = self.plan.things().map(|(name, ..)| name).collect();
        let mut moved: HashMap<&str, Option<Affine3A>> = HashMap::new();
        let mut shown = vec![false; names.len()];
        for (index, (name, thing)) in names.iter().zip(&moment.things).enumerate() {
            // A thing that somebody puts down later is there from that moment on.
            let there = worn.iter().find(|it| it.who.strip_prefix("Prop_") == Some(name) && it.switch == "there").map(|it| it.state == Some("yes"));
            let at = (thing.visible && there.unwrap_or(true)).then(|| thing.place.matrix());
            shown[index] = at.is_some();
            match (&self.props[index].thing, at) {
                (Some((shape, materials)), Some(place)) => {
                    let bend = self.props[index].flex.as_ref().map(|flex| flex.pose(second * self.plan.fps(), place, frame));
                    frame.things.push(Thing {
                        id: number(index),
                        shape: *shape,
                        place: if bend.is_some() { Affine3A::IDENTITY } else { place },
                        materials: materials.clone(),
                        bend,
                        seen: true,
                        shadow: true,
                        person: true,
                    });
                }
                (Some(_), None) => {}
                (None, at) => {
                    moved.insert(next.and_then(|it| self.next[it].loaded.as_ref()).map_or(&self.props[index].actor, |it| &it.actors[index]), at);
                }
            }
        }
        for (name, place) in &self.doors {
            moved.entry(name).or_insert(Some(*place));
        }
        let lit = |name: &str| crate::place::lit(&self.only, name);
        let active_place = next.and_then(|it| self.next[it].loaded.as_ref()).map_or(&self.place, |it| &it.place);
        active_place.stand(&moved, lit, &climate, &mood, frame);
        let air = &active_place.air;
        for (index, ((_, mesh, _), thing)) in self.plan.things().zip(&moment.things).enumerate().filter(|it| it.1.1.visible) {
            air.smokes(number(index), mesh, &thing.place.matrix(), &climate, frame);
        }
        // Only where there is weather, only when the staging asks for wind, and not for somebody in a room.
        let gust = if self.climate.is_some() || active_place.air.day.is_some() { climate.gust(second as f32) } else { Vec3::ZERO };
        let breath = air.has_breath() && lit("Smoke");
        if !breath || passed.is_none() {
            self.breaths.clear();
        }
        if breath {
            self.breaths.resize_with(self.bodies.len(), Breath::default);
        }
        let shelter = self.shelters.get(next.map_or(0, |it| it + 1)).and_then(Option::as_ref).filter(|_| breath || gust != Vec3::ZERO);

        let cast: Vec<_> = self.plan.cast().collect();
        let active_count = self.bodies.iter().filter(|b| b.is_some()).count();
        if active_count > 1 {
            let alone = self.alone;
            let has_carry = self.carry.is_some();
            let has_stride = self.stride.as_ref().is_some_and(Walks::is_on);
            let mounts = &self.mounts;
            let stage_lens = self.lens;
            let view_at = moment.view.as_ref().filter(|_| !alone).map(|it| it.at);
            let results: Vec<(Option<Frame>, Vec3, Option<(Vec3, Vec3)>)> = self
                .bodies
                .par_iter_mut()
                .zip(&moment.people)
                .zip(&cast)
                .map(|((body, person), who)| {
                    let Some(body) = body.as_mut().filter(|_| {
                        person.present
                            && !person.body.is_empty()
                            && !(alone && who.viewer && !has_carry && !has_stride && !mounts.iter().any(|it| it.0 == who.name))
                    }) else {
                        return (None, Vec3::ZERO, None);
                    };
                    let switches: HashMap<&str, &str> = worn.iter().filter(|it| it.who == who.name).filter_map(|it| Some((it.switch, it.state?))).collect();
                    let head = person.body[0].at + Vec3::Z * 1.4;
                    let indoors = shelter.is_some_and(|(ground, shelter)| {
                        ground.solids.fetch(head, 9.0);
                        shelter.is_indoors(&ground.solids, head)
                    });
                    let wind =
                        shelter.filter(|_| !indoors && gust != Vec3::ZERO).map_or(Vec3::ZERO, |(ground, _)| gust * Shelter::lee(&ground.solids, head, gust));
                    let mut local = Frame { wind, ..Frame::default() };
                    let lens = stage_lens.or(view_at);
                    body.stand(person, &switches, lens, passed, &mut local);
                    let mouth = if breath && !indoors && body.shows_head(person, lens) { body.mouth() } else { None };
                    (Some(local), wind, mouth)
                })
                .collect();
            for (index, (local, wind, mouth)) in results.into_iter().enumerate() {
                if let Some(local) = local {
                    frame.wind = wind;
                    let bone_base = frame.bones.len() as u32;
                    let shift_base = frame.shifts.len() as u32;
                    let wrinkle_base = frame.wrinkles.len() as u32;
                    frame.bones.extend(local.bones);
                    frame.shifts.extend(local.shifts);
                    frame.wrinkles.extend(local.wrinkles);
                    frame.hair.extend(local.hair);
                    frame.viewers.extend(local.viewers);
                    for mut thing in local.things {
                        if let Some(bend) = &mut thing.bend {
                            bend.first += bone_base;
                            if let Some(cage) = &mut bend.cage {
                                *cage += shift_base;
                            }
                            if let Some(wrinkles) = &mut bend.wrinkles {
                                *wrinkles += wrinkle_base;
                            }
                        }
                        frame.things.push(thing);
                    }
                }
                if breath {
                    air.breathe_for(index as u64, &mut self.breaths[index], mouth, &climate, passed, frame);
                }
            }
        } else {
            for (index, ((body, person), who)) in self.bodies.iter_mut().zip(&moment.people).zip(cast).enumerate() {
                let mouth = if let Some(body) = body.as_mut().filter(|_| {
                    person.present
                        && !person.body.is_empty()
                        && !(self.alone
                            && who.viewer
                            && self.carry.is_none()
                            && !self.stride.as_ref().is_some_and(Walks::is_on)
                            && !self.mounts.iter().any(|it| it.0 == who.name))
                }) {
                    let switches = worn.iter().filter(|it| it.who == who.name).filter_map(|it| Some((it.switch, it.state?))).collect();
                    let head = person.body[0].at + Vec3::Z * 1.4;
                    let indoors = shelter.is_some_and(|(ground, shelter)| {
                        ground.solids.fetch(head, 9.0);
                        shelter.is_indoors(&ground.solids, head)
                    });
                    frame.wind =
                        shelter.filter(|_| !indoors && gust != Vec3::ZERO).map_or(Vec3::ZERO, |(ground, _)| gust * Shelter::lee(&ground.solids, head, gust));
                    // While somebody plays, his own camera is in the picture and not the staged one.
                    let lens = self.lens.or(moment.view.as_ref().filter(|_| !self.alone).map(|it| it.at));
                    body.stand(person, &switches, lens, passed, frame);
                    if breath && !indoors && body.shows_head(person, lens) { body.mouth() } else { None }
                } else {
                    None
                };
                if breath {
                    air.breathe_for(index as u64, &mut self.breaths[index], mouth, &climate, passed, frame);
                }
            }
        }

        let dances = 0.36 * (second * 35.2).sin() + 0.31 * (second * 57.0).cos() + 0.33 * (second * 18.0).sin();
        for ((lamp, _), (_, flickers)) in moment.lamps.iter().zip(self.plan.lamps()).zip(&self.shines).filter(|((it, name), _)| it.lumens > 0.0 && lit(name)) {
            let turn = Mat3A::from_quat(lamp.place.turn);
            let half = lamp.size / 2.0;
            frame.lamps.push(Lamp {
                kind: match lamp.cone {
                    // A flame shines all around.
                    _ if *flickers > 0.0 => LampKind::Sphere,
                    Some([inner, outer]) => LampKind::Spot { inner, outer },
                    None => LampKind::Panel { across: Vec3::from(turn * glam::Vec3A::NEG_Y) * half, up: Vec3::from(turn * glam::Vec3A::Z) * half },
                },
                at: lamp.place.at,
                ahead: Vec3::from(turn * glam::Vec3A::X),
                power: lamp.color * lamp.lumens / if *flickers > 0.0 { 4.0 * std::f32::consts::PI } else { PANEL } * (1.0 + flickers * dances as f32),
                radius: half,
                reach: lamp.reach,
                shadow: lamp.shadow,
                people_only: lamp.people_only,
                mirrored: 1.0,
                housing: 0.0,
            });
        }
        if let Some(view) = &moment.view {
            let (fstop, focus) = view.lens();
            // The plan looks along X and the camera along Y.
            frame.camera = Camera {
                eye: view.at,
                turn: view.turn * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
                width: view.fov.to_radians(),
                lens: Some(Lens { fstop, focus }),
            };
        } else if let Some(mark) = self.plan.mark() {
            // The player walks here by himself. A film looks from where the scene expects him, at whoever is nearest.
            let near = self.faces().map(|it| (it, it.distance(mark.at))).filter(|it| (0.4..12.0).contains(&it.1)).min_by(|a, b| a.1.total_cmp(&b.1));
            frame.camera = Camera::looking(mark.at, near.map_or(mark.at + mark.turn * Vec3::X, |it| it.0), PLAYER);
        }
        frame.soft.clear();
        let eye = self.eyes.unwrap_or(frame.camera.eye);
        // Nobody waits for a picture that begins anew, or in which nothing goes on.
        let all = frame.cut || self.passed.is_none_or(|it| it == 0.0);
        let own = self.tracks.as_mut().filter(|it| it.place == self.was).map(|it| it.lay(eye, all)).unwrap_or_default();
        if let Some(prints) = self.prints.iter_mut().find(|it| it.place == self.was) {
            let mut way = way;
            way.extend(self.plan.beat_at(second).filter(|it| !way.contains(it)));
            frame.soft.extend(prints.lay(&way, self.plan.behind(second), second, eye, &own, self.walks));
        }
        // A thing of the scene has a number of its own, and one that belongs to the place has that of the place where everybody is now.
        let (props, next) = (&self.props, next.and_then(|it| self.next[it].loaded.as_ref()));
        let here = |thing: usize| match next {
            _ if !shown[thing] => None,
            _ if props[thing].thing.is_some() => Some(number(thing)),
            Some(it) => it.place.number(&it.actors[thing]),
            None => self.place.number(&props[thing].actor),
        };
        frame.soft.extend(self.cushions.lay(second, &self.moment, here));
    }

    /// Whoever stands in soft ground sinks, with what she holds. What the staging moves by itself goes along as far as a hand is at it, and no
    /// deeper than the ground, so that nobody's fingers are under the thing that she takes.
    fn sink(&mut self, second: f64) {
        let Some(prints) = self.prints.iter().find(|it| it.place == self.was) else { return };
        let mut along = vec![0.0f32; self.moment.things.len()];
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, who) in self.plan.cast().enumerate() {
            let sinks = prints.sinks(index, second);
            let rides = self.moves.iter().any(|it| it.0 == who.name) || self.mounts.iter().any(|it| it.0 == who.name);
            let person = &mut self.moment.people[index];
            if sinks == 0.0 || rides || person.body.is_empty() {
                continue;
            }
            build(&mut self.built[index], who, &self.people);
            if let Some(built) = self.built[index].as_ref().filter(|_| person.present) {
                let (human, posed) = (&built.human, built.human.place(&built.pose(&person.body)));
                let palms = [0, 1].map(|side| posed.bone(human.arm[side].end).at.midpoint(posed.bone(human.fingers[side][2][0]).at));
                for (along, (thing, _)) in along.iter_mut().zip(self.moment.things.iter().zip(&self.holds)).filter(|it| it.1.0.visible && it.1.1.is_none()) {
                    let near = palms.iter().map(|it| it.distance(thing.place.at)).fold(f32::INFINITY, f32::min);
                    let goes = goes_along(near) * sinks.min((thing.place.at.z - person.body[0].at.z).max(0.0));
                    *along = if goes.abs() > along.abs() { goes } else { *along };
                }
            }
            person.body[0].at.z -= sinks;
            self.moment.things.iter_mut().zip(&self.holds).filter(|(_, by)| by.as_ref() == Some(&who.name)).for_each(|(it, _)| it.place.at.z -= sinks);
            if let Some(view) = self.moment.view.as_mut().filter(|_| who.viewer) {
                view.at.z -= sinks;
            }
        }
        self.moment.things.iter_mut().zip(along).for_each(|(it, along)| it.place.at.z -= along);
    }

    /// From now on the one whose eyes the camera is has a body while he walks himself. `data` is the folder BuildData. It takes a moment the
    /// first time, because all his recordings have to fit him.
    /// With `None` his body walks without recordings and opens no clips.
    pub fn embodies(&mut self, data: Option<&Path>) -> bool {
        if std::mem::replace(&mut self.embodied, true) {
            return self.stride.is_some();
        }
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return false };
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], who, &self.people);
        self.stride = self.built[index].as_ref().map(|built| Walks::open(who, data, &self.people, &built.human));
        self.stride.is_some()
    }

    /// Press the soles that came down in the last call to `walks` into the same ground the player walks on.
    pub fn footprints(&mut self, solids: &crate::solid::Solids) {
        let (Some(walks), Some(tracks)) = (&self.stride, &mut self.tracks) else { return };
        for foot in walks.footfalls() {
            tracks.steps(solids, &foot);
        }
    }

    /// Where he is in the next picture, or none when he does not walk himself. `ground` gives the height of what a foot stands on there. Say it
    /// for every picture after `passed` and `mounts`. Gives how his steps go.
    pub fn walks(&mut self, to: Option<&Goes>, ground: &dyn Fn(Vec2) -> f32) -> Option<Beat> {
        let walks = self.stride.as_mut()?;
        let (index, who) = self.plan.cast().enumerate().find(|(_, it)| it.viewer)?;
        let rides = self.mounts.iter().any(|it| it.0 == who.name && it.1.much >= 1.0);
        walks.step(to.filter(|_| !rides), ground, self.bodies[index].as_ref().map_or(0.0, Body::lift), self.passed);
        walks.beat()
    }

    /// Whether the staging has his hands, his body, or nothing of him in this picture.
    fn held(&self, who: &str) -> Held {
        Held {
            directed: !self.alone,
            glide: self.plan.glide(),
            staged: self.carry.as_ref().is_some_and(|it| it.staged.is_some()),
            rides: self.mounts.iter().any(|it| it.0 == who),
        }
    }

    /// Lays how he walks over how the staging has him. Whatever has its hands on him comes after this.
    fn strides(&mut self) {
        let Some(walks) = self.stride.as_ref().filter(|it| self.alone && it.is_on()) else { return };
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let held = self.held(&who.name);
        let person = &mut self.moment.people[index];
        // Staged hands belong to the staged body, and only his legs go on below that.
        if let Some(built) = self.built[index].as_ref().filter(|_| !held.staged || held.rides) {
            if walks.lay(built, person) {
                (person.present, person.head) = (true, self.whole);
            }
        }
    }

    /// From a body that somebody else has to his own, and back.
    fn melt(&mut self) {
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let held = self.held(&who.name);
        let (Some(walks), Some(Some(built))) = (&mut self.stride, self.built.get(index)) else { return };
        if self.alone && self.carry.is_none() && !held.rides && !walks.is_on() {
            // Nobody sees anything of him, so there is nothing to come from.
            return walks.cut();
        }
        let things = self.moment.things.iter_mut().zip(&self.holds).filter(|(it, by)| it.visible && by.as_ref() == Some(&who.name)).map(|it| it.0);
        walks.shows(held, built, &mut self.moment.people[index], things, self.passed);
    }

    /// Puts everybody whom a vehicle carries on it.
    fn mount(&mut self) {
        self.built.resize_with(self.plan.cast().len(), || None);
        for (who, mount) in &self.mounts {
            let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.name == *who) else { continue };
            let person = &mut self.moment.people[index];
            if person.body.is_empty() {
                continue;
            }
            build(&mut self.built[index], about, &self.people);
            let Some(built) = &self.built[index] else { continue };
            if about.viewer && self.alone {
                (person.present, person.head) = (true, self.whole);
            }
            let human = &built.human;
            let before = built.pose(&person.body);
            let stood = human.place(&before);
            let (mut pose, mut posed) = (before.clone(), stood.clone());
            let lift = self.bodies[index].as_ref().map_or(0.0, Body::lift);
            heaven_anim::mount::mount(human, &mut pose, &mut posed, mount, lift);
            if let Some(snow) = self.snow.iter().find(|it| it.place == self.was) {
                let sole = self.bodies[index].as_ref().map_or(0.0, Body::sole);
                let deeper = goes_in(snow, human, &posed, sole, &self.parts);
                if deeper != [0.0; 2] {
                    let mut mount = *mount;
                    mount.soles.iter_mut().zip(deeper).for_each(|(sole, deeper)| sole.at.z -= deeper);
                    (pose, posed) = (before.clone(), stood.clone());
                    heaven_anim::mount::mount(human, &mut pose, &mut posed, &mount, lift);
                }
            }
            built.put(&pose, &before, &mut person.body);
            person.busy = [1.0; 2];
            // What is at a foot goes with that foot, and what is in a hand with that hand.
            let ends = [human.arm, human.leg].concat();
            for (thing, _) in self.moment.things.iter_mut().zip(&self.holds).filter(|(thing, by)| thing.visible && by.as_ref() == Some(who)) {
                let far = |bone: u16| stood.bone(bone).at.distance_squared(thing.place.at);
                let Some(bone) = ends.iter().map(|it| it.end).min_by(|a, b| far(*a).total_cmp(&far(*b))) else { continue };
                thing.place = thing.place.against(stood.bone(bone)).within(posed.bone(bone));
            }
        }
    }

    /// Puts the hands of the one who looks round what he lifts. On foot he has no staged body, so then he stands under his own eyes.
    fn carries(&mut self) {
        let Some(carry) = &self.carry else { return };
        let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let person = &mut self.moment.people[index];
        if person.body.is_empty() {
            return;
        }
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], about, &self.people);
        let Some(built) = &self.built[index] else { return };
        (person.present, person.head) = (true, self.whole);
        let human = &built.human;
        let before = built.pose(&person.body);
        let (mut pose, mut posed) = (before.clone(), human.place(&before));
        if let Some(stays) = carry.staged {
            let head = posed.bone(human.head());
            let turn = human.turned(&posed, human.head());
            let eyes = heaven_anim::Place::new(head.at + turn * heaven_anim::mount::EYES, turn);
            let mut moved = brought(eyes, carry.eyes, (!stays).then_some(carry.feet.turn));
            // A body at rest faces the other way than a view does.
            let round = Quat::from_rotation_z(std::f32::consts::PI);
            let (view, looks) = (heaven_anim::Place::new(eyes.at, eyes.turn * round), carry.looks * round);
            if !stays {
                let low = human.arm.iter().map(|it| eyes.at.z - posed.bone(it.end).at.z).fold(f32::INFINITY, f32::min);
                moved = follows(moved, carry.eyes, looks, low);
            }
            person.body[0] = person.body[0].within(&moved);
            person.busy = [1.0; 2];
            for (thing, _) in self.moment.things.iter_mut().zip(&self.holds).filter(|(_, by)| by.as_ref() == Some(&about.name)) {
                let lips = at_lips(thing.place, view, carry.eyes, looks);
                thing.place = lips.unwrap_or(heaven_anim::Place { scale: thing.place.scale, ..thing.place.within(&moved) });
            }
            for (lamp, _) in self.moment.lamps.iter_mut().zip(&self.shines).filter(|(_, by)| by.0.as_ref() == Some(&about.name)) {
                lamp.place = lamp.place.within(&moved);
            }
            // Hands at something that has its place keep the body that belongs to them.
            if let Some(walks) = self.stride.as_ref().filter(|_| !stays) {
                walks.steps_under(built, person);
            }
            return;
        }
        let rides = self.mounts.iter().any(|it| it.0 == about.name);
        let walks = !rides && self.stride.as_ref().is_some_and(Walks::is_on);
        if !rides && !walks {
            let lift = self.bodies[index].as_ref().map_or(0.0, Body::lift);
            heaven_anim::mount::mount(human, &mut pose, &mut posed, &standing(human, carry.feet, carry.eyes, carry.looks), lift);
        }
        // The arm of somebody who walks swings until it is at something.
        hold(human, &mut pose, &mut posed, &carry.hands, carry.feet.turn, !rides && !walks);
        built.put(&pose, &before, &mut person.body);
        person.busy = if walks { busy(&carry.hands) } else { [1.0; 2] };
    }

    /// Whether the one who looks has something on that goes with this state of a switch, as things stand now.
    pub fn viewer_has(&self, switch: &str, state: &str) -> bool {
        let body = self.plan.cast().position(|it| it.viewer).and_then(|it| self.bodies[it].as_ref());
        body.is_some_and(|body| {
            let now = self.viewer_wears(switch).or_else(|| body.person.switches.get(switch).cloned());
            now.as_deref() == Some(state) && body.person.worn.iter().any(|it| it.when.iter().any(|it| it.0 == switch && it.1 == state))
        })
    }

    /// Lays the parts of a vehicle that glide on the snow that one sees at a second, and whoever stands on them goes along. Call it after
    /// `mounts` is set.
    pub fn glide<'a>(&mut self, second: f64, parts: impl Iterator<Item = (&'a str, &'a mut Affine3A)>) {
        self.parts.clear();
        let here = self.plan.place_at(second);
        let Some(at) = self.snow.iter().position(|it| it.place == here) else { return };
        if !self.brought[at].is_empty()
            && let Some(ground) = self.snow[at].ground.as_mut()
        {
            // The picture itself comes after this, and what it brings along has to carry a runner already.
            let mut moment = self.plan.at(second);
            if let Some(next) = self.next.iter().find(|it| it.name == here) {
                moment.go(&next.lies);
            }
            let way = self.played.clone().unwrap_or_else(|| self.plan.beat_at(second).map(|beat| self.plan.way(beat)).unwrap_or_default());
            bring(ground, &self.brought[at], &self.plan, &moment, &way, second);
        }
        let snow = &self.snow[at];
        let mut lain = Vec::new();
        let mut others = Vec::new();
        // Whatever has no size is nowhere.
        for (mesh, place) in parts.filter(|it| it.1.matrix3.determinant().abs() > 1e-9) {
            let (scale, turn, at) = place.to_scale_rotation_translation();
            let was = heaven_anim::Place { at, turn, scale };
            if snow.is_runner(mesh) {
                let mut lies = snow.lay(mesh, was);
                if let Some(lies) = &mut lies {
                    // Into the snow that fell since, as its track goes.
                    lies.at.z -= self.tracks.as_ref().filter(|it| it.place == snow.place).map_or(0.0, |it| it.deeper(&snow.ground.solids, lies.at));
                    *place = lies.matrix();
                    lain.push((mesh, was, *lies));
                }
                self.parts.push(Part { mesh: mesh.into(), place: lies.unwrap_or(was), rests: lies.is_some() });
            } else if snow.under(mesh).is_none() {
                others.push((was, place));
            }
        }
        // What is fixed on a runner goes along with it, such as the parts of a binding.
        for (was, place) in others {
            if let Some((_, from, to)) = snow.carrier(&lain, was.at, 0.06) {
                *place = was.against(from).within(to).matrix();
            }
        }
        let lain: Vec<_> = lain.into_iter().map(|it| (it.1, it.2)).collect();
        for (_, mount) in &mut self.mounts {
            let soles = mount.soles.map(|sole| {
                let far = |it: &(heaven_anim::Place, heaven_anim::Place)| it.0.at.distance(sole.at);
                let runner = lain.iter().filter(|it| far(it) < 0.2).min_by(|a, b| far(a).total_cmp(&far(b)));
                runner.map_or(sole, |(was, lies)| sole.against(was).within(lies))
            });
            // Her knees take the bumps, so her hips and her eyes stay calm.
            mount.soles = soles;
        }
    }

    /// Leaves everything in the ground of whoever plays that the plan does not work out: the runners and poles of the staging, and the feet of
    /// whoever a vehicle carries. What the vehicle itself has on the ground is not in it, because the game leaves that. `passed` counts the seconds
    /// since the last picture, and is none after a cut. `strip` is the same for what the strip moves, and also none when that went on elsewhere.
    /// `lifted` is from [`Self::rest`].
    fn tread(&mut self, way: &[usize], second: f64, passed: Option<f32>, strip: Option<f32>, lifted: &HashMap<usize, heaven_anim::Place>) {
        if passed.is_none() {
            self.stands.clear();
        }
        let mut parts = std::mem::take(&mut self.parts);
        let Some(snow) = self.snow.iter().find(|it| it.place == self.was) else { return };
        let Some(tracks) = self.tracks.as_mut().filter(|it| it.place == self.was && it.is_soft()) else { return };
        let solids = &snow.ground.solids;
        // What somebody puts down later is not there before that moment.
        let worn = self.plan.worn(way, second);
        let there =
            |name: &str| worn.iter().find(|it| it.who.strip_prefix("Prop_") == Some(name) && it.switch == "there").is_none_or(|it| it.state == Some("yes"));
        let seen = |(_, ((name, mesh, _), it)): &(usize, ((&str, &str, _), &crate::plan::Thing))| it.visible && snow.under(mesh).is_some() && there(name);
        let things: Vec<_> = self.plan.things().zip(&self.moment.things).enumerate().filter(seen).collect();
        // The tracks lay a runner on the ground themselves, so they get it as it was before that.
        let places = things.iter().map(|(index, ((name, mesh, _), it))| (*name, *mesh, lifted.get(index).unwrap_or(&it.place).matrix()));
        tracks.staged(solids, places, strip);
        let walks = self.stride.as_ref().is_some_and(Walks::is_on);
        let driven = |who: &str| self.mounts.iter().any(|it| it.0 == who) || self.moves.iter().any(|it| it.0 == who);
        if !self.plan.cast().any(|it| driven(&it.name)) {
            return self.stands.clear();
        }
        let staged = things.into_iter().filter(|(_, ((_, mesh, _), _))| snow.is_runner(mesh));
        parts.extend(staged.map(|(index, ((_, mesh, _), it))| Part { mesh: mesh.into(), place: it.place, rests: lifted.contains_key(&index) }));
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, about) in self.plan.cast().enumerate() {
            let person = &self.moment.people[index];
            let carried = driven(&about.name) && !(walks && about.viewer) && person.present && !person.body.is_empty();
            if carried {
                build(&mut self.built[index], about, &self.people);
            }
            let Some(built) = self.built[index].as_ref().filter(|_| carried) else {
                self.stands.retain(|it, _| it.0 != index);
                continue;
            };
            let posed = built.human.place(&built.pose(&person.body));
            let soles = pads(&built.human, self.bodies[index].as_ref().map_or(0.0, Body::sole));
            let soles: Vec<Vec3> = soles.iter().filter(|it| it.sole.is_some()).map(|it| it.lies(&posed).at).collect();
            for (side, soles) in soles.chunks_exact(soles.len() / 2).enumerate() {
                let on = |at: &Vec3| snow.gives(*at).is_some_and(|it| at.z - it.0 < COMES_DOWN[1]);
                // A foot on a runner has that between it and the ground.
                if parts.iter().any(|it| it.holds(snow, soles[0])) || !soles.iter().any(on) {
                    self.stands.remove(&(index, side));
                    continue;
                }
                let [heel, ball] = built.human.sole(&posed, side);
                let along = ball - heel;
                let to = Footfall { at: heel.midpoint(ball), yaw: (-along.x).atan2(along.y) };
                let (foot, new) = Foot::goes(self.stands.get(&(index, side)), &to, passed);
                self.stands.insert((index, side), foot);
                if new {
                    tracks.steps(solids, &to);
                }
            }
        }
    }

    /// Lays every runner of the staging on the snow. Whoever stands on them goes along, and her knees take what differs between both. Gives where
    /// each of those things was before that.
    fn rest(&mut self) -> HashMap<usize, heaven_anim::Place> {
        let mut lifted = HashMap::new();
        let Some(snow) = self.snow.iter().find(|it| it.place == self.was) else { return lifted };
        let meshes: Vec<bool> = self.plan.things().map(|it| snow.is_runner(it.1)).collect();
        if !meshes.contains(&true) {
            return lifted;
        }
        let names: Vec<&str> = self.plan.things().map(|it| it.1).collect();
        let shown = |things: &[crate::plan::Thing], it: usize| meshes[it] && things[it].visible;
        let mut trod = vec![false; names.len()];
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, about) in self.plan.cast().enumerate() {
            let person = &mut self.moment.people[index];
            if person.body.is_empty() || !person.present {
                continue;
            }
            build(&mut self.built[index], about, &self.people);
            let Some(built) = &self.built[index] else { continue };
            let human = &built.human;
            let before = built.pose(&person.body);
            let mut posed = human.place(&before);
            let held = |it: usize| self.holds[it].as_ref() == Some(&about.name);
            let mut feet: [Option<(usize, heaven_anim::Place)>; 2] = [None; 2];
            for it in 0..names.len() {
                if !shown(&self.moment.things, it) || trod[it] || !(held(it) || self.holds[it].is_none()) {
                    continue;
                }
                let place = self.moment.things[it].place;
                // Her ankle is right over the middle of a runner that she stands on. The one in her hand is none, and neither is one beside her.
                let side = (0..2).find(|side| {
                    let ankle: Vec3 = heaven_anim::Place::new(posed.bone(human.leg[*side].end).at, Quat::IDENTITY).against(&place).at;
                    ankle.truncate().length() < 0.1 && (0.0..0.25).contains(&ankle.z)
                });
                if let (Some(side), Some(lies)) = (side, snow.lay(names[it], place)) {
                    (feet[side], trod[it]) = (Some((it, lies)), true);
                    lifted.insert(it, place);
                }
            }
            if feet.iter().all(Option::is_none) {
                continue;
            }
            let goals = [0, 1].map(|side| {
                let (it, lies) = feet[side]?;
                Some(posed.bone(human.leg[side].end).against(&self.moment.things[it].place).within(&lies))
            });
            // Her body goes up or down with the lower one of both, and a foot without a runner stays. While a ride carries her, her knees take it all.
            let rides = self.mounts.iter().find(|it| it.0 == about.name).map_or(0.0, |it| it.1.much);
            let up = [0, 1]
                .map(|side| goals[side].map_or(0.0, |it: heaven_anim::Place| it.at.z - posed.bone(human.leg[side].end).at.z))
                .into_iter()
                .fold(f32::INFINITY, f32::min)
                * (1.0 - rides);
            person.body[0].at.z += up;
            for it in (0..names.len()).filter(|it| held(*it)) {
                self.moment.things[it].place.at.z += up;
            }
            if let Some(view) = self.moment.view.as_mut().filter(|_| about.viewer) {
                view.at.z += up;
            }
            let raised = built.pose(&person.body);
            let mut pose = raised.clone();
            pose.place(&human.skeleton, &mut posed);
            for side in [0, 1] {
                let goal = goals[side].unwrap_or_else(|| {
                    let foot = *posed.bone(human.leg[side].end);
                    heaven_anim::Place { at: foot.at - Vec3::Z * up, ..foot }
                });
                human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, goal.at, goal.turn);
            }
            built.put(&pose, &raised, &mut person.body);
            for (it, lies) in feet.into_iter().flatten() {
                self.moment.things[it].place = lies;
            }
        }
        for it in 0..names.len() {
            let place = self.moment.things[it].place;
            let lies = if shown(&self.moment.things, it) && !trod[it] { snow.lay(names[it], place) } else { None };
            if let Some(lies) = lies {
                self.moment.things[it].place = lies;
                lifted.insert(it, place);
            }
        }
        lifted
    }

    /// Lets whoever leads the player heed him. Nothing of her changes when the game asks for nothing.
    fn react(&mut self, second: f64, passed: Option<f32>) {
        let went = (second - std::mem::replace(&mut self.reacted, second)).clamp(0.0, 0.25) as f32;
        let same = self.reacts.as_ref().is_none_or(|it| it.who == self.reaction.who);
        if passed.is_none() || !same {
            self.reaction = Reaction::of(self.reacts.as_ref().map(|it| it.who.clone()).unwrap_or_default());
        }
        if self.reacts.is_none() && self.reaction.is_over() {
            return;
        }
        let asks = self.reacts.clone().unwrap_or_default();
        let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.name == self.reaction.who && !it.viewer) else { return };
        // Whoever something carries is where that has her.
        let rides = self.moves.iter().any(|it| it.0 == about.name) || self.mounts.iter().any(|it| it.0 == about.name);
        let person = &mut self.moment.people[index];
        if rides || !person.present || person.body.is_empty() {
            return;
        }
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], about, &self.people);
        let Some(built) = &self.built[index] else { return };
        let holds = |by: &Option<String>| by.as_ref() == Some(&about.name);
        let carries = self.moment.things.iter().zip(&self.holds).any(|(it, by)| it.visible && holds(by)) || self.shines.iter().any(|it| holds(&it.0));
        let frame = second * self.plan.fps();
        let feet = [frame - 0.5, frame + 0.5].map(|it| self.plan.ankles(index, it.clamp(0.0, f64::from(self.plan.frames()))));
        let lifts = match feet {
            [Some(from), Some(to)] => [0, 1].map(|side| from[side].distance(to[side]) * self.plan.fps() as f32 > LIFTS),
            _ => [false; 2],
        };
        let frees = Frees { shoulders: !carries && person.busy == [0.0; 2], lifts, went };
        let before = built.pose(&person.body);
        let (mut pose, mut posed) = (before.clone(), built.human.place(&before));
        let by = self.reaction.lay(&built.human, &mut pose, &mut posed, &asks, &frees, passed.unwrap_or(0.0));
        built.put(&pose, &before, &mut person.body);
        self.moment.things.iter_mut().zip(&self.holds).filter(|it| holds(it.1)).for_each(|(it, _)| it.place.at += by);
        self.moment.lamps.iter_mut().zip(&self.shines).filter(|it| holds(&it.1.0)).for_each(|(it, _)| it.place.at += by);
    }

    /// How everybody is staged at a second, on the axes of the map in which one is now.
    fn staged_at(&self, second: f64) -> Moment {
        let mut out = self.plan.at(second);
        if let Some(next) = self.next.iter().find(|it| it.name == self.was) {
            out.go(&next.lies);
        }
        out
    }

    /// Gives somebody what is performed now, on top of how she was staged.
    fn perform(&mut self, way: &[usize], second: f64) {
        let Some(live) = &self.performed else { return };
        let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.name == live.who) else { return };
        let walks = live.body.as_ref().filter(|it| it.is_there() && it.has_legs());
        // Whoever walks away from her chair is not carried back to it by the scene that goes on.
        let goes = live.acted.is_some() || walks.is_some_and(|it| it.at.is_some());
        let from = live.from.filter(|it| goes && self.plan.place_at(*it) == self.was);
        let began = from.map_or_else(Vec::new, |it| std::mem::take(&mut self.staged_at(it).people[index].body));
        let switches: HashMap<&str, &str> =
            self.plan.worn(way, second).iter().filter(|it| it.who == live.who).filter_map(|it| Some((it.switch, it.state?))).collect();
        let person = &mut self.moment.people[index];
        live.lay(self.plan.controls(), &mut person.face);
        if live.head.is_none() && live.body.is_none() && live.acted.is_none() || person.body.is_empty() {
            return;
        }
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], about, &self.people);
        let Some(built) = &self.built[index] else { return };
        let human = &built.human;
        if !began.is_empty() {
            person.body = began;
        }
        let before = built.pose(&person.body);
        let mut pose = before.clone();
        let staged = human.place(&pose);
        let body = self.bodies[index].as_ref();
        let lift = body.map_or(0.0, Body::sole);
        let has = body.iter().flat_map(|it| it.person.worn.iter().filter(|one| one.is_on(&it.person.switches, &switches)));
        let mut on = Wears { who: index, lift, soft: Vec::new(), hard: Vec::new() };
        for one in has {
            match &one.hangs {
                Some((bone, lies)) => on.hard.push((one.asset.clone(), bone.clone(), *lies)),
                None => on.soft.push((one.asset.clone(), one.head)),
            }
        }
        if (live.body.is_some() || live.acted.is_some()) && self.shell.as_ref().is_none_or(|it| it.0 != on) {
            let shell = self.people.shell(human, &on.soft, &on.hard);
            self.shell = Some((on.clone(), shell));
        }
        let none = Shell::default();
        let shell = self.shell.as_ref().filter(|it| it.0 == on).map_or(&none, |it| &it.1);
        if let Some(acted) = &live.acted {
            if self.take.as_ref().is_none_or(|it| it.0 != on || !Arc::ptr_eq(&it.1, &acted.seen)) {
                let rows: Vec<_> = acted.seen.rows.iter().map(|it| (it.1, it.2)).collect();
                let boots = self.people.boots(human, &on.hard);
                let take = heaven_anim::act(human, &rows, acted.seen.fps, lift, shell, &boots);
                self.take = Some((on, acted.seen.clone(), take));
            }
            let Some((.., take)) = &self.take else { return };
            take.fill((acted.second - acted.seen.rows[0].0).max(0.0) as f32, &mut pose);
            if !acted.walks {
                let hips = human.hips(&human.place(&pose)) - human.hips(&human.still);
                human.shift(&mut pose, -hips.with_z(0.0));
            }
        } else {
            live.pose(human, &mut pose, shell);
        }
        let mut posed = human.place(&pose);
        if walks.is_some() || live.acted.is_some() {
            // As high as she was staged, unless the ground of the place says otherwise.
            let low = heaven_anim::repair::shoes(&staged, human, lift).iter().flatten().map(|it| it.z).fold(f32::INFINITY, f32::min);
            let place = self.next.iter().position(|it| it.name == self.was).map_or(0, |it| it + 1);
            let solid = self.shelters.get(place).and_then(Option::as_ref).filter(|_| self.studio.is_none());
            let ground = |at: Vec3| {
                let found = solid.and_then(|(ground, _)| {
                    let at = at.with_z(low);
                    ground.solids.fetch(at, 1.0);
                    ground.solids.floor(at, 0.5, 1.5, 0.05)
                });
                found.map_or(low, |it| it.high)
            };
            if live.acted.is_some() {
                // She begins where she was staged, the way that she faced there.
                let faces = heaven_anim::heading(human.turned(&staged, human.pelvis) * heaven_anim::AHEAD);
                let from = human.hips(&staged) - Quat::from_rotation_z(faces) * human.hips(&human.still);
                pose = heaven_anim::placed(human, &pose, from.with_z(low), faces);
                pose.place(&human.skeleton, &mut posed);
                heaven_anim::over(human, &mut pose, &mut posed, low, &ground);
            } else if let Some(walks) = walks {
                walks.tread(human, &mut pose, &mut posed, lift, &ground);
            }
        }
        if let Some(body) = live.body.as_ref().filter(|_| live.acted.is_none()) {
            shell.clear(human, &mut pose, &mut posed, &body.rests());
        }
        built.put(&pose, &before, &mut person.body);
    }

    /// From now on one of the cast stands before a plain background, or all of them in their scene again.
    pub fn enter_studio(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, studio: Option<Studio>) -> Result<()> {
        if let Some(studio) = &studio {
            if self.room.is_none() {
                self.room = Some(Room::open(gpu, renderer)?);
            }
            if let Some(room) = &self.room {
                room.paint(renderer, studio.color);
            }
        }
        self.studio = studio;
        Ok(())
    }

    /// Only her, whole, with nobody and nothing around her.
    fn stand_in_studio(&mut self, way: &[usize], second: f64, passed: Option<f32>, frame: &mut Frame) {
        let (Some(studio), Some(room)) = (&self.studio, &self.room) else { return };
        let index = self.plan.cast().position(|it| it.name == studio.who);
        let (mut feet, mut faces) = (Vec3::ZERO, 0.0);
        if let Some(index) = index.filter(|it| !self.moment.people[*it].body.is_empty()) {
            if self.built.get(index).is_none_or(Option::is_none) {
                self.built.resize_with(self.plan.cast().len(), || None);
                if let Some(about) = self.plan.cast().nth(index) {
                    build(&mut self.built[index], about, &self.people);
                }
            }
            // The floor and the side from which one looks are those with which she began, so that one sees her walk, turn and jump.
            let from = self.performed.as_ref().filter(|it| it.who == studio.who).and_then(|it| it.from).filter(|it| self.plan.place_at(*it) == self.was);
            let began = from.map(|it| std::mem::take(&mut self.staged_at(it).people[index].body)).filter(|it| !it.is_empty());
            let began = began.unwrap_or_else(|| self.staged.clone());
            let person = &mut self.moment.people[index];
            // Also when the shot does not have her.
            person.present = true;
            if let Some(built) = &self.built[index] {
                let human = &built.human;
                let lift = self.bodies[index].as_ref().map_or(0.0, Body::sole);
                let first = human.place(&built.pose(&began));
                let low = heaven_anim::repair::shoes(&first, human, lift).iter().flatten().map(|it| it.z).fold(f32::INFINITY, f32::min);
                faces = heaven_anim::heading(human.turned(&first, human.pelvis) * heaven_anim::AHEAD);
                feet = human.hips(&human.place(&built.pose(&person.body))).with_z(low);
            }
            let worn = self.plan.worn(way, second);
            let who = &studio.who;
            let switches = worn.iter().filter(|it| it.who == who.as_str()).filter_map(|it| Some((it.switch, it.state?))).collect();
            room.fill(studio, feet, faces, frame);
            if let Some(body) = &mut self.bodies[index] {
                body.stand(person, &switches, Some(frame.camera.eye), passed, frame);
            }
        } else {
            room.fill(studio, feet, faces, frame);
        }
        (self.lit, self.climate) = (Mood::default(), None);
    }

    /// What somebody has between her lips goes along with those, and hangs from them.
    fn hang_from_lips(&mut self, second: f64, passed: Option<f32>) {
        self.bodies.iter_mut().flatten().for_each(Body::begins);
        for Between { who, things, hangs } in &mut self.between {
            let person = &self.moment.people[*who];
            // Before the eyes of a player who looks for himself it already has another place.
            let own = self.carry.is_some() && self.plan.cast().nth(*who).is_some_and(|it| it.viewer);
            let now = things.iter().copied().find(|it| self.moment.things[*it].visible).filter(|_| !own && person.present && !person.body.is_empty());
            let mouth = now.and_then(|_| self.bodies[*who].as_mut()?.lips(person));
            let (Some(now), Some(mouth)) = (now, mouth) else {
                hangs.lets_go();
                continue;
            };
            // A lit one that takes over from the same one stays between her lips.
            let hers = |at: f64| things.iter().any(|it| self.plan.shows(*it, at));
            let step = 1.0 / self.plan.fps();
            let far = |way: f64| (1..).map(|k| f64::from(k) * step).find(|it| *it > lips::TAKES + step || !hers(second + way * it)).unwrap_or(0.0) - step;
            let planned = self.moment.things[now].place;
            let hung = lips::hang(hangs, &mouth, planned, lips::share(far(-1.0), far(1.0)), passed);
            // A shape of several parts goes as one.
            for part in things.iter().copied().filter(|it| self.moment.things[*it].visible).collect::<Vec<_>>() {
                let part = &mut self.moment.things[part];
                part.place = heaven_anim::Place { scale: part.place.scale, ..part.place.against(&planned).within(&hung) };
            }
        }
    }

    /// Whether nobody stands where the one is whose eyes the camera is, because he walks and looks for himself then. In a cue that shows his
    /// hands he has the body that the staging gives him, also where no camera directs.
    pub fn leaves_him(&self, second: f64) -> bool {
        let shown = || self.plan.beat_at(second).is_some_and(|it| self.shows_hands.contains(&self.plan.beats()[it].id));
        !self.plan.directs(second) && !shown()
    }

    /// The light at a second of the strip, after the beats that somebody came through.
    pub fn mood(&self, way: &[usize], second: f64) -> Mood {
        let (way, inside) = route(&self.plan, way, second);
        self.moods.at(&way, inside)
    }

    /// The hour and the weather at a second of the strip, after the beats that somebody came through.
    fn climate(&mut self, way: &[usize], second: f64) -> Climate {
        if self.reel.is_empty() {
            return Climate::default();
        }
        let (way, inside) = route(&self.plan, way, second);
        self.reel.at(&way, inside, self.passed)
    }

    /// Takes over places that changed on disk.
    pub fn refresh(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library) -> Result<()> {
        let _span = heaven_asset::trace::span("stage", "stage.refresh");
        {
            let _s = heaven_asset::trace::span("stage", "stage.refresh_sky");
            if let Some((reel, moods)) = if live::is_on() { self.sky.take() } else { self.sky.now()? } {
                (self.reel, self.moods) = (reel, moods);
                self.round += 1;
            }
        }
        {
            let _s = heaven_asset::trace::span("stage", "stage.refresh_grips");
            if (if live::is_on() { self.grips.take() } else { self.grips.now()? }).is_some() {
                let data = library.root().join("BuildData");
                let took = self.plan.equip(&Cast::new(library.store.clone(), &data), &data);
                self.fails = took.as_ref().err().map(|why| format!("{why:#}"));
                if took.is_ok() {
                    // Disable derived-cache reuse/writes for any secondary places loaded after a live grip change.
                    self.cast_sig = None;
                }
                if !live::is_on() {
                    took?;
                }
            }
        }
        let name = self.plan.place_at(0.0).to_owned();
        {
            let _s = heaven_asset::trace::span("stage", "stage.refresh_places");
            for (name, place) in
                std::iter::once((&name, &mut self.place)).chain(self.next.iter_mut().filter_map(|it| it.loaded.as_mut().map(|l| (&it.name, &mut l.place))))
            {
                // What gives way can have other numbers now.
                if place.refresh(gpu, renderer, library)? {
                    self.prints.iter_mut().filter(|it| it.place == *name).for_each(|it| it.find(|names| place.numbers(names)));
                }
            }
        }
        if self.shelters.is_empty() && needs_shelter(&self.reel, &self.place, &self.next) {
            let data = library.root().join("BuildData");
            let mut out = sheltered(true, &library.store, &library.own, &Atlas::open(&data)?, &data, std::iter::once(name.as_str()));
            for it in &self.next {
                if it.loaded.is_some() {
                    let mut one = sheltered(true, &library.store, &library.own, &self.atlas, &data, std::iter::once(it.name.as_str()));
                    out.push(one.pop().flatten());
                } else {
                    out.push(None);
                }
            }
            self.shelters = out;
        }
        Ok(())
    }

    /// What is wrong with the files of its places as they lie on the disk now.
    pub fn wrong(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.place)
            .chain(self.next.iter().filter_map(|it| it.loaded.as_ref().map(|l| &l.place)))
            .filter_map(Place::wrong)
            .chain(&self.sky.wrong)
            .chain(&self.grips.wrong)
            .chain(&self.fails)
    }

    /// What the steps of the one whose eyes the camera is sound like in what she has on.
    pub fn steps(&self) -> Option<&str> {
        let index = self.plan.cast().position(|it| it.viewer)?;
        let closet = &self.closets[index];
        closet.steps.get(&closet.on)?.as_deref()
    }

    /// How the one whose eyes the camera is wears something, such as `down` for `visor`.
    pub fn viewer_wears(&self, switch: &str) -> Option<String> {
        let who = self.plan.cast().find(|it| it.viewer)?;
        self.wore.iter().find(|it| it.0 == who.name && it.1 == switch).map(|it| it.2.clone())
    }

    /// How much open sky there is over a point, from 0 in a room to 1.
    pub fn open_above(&self, at: Vec3) -> f32 {
        let next = self.next.iter().position(|it| it.name == self.was);
        let Some(Some((ground, shelter))) = self.shelters.get(next.map_or(0, |it| it + 1)) else { return 1.0 };
        ground.solids.fetch(at, 9.0);
        if shelter.is_indoors(&ground.solids, at) { 0.0 } else { 1.0 }
    }

    /// How much of a wind gets to a point past the walls that stand before it, from 0.2 to 1.
    pub fn lee(&self, at: Vec3, wind: Vec3) -> f32 {
        let next = self.next.iter().position(|it| it.name == self.was);
        let Some(Some((ground, _))) = self.shelters.get(next.map_or(0, |it| it + 1)) else { return 1.0 };
        ground.solids.fetch(at, 14.0);
        Shelter::lee(&ground.solids, at, wind)
    }

    /// Between the eyes of everybody whose face can be seen in the last frame.
    pub fn faces(&self) -> impl Iterator<Item = Vec3> {
        self.bodies.iter().zip(&self.moment.people).filter(|(_, person)| person.present && person.head).filter_map(|(body, _)| body.as_ref()?.eyes())
    }

    /// Where everybody and everything of the last picture was.
    pub fn around(&self) -> Around {
        let shown = self.moment.people.iter().zip(self.plan.cast()).filter(|(it, who)| it.present && !who.viewer && !it.body.is_empty());
        let next = self.next.iter().position(|it| it.name == self.was);
        let things = self.plan.things().zip(&self.moment.things).enumerate().filter(|(_, (_, it))| it.visible);
        Around {
            people: shown.map(|(it, who)| (who.name.clone(), it.body[0].at)).collect(),
            things: things
                .flat_map(|(index, ((name, ..), it))| {
                    let actor = next.and_then(|it| self.next[it].loaded.as_ref()).map_or(&self.props[index].actor, |it| &it.actors[index]);
                    let actor = Some(actor.clone()).filter(|it| !it.is_empty() && it != name);
                    let place = it.place.matrix();
                    [Some(name.to_owned()), actor].into_iter().flatten().map(move |name| (name, place))
                })
                .collect(),
            works: self.works(),
        }
    }

    fn works(&self) -> Option<Vec3> {
        let carry = self.carry.as_ref().filter(|it| it.staged.is_some())?;
        let viewer = self.plan.cast().find(|it| it.viewer)?;
        let held = self.moment.things.iter().zip(&self.holds).filter(|(it, by)| it.visible && by.as_ref() == Some(&viewer.name));
        let before = held.map(|(it, _)| it.place.at).filter(|at| (crate::before::HANDS..1.0).contains(&at.distance(carry.eyes)) && at.z < carry.eyes.z);
        before.min_by(|a, b| a.distance(carry.eyes).total_cmp(&b.distance(carry.eyes)))
    }

    pub fn moment(&self) -> &Moment {
        &self.moment
    }
}

/// How much of the sinking a thing takes over that is so many metres from the middle of a hand: all of it in that hand, and nothing out of reach.
fn goes_along(near: f32) -> f32 {
    let share = ((0.25 - near) / (0.25 - 0.1)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// The number in a picture of a thing that the scene brings along.
pub(crate) fn number(thing: usize) -> u64 {
    (1 << 40) + thing as u64
}

/// How one of the cast is built, for whoever has to move her limbs. It is worked out once.
fn build(built: &mut Option<Built>, about: &Who, people: &Cast) {
    if built.is_none() {
        *built = Built::of(about, people).map_err(|why| trail::lost(format!("nothing can carry {}: {why:#}", about.name))).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_that_goes_on_elsewhere_moved_nothing_there() {
        let goes = |last: f64, second: f64| goes_on(Some(last), second, 1.0 / 30.0);
        assert!(goes(12.0, 12.0) && goes(12.0, 12.0 + 1.0 / 30.0) && goes(12.0, 12.0 + 1.3 / 30.0), "it waits, goes on, and hurries");
        assert!(!goes(12.0, 12.4) && !goes(12.0, 11.9), "a line that he skipped, and a wait that begins again");
        assert!(!goes_on(None, 12.0, 1.0 / 30.0));
    }

    #[test]
    fn only_a_foot_that_comes_down_on_soft_ground_goes_in_and_none_on_a_runner() {
        let (snow, human) = (crate::snow::tests::snow(|_, _| 0.0), heaven_anim::mannequin::human());
        let posed = |up: f32| {
            let mut pose = human.skeleton.rest();
            // Beside the branch that hangs over the middle.
            pose.bone(0).at += Vec3::new(1.2, 1.2, up);
            human.place(&pose)
        };
        let near = |all: [f32; 2], one: [f32; 2]| all.iter().zip(one).all(|(it, one)| (it - one).abs() < 0.002);
        assert!(near(goes_in(&snow, &human, &posed(0.0), 0.0, &[]), [0.01; 2]), "{:?}", goes_in(&snow, &human, &posed(0.0), 0.0, &[]));
        assert!(near(goes_in(&snow, &human, &posed(0.02), 0.02, &[]), [0.01; 2]), "a hard shell of 2 cm carries her that much higher");
        assert_eq!(goes_in(&snow, &human, &posed(0.1), 0.0, &[]), [0.0; 2], "she is over it");
        let ankle = posed(0.0).bone(human.leg[0].end).at;
        let under = |rests: bool| Part { mesh: "/Game/Gear/Meshes/Runner".into(), place: heaven_anim::Place::new(ankle.with_z(0.0), Quat::IDENTITY), rests };
        assert!(near(goes_in(&snow, &human, &posed(0.0), 0.0, &[under(true)]), [0.0, 0.01]), "one foot is on a runner");
        assert!(near(goes_in(&snow, &human, &posed(0.0), 0.0, &[under(false)]), [0.01; 2]), "which somebody only holds there");
    }

    #[test]
    fn a_foot_leaves_one_print_where_it_stands_and_none_while_it_comes_down_or_slides() {
        for passed in [1.0 / 30.0, 1.0 / 144.0] {
            let mut foot = None;
            let mut goes = |x: f32, yaw: f32, passed: Option<f32>| {
                let (now, new) = Foot::goes(foot.as_ref(), &Footfall { at: Vec3::X * x, yaw }, passed);
                foot = Some(now);
                new
            };
            // It comes down with a metre a second, and stands.
            let slides = (0..10).filter(|it| goes(*it as f32 * passed, 0.0, Some(passed))).count();
            let there = 9.0 * passed;
            let stands: Vec<bool> = (0..5).map(|_| goes(there, 0.0, Some(passed))).collect();
            assert_eq!((slides, stands), (0, vec![true, false, false, false, false]), "{passed}");
            // It creeps on for more than its print, and turns on the spot.
            assert_eq!((1..=60).filter(|it| goes(there + *it as f32 * 0.001, 0.0, Some(passed))).count(), 1);
            assert!(goes(there + 0.06, 0.3, Some(passed)) && !goes(there + 0.06, 0.3 + std::f32::consts::TAU, Some(passed)));
        }
        assert!(Foot::goes(None, &Footfall { at: Vec3::X, yaw: 0.0 }, None).1, "whoever stands there when a picture begins anew has his print");
    }

    #[test]
    fn only_what_is_at_a_hand_sinks_with_it() {
        assert_eq!([0.0, 0.08, 0.25, 2.0].map(goes_along), [1.0, 1.0, 0.0, 0.0]);
        assert!((goes_along(0.175) - 0.5).abs() < 1e-6, "and nothing jumps when a hand comes for it");
    }

    #[test]
    fn somebody_changes_clothes_and_comes_back_in_the_first_ones() {
        let shoes = |name: &str, sound: &str| (name.to_owned(), Some(sound.to_owned()));
        let mut closet = Closet {
            first: "House".into(),
            on: "House".into(),
            others: BTreeMap::from([("Street Hat".into(), None)]),
            steps: BTreeMap::from([shoes("House", "Sock"), shoes("Street Hat", "Boot")]),
        };
        let mut body = None;
        let mut heard = |outfit| {
            closet.change(&mut body, outfit);
            closet.steps[&closet.on].clone().unwrap()
        };
        assert_eq!(heard(None), "Sock");
        assert_eq!(heard(Some("Street Hat")), "Boot");
        assert_eq!(heard(Some("Nobody made this")), "Boot", "she keeps on what she has");
        // Another answer brings the story to where she did not change.
        assert_eq!(heard(None), "Sock");
    }

    /// A room of four walls and a ceiling, with the sky beside it.
    #[test]
    fn no_calm_snow_falls_in_a_room() {
        let folder = std::env::temp_dir().join(format!("heaven-stage-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Places")).unwrap();
        let walls = r#"{"at": [2, 0, 1], "size": [0.2, 4, 3]}, {"at": [-2, 0, 1], "size": [0.2, 4, 3]}, {"at": [0, 2, 1], "size": [4, 0.2, 3]}, {"at": [0, -2, 1], "size": [4, 0.2, 3]}"#;
        std::fs::write(folder.join("Places/Hut.json"), format!(r#"{{"boxes": [{walls}, {{"at": [0, 0, 2.6], "size": [5, 5, 0.2]}}]}}"#)).unwrap();
        std::fs::write(folder.join("Air.json"), r#"{"weathers": {"rain": {}, "snow": {"rain": 0, "wind": 0}}}"#).unwrap();
        let (store, atlas, sorts) = (Store::new(&folder), Atlas::open(&folder).unwrap(), Sorts::open(&folder).unwrap());
        let made = |climate: serde_json::Value| {
            let reel = Reel::new(sorts.clone(), climate::asked(&serde_json::json!({ "climate": climate })).unwrap()).unwrap();
            sheltered(!reel.is_empty(), &store, &folder, &atlas, &folder, ["Hut", "Nowhere"].into_iter())
        };
        let shelters = made(serde_json::json!({"weather": "snow"}));
        let nothing = made(serde_json::Value::Null);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(nothing.is_empty(), "nobody asks for weather");
        let (ground, shelter) = shelters[0].as_ref().unwrap();
        ground.solids.fetch(Vec3::ZERO, 9.0);
        assert!(shelter.is_indoors(&ground.solids, Vec3::Z * 1.4));
        assert!(!shelter.is_indoors(&ground.solids, Vec3::new(20.0, 0.0, 1.4)));
        assert!(shelters[1].is_none(), "a place that does not open leaves the others alone");
    }
}
