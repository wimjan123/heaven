//! What hangs in the air of a place: steam, smoke, beams and dust. BuildData/Air.json says how each kind rises, spreads, curls and
//! fades, and air.json of a place says where there is some. A place without that file has none.
//!
//! Plumes follow the second of the strip. Breath follows each person while the player waits or walks.

use std::{collections::BTreeMap, f32::consts::TAU, path::Path};

use anyhow::{Context, Result};
use glam::{Affine3A, Quat, Vec3};
use heaven_asset::trail;
use heaven_render::{Ball, Billow, Dust, Frame, Lamp, LampKind, NODES, Smoke};
use serde::Deserialize;

use crate::{
    Climate,
    climate::STILL,
    hours::{Day, rounds},
};

fn one() -> f32 {
    1.0
}

fn white() -> Vec3 {
    Vec3::ONE
}

fn upwards() -> Vec3 {
    Vec3::Z
}

/// How one kind of smoke behaves. Metres, seconds and metres a second.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kind {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    /// How long it is seen after it left its source. A room of it has no end.
    #[serde(default)]
    lasts: f32,
    /// How fast it leaves the source, how soon it loses that, and how fast it rises after that by its own warmth.
    #[serde(default)]
    leaves: f32,
    #[serde(default = "one")]
    slows: f32,
    #[serde(default)]
    rises: f32,
    /// Its radius at the source and at the end.
    #[serde(default)]
    wide: [f32; 2],
    /// How much light it takes away in a metre, at the source.
    thick: f32,
    /// How soon it thins out while it spreads. 2 keeps every drop of it, and steam that dries in the air is quicker.
    #[serde(default = "one")]
    thins: f32,
    #[serde(default = "white")]
    color: Vec3,
    #[serde(default)]
    forward: f32,
    /// Billows in the width of a plume, or metres of one in a room.
    grain: f32,
    #[serde(default)]
    torn: f32,
    #[serde(default)]
    turns: f32,
    #[serde(default)]
    quick: f32,
    /// How much it snakes on its way, in its own radius.
    #[serde(default)]
    sways: f32,
    /// How much of the wind it takes on.
    #[serde(default)]
    blown: f32,
    /// It is above the roofs, where nothing breaks the wind.
    #[serde(default)]
    roofs: bool,
    /// It comes in puffs: seconds that one takes, and seconds from one to the next.
    #[serde(default)]
    puffs: Option<[f32; 2]>,
    /// How much of the lamps around it and of a beam is seen in it.
    #[serde(default = "one")]
    lamps: f32,
    #[serde(default = "one")]
    beams: f32,
    #[serde(default)]
    casts: bool,
}

/// What comes off a thing, and where on its own axes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Smokes {
    kind: String,
    at: Vec3,
}

/// All kinds, by name.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kinds {
    #[allow(dead_code)]
    about: String,
    kinds: BTreeMap<String, Kind>,
    /// Things that smoke wherever they are, by the name of their mesh.
    things: BTreeMap<String, Smokes>,
    /// Specks of dust: how many in a cubic metre, how large, how bright, and how fast they sink.
    dust: BTreeMap<String, Specks>,
    // The other half of the file belongs to climate.rs and hours.rs.
    #[allow(dead_code)]
    weathers: serde_json::Value,
    #[allow(dead_code)]
    day: serde_json::Value,
    #[allow(dead_code)]
    clock: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Specks {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    many: f32,
    size: f32,
    bright: f32,
    #[serde(default = "white")]
    color: Vec3,
    #[serde(default)]
    drifts: Vec3,
}

/// Some of a kind at a spot, or on every piece with a name.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    kind: String,
    /// Spots on the axes of the map. Or, with `on`, on the axes of that piece.
    at: Vec<Vec3>,
    #[serde(default)]
    on: String,
    #[serde(default = "upwards")]
    way: Vec3,
    /// More or less of it, and larger or smaller.
    #[serde(default = "one")]
    much: f32,
    #[serde(default = "one")]
    size: f32,
}

/// A box full of it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Room {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    kind: String,
    middle: Vec3,
    size: Vec3,
    /// Degrees around Z.
    #[serde(default)]
    yaw: f32,
    /// Metres in which it fades at its sides.
    edge: f32,
    #[serde(default = "one")]
    much: f32,
    /// How its billows drift by themselves.
    #[serde(default)]
    drifts: Vec3,
}

/// A lamp whose beam is seen. It may turn: `swings` is how many degrees to each side around Z and up, and `every` in how many seconds.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Beam {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    at: Vec3,
    to: Vec3,
    color: Vec3,
    /// Candela in its middle.
    candela: f32,
    /// Degrees from its middle to its edge.
    wide: f32,
    /// How sharp that edge is, from 0 to 1.
    #[serde(default = "sharp")]
    sharp: f32,
    reach: f32,
    #[serde(default)]
    swings: [f32; 2],
    #[serde(default = "one")]
    every: f32,
    /// Where in its swing it begins, from 0 to 1.
    #[serde(default)]
    from: f32,
}

fn sharp() -> f32 {
    0.7
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    #[allow(dead_code)]
    about: String,
    sources: Vec<Source>,
    rooms: Vec<Room>,
    beams: Vec<Beam>,
    /// Boxes with specks in them. `kind` names a row of `dust`, and `edge` counts for nothing.
    dust: Vec<Room>,
    /// The kind that comes out of the mouth of whoever stands outside.
    breath: String,
    /// It follows the hour and the weather.
    day: Option<Day>,
}

/// Air that moves: metres a second, with gusts of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wind(pub Vec3);

impl Wind {
    /// How far something light went between two seconds.
    pub fn between(&self, from: f64, to: f64) -> Vec3 {
        // Two waves that never fall together make gusts, and what they add up to is known.
        const WAVES: [(f64, f64, f64); 2] = [(0.35, 0.31, 0.0), (0.2, 0.83, 1.7)];
        let sum = |t: f64| t + WAVES.iter().map(|(high, quick, first)| -high / quick * (quick * t + first).cos()).sum::<f64>();
        self.0 * (sum(to) - sum(from)) as f32
    }
}

/// One plume that is always there.
#[derive(Clone, Debug)]
struct Stands {
    kind: Kind,
    at: Vec3,
    way: Vec3,
    much: f32,
    size: f32,
    id: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Air {
    stands: Vec<Stands>,
    rooms: Vec<(Kind, Room, u64)>,
    beams: Vec<Beam>,
    dust: Vec<(Specks, Room)>,
    breath: Option<Kind>,
    things: BTreeMap<String, (Kind, Vec3)>,
    pub day: Option<Day>,
}

/// The breath of one person: when it last came, from where and which way.
#[derive(Clone, Debug, Default)]
pub struct Breath {
    puffs: Vec<(f64, Vec3, Vec3, Vec3)>,
    next: f64,
    last: Option<f64>,
    mouth: Option<Vec3>,
}

pub fn kinds(data: &Path) -> Result<Kinds> {
    let path = data.join("Air.json");
    serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())
}

/// The same number for the same smoke, and never that of somebody's breath.
fn id(place: &str, index: usize) -> u64 {
    place.bytes().fold(0xcbf2_9ce4_8422_2325, |sum: u64, it| (sum ^ u64::from(it)).wrapping_mul(0x100_0000_01b3)) << 16 | index as u64
}

impl Kind {
    /// Between the houses there is only a part of it.
    fn wind(&self, climate: &Climate) -> Wind {
        Wind(STILL + (climate.wind() - STILL) * if self.roofs { 1.0 } else { 0.22 })
    }

    /// The balls of a plume at a second. `ages` is the part of its life that there is any of, for a puff.
    fn balls(&self, at: Vec3, way: Vec3, much: f32, size: f32, wind: Wind, seconds: f64, ages: [f32; 2], seed: f32) -> Vec<Ball> {
        let life = self.lasts.max(0.05);
        let slows = self.slows.max(1e-3);
        (0..NODES)
            .map(|index| {
                // Closer together where it changes fastest.
                let share = (index as f32 / (NODES - 1) as f32).powf(1.35);
                let age = ages[0] + (ages[1] - ages[0]) * share;
                let t = (age / life).clamp(0.0, 1.0);
                let left = seconds - f64::from(age);
                let wide = (self.wide[0] + (self.wide[1] - self.wide[0]) * t.powf(0.7)) * size;
                let gone = (1.0 - (-slows * age).exp()) / slows;
                // It takes a moment to take on the wind.
                let caught = 1.0 - (-age * 1.4).exp();
                let turn = |quick: f64, first: f32| ((left * quick) as f32 + first + seed * 7.0 - age * 0.6).sin();
                let sway = Vec3::new(turn(1.1, 0.0) + 0.5 * turn(2.3, 1.0), turn(0.9, 2.0) + 0.5 * turn(2.7, 4.0), 0.0) * (self.sways * wide * t.sqrt());
                let at =
                    at + way * (self.leaves * size * gone) + Vec3::Z * (self.rises * size * age) + wind.between(left, seconds) * (self.blown * caught) + sway;
                // No source is ever quite even.
                let even = 0.86 + 0.14 * ((left * 1.7) as f32 + seed * 5.0).sin();
                let begins = (age / (0.04 * life)).clamp(0.0, 1.0);
                let ends = 1.0 - t;
                let thin = (self.wide[0] * size / wide).powf(self.thins);
                Ball { at, radius: wide, thick: self.thick * much / size * thin * even * begins * ends * (2.0 - ends), gone: age, age: t }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn smoke(&self, id: u64, at: Vec3, way: Vec3, much: f32, size: f32, wind: Wind, seconds: f64, ages: [f32; 2]) -> Smoke {
        let seed = (id % 977) as f32 * 0.137;
        let mut balls = self.balls(at, way, much, size, wind, seconds, ages, seed);
        // A puff is thin at both ends, and its first ball begins in the open.
        if ages[0] > 0.0 {
            balls[0].thick = 0.0;
        }
        if ages[1] < self.lasts {
            balls[NODES - 1].thick = 0.0;
        }
        Smoke {
            id,
            billow: Billow::Plume(balls),
            color: self.color,
            forward: self.forward,
            grain: self.grain,
            torn: self.torn,
            turns: self.turns,
            quick: self.quick,
            phase: rounds(seconds * f64::from(self.quick), 100.0),
            seed,
            lamps: self.lamps,
            beams: self.beams,
            casts: self.casts,
            near: 0.0,
        }
    }
}

impl Beam {
    fn lamp(&self, seconds: f64) -> Lamp {
        let turn = TAU * ((seconds / f64::from(self.every.max(0.1))).fract() as f32 + self.from);
        let ahead = (self.to - self.at).normalize_or(Vec3::NEG_Z);
        let side = ahead.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::X);
        let swung = Quat::from_rotation_z((self.swings[0] * turn.sin()).to_radians())
            * Quat::from_axis_angle(side, (self.swings[1] * (turn * 2.0 + 0.9).sin()).to_radians());
        let outer = self.wide.to_radians();
        Lamp {
            kind: LampKind::Spot { inner: outer * self.sharp.clamp(0.0, 0.98), outer },
            at: self.at,
            ahead: swung * ahead,
            power: self.color * self.candela,
            radius: 0.04,
            reach: self.reach,
            shadow: true,
            people_only: false,
            mirrored: 1.0,
            housing: 0.15,
        }
    }
}

impl Air {
    /// `called` gives every place where a piece with this name stands.
    pub fn open(data: &Path, name: &str, called: impl Fn(&str) -> Vec<Affine3A>) -> Result<Self> {
        let path = data.join(name).join("air.json");
        if !trail::exists(&path) {
            return Ok(Self::default());
        }
        let file: File = serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())?;
        let kinds = kinds(data)?;
        let find = |kind: &str| {
            kinds.kinds.get(kind).cloned().with_context(|| {
                format!(
                    "{} asks for {kind}, and Air.json has no such kind. It has {}",
                    path.display(),
                    kinds.kinds.keys().cloned().collect::<Vec<_>>().join(", ")
                )
            })
        };
        let mut air = Self { beams: file.beams, day: file.day, ..Default::default() };
        for (mesh, it) in &kinds.things {
            air.things.insert(mesh.clone(), (find(&it.kind)?, it.at));
        }
        for source in file.sources {
            let kind = find(&source.kind)?;
            let stands = if source.on.is_empty() { vec![Affine3A::IDENTITY] } else { called(&source.on) };
            anyhow::ensure!(!stands.is_empty(), "{} wants {} on {}, and nothing there has that name", path.display(), source.kind, source.on);
            for stand in stands {
                for at in &source.at {
                    air.stands.push(Stands {
                        kind: kind.clone(),
                        at: stand.transform_point3(*at),
                        way: stand.transform_vector3(source.way).normalize_or(Vec3::Z),
                        much: source.much,
                        size: source.size,
                        id: id(name, air.stands.len()),
                    });
                }
            }
        }
        air.breath = if file.breath.is_empty() { None } else { Some(find(&file.breath)?) };
        for room in file.dust {
            air.dust.push((kinds.dust.get(&room.kind).cloned().with_context(|| format!("{} asks for dust of the kind {}", path.display(), room.kind))?, room));
        }
        for room in file.rooms {
            air.rooms.push((find(&room.kind)?, room, id(name, 0x8000 + air.rooms.len())));
        }
        Ok(air)
    }

    /// Adds what there is at the second of the frame.
    pub fn fill(&self, lit: bool, climate: &Climate, frame: &mut Frame) {
        frame.smoke.clear();
        frame.beams.clear();
        frame.dust.clear();
        if !lit {
            return;
        }
        let seconds = f64::from(frame.seconds);
        for it in &self.stands {
            let wind = it.kind.wind(climate);
            frame.smoke.push(it.kind.smoke(it.id, it.at, it.way, it.much, it.size, wind, seconds, [0.0, it.kind.lasts]));
        }
        for (kind, room, id) in &self.rooms {
            // After ten times its pattern it is the same again.
            let round = f64::from(kind.grain) * 40.0;
            let way = room.drifts.as_dvec3() * seconds + climate.blown * f64::from(kind.blown);
            let drift = Vec3::from_array(way.to_array().map(|it| rounds(it, round)));
            let billow =
                Billow::Room { middle: room.middle, half: room.size / 2.0, yaw: room.yaw.to_radians(), edge: room.edge, thick: kind.thick * room.much, drift };
            frame.smoke.push(Smoke {
                id: *id,
                billow,
                color: kind.color,
                forward: kind.forward,
                grain: kind.grain,
                torn: kind.torn,
                turns: kind.turns,
                quick: 0.0,
                phase: 0.0,
                seed: (*id % 977) as f32 * 0.137,
                lamps: kind.lamps,
                beams: kind.beams,
                casts: kind.casts,
                near: 0.0,
            });
        }
        for (specks, room) in &self.dust {
            frame.dust.push(Dust {
                middle: room.middle,
                half: room.size / 2.0,
                yaw: room.yaw.to_radians(),
                many: specks.many * room.much,
                size: specks.size,
                drift: (specks.drifts + room.drifts) * frame.seconds,
                bright: specks.bright,
                color: specks.color,
            });
        }
        for beam in &self.beams {
            frame.beams.push(frame.lamps.len() as u32);
            frame.lamps.push(beam.lamp(seconds));
        }
    }

    /// Lets somebody breathe in the cold. `mouth` is where that is now and which way she looks, or none while she is indoors.
    pub fn breathe(&self, who: u64, breath: &mut Breath, mouth: Option<(Vec3, Vec3)>, climate: &Climate, frame: &mut Frame) {
        self.breathe_for(who, breath, mouth, climate, None, frame);
    }

    /// During play the strip can loop or stop while an earlier breath still drifts away.
    pub(crate) fn breathe_for(&self, who: u64, breath: &mut Breath, mouth: Option<(Vec3, Vec3)>, climate: &Climate, passed: Option<f32>, frame: &mut Frame) {
        let Some((kind, [takes, every])) = self.breath.as_ref().and_then(|it| Some((it, it.puffs?))) else { return };
        let now = breath.last.zip(passed).map_or(f64::from(frame.seconds), |(last, dt)| last + f64::from(dt));
        // Somebody who was away, or a second that went back, begins anew.
        let since = breath.last.map_or(1.0, |last| now - last);
        if !(0.0..0.5).contains(&since) {
            *breath = Breath { next: now + f64::from(every) * (who % 13) as f64 / 13.0, ..Default::default() };
        }
        breath.last = Some(now);
        let was = std::mem::replace(&mut breath.mouth, mouth.map(|it| it.0));
        if let Some((at, ahead)) = mouth {
            if now >= breath.next {
                let goes = was.filter(|_| since > 1e-3).map_or(Vec3::ZERO, |was| ((at - was) / since as f32).clamp_length_max(3.0));
                // Nobody breathes like a clock.
                let count = (now * 7.0) as u64 ^ who;
                breath.next = now + f64::from(every) * (0.82 + 0.36 * (count.wrapping_mul(2_654_435_761) >> 16 & 1023) as f64 / 1023.0);
                breath.puffs.push((now, at, (ahead - Vec3::Z * 0.32).normalize_or(Vec3::Y), goes));
            }
        }
        breath.puffs.retain(|it| now - it.0 < f64::from(takes + kind.lasts));
        for (began, at, way, goes) in &breath.puffs {
            let gone = (now - began) as f32;
            let ages = [(gone - takes).max(0.0), gone.clamp(0.02, kind.lasts)];
            if ages[1] - ages[0] < 0.02 {
                continue;
            }
            // Air that left while she walked keeps some of that.
            let at = *at + *goes * (gone.min(takes) + 0.25 * (gone - takes).clamp(0.0, 1.0));
            // Its own number for each breath, so that no light of the last one stays in it.
            let id = who << 20 ^ (began * 10.0) as u64 ^ 1 << 62;
            frame.smoke.push(kind.smoke(id, at, *way, 1.0, 1.0, kind.wind(climate), now, ages));
        }
    }

    /// The smoke of a thing that stands so.
    pub fn smokes(&self, id: u64, mesh: &str, place: &Affine3A, climate: &Climate, frame: &mut Frame) {
        let name = mesh.rsplit(['/', '.']).next().unwrap_or(mesh);
        let Some((kind, at)) = self.things.get(name) else { return };
        let at = place.transform_point3(*at);
        frame.smoke.push(kind.smoke(id | 1 << 61, at, Vec3::Z, 1.0, 1.0, kind.wind(climate), f64::from(frame.seconds), [0.0, kind.lasts]));
    }

    pub fn has_breath(&self) -> bool {
        self.breath.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breath_leaves_each_mouth_and_clears_indoors() {
        let kind = serde_json::from_str(r#"{"thick":10,"wide":[0.01,0.12],"grain":1,"lasts":1.5,"leaves":1,"puffs":[0.6,3]}"#).unwrap();
        let air = Air { breath: Some(kind), ..Air::default() };
        let mut breaths = [Breath::default(), Breath::default()];
        let mut frame = Frame::default();
        let mut first = None;
        for tick in 0..=40 {
            frame.seconds = (tick % 4) as f32 * 0.1;
            frame.smoke.clear();
            for (index, breath) in breaths.iter_mut().enumerate() {
                let mouth = (tick < 6).then_some((Vec3::X * index as f32, Vec3::Y));
                air.breathe_for(index as u64, breath, mouth, &Climate::default(), Some(0.1), &mut frame);
            }
            if tick == 2 {
                first = Some(frame.smoke[0].id);
            }
            if tick == 5 {
                assert_eq!(first, Some(frame.smoke[0].id), "a waiting loop keeps the same breath");
                assert_eq!(frame.smoke.len(), 2);
                assert_ne!(frame.smoke[0].id, frame.smoke[1].id);
                for (index, it) in frame.smoke.iter().enumerate() {
                    let Billow::Plume(balls) = &it.billow else { panic!("no plume") };
                    assert_eq!(balls[0].at, Vec3::X * index as f32);
                    assert!(balls.last().unwrap().at.y > 0.0);
                }
            }
            if tick == 9 {
                assert_eq!(frame.smoke.len(), 2, "both puffs linger after the mouths leave");
            }
        }
        assert!(frame.smoke.is_empty());

        let back = Vec3::new(4.0, 3.0, 1.5);
        for _ in 0..5 {
            frame.smoke.clear();
            air.breathe_for(0, &mut breaths[0], Some((back, Vec3::Y)), &Climate::default(), Some(0.1), &mut frame);
        }
        let Billow::Plume(balls) = &frame.smoke[0].billow else { panic!("no plume") };
        assert_eq!(balls[0].at, back, "a missing mouth has no speed when it returns");
    }
}
