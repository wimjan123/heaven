//! The places of the game: their named spots, how their maps lie against each other, and where somebody goes on in another one.
//! tools/story/places.py says the same for Unreal, and checks the files.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use glam::{Vec2, Vec3, vec2};
use heaven_asset::trail;
use serde_json::Value;

/// Metres around a spot without a size, up from its ground, and before a way at which the next map loads.
const RADIUS: f32 = 1.0;
const HIGH: f32 = 2.2;
const AHEAD: f32 = 15.0;

/// Where something stands and how far it is turned to the left, in radians. Not turned it looks along +Y.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lies {
    pub at: Vec3,
    pub yaw: f32,
}

impl Lies {
    pub fn new(at: Vec3, yaw: f32) -> Self {
        Self { at, yaw }
    }

    pub fn point(&self, at: Vec3) -> Vec3 {
        self.at + turned(at, self.yaw)
    }

    /// This, when it stands in something that lies like `other`.
    pub fn within(&self, other: &Self) -> Self {
        Self { at: other.point(self.at), yaw: self.yaw + other.yaw }
    }

    pub fn undone(&self) -> Self {
        Self { at: turned(-self.at, -self.yaw), yaw: -self.yaw }
    }

    /// A point of the world as this sees it.
    pub fn against(&self, at: Vec3) -> Vec3 {
        turned(at - self.at, -self.yaw)
    }

    /// Where it looks.
    pub fn ahead(&self) -> Vec3 {
        ahead(self.yaw)
    }
}

/// The way that somebody looks who is turned this far to the left.
pub fn ahead(yaw: f32) -> Vec3 {
    Vec3::new(-yaw.sin(), yaw.cos(), 0.0)
}

fn turned(at: Vec3, yaw: f32) -> Vec3 {
    vec2(at.x, at.y).rotate(Vec2::from_angle(yaw)).extend(at.z)
}

/// A bearing in degrees runs clockwise from +Y.
pub fn bearing(degrees: f32) -> f32 {
    -degrees.to_radians()
}

/// A named spot of a place. A circle, or a box when it has a size.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub lies: Lies,
    /// Somebody who stands here looks along it.
    pub turned: bool,
    /// Half the size of a box: across and ahead.
    pub half: Vec2,
    pub high: f32,
    pub radius: f32,
}

impl Spot {
    /// Whether somebody with his feet here is on it.
    pub fn holds(&self, feet: Vec3) -> bool {
        let own = self.lies.against(feet);
        // A step up or down inside the spot still counts.
        (-0.5..=self.high).contains(&own.z)
            && if self.radius > 0.0 { vec2(own.x, own.y).length() <= self.radius } else { own.x.abs() <= self.half.x && own.y.abs() <= self.half.y }
    }

    /// Metres from its middle to its edge at most.
    pub fn reach(&self) -> f32 {
        self.radius.max(self.half.max_element())
    }
}

/// Where the player goes on in another map.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub at: String,
    pub to: String,
    pub ahead: f32,
}

/// A piece of a map that stands elsewhere than where the map has it, such as a door that is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub piece: String,
    pub at: Vec3,
    pub by: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct Home {
    /// Such as `/Game/Venues/Harbour`.
    pub map: String,
    pub spots: BTreeMap<String, Spot>,
    pub ways: Vec<Way>,
    pub moved: Vec<Moved>,
    /// Where the scenes of this place have their own middle.
    pub mark: Lies,
    /// What it is made of underfoot, as in BuildData/Acoustics.
    pub floor: String,
    /// What stands here and may stand in another map too.
    pieces: BTreeMap<String, Lies>,
    /// Boxes of a technical place that has no map.
    pub boxes: Vec<Block>,
}

/// A solid box of a technical place, by its middle and its whole size.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// It moves by this name.
    pub piece: String,
    pub at: Vec3,
    pub size: Vec3,
    pub lies: Lies,
}

/// All places by name.
#[derive(Clone, Debug, Default)]
pub struct Atlas {
    pub places: BTreeMap<String, Home>,
}

fn json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&trail::read(path).with_context(|| path.display().to_string())?).with_context(|| path.display().to_string())
}

/// Metres that no place is large. A number beyond this is a slip of the hand, and a way to there would take all memory.
const FAR: f64 = 1e5;

/// The first number in it that lies beyond every place.
fn beyond(from: &Value) -> Option<f64> {
    match from {
        Value::Number(it) => it.as_f64().filter(|it| it.abs() > FAR),
        Value::Array(all) => all.iter().find_map(beyond),
        Value::Object(all) => all.values().find_map(beyond),
        _ => None,
    }
}

fn vector(from: &Value) -> Option<Vec3> {
    let it: Vec<f32> = from.as_array()?.iter().filter_map(|it| Some(it.as_f64()? as f32)).collect();
    Some(Vec3::new(*it.first()?, *it.get(1)?, it.get(2).copied().unwrap_or(0.0)))
}

fn number(from: &Value) -> Option<f32> {
    from.as_f64().map(|it| it as f32)
}

fn names(folder: &Path) -> impl Iterator<Item = PathBuf> {
    heaven_asset::live::folder(folder).into_iter()
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl Atlas {
    /// `data` is the folder BuildData.
    pub fn open(data: &Path) -> Result<Self> {
        let mut known: BTreeSet<String> = names(data).filter(|it| trail::exists(it.join("export.json"))).map(|it| stem(&it)).collect();
        known.extend(names(&data.join("Places")).filter(|it| it.extension().is_some_and(|it| it == "json")).map(|it| stem(&it)));
        let places = known.into_iter().map(|name| Ok((name.clone(), home(data, &name)?))).collect::<Result<_>>()?;
        Ok(Self { places })
    }

    /// Only this place, for whoever needs nothing of the others.
    pub fn only(data: &Path, name: &str) -> Result<Self> {
        let known = [format!("Places/{name}.json"), format!("{name}/export.json")];
        if !known.iter().any(|it| trail::exists(data.join(it))) {
            bail!("there is no place {name}. BuildData/{} or BuildData/{} says that it is one", known[0], known[1]);
        }
        Ok(Self { places: BTreeMap::from([(name.into(), home(data, name)?)]) })
    }

    pub fn find(&self, place: &str) -> Option<&Home> {
        self.places.get(place)
    }

    /// Where the map of another place lies in this one, by the pieces that both have. Goes through places in between.
    pub fn across(&self, here: &str, there: &str) -> Option<Lies> {
        if self.find(here)?.map == self.find(there)?.map {
            return Some(Lies::default());
        }
        let mut reached = BTreeMap::from([(here, Lies::default())]);
        let mut waiting = VecDeque::from([here]);
        while let Some(at) = waiting.pop_front() {
            if at == there {
                return reached.get(at).copied();
            }
            let mine = &self.find(at)?.pieces;
            for (name, other) in &self.places {
                if reached.contains_key(name.as_str()) {
                    continue;
                }
                let Some((piece, own)) = mine.iter().find(|(piece, _)| other.pieces.contains_key(*piece)) else { continue };
                // A point of that map: first back to the piece, then to where the piece stands here, then to where this began.
                reached.insert(name, other.pieces[piece].undone().within(own).within(&reached[at]));
                waiting.push_back(name);
            }
        }
        None
    }

    /// A spot on the axes of the map of `place`. `Other/spot` is one of another place.
    pub fn spot(&self, place: &str, name: &str) -> Option<Spot> {
        let (other, own) = name.split_once('/').map_or((place, name), |(other, own)| (other, own));
        let mut found = self.find(other)?.spots.get(own)?.clone();
        if other != place {
            found.lies = found.lies.within(&self.across(place, other)?);
        }
        Some(found)
    }
}

fn home(data: &Path, name: &str) -> Result<Home> {
    let own = data.join(format!("Places/{name}.json"));
    let about = if trail::exists(&own) { json(&own)? } else { Value::Null };
    let folder = data.join(name);
    let plan =
        ["export.json", "montage.json"].iter().map(|it| folder.join(it)).find(|it| trail::exists(it)).map(|it| json(&it)).transpose()?.unwrap_or_default();
    if let Some(number) = beyond(&about).or_else(|| beyond(&plan)) {
        bail!("{name} says {number} somewhere, and no place is that large");
    }
    let mut out = Home { map: about["map"].as_str().map_or_else(|| format!("/Game/{name}/{name}"), str::to_owned), ..Home::default() };
    out.floor =
        json(&data.join(format!("Acoustics/{name}.json"))).ok().and_then(|it| it["floor"].as_str().map(str::to_owned)).unwrap_or_else(|| "Stone".into());
    let lies = |it: &Value| Some(Lies::new(vector(&it["at"])?, number(&it["yaw"]).unwrap_or(0.0).to_radians()));
    // A location is a piece itself. A piece that stands here twice does not say which of the two is meant.
    out.pieces.insert(name.into(), Lies::default());
    let shared = |from: &Value| from["joined"].as_object().into_iter().flatten().map(|(piece, it)| (piece.clone(), it.clone())).collect::<BTreeMap<_, _>>();
    let mut joined = shared(&plan);
    joined.extend(shared(&about));
    for (piece, it) in &joined {
        let once = it.as_array().map_or(Some(it), |all| (all.len() == 1).then(|| &all[0]));
        if let Some(lies) = once.and_then(lies) {
            out.pieces.insert(piece.clone(), lies);
        }
    }
    for (spot, it) in about["spots"].as_object().into_iter().flatten() {
        let Some(at) = vector(&it["at"]) else { continue };
        let size = vector(&it["size"]);
        out.spots.insert(
            spot.clone(),
            Spot {
                lies: Lies::new(at, bearing(number(&it["bearing"]).unwrap_or(0.0))),
                turned: !it["bearing"].is_null(),
                half: size.map_or(Vec2::ZERO, |it| vec2(it.x, it.y) / 2.0),
                high: size.map_or(HIGH, |it| it.z),
                radius: if size.is_some() { 0.0 } else { number(&it["radius"]).unwrap_or(RADIUS) },
            },
        );
    }
    let text = |it: &Value| it.as_str().unwrap_or_default().to_owned();
    out.ways = about["ways"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|it| Way { at: text(&it["at"]), to: text(&it["to"]), ahead: number(&it["ahead"]).unwrap_or(AHEAD) })
        .collect();
    let mark = Lies::new(vector(&about["mark"]["at"]).unwrap_or_default(), bearing(number(&about["mark"]["bearing"]).unwrap_or(0.0)));
    out.mark = mark;
    for (piece, it) in about["props"].as_object().into_iter().flatten() {
        if let (Some(at), Some(by)) = (vector(&it["at"]), vector(&it["stands"])) {
            out.moved.push(Moved { piece: piece.clone(), at: mark.point(at), by: turned(by, mark.yaw) });
        }
    }
    let blocks = |from: &Value, lies: Lies| {
        from["boxes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|it| Some(Block { piece: text(&it["piece"]), at: vector(&it["at"])?, size: vector(&it["size"])?, lies }))
            .collect::<Vec<_>>()
    };
    out.boxes = blocks(&about, Lies::default());
    if !out.boxes.is_empty() {
        for (piece, it) in &joined {
            let file = data.join(format!("Pieces/{piece}.json"));
            if let Some(lies) = lies(it).filter(|_| trail::exists(&file)) {
                out.boxes.extend(blocks(&json(&file)?, lies));
            }
        }
    }
    Ok(out)
}
