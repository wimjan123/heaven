//! The light of a moment: which lamps burn and which surfaces glow. A place names its moods in its montage.json, and a scene says
//! which one it plays in, or changes it at a line, a choice or a cue.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use heaven_render::{Fog, Frame, Outside};
use serde::Deserialize;
use serde_json::Value;

use crate::climate::Leg;

/// What `moods` in the montage.json of a place says about one of them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct About {
    pub about: String,
    /// How strong each kind of lamp burns. One that is not here burns as usual.
    pub lamps: BTreeMap<String, f32>,
    /// The same for materials that give light, by their name.
    pub glow: BTreeMap<String, f32>,
    /// In stops, instead of that of the place.
    pub exposure: Option<f32>,
    /// Instead of the one under `engine`.
    pub sky: Option<Sky>,
}

/// The open sky over a place, with the light in it and the haze that far things sink into.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sky {
    /// Towards the sun, also when that is below the horizon.
    pub sun: Vec3,
    pub zenith: Vec3,
    pub horizon: Vec3,
    /// The light around the sun.
    #[serde(default)]
    pub glow: Vec3,
    #[serde(default)]
    pub fog: Option<Mist>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mist {
    pub color: Vec3,
    /// How much a metre takes away at `height`, and how fast that gets less for each metre up.
    pub thick: f32,
    pub fall: f32,
    pub height: f32,
    /// Metres before it begins, and the most that it hides.
    pub start: f32,
    pub most: f32,
}

impl Sky {
    fn towards(&self, to: &Self, share: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * share;
        let fog = match (self.fog, to.fog) {
            (Some(a), Some(b)) => Some(Mist {
                color: a.color.lerp(b.color, share),
                thick: mix(a.thick, b.thick),
                fall: mix(a.fall, b.fall),
                height: mix(a.height, b.height),
                start: mix(a.start, b.start),
                most: mix(a.most, b.most),
            }),
            (from, to) => {
                if share < 0.5 {
                    from
                } else {
                    to
                }
            }
        };
        Self {
            sun: self.sun.lerp(to.sun, share),
            zenith: self.zenith.lerp(to.zenith, share),
            horizon: self.horizon.lerp(to.horizon, share),
            glow: self.glow.lerp(to.glow, share),
            fog,
        }
    }

    /// `clouds` says how closed the sky is, and `blown` how far the wind took them.
    pub fn fill(&self, clouds: f32, blown: Vec2, frame: &mut Frame) {
        let sun = self.sun.normalize_or(Vec3::Z);
        // The ones that are lit from below the horizon still have the light, and the ground does not.
        let day = ((sun.z + 0.1) / 0.2).clamp(0.0, 1.0);
        frame.sky = Vec3::ONE;
        frame.dome = None;
        frame.outside = Some(Outside {
            toward: sun,
            light: self.glow * 6.0,
            share: 1.0,
            cover: clouds,
            zenith: self.zenith,
            horizon: self.horizon,
            stars: 0.0,
            moon_way: Vec3::Z,
            moon: 0.0,
            scale: 1.0,
            blown,
            rain: 0.0,
            wet: 0.0,
            pools: 0.0,
            lamps: 1.0,
            windows: 1.0,
            stops: 0.0,
            filter: 1.0,
            day,
            patience: 48.0,
        });
        frame.fog = self.fog.map(|it| Fog {
            color: it.color,
            thick: it.thick,
            fall: it.fall,
            height: it.height,
            start: it.start,
            most: it.most,
            dome_horizon: Some([-0.1, 0.065]),
        });
    }
}

/// From one mood to another. Without a name it is the usual light.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mood {
    pub from: String,
    pub to: String,
    /// How much of the way is done.
    pub share: f32,
}

impl Mood {
    pub fn of(name: &str) -> Self {
        Self { from: name.into(), to: name.into(), share: 1.0 }
    }

    /// Something that each mood may say a number about, now. `usual` is what counts where one says nothing.
    pub fn mix(&self, all: &BTreeMap<String, f32>, usual: f32) -> f32 {
        let of = |name: &str| all.get(name).copied().unwrap_or(usual);
        let (from, to) = (of(&self.from), of(&self.to));
        from + (to - from) * self.share
    }

    /// The sky of now, where a mood without one has that of the place.
    pub fn sky(&self, all: &BTreeMap<String, Sky>, usual: Option<Sky>) -> Option<Sky> {
        let of = |name: &str| all.get(name).copied().or(usual);
        match (of(&self.from), of(&self.to)) {
            (Some(from), Some(to)) => Some(from.towards(&to, self.share)),
            (from, to) => {
                if self.share < 0.5 {
                    from
                } else {
                    to
                }
            }
        }
    }

    /// The one that counts for what can only be one or the other.
    pub fn nearest(&self) -> &str {
        if self.share < 0.5 { &self.from } else { &self.to }
    }
}

/// `mood` of a scene: a name, or a list of `{"at": moment, "to": name, "over": seconds}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moods(Vec<Change>);

#[derive(Clone, Debug, PartialEq)]
struct Change {
    /// The line, choice or cue it belongs to. Empty is the beginning of the scene.
    beat: String,
    after: f64,
    to: String,
    over: f64,
}

impl Moods {
    pub fn read(montage: &Value) -> Result<Self> {
        let one = |it: &Value| -> Result<Change> {
            let to = it["to"].as_str().context("a `mood` without `to`")?.to_owned();
            let (name, after) = match &it["at"] {
                Value::Array(both) => (both.first().unwrap_or(&Value::Null), both.get(1).and_then(Value::as_f64).unwrap_or(0.0)),
                only => (only, 0.0),
            };
            let (beat, after) = match name {
                Value::String(name) => {
                    ensure!(!name.ends_with("/end"), "`mood` {to} begins at the end of a line. Name the line, choice or cue that comes after it");
                    (name.strip_prefix("line:").or_else(|| name.strip_prefix("choice:")).unwrap_or(name).to_owned(), after)
                }
                other => (String::new(), other.as_f64().unwrap_or(0.0) + after),
            };
            Ok(Change { beat, after, to, over: it["over"].as_f64().unwrap_or(0.0) })
        };
        Ok(Self(match &montage["mood"] {
            Value::Null => Vec::new(),
            Value::String(name) => vec![Change { beat: String::new(), after: 0.0, to: name.clone(), over: 0.0 }],
            Value::Array(all) => all.iter().map(one).collect::<Result<_>>()?,
            other => vec![one(other)?],
        }))
    }

    /// `way` ends with the part that is on now, and `inside` is how many seconds of that are over.
    pub fn at(&self, way: &[Leg], inside: f64) -> Mood {
        // Every change on the way, with the seconds since it began.
        let mut done: Vec<(f64, &Change)> = Vec::new();
        let whole: f64 = way.iter().rev().skip(1).map(|it| it.seconds).sum::<f64>() + inside;
        let mut began = 0.0;
        for (index, leg) in way.iter().enumerate() {
            let here = |it: &&Change| it.beat == leg.name && !leg.name.is_empty() || it.beat.is_empty() && index == 0;
            done.extend(self.0.iter().filter(here).map(|it| (whole - began - it.after, it)).filter(|it| it.0 >= 0.0));
            began += leg.seconds;
        }
        if way.is_empty() {
            done.extend(self.0.iter().filter(|it| it.beat.is_empty()).map(|it| (inside - it.after, it)).filter(|it| it.0 >= 0.0));
        }
        done.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some((since, last)) = done.last() else { return Mood::default() };
        let from = done.iter().rev().nth(1).map_or(&last.to, |it| &it.1.to);
        let t = if last.over > 0.0 { (since / last.over).min(1.0) as f32 } else { 1.0 };
        Mood { from: from.clone(), to: last.to.clone(), share: t * t * (3.0 - 2.0 * t) }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_mood_changes_at_its_moment_and_stays() {
        let moods =
            Moods::read(&json!({"mood": [{"at": 0, "to": "Night"}, {"at": "dark", "to": "Blackout"}, {"at": ["dark", 2], "to": "Dim", "over": 2}]})).unwrap();
        let way = |names: &[&str]| names.iter().map(|it| Leg { name: (*it).into(), seconds: 3.0 }).collect::<Vec<_>>();
        assert_eq!(moods.at(&way(&["talk"]), 1.0), Mood::of("Night"));
        assert_eq!(moods.at(&way(&["talk", "dark"]), 0.5), Mood { from: "Night".into(), to: "Blackout".into(), share: 1.0 });
        let half = moods.at(&way(&["talk", "dark", "after"]), 0.0);
        assert_eq!((half.from.as_str(), half.to.as_str(), half.share), ("Blackout", "Dim", 0.5));
        let lamps = BTreeMap::from([("Blackout".to_owned(), 0.0)]);
        assert_eq!(half.mix(&lamps, 1.0), 0.5, "the one that says nothing burns as usual");
        assert_eq!(Moods::read(&json!({"mood": "Night"})).unwrap().at(&way(&["talk"]), 0.0), Mood::of("Night"));
        assert_eq!(Moods::default().at(&way(&["talk"]), 0.0), Mood::default());
    }
}
