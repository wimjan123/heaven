//! What the player himself sounds like, and what he drives: his steps by shoe and floor, motors and wind, and how the room he is in
//! answers. BuildData/Sounds.json has the recordings by name, and BuildData/Acoustics the rooms.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use glam::{Vec3, vec3};
use heaven_asset::{Camera, trail};
use serde::Deserialize;
use serde_json::Value;

use super::{Echo, Order, Part, Tone, Wave};
use crate::ride::{Hums, Sounds};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct About {
    files: Vec<String>,
    /// The peak at arm's length, in dB under the loudest there is.
    level: f32,
    loops: bool,
    /// Live music follows the player's music volume, even when a vehicle drives it.
    music: bool,
}

/// What there is to hear around him in one picture.
pub struct Heard<'a> {
    pub ear: &'a Camera,
    pub feet: Vec3,
    /// The place, and the mood of its light, because a dark house can sound like another one.
    pub place: &'a str,
    pub mood: &'a str,
    /// What the staging itself says it sounds like now, and in how many seconds that goes over from the one before.
    pub said: Option<(&'a str, f32)>,
    /// The loops of all places that can be heard: by name, their file, and how loud they may be now.
    pub loops: &'a [(&'a str, &'a Path, f32)],
    /// Seconds since the last picture.
    pub passed: f32,
    /// Where he put a foot down since the last picture, and what he wears on it.
    pub steps: &'a [Vec3],
    pub shoe: Option<&'a str>,
    pub hums: &'a [Hums],
    pub sounds: &'a [Sounds],
    /// Somebody is talking, and what he rides gives way.
    pub talks: bool,
    /// How hard it rains or snows now. None for a scene that leaves the weather alone.
    pub rain: Option<f32>,
}

pub struct World {
    data: PathBuf,
    folder: PathBuf,
    known: BTreeMap<String, About>,
    waves: HashMap<String, Option<Arc<Wave>>>,
    rooms: HashMap<String, Arc<Value>>,
    /// Which recording of a sound comes next.
    turns: HashMap<String, usize>,
    /// Every sound that goes on, with its number.
    going: HashMap<(String, usize), u64>,
    keys: u64,
    room: Option<String>,
    /// The background of every place that is heard or dies away: its number, its sound, and how much of it is there.
    around: HashMap<String, (u64, Arc<Wave>, f32)>,
    /// How much of what he rides is heard: less while somebody talks.
    rides: f32,
}

/// Seconds in which the background of one room goes over into that of the next.
const GOES: f32 = 0.8;
/// How much is left of what he rides while somebody talks, 6 dB less, and the seconds in which that comes and goes.
const UNDER: f32 = 0.5;
const GIVES: f32 = 0.3;

fn number(from: &Value, otherwise: f32) -> f32 {
    from.as_f64().map_or(otherwise, |it| it as f32)
}

/// Whether a point lies in a box with its middle at `at`, on the floor or, when it has a height, from there up.
fn within(about: &Value, point: Vec3) -> bool {
    let size = &about["size"];
    let inside = |axis: usize| (point[axis] - number(&about["at"][axis], 0.0)).abs() <= number(&size[axis], 0.0) / 2.0;
    let high = size[2].as_f64().is_none_or(|high| (-0.4..high as f32).contains(&(point.z - number(&about["at"][2], 0.0))));
    inside(0) && inside(1) && high
}

/// How much is heard of what he rides after `passed` more seconds, evenly from all of it to [`UNDER`] and back.
fn gives(rides: f32, talks: bool, passed: f32) -> f32 {
    let step = (1.0 - UNDER) * passed / GIVES;
    (if talks { rides - step } else { rides + step }).clamp(UNDER, 1.0)
}

impl World {
    pub fn open(root: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            sounds: BTreeMap<String, About>,
        }
        let path = root.join("BuildData/Sounds.json");
        let known = if trail::exists(&path) {
            serde_json::from_slice::<File>(&trail::read(&path)?).with_context(|| path.display().to_string())?.sounds
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            data: root.join("BuildData"),
            folder: root.join("assets/audio/foley"),
            known,
            waves: HashMap::new(),
            rooms: HashMap::new(),
            turns: HashMap::new(),
            going: HashMap::new(),
            keys: 1 << 32,
            room: None,
            around: HashMap::new(),
            rides: 1.0,
        })
    }

    /// A sound card that is new has heard nothing yet.
    pub fn again(&mut self) {
        self.going.clear();
        self.around.clear();
        self.room = None;
    }

    fn acoustics(&mut self, name: &str) -> Arc<Value> {
        let path = self.data.join(format!("Acoustics/{name}.json"));
        self.rooms
            .entry(name.into())
            .or_insert_with(|| Arc::new(trail::read(&path).ok().and_then(|it| serde_json::from_slice(&it).ok()).unwrap_or_default()))
            .clone()
    }

    /// The next recording of a sound, and how loud it plays to have its level.
    fn wave(&mut self, name: &str) -> Option<(Arc<Wave>, f32, Part)> {
        let about = self.known.get(name)?;
        let turn = self.turns.entry(name.into()).or_default();
        let file = about.files.get(*turn % about.files.len().max(1))?.clone();
        *turn += 1;
        let level = 10f32.powf(about.level / 20.0);
        let path = self.folder.join(format!("{file}.wav"));
        let wave = self
            .waves
            .entry(file)
            .or_insert_with(|| {
                let made = Wave::whole(&path);
                if let Err(why) = &made {
                    eprintln!("{why:#}");
                }
                made.ok().map(Arc::new)
            })
            .clone()?;
        let loud = level / wave.peak().max(1e-3);
        Some((wave, loud, if about.music { Part::Music } else { Part::Effects }))
    }

    fn key(&mut self) -> u64 {
        self.keys += 1;
        self.keys
    }

    pub fn tell(&mut self, heard: &Heard, out: &mut Vec<Order>) {
        out.push(Order::Ear { at: heard.ear.eye, turn: heard.ear.turn });
        let place = self.acoustics(heard.place);
        let room = place["rooms"].as_array().into_iter().flatten().find(|it| within(it, heard.feet)).and_then(|it| it["acoustics"].as_str());
        // The light of a house counts for the room that has the same name as the place, and the others stay what they are.
        let room = room.filter(|it| *it != heard.place);
        let found = room.or(place["moods"][heard.mood].as_str()).unwrap_or(heard.place);
        let name = heard.said.map_or(found, |it| it.0).to_owned();
        let room = self.acoustics(&name);
        if self.room.as_ref() != Some(&name) {
            let echo = if room["seconds"].is_object() {
                let across = 2.0 * number(&room["walls"]["inradius"], 3.0);
                let rings = [number(&room["seconds"]["low"], 0.5), number(&room["seconds"]["high"], 0.3)];
                Echo::new([across, number(&room["height"], 3.0)], rings, number(&room["wet"], -15.0))
            } else {
                Echo::default()
            };
            out.push(Order::Room(echo));
            self.room = Some(name.clone());
        }
        let room_name = name;
        self.surround(&room_name, heard, out);
        if let Some(shoe) = heard.shoe {
            for step in heard.steps {
                let floor = room["floors"].as_array().into_iter().flatten().find(|it| within(it, *step)).unwrap_or(&room)["floor"].as_str();
                let Some((wave, loud, part)) = floor.and_then(|floor| self.wave(&format!("{shoe}On{floor}"))) else { continue };
                let tone = Tone { at: Some(*step + vec3(0.0, 0.0, 0.05)), loud: loud * 0.8, near: 1.7, reach: 14.0, echo: 1.0, part, ..Tone::default() };
                out.push(Order::Once { key: self.key(), wave, tone, from: 0, wait: 0 });
            }
        }
        self.rides = gives(self.rides, heard.talks, heard.passed);
        for sound in heard.sounds {
            let Some((wave, loud, part)) = self.wave(&sound.name) else { continue };
            let tone = Tone { at: sound.at, loud: loud * sound.loud * self.rides, near: 1.5, reach: 30.0, echo: 1.0, part, ..Tone::default() };
            out.push(Order::Once { key: self.key(), wave, tone, from: 0, wait: 0 });
        }
        // The same recording can play at several contacts. Keep its sources in
        // emission order, counting quiet ones so the next voice never changes hands.
        for (i, hum) in heard.hums.iter().enumerate() {
            let nth = heard.hums[..i].iter().filter(|other| other.name == hum.name).count();
            let source = (hum.name.clone(), nth);
            let known = self.going.get(&source).copied();
            if known.is_none() && hum.loud < 1e-3 {
                continue;
            }
            // A loop is one recording, so asking for it again gives the same.
            let Some((wave, loud, part)) = self.wave(&hum.name) else { continue };
            let key = known.unwrap_or_else(|| self.key());
            self.going.insert(source, key);
            let tone = Tone { at: hum.at, loud: loud * hum.loud * self.rides, pitch: hum.pitch, near: 2.0, reach: 60.0, echo: 0.6, part, ..Tone::default() };
            out.push(Order::Goes { key, wave, tone, from: 0 });
        }
        self.going.retain(|(name, nth), &mut key| {
            let keep = heard.hums.iter().filter(|it| it.name == *name).nth(*nth).is_some();
            if !keep {
                out.push(Order::Ends { key });
            }
            keep
        });
    }

    /// Lets the background of this place come up, and every other one die away.
    fn surround(&mut self, name: &str, heard: &Heard, out: &mut Vec<Order>) {
        let step = heard.passed / heard.said.map_or(GOES, |it| it.1).max(0.03);
        for (own, file, may) in heard.loops {
            let here = *own == name;
            let falls = pours(heard.rain, &self.acoustics(own)["rained"]);
            if here && !self.around.contains_key(*own) {
                match Wave::open(file) {
                    Ok(wave) => {
                        // The first one of a scene is there at once, as it was before anybody listened.
                        let much = if self.around.is_empty() { 1.0 } else { 0.0 };
                        let (key, wave) = (self.key(), Arc::new(wave));
                        // Nothing may come from the disk while the sound card waits for it.
                        let all = wave.clone();
                        std::thread::spawn(move || all.fetch(0..all.len()));
                        self.around.insert((*own).into(), (key, wave, much));
                    }
                    Err(why) => eprintln!("{why:#}"),
                }
            }
            let Some((key, wave, much)) = self.around.get_mut(*own) else { continue };
            *much = (*much + if here { step } else { -step }).clamp(0.0, 1.0);
            // Two sounds that cross are as loud together as each of them alone.
            let loud = (*much * std::f32::consts::FRAC_PI_2).sin() * may * falls;
            out.push(Order::Goes { key: *key, wave: wave.clone(), tone: Tone { loud: loud.max(1e-4), ..Tone::default() }, from: 0 });
        }
        let gone: Vec<String> = self
            .around
            .iter()
            .filter(|(own, it)| it.2 <= 0.0 && *own != name || !heard.loops.iter().any(|row| row.0 == **own))
            .map(|it| it.0.clone())
            .collect();
        for own in gone {
            if let Some((key, ..)) = self.around.remove(&own) {
                out.push(Order::Ends { key });
            }
        }
    }

    /// Whether a sound goes round without a seam.
    pub fn loops(&self, name: &str) -> bool {
        self.known.get(name).is_some_and(|it| it.loops)
    }
}

/// How loud a background of rain or snow is when it falls this hard. `rained` is how hard it fell when that was made: `true` says 1, and
/// without it the background has nothing to do with the weather.
fn pours(rain: Option<f32>, rained: &Value) -> f32 {
    let made = if rained == true { Some(1.0) } else { rained.as_f64().map(|it| it as f32).filter(|it| *it > 0.0) };
    rain.zip(made).map_or(1.0, |(rain, made)| (rain / made).clamp(0.0, 2.0).sqrt())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_room_ends_at_its_walls_and_its_floors() {
        let hall = json!({"at": [4.0, -7.0, -7.0], "size": [3.0, 10.0, 3.1]});
        assert!(within(&hall, vec3(5.0, -3.0, -7.0)));
        assert!(!within(&hall, vec3(6.0, -3.0, -7.0)), "beside it");
        assert!(!within(&hall, vec3(5.0, -3.0, -3.5)), "a floor above it");
        assert!(within(&json!({"at": [1.0, 1.0], "size": [2.0, 2.0]}), vec3(1.5, 0.5, 40.0)), "a mat has no height");
    }

    #[test]
    fn a_storm_that_dies_down_gets_softer() {
        let storm = json!(4.0);
        assert_eq!([4.0, 1.0, 0.0].map(|rain| pours(Some(rain), &storm)), [1.0, 0.5, 0.0]);
        assert_eq!(pours(Some(1.0), &json!(true)), 1.0);
        assert_eq!(pours(None, &storm), 1.0, "a scene without weather has it as it was made");
        assert_eq!(pours(Some(0.0), &Value::Null), 1.0, "a kitchen does not mind");
    }

    #[test]
    fn the_background_of_a_place_follows_the_weather() {
        let root = std::env::temp_dir().join(format!("heaven-pours-{}", std::process::id()));
        std::fs::create_dir_all(root.join("BuildData/Acoustics")).unwrap();
        std::fs::write(root.join("BuildData/Acoustics/Street.json"), r#"{"rained": 2.0}"#).unwrap();
        let file = root.join("Street.wav");
        crate::sound::write(&file, &[[0.0; 2]; 4800]).unwrap();
        let (mut world, ear) = (World::open(&root).unwrap(), Camera::looking(Vec3::ZERO, Vec3::Y, 1.0));
        let mut loud = |rain| {
            let mut out = Vec::new();
            let loops = [("Street", file.as_path(), 1.0)];
            let heard = Heard {
                ear: &ear,
                feet: Vec3::ZERO,
                place: "Street",
                mood: "",
                said: None,
                loops: &loops,
                passed: 0.1,
                steps: &[],
                shoe: None,
                hums: &[],
                sounds: &[],
                talks: false,
                rain,
            };
            world.tell(&heard, &mut out);
            out.iter().find_map(|it| if let Order::Goes { tone, .. } = it { Some(tone.loud) } else { None }).unwrap()
        };
        assert!((loud(Some(2.0)) - 1.0).abs() < 1e-6);
        assert!((loud(Some(0.5)) - 0.5).abs() < 1e-6, "a quarter of the snow is half as loud");
        assert!((loud(None) - 1.0).abs() < 1e-6);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn two_sources_of_one_loop_can_stop_independently() {
        let root = std::env::temp_dir().join(format!("heaven-sources-{}", std::process::id()));
        std::fs::create_dir_all(root.join("BuildData")).unwrap();
        std::fs::create_dir_all(root.join("assets/audio/foley")).unwrap();
        std::fs::write(root.join("BuildData/Sounds.json"), r#"{"sounds":{"Wheel":{"files":["Roll"],"loops":true}}}"#).unwrap();
        crate::sound::write(&root.join("assets/audio/foley/Roll.wav"), &[[0.1, 0.2]; 4800]).unwrap();
        let mut world = World::open(&root).unwrap();
        let ear = Camera::looking(Vec3::ZERO, Vec3::Y, 1.0);
        let wheels = [-Vec3::X, Vec3::X].map(|at| Hums { name: "Wheel".into(), loud: 0.5, pitch: 1.0, at: Some(at) });
        let mut heard = Heard {
            ear: &ear,
            feet: Vec3::ZERO,
            place: "Field",
            mood: "",
            said: None,
            loops: &[],
            passed: 0.1,
            steps: &[],
            shoe: None,
            hums: &wheels,
            sounds: &[],
            talks: false,
            rain: None,
        };
        let mut out = Vec::new();
        world.tell(&heard, &mut out);
        let keys: Vec<_> = out.iter().filter_map(|it| if let Order::Goes { key, .. } = it { Some(*key) } else { None }).collect();
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1]);
        out.clear();
        let mut quiet = wheels.clone();
        quiet[0].loud = 0.0;
        heard.hums = &quiet;
        world.tell(&heard, &mut out);
        assert!(out.iter().any(|it| matches!(it, Order::Goes { key, tone, .. } if *key == keys[0] && tone.loud == 0.0)));
        assert!(out.iter().any(|it| matches!(it, Order::Goes { key, tone, .. } if *key == keys[1] && tone.at == Some(Vec3::X))));
        out.clear();
        heard.hums = &wheels[..1];
        world.tell(&heard, &mut out);
        assert!(out.iter().any(|it| matches!(it,Order::Goes {key,..} if *key == keys[0])));
        assert!(out.iter().any(|it| matches!(it,Order::Ends {key} if *key == keys[1])));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_recording_has_its_level_each_time_it_is_told() {
        let root = std::env::temp_dir().join(format!("heaven-level-{}", std::process::id()));
        std::fs::create_dir_all(root.join("BuildData")).unwrap();
        std::fs::create_dir_all(root.join("assets/audio/foley")).unwrap();
        let sounds = json!({"Motor": {"files": ["Soft", "Loud", "Silent"], "level": -20.0}, "Song": {"files": ["Soft"], "music": true}});
        std::fs::write(root.join("BuildData/Sounds.json"), json!({"sounds": sounds}).to_string()).unwrap();
        for (name, strong) in [("Soft", 0.25), ("Loud", 0.5), ("Silent", 0.0)] {
            crate::sound::write(&root.join(format!("assets/audio/foley/{name}.wav")), &[[0.0, 0.1 * strong], [-strong, 0.0]]).unwrap();
        }
        let mut world = World::open(&root).unwrap();
        let told: Vec<_> = (0..6).map(|_| world.wave("Motor").unwrap()).collect();
        assert_eq!(world.wave("Song").unwrap().2, Part::Music);
        std::fs::remove_dir_all(&root).unwrap();
        for ((wave, loud, part), strong) in told.iter().zip([0.25f32, 0.5, 0.0].into_iter().cycle()) {
            assert_eq!(*part, Part::Effects);
            // As the file has it, in 16 bits. Silence is not made louder without end.
            let peak = (strong * 32767.0).round() / 32768.0;
            assert_eq!(wave.peak(), peak);
            assert_eq!(*loud, 10f32.powf(-1.0) / peak.max(1e-3));
        }
        assert!((0..3).all(|it| Arc::ptr_eq(&told[it].0, &told[it + 3].0)), "a recording is read once, and so is its peak");
    }

    #[test]
    fn what_he_rides_gives_way_to_who_talks() {
        let half = gives(1.0, true, GIVES / 2.0);
        assert!((half - 0.75).abs() < 1e-6);
        assert_eq!(gives(half, true, 1.0), UNDER);
        assert_eq!(gives(UNDER, false, 1.0), 1.0, "and comes back");
    }
}
