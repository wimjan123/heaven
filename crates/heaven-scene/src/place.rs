//! A place as its map says: what stands where, its lamps, and how its light becomes a picture.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Quat, Vec3};
use heaven_asset::live::{self, Live};
use heaven_bake::Store;
use heaven_gpu::Gpu;
use heaven_render::{Finish, Frame, Haze, LampKind, MaterialId, Renderer, Thing};
use serde_json::Value;

use crate::{
    Climate, Library, Mood,
    air::Air,
    hours::{self, Hours},
    location::{Described, Location, Shining},
    owned::Uses,
    weather::Weather,
};

/// Lumens of a panel for each candela it shines straight ahead. That should be pi, but Unreal divides by half of the surface, so
/// all its panels are twice as bright as their number, and every scene was lit and approved like that.
pub(crate) const PANEL: f32 = std::f32::consts::PI / 2.0;

struct Standing {
    /// The name of its actor, such as `HisChair_0`. A scene moves things by that name.
    actor: String,
    /// Such as `HisChair`.
    mesh: String,
    thing: Thing,
    /// The thing that it stands on or hangs from.
    on: Option<usize>,
    /// When it hangs on that with one end only.
    slides: Option<Slides>,
    /// Its materials in a mood in which they glow more or less.
    moods: BTreeMap<String, Vec<MaterialId>>,
}

/// Something that rides with one end only, such as the arm of a door closer. It turns round its own origin, which stays on what it rides on,
/// and its far end runs in a rail that stands still. The rail lies along the X of what it rides on, as that stands when nobody moved it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slides {
    /// Metres from its origin to the end in the rail, along its own X.
    long: f32,
    /// Where the rail lies, in metres along the Y of what it rides on.
    along: f32,
}

impl Slides {
    fn read(about: &Value) -> Option<Self> {
        Some(Self { long: number(about, "long")?, along: number(about, "along")? })
    }

    /// Where it lies. `home` and `now` are where the thing that it rides on stood and stands, and `own` is where the place has it.
    fn lies(&self, home: &Affine3A, now: &Affine3A, own: &Affine3A) -> Affine3A {
        let spindle = home.inverse().transform_point3((*now * home.inverse() * *own).translation.into());
        let aside = self.along - spindle.y;
        let ahead = (self.long * self.long - aside * aside).max(0.0).sqrt();
        *home * Affine3A::from_rotation_translation(Quat::from_rotation_z(aside.atan2(ahead)), spindle)
    }
}

/// What a place says about one of its things that move: what it rides on and how, and the kinds of lamps that hang on it.
struct Rider {
    mesh: String,
    rides: Option<String>,
    slides: Option<Slides>,
    lamps: Vec<String>,
}

fn riders(data: &Path) -> Vec<Rider> {
    let mut out = Vec::new();
    for folder in live::folder(data) {
        let about: Value = heaven_asset::trail::read(folder.join("export.json")).ok().and_then(|it| serde_json::from_slice(&it).ok()).unwrap_or_default();
        for (name, it) in about["movable"].as_object().into_iter().flatten() {
            let lamps = match &it["lamp"] {
                Value::String(one) => vec![one.clone()],
                many => many.as_array().into_iter().flatten().filter_map(|it| it.as_str().map(str::to_owned)).collect(),
            };
            out.push(Rider { mesh: name.clone(), rides: it["rides"].as_str().map(str::to_owned), slides: Slides::read(&it["slides"]), lamps });
        }
    }
    out
}

/// Rays, light and mist of a place, and what its things look like.
pub struct Place {
    map: String,
    /// What it was read from.
    live: Option<Live<Read>>,
    read: Arc<Read>,
    /// Something of it is another one on the card now, so it has to stand up again.
    stale: bool,
    /// Why the newest version does not stand here. The one before does.
    fails: Option<String>,
    things: Vec<Standing>,
    /// What of it is on the card.
    _uses: Vec<Uses>,
    lamps: Vec<Shining>,
    hazes: Vec<Haze>,
    pub finish: Finish,
    weather: Weather,
    exposures: BTreeMap<String, f32>,
    skies: BTreeMap<String, crate::mood::Sky>,
    sky: Option<crate::mood::Sky>,
    pub air: Air,
    hours: Hours,
    /// For each lamp, when it goes on in the evening. None for one that always burns.
    switches: Vec<Option<f32>>,
}

pub(crate) fn number(from: &Value, name: &str) -> Option<f32> {
    from.get(name)?.as_f64().map(|it| it as f32)
}

impl Standing {
    /// A plan numbers the things of a place, such as `HisChair_0`. Something that can also be used, such as a door with its bolt,
    /// is one actor without a number. Its parts are known by their meshes.
    fn is(&self, name: &str) -> bool {
        self.actor == name || (!self.actor.ends_with(|last: char| last.is_ascii_digit()) && name.strip_suffix("_0") == Some(&self.mesh))
    }
}

/// Everything about a place that takes the disk or a processor. Any thread can work it out.
#[derive(Default)]
struct Read {
    described: Described,
    hours: Hours,
    air: Air,
    rides: Vec<Rider>,
}

/// The short name of a mesh, such as `HisChair`.
fn short(mesh: &str) -> &str {
    mesh.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default()
}

/// Which meshes were baked already, so that a new one is before anybody has to wait for it.
type Baked = Mutex<Option<HashSet<String>>>;

impl Read {
    fn open(store: &Store, own: &Path, data: &Path, map: &str, baked: &Baked) -> Result<Self> {
        let name = map.rsplit('/').next().unwrap_or_default();
        let described = Location::new(data, name).describe(own)?;
        let air = Air::open(data, name, |mesh| described.pieces.iter().filter(|it| short(&it.mesh) == mesh).map(|it| it.place).collect())?;
        let meshes: HashSet<String> = described.pieces.iter().map(|it| it.mesh.clone()).collect();
        let before = baked.lock().unwrap_or_else(|it| it.into_inner()).replace(meshes.clone());
        for mesh in before.iter().flat_map(|before| meshes.difference(before)) {
            // What is wrong with it is told when somebody loads it.
            let _ = store.blocks(mesh);
        }
        Ok(Self { described, hours: Hours::open(data)?, air, rides: riders(data) })
    }
}

impl Place {
    /// `data` is the folder with BuildData.
    pub fn open(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, map: &str, data: &Path) -> Result<Self> {
        let _span = heaven_asset::trace::span_detail("place", "place.open", || map.to_owned());
        let (store, own) = (library.store.clone(), library.own.clone());
        let (data, name, baked) = (data.to_owned(), map.to_owned(), Baked::default());
        let (read, live) = {
            let _s = heaven_asset::trace::span("place", "place.read_open");
            Live::open(move || Read::open(&store, &own, &data, &name, &baked))?
        };
        let stood = {
            let _s = heaven_asset::trace::span("place", "place.stand_up");
            Self::stand_up(gpu, renderer, library, map, Arc::new(read))?
        };
        Ok(Self { live: Some(live), ..stood })
    }

    /// A place with nothing in it, for as long as nobody can read what it should be.
    pub fn nothing(map: &str) -> Self {
        Self {
            map: map.into(),
            live: None,
            read: Arc::default(),
            stale: false,
            fails: None,
            things: Vec::new(),
            _uses: Vec::new(),
            lamps: Vec::new(),
            hazes: Vec::new(),
            finish: Finish::default(),
            weather: Weather::default(),
            exposures: BTreeMap::new(),
            skies: BTreeMap::new(),
            sky: None,
            air: Air::default(),
            hours: Hours::default(),
            switches: Vec::new(),
        }
    }

    /// Shapes or materials are others now, so it fetches its own again before the next picture.
    pub fn is_stale(&mut self) {
        self.stale = true;
    }

    /// Brings to the card what is not there yet.
    fn stand_up(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, map: &str, read: Arc<Read>) -> Result<Self> {
        let (things, lamps, uses) = Self::things_of(gpu, renderer, library, &read)?;
        let Read { described, hours, air, .. } = &*read;
        let mut place = Self {
            things,
            _uses: uses,
            lamps,
            hazes: described.hazes.clone(),
            finish: described.finish,
            weather: described.weather.clone(),
            exposures: described.exposures.clone(),
            skies: described.skies.clone(),
            sky: described.sky,
            air: air.clone(),
            hours: hours.clone(),
            ..Self::nothing(map)
        };
        place.read = read;
        place.wire(library, renderer)?;
        Ok(place)
    }

    fn things_of(gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library, read: &Read) -> Result<(Vec<Standing>, Vec<Shining>, Vec<Uses>)> {
        let Read { described, rides, .. } = read;
        let dome = described.weather.load(gpu, renderer, library)?;
        let (loaded, uses) = library.load(gpu, renderer, &described.pieces.iter().map(|it| (it.mesh.clone(), it.materials.clone())).collect::<Vec<_>>())?;
        let (mut things, mut stands) = (Vec::new(), Vec::new());
        for (piece, loaded) in described.pieces.iter().zip(loaded) {
            // Something that could not be loaded leaves a gap, and the lamps on the others still have to find theirs.
            let Some((shape, _)) = loaded else {
                stands.push(None);
                continue;
            };
            stands.push(Some(things.len()));
            let materials = library.dress_lit(renderer, &piece.mesh, &piece.materials, piece.bay)?;
            let mut moods = BTreeMap::new();
            for (mood, shares) in &*piece.glow {
                if let Some(dim) = library.dimmed(renderer, &piece.mesh, &piece.materials, shares)? {
                    moods.insert(mood.clone(), dim);
                }
            }
            let thing =
                Thing { id: things.len() as u64, shape, place: piece.place, materials, bend: None, seen: piece.seen, shadow: piece.shadow, person: false };
            things.push(Standing { actor: piece.actor.clone(), mesh: short(&piece.mesh).into(), thing, on: None, slides: None, moods });
        }
        let mut lamps: Vec<_> = described.lamps.iter().map(|it| Shining { on: it.on.and_then(|on| stands[on]), ..it.clone() }).collect();
        for Rider { mesh: name, rides, slides, lamps: kinds } in rides {
            // The nearest of those that share a name, and never one across the city.
            let near = |things: &[Standing], name: &str, at: Vec3| {
                let far = |it: &Standing| Vec3::from(it.thing.place.translation).distance(at);
                things
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| it.mesh == name && far(it) < 4.0)
                    .min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
                    .map(|(index, _)| index)
            };
            if let Some(rides) = rides {
                for index in (0..things.len()).filter(|index| things[*index].mesh == *name).collect::<Vec<_>>() {
                    things[index].on = near(&things, rides, things[index].thing.place.translation.into());
                    things[index].slides = *slides;
                }
            }
            for it in lamps.iter_mut().filter(|it| it.on.is_none()) {
                let kind = it.name.split('_').next().unwrap_or_default();
                if kinds.iter().any(|one| one.eq_ignore_ascii_case(kind)) {
                    it.on = near(&things, name, it.lamp.at);
                }
            }
        }
        Ok((things, lamps, dome.into_iter().chain([uses]).collect()))
    }

    /// Finds the lamps and the windows that go by the clock.
    fn wire(&mut self, library: &mut Library, renderer: &mut Renderer) -> Result<()> {
        self.switches = vec![None; self.lamps.len()];
        let Some(day) = &self.air.day else { return Ok(()) };
        for (kind, names) in [(1.0, &day.lanterns), (2.0, &day.windows)] {
            for it in self.things.iter_mut().filter(|it| names.contains(&it.mesh)) {
                it.thing.materials = library.clocked(renderer, &it.thing.materials, kind);
            }
        }
        // A name that nothing has is a mistake in air.json, and nobody would ever see it.
        for name in day.lanterns.iter().chain(&day.windows) {
            ensure!(
                self.things.iter().any(|it| it.mesh == *name),
                "air.json of {} says that {name} goes by the clock, and nothing there has that name",
                self.map
            );
        }
        let stands: Vec<Vec3> = self.things.iter().filter(|it| day.lanterns.contains(&it.mesh)).map(|it| it.thing.place.translation.into()).collect();
        for (shining, switch) in self.lamps.iter().zip(&mut self.switches) {
            let near = |at: &&Vec3| {
                let off = shining.lamp.at - **at;
                off.truncate().length() < day.beside && (0.0..6.0).contains(&off.z)
            };
            // The one that it hangs on, or else the one below it.
            let hangs =
                shining.on.map(|on| &self.things[on]).filter(|it| day.lanterns.contains(&it.mesh)).map(|it| hours::own_hour(it.thing.place.translation.into()));
            *switch = hangs.or_else(|| {
                stands.iter().filter(near).min_by(|a, b| a.distance(shining.lamp.at).total_cmp(&b.distance(shining.lamp.at))).map(|at| hours::own_hour(*at))
            });
        }
        Ok(())
    }

    /// Takes over what changed in its files. It stays as it was when there is a mistake in them. In a game that goes on it is read
    /// beside the pictures, and [`Place::wrong`] tells about a mistake. For a command it is there at once, and a mistake is an error.
    pub fn refresh(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library) -> Result<bool> {
        let plays = live::is_on();
        let Some(live) = &mut self.live else { return Ok(false) };
        let read = match if plays { live.take() } else { live.now()? } {
            Some(new) => Arc::new(new),
            None if self.stale => self.read.clone(),
            None => return Ok(false),
        };
        match Self::stand_up(gpu, renderer, library, &self.map, read) {
            Ok(it) => {
                *self = Self { live: self.live.take(), ..it };
                return Ok(true);
            }
            // The next change is the next try.
            Err(why) if plays => (self.stale, self.fails) = (false, Some(format!("{why:#}"))),
            Err(why) => return Err(why),
        }
        Ok(false)
    }

    /// What is wrong with its files as they lie on the disk now.
    pub fn wrong(&self) -> Option<&String> {
        self.live.as_ref().and_then(|it| it.wrong.as_ref()).or(self.fails.as_ref())
    }

    /// Put it in the picture. `moved` has the place of each thing that a scene moves, and none for one that is not there.
    /// `lit` says which lamps burn.
    pub fn stand(&self, moved: &HashMap<&str, Option<Affine3A>>, lit: impl Fn(&str) -> bool, climate: &Climate, mood: &Mood, frame: &mut Frame) {
        let own = |standing: &Standing| moved.iter().find(|(name, _)| standing.is(name)).map(|(_, place)| *place);
        // What nobody moves by itself goes along with what it stands on.
        let place = |standing: &Standing| {
            own(standing).unwrap_or_else(|| {
                let Some(under) = standing.on.map(|on| &self.things[on]) else { return Some(standing.thing.place) };
                let (home, rests) = (under.thing.place, standing.thing.place);
                if let Some(slides) = standing.slides {
                    // Also while nothing moved, so that it does not jump when something begins to.
                    return Some(slides.lies(&home, &own(under).unwrap_or(Some(home))?, &rests));
                }
                own(under).map_or(Some(rests), |now| Some(now? * home.inverse() * rests))
            })
        };
        for standing in &self.things {
            if let Some(place) = place(standing) {
                // What a scene moves belongs to its people, so the lamps of the scene shine on it too.
                let person = own(standing).is_some();
                let mut thing = Thing { place, person, ..standing.thing.clone() };
                if let Some(materials) = standing.moods.get(mood.nearest()) {
                    thing.materials.clone_from(materials);
                }
                frame.things.push(thing);
            }
        }
        let moon = self.lamps.iter().find(|it| it.lamp.kind == LampKind::Sun).map(|it| &it.lamp);
        let moment = self.air.day.as_ref().and_then(|day| self.hours.now(day, climate, moon));
        for (shining, switch) in self.lamps.iter().zip(&self.switches).filter(|it| lit(&it.0.name)) {
            let mut lamp = shining.lamp;
            lamp.power *= mood.mix(&shining.moods, 1.0);
            if let Some(moment) = &moment {
                // It stays in the list while it is off, so that the card does not have to sort all of them again.
                lamp.power *= if lamp.kind == LampKind::Sun { moment.night } else { switch.map_or(1.0, |own| moment.burns(own)) };
            }
            if let Some(on) = shining.on {
                let standing = &self.things[on];
                let Some(now) = place(standing) else { continue };
                let change = now * standing.thing.place.inverse();
                (lamp.at, lamp.ahead) = (change.transform_point3(lamp.at), change.transform_vector3(lamp.ahead));
                if let LampKind::Panel { across, up } = lamp.kind {
                    lamp.kind = LampKind::Panel { across: change.transform_vector3(across), up: change.transform_vector3(up) };
                }
            }
            frame.lamps.push(lamp);
        }
        frame.hazes.extend(&self.hazes);
        frame.finish = self.finish;
        // Halfway in stops, as an eye goes.
        let stops: BTreeMap<String, f32> = self.exposures.iter().map(|(name, it)| (name.clone(), it.log2())).collect();
        frame.finish.exposure = mood.mix(&stops, self.finish.exposure.log2()).exp2();
        self.weather.fill(lit("Sky"), frame);
        if let Some(sky) = mood.sky(&self.skies, self.sky).filter(|_| lit("Sky")) {
            // A scene that says nothing about the weather has some clouds in a clear sky.
            let clouds = if climate.is_tonight() { 0.2 } else { climate.now.clouds };
            sky.fill(clouds, climate.blown.as_vec3().truncate(), frame);
        }
        if let Some(moment) = &moment {
            moment.fill(frame);
        }
        if let (Some(rain), Some(was)) = (&mut frame.rain, self.weather.rain) {
            rain.went = hours::fallen(was.fall, f64::from(frame.seconds), climate);
        }
        frame.jumps = climate.jumps;
        self.air.fill(lit("Smoke"), climate, frame);
    }

    /// The things with this name and where they stand, or only the one nearest to a spot. A map numbers those that share a name.
    pub fn called(&self, name: &str, near: Option<Vec3>) -> Vec<(String, Affine3A)> {
        let mut all: Vec<_> = self.things.iter().filter(|it| it.mesh == name).map(|it| (it.actor.clone(), it.thing.place)).collect();
        if let Some(near) = near {
            let far = |it: &(String, Affine3A)| Vec3::from(it.1.translation).distance(near);
            all.sort_by(|a, b| far(a).total_cmp(&far(b)));
            all.truncate(1);
        }
        all
    }

    /// The numbers in a picture of the things with one of these names. A name with a `*` at its end stands for all that begin so.
    pub fn numbers(&self, names: &[String]) -> Vec<u64> {
        self.things.iter().filter(|it| crate::prints::is_one(names, &it.mesh)).map(|it| it.thing.id).collect()
    }

    /// The number in a picture of one actor. An empty name is none.
    pub fn number(&self, actor: &str) -> Option<u64> {
        if actor.is_empty() {
            return None;
        }
        self.things.iter().find(|it| it.is(actor)).map(|it| it.thing.id)
    }

    pub fn has(&self, actor: &str) -> bool {
        self.things.iter().any(|it| it.is(actor))
    }

    /// A view that the place itself names, such as `Seat`.
    pub fn count(&self) -> (usize, usize) {
        (self.things.len(), self.lamps.len())
    }
}

/// Whether a lamp burns when somebody asks for `only` some: with one of these in its name, or called exactly `=this`. All of them
/// burn when it is empty.
pub fn lit(only: &[String], name: &str) -> bool {
    only.is_empty()
        || only.iter().any(|it| if let Some(whole) = it.strip_prefix('=') { name == whole } else { name.to_lowercase().contains(&it.to_lowercase()) })
}

/// The names of all views of a place.
pub fn views(data: &Path, place: &str) -> Result<Vec<String>> {
    Ok(Location::new(data, place).read("montage")?["shots"].as_object().into_iter().flatten().map(|(name, _)| name.clone()).collect())
}

/// The views in montage.json of a place, on the axes of `BuildData`.
pub fn shot(data: &Path, place: &str, name: &str) -> Result<heaven_render::Camera> {
    let about: Value = serde_json::from_slice(&heaven_asset::trail::read(data.join(place).join("montage.json"))?)?;
    let shot = about["shots"].get(name).with_context(|| {
        format!(
            "{place} has no view {name}. It has {}",
            about["shots"].as_object().into_iter().flatten().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")
        )
    })?;
    let point =
        |key: &str| -> Option<Vec3> { Some(Vec3::from_slice(&shot[key].as_array()?.iter().filter_map(|it| Some(it.as_f64()? as f32)).collect::<Vec<_>>())) };
    let lens = shot["lens"].as_f64().unwrap_or(30.0) as f32;
    // A lens in millimetres in front of a sensor of 36.
    Ok(heaven_render::Camera::looking(
        point("eye").context("a view without an eye")?,
        point("target").context("a view without a target")?,
        2.0 * (18.0 / lens).atan(),
    ))
}

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;

    #[test]
    fn the_end_of_an_arm_stays_in_its_rail_while_the_door_turns() {
        let slides = Slides::read(&serde_json::json!({"long": 0.3, "along": 0.05})).unwrap();
        assert_eq!(Slides::read(&Value::Null), None);
        let home = Affine3A::from_rotation_translation(Quat::from_rotation_z(90f32.to_radians()), vec3(2.8, -1.7, 0.0));
        let own = home * Affine3A::from_translation(vec3(0.24, 0.07, 2.27));
        let mut before = f32::MIN;
        for open in 0..=93 {
            let now = home * Affine3A::from_rotation_z((open as f32).to_radians());
            let arm = slides.lies(&home, &now, &own);
            // Its spindle stays where it sits on the leaf.
            let on_leaf = now.inverse().transform_point3(arm.translation.into());
            assert!(on_leaf.distance(vec3(0.24, 0.07, 2.27)) < 1e-5, "{open} degrees: {on_leaf}");
            // Its end only moves along the rail, and always the same way.
            let end = home.inverse().transform_point3(arm.transform_point3(Vec3::X * slides.long));
            assert!((end.y - slides.along).abs() < 1e-5 && (end.z - 2.27).abs() < 1e-5, "{open} degrees: {end}");
            assert!(open == 0 || end.x < before, "{open} degrees: {end}");
            before = end.x;
        }
    }
}
