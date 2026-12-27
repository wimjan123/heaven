//! The materials of a place, straight from materials.json in BuildData.
//!
//! A surface gets the names that tools/editor/location_assets.py gives it in Unreal, `Tile` and `ColorA` and so on. From there
//! the rules in engine/translate.json fill a look, the same ones that serve what did come out of Unreal.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use heaven_asset::raw;
use serde_json::{Map, Value, json};

use crate::location::{self, Location};

/// Every materials.json that was read so far.
pub struct Surfaces {
    data: PathBuf,
    places: HashMap<String, Option<Wardrobe>>,
    cities: HashMap<String, Option<Palette>>,
    files: location::Files,
    /// The folders in which a name alone is looked for first, such as those of the place that is on.
    pub near: Vec<String>,
}

/// What the things of one place can wear.
struct Wardrobe {
    /// The place that has the materials and maps that are not its own.
    from: String,
    /// materials.json of that place, with the maps of both.
    look: Value,
    surfaces: Map<String, Value>,
    /// Colours of the city that one sees from there, which `street` in materials.json names. It is not a location of this kind.
    street: Map<String, Value>,
    /// The place that keeps each map, for the ones that are not of `from`.
    maps: HashMap<String, String>,
}

/// What the streets, the venues and the shops of a city can wear. Each surface is a colour with roughness, metal and glow, on one
/// of a few families that bring the pictures. Whoever builds the city in Unreal makes the same there.
struct Palette {
    street: String,
    /// The place whose families of surfaces it uses, with their pictures: its own, or those of the city that it names in `wears`.
    home: String,
    family: HashMap<String, String>,
    colors: Map<String, Value>,
    clear: Value,
    /// Families that are one large picture.
    sheets: Vec<String>,
    /// Finishes that only the shops have, with their family first, and pages that are a picture of their own.
    shops: Map<String, Value>,
    prints: Vec<String>,
}

fn list(from: &Value) -> Vec<f64> {
    from.as_array().into_iter().flatten().filter_map(Value::as_f64).collect()
}

fn number(from: &Value, name: &str) -> Result<f64> {
    from[name].as_f64().with_context(|| format!("it needs a number for {name}"))
}

fn numbers<const N: usize>(from: &Value, name: &str) -> Result<[f64; N]> {
    list(&from[name]).get(..N).and_then(|it| it.try_into().ok()).with_context(|| format!("it needs {N} numbers for {name}"))
}

fn text<'a>(from: &'a Value, name: &str) -> Result<&'a str> {
    from[name].as_str().with_context(|| format!("it needs a {name}"))
}

/// How much a mirror gives back of what comes in straight.
fn facing(entry: &Value) -> Result<f64> {
    let ior = number(entry, "ior")?;
    Ok(((ior - 1.0) / (ior + 1.0)).powi(2))
}

impl Palette {
    /// The city that `place` belongs to: its streets, or its venues.
    fn read(data: &Path, place: &str) -> Option<Result<Self>> {
        let folders = std::fs::read_dir(data).ok()?.flatten().filter_map(|it| it.file_name().to_str().map(str::to_owned));
        let (street, city) = folders
            .filter_map(|it| Some((Location::new(data, &it).read("city").ok()?, it)))
            .map(|(city, it)| (it, city))
            .find(|(it, city)| it == place || city["venues"] == place)?;
        Some((|| {
            let here = Location::new(data, &street);
            let book = here.read("shops")?;
            let object = |from: &Value| from.as_object().cloned().unwrap_or_default();
            let shops = if street == place { Map::new() } else { object(&book["surfaces"]).into_iter().chain(object(&book["ingredients"])).collect() };
            let words = |from: &Value| from.as_array().into_iter().flatten().filter_map(|it| Some(it.as_str()?.to_owned())).collect::<Vec<_>>();
            let prints = if street == place { Vec::new() } else { words(&book["prints"]) };
            let family = city["families"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(family, names)| names.as_array().into_iter().flatten().filter_map(|it| Some((it.as_str()?.to_owned(), family.clone()))))
                .collect();
            Ok(Self {
                family,
                colors: if street == place { object(&here.read("materials")?) } else { Map::new() },
                clear: city["clear"].clone(),
                sheets: words(&city["sheets"]),
                shops,
                prints,
                home: city["wears"].as_str().unwrap_or(&street).to_owned(),
                street,
            })
        })())
    }

    fn dress(&self, place: &str, key: &str) -> Option<Result<raw::Material>> {
        let made = |home: &str, family: &str, color: Option<&Value>, rest: [&Value; 3]| -> Result<raw::Material> {
            let mut scalars = BTreeMap::new();
            for (name, it) in ["Roughness", "Metal", "Glow"].into_iter().zip(rest) {
                scalars.insert(name.to_owned(), it.as_f64().with_context(|| format!("it needs a number for {name}"))? as f32);
            }
            scalars.extend(self.clear[key].as_f64().filter(|_| family == "Glass").map(|it| ("Opacity".to_owned(), it as f32)));
            // A family that is one picture has no colour of its own.
            let sheet = self.sheets.iter().chain(&self.prints).any(|it| it == family);
            // The pictures of each family, in the folder of the city that has them.
            let pictures = match family {
                _ if sheet => vec![("Sheet", family.to_owned())],
                "Solid" | "Glass" => Vec::new(),
                "Petals" => vec![("Color", "Petals_diff".to_owned())],
                "Canal" => vec![("Normal", "Water_N".to_owned())],
                _ => [("Color", "diff"), ("Rough", "rough"), ("Normal", "N")].map(|(slot, kind)| (slot, format!("{family}_{kind}"))).to_vec(),
            };
            let color = color.filter(|_| !sheet).map(|it| <[f64; 3]>::try_from(list(it)).ok().context("a colour has three numbers")).transpose()?;
            Ok(raw::Material {
                parents: vec![format!("/City/M_{}", if sheet { "Sheet" } else { family })],
                textures: pictures.into_iter().map(|(slot, it)| (slot.to_owned(), format!("/Game/{home}/Textures/{it}"))).collect(),
                blend: if family == "Glass" { "Translucent" } else { "Opaque" }.into(),
                two_sided: matches!(family, "Glass" | "Petals"),
                scalars,
                vectors: color.map(|[r, g, b]| ("Tint".to_owned(), [r as f32, g as f32, b as f32, 1.0])).into_iter().collect(),
                ..Default::default()
            })
        };
        if self.prints.iter().any(|it| it == key) {
            return Some(made(place, key, None, [&json!(0.81), &json!(0), &json!(0)]));
        }
        if let Some(entry) = self.shops.get(key) {
            return Some(made(&self.home, entry[0].as_str().unwrap_or("Solid"), Some(&entry[1]), [&entry[2], &entry[3], &json!(0)]));
        }
        let entry = self.colors.get(key)?;
        Some(made(&self.home, self.family.get(key).map_or("Solid", String::as_str), Some(&entry[0]), [&entry[1], &entry[2], &entry[3]]))
    }
}

impl Wardrobe {
    fn read(place: &Location) -> Result<Self> {
        let own = place.read("materials")?;
        let from = own["from"].as_str().unwrap_or(&place.name).to_owned();
        let mut look = if from == place.name { own.clone() } else { place.beside(&from).read("materials")? };
        let mut surfaces = look["surfaces"].as_object().cloned().unwrap_or_default();
        let mut maps = HashMap::new();
        let mut keep = |name: &str, from: &Value, look: &mut Value| {
            for (map, about) in from["maps"].as_object().into_iter().flatten() {
                maps.insert(map.clone(), name.to_owned());
                look["maps"][map] = about.clone();
            }
        };
        for shared in own["with"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let shelf = place.beside(shared).read("materials")?;
            surfaces.extend(shelf["surfaces"].as_object().cloned().unwrap_or_default());
            keep(shared, &shelf, &mut look);
        }
        if from != place.name {
            keep(&place.name, &own, &mut look);
        }
        surfaces.extend(own["surfaces"].as_object().cloned().unwrap_or_default());
        let street = look["street"].as_str().and_then(|it| place.beside(it).read("materials").ok()).and_then(|it| it.as_object().cloned()).unwrap_or_default();
        Ok(Self { from, look, surfaces, street, maps })
    }

    fn entry(&self, key: &str) -> Option<Value> {
        let Some(entry) = self.surfaces.get(key) else {
            // The distant city borrows the colours of the street: a colour, roughness, metal and glow.
            let borrowed = self.street.get(key)?;
            return Some(
                json!({"parent": "Solid", "color": borrowed[0], "roughness": borrowed[1], "metallic": borrowed[2], "glow": [borrowed[3], borrowed[3]]}),
            );
        };
        let Some(like) = entry["like"].as_str() else { return Some(entry.clone()) };
        let mut whole = self.surfaces.get(like)?.as_object()?.clone();
        whole.extend(entry.as_object()?.clone());
        Some(whole.into())
    }

    /// The same sums as `values` in tools/editor/location_assets.py, with what its graphs have as their own numbers.
    fn dress(&self, entry: &Value) -> Result<raw::Material> {
        let parent = text(entry, "parent")?;
        let map = |name: &str| &self.look["maps"][name];
        let fine = map("Noise_N")["slope"].as_f64().unwrap_or(0.5);
        let mut scalars: BTreeMap<&str, f64> = BTreeMap::new();
        let mut vectors: BTreeMap<&str, [f64; 3]> = BTreeMap::new();
        let mut textures: BTreeMap<&str, String> = BTreeMap::new();
        let mut scan = || -> Result<String> {
            let scan = text(entry, "scan")?.to_owned();
            for (name, kind) in [("Color", "D"), ("Rough", "R"), ("Normal", "N")] {
                textures.insert(name, format!("{scan}_{kind}"));
            }
            Ok(format!("{scan}_N"))
        };
        match parent {
            "Masonry" => {
                let k = &self.look["masonry"];
                let normal = scan()?;
                // Height scans store their gradient over a reference. The paving scan is a finished normal map.
                let depth = match map(&normal)["slope"].as_f64() {
                    Some(slope) => number(entry, "depth")? / number(entry, "tile")? * slope,
                    None => 1.0,
                };
                let [scale, distance, strength] = numbers(k, "grain")?;
                let [across, down] = numbers(map("Weather"), "metres")?;
                let grime = list(&k["grime"][0]);
                let level = entry["floor"].as_bool().unwrap_or(false) || entry["floor"].as_f64().is_some_and(|it| it != 0.0);
                scalars = BTreeMap::from([
                    ("Tile", number(entry, "tile")?),
                    ("Relief", number(k, "strength")? * depth),
                    ("WeatherAcross", across),
                    ("WeatherDown", if level { down * grime[1] / grime[0] } else { down }),
                    ("DeckHeight", entry["damp"].as_f64().unwrap_or(0.0) * 100.0),
                    ("GrainScale", scale),
                    ("Grain", distance * scale * strength * fine),
                ]);
                vectors.insert("Tint", numbers(entry, "tint")?);
            }
            "Scan" => {
                let normal = scan()?;
                let [low, high] = numbers(entry, "roughness")?;
                scalars = BTreeMap::from([
                    ("Tile", number(entry, "tile")?),
                    ("Relief", number(entry, "strength")? * number(entry, "depth")? / number(entry, "tile")? * number(map(&normal), "slope")?),
                    ("RoughA", low),
                    ("RoughB", high),
                ]);
                vectors.insert("Tint", numbers(entry, "tint")?);
            }
            "Paving" => {
                scan()?;
            }
            "Finish" | "Inlay" => {
                let ([low, high], [smooth, rough]) = (numbers(entry, "ramp")?, numbers(entry, "roughness")?);
                let [from, until] = numbers(entry, "roughRamp").unwrap_or([low, high]);
                let [dark, light] = numbers(entry, "speck").unwrap_or([1.0, 1.0]);
                scalars = BTreeMap::from([
                    ("Scale", number(entry, "scale")?),
                    ("RampLow", low),
                    ("RampHigh", high),
                    ("RoughLow", from),
                    ("RoughHigh", until),
                    ("RoughA", smooth),
                    ("RoughB", rough),
                    ("SpeckA", dark),
                    ("SpeckB", light),
                    ("Metallic", number(entry, "metallic")?),
                ]);
                if let Ok([scale, distance, strength]) = numbers(entry, "grain") {
                    scalars.extend([("GrainScale", scale), ("Grain", scale * distance * strength * fine)]);
                }
            }
            "Wood" => {
                let scale = list(&entry["scale"]);
                let ([low, high], [smooth, rough]) = (numbers(entry, "ramp")?, numbers(entry, "roughness")?);
                scalars = BTreeMap::from([
                    ("Across", scale.iter().copied().fold(0.0, f64::max)),
                    ("Along", scale.iter().copied().fold(f64::MAX, f64::min)),
                    ("RampLow", low),
                    ("RampHigh", high),
                    ("RoughA", smooth),
                    ("RoughB", rough),
                ]);
            }
            "Cloth" | "Woven" => {
                let ([scale, distance], [r, g, b, much]) = (numbers(entry, "weave")?, numbers(entry, "fuzz")?);
                scalars = BTreeMap::from([
                    ("Roughness", number(entry, "roughness")?),
                    ("FuzzAmount", much),
                    ("WeaveScale", scale),
                    ("Weave", scale * distance * 0.5 * fine),
                ]);
                vectors.insert("Fuzz", [r, g, b]);
                if parent == "Cloth" {
                    let [low, high] = numbers(entry, "ramp")?;
                    scalars.extend([("Scale", number(entry, "scale")?), ("RampLow", low), ("RampHigh", high)]);
                } else {
                    scalars.insert("Repeat", number(entry, "repeat")?);
                    textures.insert("Sheet", text(entry, "sheet")?.into());
                }
            }
            "Pane" => {
                let ([across, along], [low, high], [_, bright]) = (numbers(entry, "scale")?, numbers(entry, "ramp")?, numbers(entry, "glow")?);
                let [every, walkers] = numbers(entry, "walkers").unwrap_or([30.0, 0.0]);
                scalars = BTreeMap::from([
                    ("Across", across),
                    ("Along", along),
                    ("RampLow", low),
                    ("RampHigh", high),
                    ("Roughness", number(entry, "roughness")?),
                    ("GlowBright", bright),
                    ("Every", every),
                    ("Walkers", walkers),
                ]);
                vectors.insert("Tint", numbers(entry, "tint").unwrap_or([0.004, 0.005, 0.007]));
            }
            "Pool" => {
                scalars = BTreeMap::from([("Roughness", number(entry, "roughness")?), ("Specular", facing(entry)? / 0.08)]);
                vectors.insert("Tint", numbers(entry, "color")?);
            }
            "Clear" => {
                scalars = BTreeMap::from([("Roughness", number(entry, "roughness")?), ("Specular", 1.0), ("Facing", facing(entry)?)]);
                vectors.insert("Tint", numbers(entry, "color")?);
            }
            "Lead" | "Solid" | "Print" => {
                let [dim, bright] = numbers(entry, "glow")?;
                scalars = BTreeMap::from([
                    ("Roughness", number(entry, "roughness")?),
                    ("Metallic", number(entry, "metallic")?),
                    ("GlowDim", dim),
                    ("GlowBright", bright),
                ]);
                match parent {
                    "Lead" => drop(scalars.insert("SmallCells", f64::from(entry["cells"].as_f64().unwrap_or(1.0) > 1.0))),
                    "Print" => drop(textures.insert("Sheet", text(entry, "sheet")?.into())),
                    _ => drop(vectors.insert("Tint", numbers(entry, "color")?)),
                }
            }
            other => bail!("nobody knows the parent {other}. tools/editor/location_assets.py has the ones there are"),
        }
        if ["Finish", "Inlay", "Wood", "Cloth", "Pane", "Lead"].contains(&parent) {
            for (name, index) in [("ColorA", 0), ("ColorB", 1)] {
                vectors.insert(name, list(&entry["color"][index]).try_into().ok().context("it needs two colours")?);
            }
        }
        Ok(raw::Material {
            parents: vec![format!("/Game/{}/Materials/M_{parent}", self.from)],
            blend: if parent == "Clear" { "Translucent" } else { "Opaque" }.into(),
            two_sided: parent == "Clear",
            scalars: scalars.into_iter().map(|(name, it)| (name.to_owned(), it as f32)).collect(),
            vectors: vectors.into_iter().map(|(name, [r, g, b])| (name.to_owned(), [r as f32, g as f32, b as f32, 1.0])).collect(),
            textures: textures
                .into_iter()
                .map(|(name, it)| (name.to_owned(), format!("/Game/{}/Textures/{it}", self.maps.get(&it).unwrap_or(&self.from))))
                .collect(),
            ..Default::default()
        })
    }
}

impl Surfaces {
    /// `data` is the folder BuildData.
    pub fn new(data: &Path) -> Self {
        Self { data: data.into(), places: HashMap::new(), cities: HashMap::new(), files: Vec::new(), near: Vec::new() }
    }

    /// Forget everything when one of the files changed. True when it did.
    pub fn refresh(&mut self) -> bool {
        let stale = location::changed(&self.files);
        if stale {
            self.places.clear();
            self.cities.clear();
            self.files.clear();
        }
        stale
    }

    fn city(&mut self, place: &str, key: &str, name: &str) -> Option<Result<raw::Material>> {
        if !self.cities.contains_key(place) {
            let palette = match Palette::read(&self.data, place) {
                Some(Err(error)) => {
                    // Nobody knows which street it belongs to, so whoever repairs any of them is heard.
                    for city in heaven_asset::live::folder(&self.data).into_iter().filter(|it| it.join("city.json").exists()) {
                        self.files.extend(
                            ["materials", "shops", "city"]
                                .into_iter()
                                .flat_map(|file| Location::new(&self.data, &city.file_name().unwrap_or_default().to_string_lossy()).files_of(file)),
                        );
                    }
                    return Some(Err(error.context(format!("the materials of {place}"))));
                }
                other => other.and_then(Result::ok),
            };
            if let Some(it) = &palette {
                let here = Location::new(&self.data, &it.street);
                self.files.extend(["materials", "shops", "city"].into_iter().flat_map(|file| here.files_of(file)));
            }
            self.cities.insert(place.into(), palette);
        }
        let made = self.cities.get(place)?.as_ref()?.dress(place, key)?;
        Some(made.map(|it| raw::Material { source: name.into(), ..it }).with_context(|| format!("{key} of {place}")))
    }

    /// A surface by its name alone, as the parts of a prop have it: from the first folder of BuildData that knows it. A name that ends in
    /// a colour, such as `InspectEFECE4`, is that colour.
    fn anywhere(&mut self, name: &str) -> Option<Result<raw::Material>> {
        let all = heaven_asset::live::folder(&self.data).into_iter().filter_map(|it| Some(it.file_name()?.to_string_lossy().into_owned()));
        for folder in self.near.iter().cloned().chain(all).collect::<Vec<_>>() {
            let here = Location::new(&self.data, &folder);
            let known = here.read("materials").is_ok_and(|it| it["surfaces"].get(name).is_some());
            if known {
                return Some(self.find(&format!("/Game/{}/Materials/MI_{name}", here.name))?.map(|it| raw::Material { source: name.into(), ..it }));
            }
        }
        let code = name.len().checked_sub(6).and_then(|at| name.get(at..)).and_then(|it| u32::from_str_radix(it, 16).ok())?;
        let light = |shift: u32| {
            let it = ((code >> shift) & 255) as f32 / 255.0;
            if it <= 0.040_45 { it / 12.92 } else { ((it + 0.055) / 1.055).powf(2.4) }
        };
        Some(Ok(raw::Material {
            source: name.into(),
            parents: vec!["/Game/Any/Materials/M_Solid".into()],
            vectors: BTreeMap::from([("Tint".into(), [light(16), light(8), light(0), 1.0])]),
            scalars: BTreeMap::from([("Roughness".into(), 0.45), ("Metallic".into(), 0.0)]),
            ..Default::default()
        }))
    }

    /// A material such as `/Game/Cellar/Materials/MI_Block`, or only `Block`. None when BuildData does not know it.
    pub fn find(&mut self, name: &str) -> Option<Result<raw::Material>> {
        if !name.contains('/') {
            return self.anywhere(name);
        }
        let (place, key) = name.strip_prefix("/Game/")?.split_once("/Materials/")?;
        let key = key.strip_prefix("MI_").unwrap_or(key);
        if !self.places.contains_key(place) {
            let here = Location::new(&self.data, place);
            let wardrobe = here.read("materials").is_ok_and(|it| it["surfaces"].is_object()).then(|| Wardrobe::read(&here));
            self.files.extend(here.files_of("materials"));
            self.places.insert(
                place.into(),
                match wardrobe {
                    Some(Err(error)) => return Some(Err(error.context(format!("the materials of {place}")))),
                    other => other.and_then(Result::ok),
                },
            );
        }
        let Some(wardrobe) = self.places.get(place)?.as_ref() else { return self.city(place, key, name) };
        let entry = wardrobe.entry(key)?;
        Some(wardrobe.dress(&entry).map(|it| raw::Material { source: name.into(), ..it }).with_context(|| format!("{key} of {place}")))
    }
}
