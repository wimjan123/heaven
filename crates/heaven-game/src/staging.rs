//! What the staging of a scene says to a player who walks: what begins it, how he leaves it, where he has to be for a cue, which things
//! he can look at, and where he stands when it begins.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use glam::Vec3;
use heaven_scene::{Atlas, Lies, atlas::bearing};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    companion::Leads,
    guide::Aim,
    scene::{Scene, Step},
};

/// Metres to somebody when a staging does not say how near.
const NEAR: f32 = 2.5;
/// Where he has to be for a cue, and for something to look at, that does not say.
const CUE: f32 = 3.0;
const LOOK: f32 = 1.4;
/// Metres from a spot to the thing that somebody faces on it.
pub(crate) const REACHES: f32 = 0.6;

/// Where the player has to be: near somebody, or on a spot of the place.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Near {
        who: String,
        within: f32,
    },
    /// `within` is how near the middle of the spot he has to come. None is on the spot itself, as large as the place has it.
    At {
        spot: String,
        within: Option<f32>,
    },
}

/// What begins a scene in the world.
#[derive(Clone, Debug, PartialEq)]
pub enum Begins {
    At(String),
    Near { who: String, within: f32 },
    After(String),
    Leaving(String),
}

/// From when on, and how far, the player can walk away from a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Leave {
    /// The lines, choices and cues in which it counts. Empty is always.
    pub during: BTreeSet<String>,
    /// Somebody in the scene, or a spot.
    pub from: String,
    pub beyond: f32,
}

/// What of a vehicle ends a cue.
#[derive(Clone, Debug, PartialEq)]
pub struct GoesOn {
    pub event: String,
    /// The cue ends in no other way. Where it waits for him only says where he has to go.
    pub only: bool,
}

/// Something to look at, where an answer stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub at: Where,
    /// How near he has to be, in metres over the ground.
    pub within: f32,
    /// What he takes in his hands or reads, by its name in BuildData/Inspect. Empty for a thing that he only looks at.
    pub item: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Where {
    /// On the axes of the map of the place.
    Point(Vec3),
    /// A thing of the scene, and how far over it.
    Thing(String, f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Staging {
    /// What she thinks at a cue while he may walk, for whoever does not know where to go.
    pub aims: BTreeMap<String, Aim>,
    pub begins: Option<Begins>,
    pub leave: Vec<Leave>,
    /// Where he has to be for a cue, and after how many seconds it goes on anyway. 0 is never.
    pub waits: BTreeMap<String, (Reach, f32)>,
    /// The cues in which a player who walks sees his own hands do what the staging has them do. True when they are at something that has its
    /// place, so that he does not turn them along with his view.
    pub hands: BTreeMap<String, bool>,
    pub looks: BTreeMap<String, Look>,
    /// What a cue asks of the vehicle, and what ends the cue.
    pub vehicles: BTreeMap<String, (Value, Option<GoesOn>)>,
    /// Where he stands when it begins, on the axes of the map. None when the staging does not say.
    pub player: Option<Lies>,
    /// He is put there, also when he walked in from the same place.
    pub moves: bool,
    /// Who leads him in some of the cues and heeds where he is. None in a scene that does not ask for it.
    pub companion: Option<Leads>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct File {
    starts: Value,
    leave: Vec<Value>,
    cues: BTreeMap<String, Value>,
    lines: BTreeMap<String, Value>,
    looks: BTreeMap<String, Value>,
    props: BTreeMap<String, Value>,
    mark: Option<Value>,
    player: Value,
    companion: Option<Leads>,
}

/// Whether a vehicle has something for him to do in a cue with this under `vehicle`: he drives it, takes steps with it, looks at something
/// from it, or brings it to where the cue goes on. One that only stands there or carries him leaves his hands free.
fn is_busy(asks: &Value) -> bool {
    let has = |name: &str| match &asks[name] {
        Value::Null | Value::Bool(false) => false,
        Value::Array(all) => !all.is_empty(),
        _ => true,
    };
    ["drives", "does", "looks_at", "goes_on"].into_iter().any(has)
}

fn number(from: &Value, otherwise: f32) -> f32 {
    from.as_f64().map_or(otherwise, |it| it as f32)
}

fn text(from: &Value) -> String {
    from.as_str().unwrap_or_default().into()
}

fn vector(from: &Value) -> Option<Vec3> {
    let it: Vec<f32> = from.as_array()?.iter().map(|it| number(it, 0.0)).collect();
    Some(Vec3::new(*it.first()?, *it.get(1)?, it.get(2).copied().unwrap_or(0.0)))
}

fn named(moment: &Value) -> String {
    let name = text(moment.get(0).unwrap_or(moment));
    let name = name.strip_prefix("line:").or_else(|| name.strip_prefix("choice:")).unwrap_or(&name);
    name.strip_suffix("/end").unwrap_or(name).into()
}

fn mark(from: &Value) -> Lies {
    let at = from.as_object().into_iter().flatten().find_map(|(_, it)| vector(it)).unwrap_or_default();
    Lies::new(at, bearing(number(&from["bearing"], 0.0)))
}

/// What she thinks, by the cue or the choice where he may walk: the first thought, the one after a while, and a sound from there.
fn aims(from: &Value, scene: &Scene) -> Result<BTreeMap<String, Aim>> {
    let known = |name: &str| scene.steps.iter().any(|it| it.id() == Some(name));
    let all = from.as_object().into_iter().flatten();
    all.map(|(name, it)| {
        ensure!(known(name), "{} has no {name}", scene.name);
        Ok((name.clone(), Aim { says: text(&it["says"]), again: text(&it["again"]), sound: text(&it["sound"]) }))
    })
    .collect()
}

impl Staging {
    /// Whether his hands are free for this cue. What a vehicle asks of him in the same one has a prompt of its own.
    pub fn frees_hands(&self, cue: &str) -> bool {
        self.vehicles.get(cue).is_none_or(|it| !is_busy(&it.0))
    }

    /// `root` is the checkout. A scene without a staging has nothing to say.
    pub fn open(root: &Path, scene: &Scene, atlas: &Atlas) -> Result<Self> {
        let own = |name: &str| crate::scene::file(root, &scene.name).with_file_name(name);
        let read = |path: &Path| serde_json::from_slice(&heaven_asset::trail::read(path)?).with_context(|| path.display().to_string());
        let (path, thoughts) = (own("montage.json"), own("thoughts.json"));
        let mut made = Self::default();
        if heaven_asset::trail::exists(&path) {
            made = serde_json::from_value(read(&path)?)
                .map_err(Into::into)
                .and_then(|it| Self::read(&it, scene, atlas))
                .with_context(|| path.display().to_string())?;
        }
        if heaven_asset::trail::exists(&thoughts) {
            made.aims = aims(&read(&thoughts)?, scene).with_context(|| thoughts.display().to_string())?;
        }
        Ok(made)
    }

    fn read(file: &File, scene: &Scene, atlas: &Atlas) -> Result<Self> {
        let own = file.mark.as_ref().map(mark).or(atlas.find(&scene.place).map(|it| it.mark)).unwrap_or_default();
        let starts = &file.starts;
        let within = number(&starts["within"], NEAR);
        let begins = starts["at"]
            .as_str()
            .map(|at| Begins::At(at.into()))
            .or_else(|| starts["near"].as_str().map(|who| Begins::Near { who: who.into(), within }))
            .or_else(|| starts["after"].as_str().map(|other| Begins::After(other.into())))
            .or_else(|| starts["leaving"].as_str().map(|other| Begins::Leaving(other.into())));
        let leave = file
            .leave
            .iter()
            .map(|it| Leave {
                during: if it["at"].is_null() { BTreeSet::new() } else { onwards(scene, &named(&it["at"])) },
                from: text(&it["from"]),
                beyond: number(&it["beyond"], 0.0),
            })
            .collect();
        let waits = file
            .cues
            .iter()
            .filter_map(|(name, cue)| {
                let it = cue.get("waits")?;
                let within = it["within"].as_f64().map(|it| it as f32);
                let reach = it["at"].as_str().map_or_else(
                    || Reach::Near { who: text(&it["near"]), within: within.unwrap_or(CUE) },
                    |at| Reach::At { spot: at.into(), within: within.filter(|it| *it > 0.0) },
                );
                Some((name.clone(), (reach, number(&it["most"], 0.0))))
            })
            .collect();
        let hands = file
            .cues
            .iter()
            .chain(&file.lines)
            .filter_map(|(name, cue)| match cue.get("hands")? {
                Value::Bool(true) => Some(Ok((name.clone(), false))),
                Value::Bool(false) => None,
                Value::String(it) if it == "there" => Some(Ok((name.clone(), true))),
                it => Some(Err(anyhow::anyhow!("`hands` of {name} is true or \"there\", and not {it}"))),
            })
            .collect::<Result<_>>()?;
        let rides = file.cues.iter().filter_map(|(name, cue)| {
            let asks = cue.get("vehicle")?;
            let ends = &asks["goes_on"];
            let ends = ends["event"].as_str().map(|event| GoesOn { event: event.into(), only: ends["only"] == true });
            Some((name.clone(), (asks.clone(), ends)))
        });
        let vehicles = rides.collect();
        let mut looks = BTreeMap::new();
        for (name, it) in &file.looks {
            let high = Vec3::Z * number(&it["high"], 0.0);
            let at = match it["at"].as_str() {
                Some(thing) if file.props.contains_key(thing) => Where::Thing(thing.into(), high.z),
                Some(spot) => {
                    let found = atlas
                        .spot(&scene.place, spot)
                        .with_context(|| format!("`looks` puts {name} at {spot}, which is no spot of {} and no prop", scene.place))?;
                    // Such a spot is where somebody stands who uses the thing, and the thing is what he faces there.
                    Where::Point(found.lies.at + if found.turned { found.lies.ahead() * REACHES } else { Vec3::ZERO } + high)
                }
                None => Where::Point(own.point(vector(&it["at"]).with_context(|| format!("`looks` does not say where {name} is"))?) + high),
            };
            looks.insert(name.clone(), Look { at, within: number(&it["within"], LOOK), item: text(&it["item"]) });
        }
        for step in &scene.steps {
            if let Step::Choice { answers, .. } = step {
                for look in answers.iter().filter_map(|it| it.look.as_ref()) {
                    ensure!(looks.contains_key(look), "the text has #look:{look}, and `looks` does not say where that is");
                }
            }
        }
        if let Some(leads) = &file.companion {
            leads.check(scene)?;
        }
        // His eyes are where the staging has them, and he stands under those.
        let place = |it: &Value| -> Option<Lies> {
            let yaw = bearing(number(&it["bearing"], 0.0));
            match it["at"].as_str() {
                Some(spot) => atlas.spot(&scene.place, spot).map(|found| if it["bearing"].is_null() { found.lies } else { Lies::new(found.lies.at, yaw) }),
                // It says where his eyes are, over the mark of the scene, so that also tells on which floor he is.
                None => {
                    let eye = vector(&it["at"])?;
                    let feet = if eye.z == 0.0 { 0.0 } else { eye.z - crate::walker::EYES };
                    Some(Lies::new(own.point(eye.with_z(feet)), own.yaw + yaw))
                }
            }
        };
        Ok(Self {
            aims: BTreeMap::new(),
            begins,
            leave,
            waits,
            hands,
            looks,
            vehicles,
            player: place(&file.player),
            moves: file.player["moved"] == true,
            companion: file.companion.clone(),
        })
    }
}

/// The names of every line, choice and cue that can come from this one on.
fn onwards(scene: &Scene, name: &str) -> BTreeSet<String> {
    let (mut seen, mut waiting) = (BTreeSet::new(), vec![scene.steps.iter().position(|it| it.id() == Some(name))]);
    while let Some(at) = waiting.pop() {
        let Some(at) = at.filter(|at| seen.insert(*at)) else { continue };
        match &scene.steps[at] {
            Step::Line { next, .. } | Step::Cue { next, .. } | Step::Remember { next, .. } | Step::Forget { next, .. } => waiting.push(*next),
            Step::Choice { answers, .. } => waiting.extend(answers.iter().map(|it| it.next)),
            Step::Branch { then, otherwise, .. } => waiting.extend([*then, *otherwise]),
        }
    }
    seen.into_iter().filter_map(|at| scene.steps[at].id().map(str::to_owned)).collect()
}
