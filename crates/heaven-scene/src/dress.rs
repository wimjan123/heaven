//! Who wears what, from `BuildData/Characters` and `BuildData/Wardrobe`. [`Dresser::dress`] gives the same list of parts that
//! the exporter writes for somebody who got dressed in Unreal (tools/characters/dress.py, HeavenDress.cpp), so everything behind
//! it stays as it is.
//!
//! From the export of `BP_<Name>` comes only what MetaHuman Creator made: the face, the hair and lashes that were assembled
//! with it, and their materials. A test holds the rest against that export for everybody. What Unreal does by itself is here
//! too, each with a remark that begins with "Unreal".

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Vec3};
use heaven_asset::raw;
use heaven_bake::{Shoulders, Store, Under, axes};
use serde_json::{Map, Value, json};

use crate::pieces::{self, Piece, Rules, spoken};

/// The material that loose hair begins with.
const HAIR: &str = "/MetaHumanCharacter/Materials/MI_Hair";
/// Thickness of a loose hair at its tip, and the density of its shadow, when nobody says so.
const TIP: f32 = 0.07;
const SHADE: f32 = 0.22;
/// Centimetres. Anything smaller throws no shadow, unless it hangs.
const SMALL: f32 = 6.0;

/// Somebody with everything on.
#[derive(Clone, Debug, Default)]
pub struct Dressed {
    pub about: raw::Person,
    /// Materials that only she has, such as hair with her dye.
    pub made: BTreeMap<String, raw::Material>,
}

/// What somebody wears instead of what BuildData gives her.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wish {
    /// Names of `BuildData/Wardrobe`: her hair, her clothes, her nails.
    pub wardrobe: Option<Vec<String>>,
    /// One name of `BuildData/Wardrobe` for her jewels, or an empty one for none.
    pub accessories: Option<String>,
    /// Another cloth or colour for a part of a piece, such as `wine satin` for `Shirt.cloth`. The words are in
    /// `BuildData/Heaven/wear.json`.
    pub colours: BTreeMap<String, String>,
}

/// The files of BuildData about people.
#[derive(Clone, Debug)]
pub struct Dresser {
    data: PathBuf,
}

/// Everything in the wardrobe of one person, put together as tools/characters/profile.py does.
#[derive(Default)]
struct Outfit {
    profile: Value,
    /// One owner for hair, brows and lashes.
    items: Map<String, Value>,
    /// Jewels, nails and layers of hair.
    parts: Map<String, Value>,
    garments: Vec<Value>,
    /// What she wears of the library, in no order.
    pieces: Vec<Piece>,
    /// The drawing over her skin, and whether the stockings in it are worn.
    ink: Option<(String, bool)>,
    /// What the clothes ask of the body below them.
    under: Value,
    /// Hair that was made for somebody else, by the name of the attachment, and for whom.
    lent: BTreeMap<String, String>,
}

fn text<'a>(from: &'a Value, name: &str) -> Option<&'a str> {
    from[name].as_str()
}

fn number(from: &Value, name: &str) -> Option<f32> {
    from[name].as_f64().map(|it| it as f32)
}

fn vector(from: &Value) -> Option<[f32; 3]> {
    let list = from.as_array()?;
    Some(std::array::from_fn(|at| list.get(at).and_then(Value::as_f64).unwrap_or(0.0) as f32))
}

fn color(from: &Value) -> Option<[f32; 4]> {
    let [r, g, b] = vector(from)?;
    Some([r, g, b, from[3].as_f64().unwrap_or(1.0) as f32])
}

/// A name without a folder lies in `folder`.
fn within(folder: &str, name: &str) -> String {
    if name.starts_with('/') { name.into() } else { format!("{folder}/{name}") }
}

/// The turn of a Rotator of Unreal, in degrees and on Unreal's axes.
fn turned(pitch: f32, yaw: f32, roll: f32) -> [f32; 4] {
    let [(sp, cp), (sy, cy), (sr, cr)] = [pitch, yaw, roll].map(|it| (f64::from(it).to_radians() / 2.0).sin_cos());
    [cr * sp * sy - sr * cp * cy, -cr * sp * cy - sr * cp * sy, cr * cp * sy - sr * sp * cy, cr * cp * cy + sr * sp * sy].map(|it| it as f32)
}

/// Back to the axes and the unit of Unreal.
fn back(place: &Affine3A) -> raw::Place {
    let (scale, turn, at) = place.to_scale_rotation_translation();
    raw::Place { at: axes::way((at / axes::UNIT).into()).into(), turn: axes::turn(turn.into()).into(), scale: scale.into() }
}

/// The joints of a head at rest, and which of them its mesh really has.
struct Head {
    rest: BTreeMap<String, Vec3>,
    whole: BTreeMap<String, Affine3A>,
    kept: BTreeSet<String>,
}

impl Head {
    /// `used` also asks which joints the mesh follows.
    fn read(store: &Store, mesh: &str, used: bool) -> Result<Self> {
        let about: raw::Skin = store.raw(mesh)?.header()?;
        let whole = crate::library::rest(&about.bones);
        let mut kept = BTreeSet::new();
        if used {
            // Of the raw file a packed game has only the header.
            let file = store.mesh(mesh)?;
            let (joints, weights): (&[u16], &[u16]) = (bytemuck::cast_slice(file.bytes("joints")?), bytemuck::cast_slice(file.bytes("weights")?));
            let mut used = vec![false; about.bones.len()];
            joints.iter().zip(weights).filter(|(_, weight)| **weight > 0).for_each(|(joint, _)| used[usize::from(*joint)] = true);
            for (index, _) in used.iter().enumerate().filter(|(_, used)| **used) {
                let mut at = index as i32;
                while let Some(bone) = usize::try_from(at).ok().and_then(|at| about.bones.get(at)).filter(|bone| kept.insert(bone.name.clone())) {
                    at = bone.parent;
                }
            }
        }
        Ok(Self { rest: whole.iter().map(|(name, place)| (name.clone(), place.translation.into())).collect(), whole, kept })
    }

    /// Unreal leaves out the joints that no point of an assembled face follows any more. Something on such a joint follows
    /// the closest one that is left.
    fn follow(&self, joint: &str, at: Vec3) -> Result<&str> {
        if let Some((name, _)) = self.whole.get_key_value(joint).filter(|_| self.kept.contains(joint)) {
            return Ok(name);
        }
        let near = self.rest.iter().filter(|(name, place)| self.kept.contains(*name) && name.starts_with("FACIAL_") && place.length() > axes::UNIT);
        near.min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at))).map(|it| it.0.as_str()).with_context(|| format!("no joint is near {joint}"))
    }
}

impl Dresser {
    pub fn new(data: &Path) -> Self {
        Self { data: data.into() }
    }

    fn file(&self, folder: &str, name: &str) -> PathBuf {
        self.data.join(folder).join(format!("{name}.json"))
    }

    fn read(&self, folder: &str, name: &str) -> Result<Value> {
        ensure!(name.chars().all(|it| it.is_alphanumeric() || it == '_') && !name.is_empty(), "{name} is no name");
        let path = self.file(folder, name);
        serde_json::from_str(&heaven_asset::trail::text(&path).with_context(|| format!("{}", path.display()))?).with_context(|| format!("{}", path.display()))
    }

    /// Whether BuildData knows this person.
    pub fn knows(&self, name: &str) -> bool {
        heaven_asset::trail::exists(self.file("Characters", name))
    }

    /// Every file that decides how somebody looks, to notice a change. A name can be there twice.
    pub fn files(&self, name: &str, wish: &Wish) -> Vec<PathBuf> {
        let mut out = vec![self.file("Characters", name), self.file("Models", name), self.file("Wardrobe", "GroomMotion")];
        let Ok(profile) = self.read("Characters", name) else { return out };
        let worn = wish.wardrobe.clone().unwrap_or_else(|| words(&profile["wardrobe"]));
        out.extend(worn.iter().flat_map(|it| if self.is_piece(it) { self.cut_from(it) } else { vec![self.file("Wardrobe", it)] }));
        if worn.iter().any(|it| self.is_piece(it)) {
            out.push(self.file("Heaven", "wear"));
        }
        out.extend(wish.accessories.as_deref().or(text(&profile, "accessories")).filter(|it| !it.is_empty()).map(|it| self.file("Wardrobe", it)));
        out.extend([("look", "Looks"), ("ink", "Looks"), ("brows", "Brows")].iter().filter_map(|(key, folder)| Some(self.file(folder, text(&profile, key)?))));
        out
    }

    /// What she wears as BuildData has it.
    pub fn usual(&self, name: &str) -> Result<Wish> {
        let profile = self.read("Characters", name)?;
        Ok(Wish {
            wardrobe: Some(words(&profile["wardrobe"])),
            accessories: Some(text(&profile, "accessories").unwrap_or_default().into()),
            colours: colours(&profile),
        })
    }

    /// What outfits of `BuildData/Wardrobe` come down to, such as `["Work/Winter", "RedHat"]`. One with a `wardrobe` in it stands for
    /// everything on that list, in its own colours, and the others are worn themselves.
    pub fn wish(&self, outfits: &[String]) -> Result<Wish> {
        let (mut worn, mut dyes) = (Vec::new(), BTreeMap::new());
        for outfit in outfits {
            let (folder, name) = outfit.rsplit_once('/').map_or(("Wardrobe".into(), outfit.as_str()), |(folder, name)| (format!("Wardrobe/{folder}"), name));
            ensure!(!folder.contains(".."), "{outfit} lies outside BuildData/Wardrobe");
            let about = self.read(&folder, name)?;
            if about["wardrobe"].is_array() {
                worn.extend(words(&about["wardrobe"]));
                dyes.extend(colours(&about));
            } else {
                worn.push(outfit.clone());
            }
        }
        Ok(Wish { wardrobe: Some(worn), accessories: None, colours: dyes })
    }

    /// What the steps of somebody sound like in these outfits, such as `Boot`: `steps` of the last one that says so, or else of her own file.
    pub fn steps(&self, name: &str, outfits: &[String]) -> Option<String> {
        let of = |outfit: &String| {
            let (folder, name) = outfit.rsplit_once('/').map_or(("Wardrobe".into(), outfit.as_str()), |(folder, name)| (format!("Wardrobe/{folder}"), name));
            self.read(&folder, name).ok()?["steps"].as_str().map(str::to_owned)
        };
        outfits.iter().rev().find_map(of).or_else(|| self.read("Characters", name).ok()?["sounds"]["steps"].as_str().map(str::to_owned))
    }

    /// Whether it is a piece of the library, which goes before a garment of the same name.
    fn is_piece(&self, name: &str) -> bool {
        name.chars().all(char::is_alphanumeric) && heaven_asset::trail::exists(self.file("Pieces", name))
    }

    /// Every file that says how a piece is cut.
    fn cut_from(&self, name: &str) -> Vec<PathBuf> {
        let seen = std::cell::RefCell::new(Vec::new());
        let read = |folder: &str, name: &str| {
            let file = self.read(folder, name)?;
            seen.borrow_mut().push(self.file(folder, name));
            Ok(file)
        };
        let _ = pieces::cut(&read, name);
        seen.into_inner()
    }

    fn rules(&self) -> Result<Rules> {
        let mut out = Rules::read(&heaven_asset::trail::text(self.file("Heaven", "wear"))?)?;
        out.drawings = self.data.join("Drawings");
        Ok(out)
    }

    fn piece(&self, rules: &Rules, name: &str) -> Result<Piece> {
        rules.piece(name, &pieces::cut(&|folder, name| self.read(folder, name), name)?)
    }

    /// Which part of the wardrobe the piece occupies, independent of its spoken name.
    pub fn takes(&self, name: &str, place: &str) -> Result<bool> {
        let rules = self.rules()?;
        Ok(rules.takes(&self.piece(&rules, name)?).contains(place))
    }

    /// Every piece of the library.
    pub fn library(&self) -> Vec<String> {
        // A game that runs notices a new one.
        let mut out: Vec<String> = heaven_asset::live::folder(&self.data.join("Pieces"))
            .iter()
            .filter_map(|it| it.file_name()?.to_str()?.strip_suffix(".json").map(str::to_owned))
            .collect();
        out.sort();
        out
    }

    /// What a piece is, for a list: what it is worn as, its parts, and why it does not go with what she wears now.
    pub fn about(&self, now: &Wish, name: &str) -> Result<(String, Vec<String>, Option<String>)> {
        let rules = self.rules()?;
        let piece = self.piece(&rules, name)?;
        let worn = now.wardrobe.iter().flatten().filter(|it| *it != name && self.is_piece(it)).map(|it| self.piece(&rules, it)).collect::<Result<Vec<_>>>()?;
        // What is in the same place comes off by itself.
        let against = worn.iter().filter(|it| rules.takes(it).is_disjoint(&rules.takes(&piece))).find_map(|it| rules.against(&piece, it));
        Ok((rules.word(&piece), piece.parts().map(str::to_lowercase).collect(), against))
    }

    /// Another cloth or colour for something that she wears. `key` is a piece, or one of its parts as `Shirt.buttons`.
    pub fn dye(&self, name: &str, now: &Wish, key: &str, words: &str) -> Result<Wish> {
        let mut out = now.clone();
        let piece = key.split('.').next().unwrap_or_default();
        let worn = now.wardrobe.clone().or(self.usual(name)?.wardrobe).unwrap_or_default();
        ensure!(worn.iter().any(|it| it == piece), "{name} does not wear {piece}");
        ensure!(self.is_piece(piece), "{piece} is no piece of the library, so its colours are part of it");
        out.colours.insert(key.into(), words.into());
        let rules = self.rules()?;
        self.piece(&rules, piece)?.dyed(&out.colours, &rules)?;
        Ok(out)
    }

    /// Everything of hers that is not sewn: her hair and her nails.
    pub fn bare(&self, now: &Wish) -> Result<Vec<String>> {
        now.wardrobe
            .iter()
            .flatten()
            .filter(|it| !self.is_piece(it))
            .filter_map(|it| self.read("Wardrobe", it).map(|about| about["cloth"].is_null().then(|| it.clone())).transpose())
            .collect()
    }

    /// Her whole body and her face, as pieces of the library find them.
    pub fn meshes(&self, store: &Store, name: &str) -> Result<(String, String)> {
        let base: raw::Person = store.raw(&crate::cast::blueprint(store, name))?.header()?;
        let face = base.parts.into_iter().find(|it| it.name == "Face").with_context(|| format!("{name} came without a face"))?.asset;
        Ok((text(&self.read("Characters", name)?, "body_mesh").with_context(|| format!("{name} has no whole body"))?.into(), face))
    }

    /// Refuses clothes that nobody can wear together, in words for a player.
    pub fn goes_together(&self, things: &[String]) -> Result<()> {
        let rules = self.rules()?;
        let pieces = things.iter().filter(|it| self.is_piece(it)).map(|it| self.piece(&rules, it)).collect::<Result<Vec<_>>>()?;
        rules.check(&pieces)
    }

    fn outfit(&self, name: &str, wish: &Wish) -> Result<Outfit> {
        let profile = self.read("Characters", name)?;
        let mut out = Outfit::default();
        if let Some(set) = wish.accessories.as_deref().or(text(&profile, "accessories")).filter(|it| !it.is_empty()) {
            out.parts = self.read("Wardrobe", set)?.as_object().cloned().context("jewels are a list of names")?;
        }
        let worn = wish.wardrobe.clone().unwrap_or_else(|| words(&profile["wardrobe"]));
        if let Some(look) = text(&profile, "ink") {
            let look = self.read("Looks", look)?;
            let material = text(&look, "material").context("ink without a material")?;
            out.ink = Some((material.into(), text(&look, "knit").is_none_or(|knit| worn.iter().any(|it| it == knit))));
        }
        let (mut hides, usual) = (BTreeSet::new(), words(&profile["wardrobe"]));
        out.under = json!({ "underwear": null, "bare": null });
        let dyes = colours(&profile).into_iter().chain(wish.colours.clone()).collect();
        for kit in worn {
            if self.is_piece(&kit) {
                let rules = self.rules()?;
                ensure!(!out.pieces.iter().any(|it| it.name == kit), "{name} wears {kit} twice");
                out.pieces.push(self.piece(&rules, &kit)?.dyed(&dyes, &rules)?);
                continue;
            }
            let lender = if usual.contains(&kit) { None } else { self.wearer(&kit) };
            let mut kit = self.read("Wardrobe", &kit)?;
            if let Some(lender) = lender {
                let layers = kit["layers"].as_object().into_iter().flatten().filter(|(_, part)| part["groom"].is_string()).map(|(key, _)| key.clone());
                let own = kit["items"].as_object().into_iter().flatten().filter(|(key, _)| *key == "Hair").map(|(key, _)| key.clone());
                out.lent.extend(layers.chain(own).map(|key| (key, lender.clone())));
            }
            for (key, part) in std::mem::take(&mut kit["layers"]).as_object().into_iter().flatten() {
                let mut part = part.clone();
                // What hangs from a joint comes and goes with a switch as a garment does.
                if kit["when"].is_object() {
                    part["when"] = kit["when"].clone();
                }
                ensure!(out.parts.insert(key.clone(), part).is_none(), "{name} has two attachments named {key}");
            }
            for (key, item) in kit["items"].as_object().into_iter().flatten() {
                ensure!(out.items.insert(key.clone(), item.clone()).is_none(), "{name} has two wardrobe items for {key}");
            }
            // What is sewn to size has a file for each wearer. Somebody who is another one with a bruise or a scar has the same size.
            if let Some(cloth) = text(&kit, "cloth").map(|it| it.replace("{wearer}", text(&profile, "wearer").unwrap_or(name))) {
                kit["cloth"] = cloth.as_str().into();
                ensure!(!out.garments.iter().any(|it| text(it, "cloth") == Some(&cloth)), "{name} wears {cloth} twice");
                // The last one that says something about it decides.
                hides.extend(words(&kit["hides"]));
                for key in ["underwear", "bare"] {
                    if !kit[key].is_null() {
                        out.under[key] = kit[key].clone();
                    }
                }
                out.garments.push(kit);
            }
        }
        out.under["hides"] = hides.into_iter().collect();
        if !out.pieces.is_empty() {
            ensure!(
                out.garments.is_empty(),
                "{} belongs to a whole outfit and cannot be worn with {}",
                out.garments[0]["pattern"].as_str().or(text(&out.garments[0], "cloth")).unwrap_or_default(),
                out.pieces[0].name
            );
            let rules = self.rules()?;
            rules.check(&out.pieces)?;
            // The skin below is the same whatever goes over it, so that only its shape is made again.
            (out.under["bare"], out.under["bare_face"], out.under["underwear"]) = (rules.bare.into(), rules.bare_face.into(), json!(rules.underwear));
        }
        if out.under["underwear"].is_null() {
            // Epic's own underwear is a light grey that no approved picture ever showed, so she keeps the colour she had.
            out.under["underwear"] = self.read("Heaven", "exported").unwrap_or_default()[format!("body {name}")][0]["underwear"].clone();
        }
        let tone = text(&profile, "look").map(|look| self.read("Looks", look)).transpose()?.map(|it| it["complexion"]["body"].clone()).filter(Value::is_array);
        if let Some(tone) = tone {
            out.under["body"] = tone;
            out.under["tone"] = format!("{}/MI_Body_Skin", text(&profile, "skin").and_then(|it| it.rsplit_once('/')).map_or("", |it| it.0)).into();
        }
        out.profile = profile;
        Ok(out)
    }

    /// What the body has to be under these clothes, or nothing when the exported one is that.
    fn under(&self, store: &Store, name: &str, outfit: &Outfit) -> Result<Option<Under>> {
        let known = self.read("Heaven", "exported").unwrap_or_default()[format!("body {name}")][0].clone();
        if (known.is_null() || known == outfit.under) && outfit.pieces.is_empty() {
            return Ok(None);
        }
        let table = self.read("Motion", "fitting")?["hides"].take();
        for part in words(&outfit.under["hides"]) {
            ensure!(table[&part].is_array(), "the clothes of {name} hide her {part}, and BuildData/Motion/fitting.json does not know what that is");
        }
        let told = |key: &str| text(&outfit.under, key).map(str::to_owned);
        let whole: String = text(&outfit.profile, "body_mesh").with_context(|| format!("{name} has no whole body"))?.into();
        Ok(Some(Under {
            muscles: Some(format!("/Game/Cast/Bodies/SK_{name}")).filter(|it| store.raw(it).is_ok()).unwrap_or_else(|| whole.clone()),
            whole,
            hides: words(&outfit.under["hides"]).iter().flat_map(|part| words(&table[part])).collect(),
            underwear: vector(&outfit.under["underwear"]),
            bare: told("bare"),
            tone: told("tone"),
        }))
    }

    /// Everybody in BuildData.
    fn cast(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.data.join("Characters"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|it| it.file_name().to_str()?.strip_suffix(".json").map(str::to_owned))
            .collect();
        out.sort();
        out
    }

    /// Who wears something as BuildData has it.
    fn wearer(&self, kit: &str) -> Option<String> {
        self.cast().into_iter().find(|name| self.read("Characters", name).is_ok_and(|it| words(&it["wardrobe"]).iter().any(|it| it == kit)))
    }

    /// How high somebody stands in the shoes that BuildData gives her out of the library, in metres, or nothing without any.
    pub fn lift(&self, name: &str) -> Option<f32> {
        let wardrobe = words(&self.read("Characters", name).ok()?["wardrobe"]);
        let lifts =
            wardrobe.iter().filter(|it| self.is_piece(it)).filter_map(|it| pieces::cut(&|folder, name| self.read(folder, name), it).ok()?["lift_cm"].as_f64());
        lifts.map(|it| it as f32 * 0.01).reduce(f32::max)
    }

    /// What is hers: what she wears, and what hangs in her own closet.
    pub fn own_things(&self, name: &str) -> Result<Vec<String>> {
        let mut out = words(&self.read("Characters", name)?["wardrobe"]);
        out.extend(words(&self.read("Heaven", "closet")?["closets"][name]));
        Ok(out)
    }

    /// What somebody can choose from: her own things, and everything of the library.
    pub fn closet(&self, name: &str) -> Result<Vec<String>> {
        let mut out = self.own_things(name)?;
        // The library fits everybody whose whole body is known.
        if self.read("Characters", name)?["body_mesh"].is_string() {
            out.extend(self.library());
        }
        // The basic clothes of MetaHuman Creator lie under everything and are no choice.
        out.retain(|kit| self.is_piece(kit) || self.read("Wardrobe", kit).is_ok_and(|it| it["items"]["Outfits"].is_null()));
        let mut seen = BTreeSet::new();
        out.retain(|it| seen.insert(it.clone()));
        Ok(out)
    }

    /// Hair that grows on skin or hangs from the head goes over to another head, for a trial. A hairline is somebody's own, so a
    /// style that stays has to be grown for her. One that was only shifted to fit a head cannot go at all.
    fn can_lend(&self, kit: &Value) -> bool {
        let hair = &kit["items"]["Hair"];
        hair["head_fit"].is_null()
            && hair["accent"].is_null()
            && (hair.is_object() || kit["layers"].as_object().into_iter().flatten().any(|(key, it)| key.starts_with("hair") && it["groom"].is_string()))
    }

    /// The places that something takes, so that two things in one place never meet.
    pub fn covers(&self, kit: &str) -> Result<BTreeSet<String>> {
        if self.is_piece(kit) {
            let rules = self.rules()?;
            return Ok(rules.takes(&self.piece(&rules, kit)?));
        }
        let (about, closet) = (self.read("Wardrobe", kit)?, self.read("Heaven", "closet")?);
        let mut out: BTreeSet<String> = about["items"].as_object().into_iter().flatten().map(|it| it.0.clone()).collect();
        out.extend(about["layers"].as_object().into_iter().flatten().map(|(key, part)| if part["groom"].is_string() { "Hair".into() } else { key.clone() }));
        if about["cloth"].is_string() {
            let known = words(&closet["covers"][kit]);
            out.extend(if known.is_empty() {
                ["top", "legs", "socks", "shoes", "sleeveLeft", "sleeveRight", "rolledLeft", "rolledRight"].map(String::from).to_vec()
            } else {
                known
            });
        }
        if about["stockings"].is_object() {
            out.insert("stockings".into());
        }
        Ok(out)
    }

    /// What she wears with something from her closet on. Whatever was in its place comes off.
    pub fn put_on(&self, name: &str, now: &Wish, thing: &str) -> Result<Wish> {
        let mut out =
            Wish { wardrobe: now.wardrobe.clone().or(self.usual(name)?.wardrobe), accessories: now.accessories.clone(), colours: now.colours.clone() };
        if self.is_piece(thing) {
            return self.put_on_piece(name, out, thing);
        }
        let about = self.read("Wardrobe", thing).with_context(|| format!("there is no {thing} in BuildData/Wardrobe"))?;
        // A set of jewels has no items, and everything in it is a thing that hangs somewhere.
        if about["items"].is_null() {
            let jewel = |it: &Value| it["mesh"].is_string() && it["socket"].is_string();
            ensure!(about.as_object().is_some_and(|all| !all.is_empty() && all.values().all(jewel)), "{thing} is nothing that somebody can wear");
            out.accessories = Some(thing.into());
            return Ok(out);
        }
        let hers = self.closet(name)?.iter().any(|it| it == thing);
        ensure!(
            hers || about["cloth"].is_null() && self.can_lend(&about),
            "{thing} was not made for {name}. Clothes are cut for somebody, and have to be brought for each wearer"
        );
        let closet = self.read("Heaven", "closet")?;
        let new: Vec<String> = std::iter::once(thing.to_owned()).chain(words(&closet["with"][thing])).collect();
        let mut places = BTreeSet::new();
        for it in &new {
            places.extend(self.covers(it)?);
        }
        let mut wardrobe = out.wardrobe.take().unwrap_or_default();
        for it in std::mem::take(&mut wardrobe) {
            // A whole outfit was made for itself, and nothing of the library lies right under it.
            if !new.contains(&it) && self.covers(&it)?.is_disjoint(&places) && !(about["cloth"].is_string() && self.is_piece(&it)) {
                wardrobe.push(it);
            }
        }
        wardrobe.extend(new);
        out.wardrobe = Some(wardrobe);
        Ok(out)
    }

    /// A piece takes the place of what was there, and of a whole outfit. What it cannot go with is said in words.
    fn put_on_piece(&self, name: &str, mut out: Wish, thing: &str) -> Result<Wish> {
        ensure!(self.read("Characters", name)?["body_mesh"].is_string(), "{name} has no whole body that {} could go on", spoken(thing));
        let (rules, mut wardrobe) = (self.rules()?, out.wardrobe.take().unwrap_or_default());
        let piece = self.piece(&rules, thing)?;
        let places = rules.takes(&piece);
        let mut kept = Vec::new();
        for it in std::mem::take(&mut wardrobe) {
            let stays = if self.is_piece(&it) { self.covers(&it)?.is_disjoint(&places) } else { self.read("Wardrobe", &it)?["cloth"].is_null() };
            if stays && it != thing {
                kept.push(it);
            }
        }
        kept.push(thing.into());
        self.goes_together(&kept)?;
        out.colours.retain(|key, _| kept.iter().any(|it| key.split('.').next() == Some(it)));
        out.wardrobe = Some(kept);
        Ok(out)
    }

    /// What she wears without something. Hair cannot be taken off, only changed.
    pub fn take_off(&self, name: &str, now: &Wish, thing: &str) -> Result<Wish> {
        let mut out = Wish {
            wardrobe: now.wardrobe.clone().or(self.usual(name)?.wardrobe),
            accessories: now.accessories.clone().or(self.usual(name)?.accessories),
            colours: now.colours.clone(),
        };
        if out.accessories.as_deref() == Some(thing) {
            out.accessories = Some(String::new());
            return Ok(out);
        }
        // Whoever comes with a style of BuildData has no hair of her own below it.
        let styled = || -> Result<bool> { self.usual(name)?.wardrobe.iter().flatten().try_fold(false, |yes, it| Ok(yes || self.covers(it)?.contains("Hair"))) };
        ensure!(!(self.covers(thing)?.contains("Hair") && styled()?), "{thing} is her hair. Put on another style instead");
        let with = words(&self.read("Heaven", "closet")?["with"][thing]);
        let wardrobe = out.wardrobe.as_mut().context("just filled")?;
        let before = wardrobe.len();
        wardrobe.retain(|it| it != thing && !with.contains(it));
        ensure!(wardrobe.len() < before, "{name} does not wear {thing}");
        let mut covered = BTreeSet::new();
        for it in wardrobe.iter() {
            covered.extend(self.covers(it)?);
        }
        let keeps = words(&self.read("Heaven", "closet")?["keeps"][name]);
        ensure!(keeps.iter().all(|it| covered.contains(it)), "{name} has no finished body under {thing}. Put on something else instead");
        Ok(out)
    }

    /// Everything somebody wears. Without a `wish` that is what BuildData gives her.
    pub fn dress(&self, store: &Store, name: &str, wish: &Wish) -> Result<Dressed> {
        let source = crate::cast::blueprint(store, name);
        let base: raw::Person = store.raw(&source)?.header()?;
        let mut outfit = self.outfit(name, wish)?;
        let model = heaven_asset::trail::exists(self.file("Models", name)).then(|| self.read("Models", name)).transpose()?;
        let rigged = text(&outfit.profile, "assembled").or(text(&outfit.profile, "blueprint")).is_some();
        let mut made = BTreeMap::new();
        if !outfit.pieces.is_empty() {
            let face = base.parts.iter().find(|it| it.name == "Face").with_context(|| format!("{source} came without a face"))?;
            let body = text(&outfit.profile, "body_mesh").with_context(|| format!("{name} has no whole body"))?;
            outfit.garments = self.library_on(store, name, &source, body, &face.asset, &outfit.pieces, &mut made)?;
        }
        let mut now = Dressing {
            store,
            source: &source,
            base: &base,
            outfit: &outfit,
            model: model.as_ref(),
            out: Dressed { made, ..Default::default() },
            motion: self.read("Wardrobe", "GroomMotion")?,
        };
        // What is sewn to size knows itself which skin nobody ever sees under it.
        let mut covers = Vec::new();
        for cloth in outfit.garments.iter().filter(|it| !it["when"].is_object()).filter_map(|it| text(it, "cloth")) {
            if store.covers(cloth)? {
                covers.push(cloth.to_owned());
            }
        }
        now.body(name, rigged, &self.under(store, name, &outfit)?, &covers)?;
        let mut replaced: BTreeSet<&str> =
            outfit.garments.iter().flat_map(|it| it["replaces"].as_array().into_iter().flatten()).filter_map(Value::as_str).collect();
        now.clothes()?;
        if rigged {
            // Hair that was approved with a stiff place on the head keeps it. Brows and lashes stay on the skin.
            let layer = model.as_ref().and_then(|it| it["grooms"].as_array()?.iter().find(|it| text(it, "binding").is_some_and(|it| it.ends_with("/GB_Hair"))));
            if let Some(layer) = layer.filter(|_| outfit.items.get("Hair").is_some_and(|it| it["head_fit"].is_array())) {
                now.neutral(layer, "Hair", true)?;
                replaced.insert("Hair");
            }
            if outfit.profile["brows"].is_string() {
                now.brows(name)?;
                replaced.insert("Eyebrows");
            }
            now.assembled(name, &replaced)?;
        } else {
            for layer in model.as_ref().context("somebody without a rig needs a file in BuildData/Models")?["grooms"].as_array().into_iter().flatten() {
                let slot = text(layer, "binding").and_then(|it| it.rsplit("/GB_").next()).context("hair without a binding")?.to_owned();
                now.neutral(layer, &slot, false)?;
            }
        }
        // A streak or a fringe that goes with hair on somebody who once stood here without a rig.
        if let Some(accent) = outfit.items.get("Hair").map(|it| &it["accent"]).filter(|it| it.is_object() && model.is_some()) {
            let mut accent = accent.clone();
            (accent["socket"], accent["groom"]) = ("head".into(), accent["asset"].take());
            now.fitting(name, "Accent", &accent)?;
        }
        for (key, part) in &outfit.parts {
            now.fitting(name, key, part)?;
        }
        now.finish(&source)
    }
}

impl Dresser {
    /// Pieces of the library as garments: their files on her, and a material for each part.
    fn library_on(
        &self,
        store: &Store,
        name: &str,
        source: &str,
        body: &str,
        face: &str,
        pieces: &[Piece],
        made: &mut BTreeMap<String, raw::Material>,
    ) -> Result<Vec<Value>> {
        let rules = self.rules()?;
        let mut wears: Vec<_> = pieces.iter().map(|it| (it, it.wears(&rules))).collect();
        // The order in which she put them on makes no difference.
        wears.sort_by(|a, b| a.1.layer.cmp(&b.1.layer).then(a.1.piece.cmp(&b.1.piece)));
        let files = store.worn(name, body, face, &wears.iter().map(|it| it.1.clone()).collect::<Vec<_>>())?;
        wears
            .iter()
            .zip(files)
            .map(|((piece, own), file)| {
                let mut fabric = Vec::new();
                let sections = store.sections(&piece.name)?;
                let parts = sections.iter().map(|it| piece.material(&rules, &it.part, it.sheet, source)).collect::<Result<Vec<_>>>()?;
                let art = piece.artwork(&rules, |part| sections.iter().any(|it| it.part == part && it.sheet), source)?;
                let edges = own.edges.iter().map(|it| piece.material(&rules, &format!("{it:?}"), false, source)).collect::<Result<Vec<_>>>()?;
                for material in parts.into_iter().chain(art).chain(edges) {
                    fabric.push(material.source.clone());
                    made.insert(material.source.clone(), material);
                }
                Ok(json!({ "cloth": file, "fabric": fabric, "replaces": ["SkeletalMesh"] }))
            })
            .collect()
    }
}

/// The cloths and colours that somebody chose for the pieces she wears.
fn colours(profile: &Value) -> BTreeMap<String, String> {
    profile["colours"].as_object().into_iter().flatten().filter_map(|(key, it)| Some((key.clone(), it.as_str()?.to_owned()))).collect()
}

/// Every word of a list.
/// Which switches have to stand how, for something that is not always worn.
fn conditions(from: &Value) -> BTreeMap<String, String> {
    from.as_object().into_iter().flatten().filter_map(|(switch, state)| Some((switch.clone(), state.as_str()?.to_owned()))).collect()
}

fn words(from: &Value) -> Vec<String> {
    from.as_array().into_iter().flatten().filter_map(|it| it.as_str().map(str::to_owned)).collect()
}

/// Halfway somebody's dressing.
struct Dressing<'a> {
    store: &'a Store,
    source: &'a str,
    base: &'a raw::Person,
    outfit: &'a Outfit,
    model: Option<&'a Value>,
    motion: Value,
    out: Dressed,
}

/// What grows on a head, by the names that an assembled person has for it. Whoever has no beard comes without that part.
const GROWS: [&str; 5] = ["Hair", "Eyebrows", "Eyelashes", "Mustache", "Beard"];

impl Dressing<'_> {
    fn given(&self, name: &str) -> Result<&raw::Part> {
        self.base.parts.iter().find(|it| it.name == name).with_context(|| format!("{} came without {name}", self.source))
    }

    /// The face of somebody else, as she was exported.
    fn face_of(&self, name: &str) -> Result<String> {
        let other: raw::Person = self.store.raw(&crate::cast::blueprint(self.store, name))?.header()?;
        other.parts.into_iter().find(|it| it.name == "Face").map(|it| it.asset).with_context(|| format!("{name} came without a face"))
    }

    /// The materials that a mesh, a garment or hair has by itself.
    fn slots(&self, asset: &str) -> Result<Vec<raw::Slot>> {
        Ok(self.store.raw(asset)?.header::<raw::Skin>()?.slots)
    }

    fn body(&mut self, name: &str, rigged: bool, under: &Option<Under>, covers: &[String]) -> Result<()> {
        let (body, face) = (self.given("Body")?.clone(), self.given("Face")?.clone());
        let mut body = raw::Part { overlay: String::new(), ..body };
        let mut face = face;
        if let Some(model) = self.model.filter(|_| !rigged) {
            body.asset = text(model, "body_mesh").context("a model without a body")?.into();
            face.asset = text(model, "face_mesh").context("a model without a face")?.into();
        }
        if rigged {
            // It is made for what she has on: without the skin inside closed shoes, and with underwear in the colour of the clothes.
            body.asset = match under {
                // Under pieces of the library only the shape of her skin changes. The rest of her is made once.
                Some(under) if !self.outfit.pieces.is_empty() => {
                    let whole = self.store.body_under(name, under, &[]).with_context(|| format!("the body of {name}"))?;
                    let cut = self.store.body_cut(name, &whole, covers).with_context(|| format!("the body of {name} under these clothes"))?;
                    self.out.about.dress["WholeBody"] = whole.into();
                    cut
                }
                Some(under) => self.store.body_under(name, under, covers).with_context(|| format!("the body of {name} under these clothes"))?,
                None => {
                    let whole = format!("/Game/Cast/Bodies/SK_{name}");
                    // Whoever came without a whole body keeps the one of the export.
                    if self.store.raw(&whole).is_ok() { whole } else { body.asset }
                }
            };
        }
        body.materials = self.slots(&body.asset)?.into_iter().map(|it| it.material).collect();
        if let Some(skin) = text(&self.outfit.profile, "skin") {
            let slot = self
                .slots(&face.asset)?
                .iter()
                .position(|it| it.name == "head_LOD1_shader_shader")
                .with_context(|| format!("the face of {name} has no skin"))?;
            *face.materials.get_mut(slot).with_context(|| format!("the face of {name} came without its skin"))? = skin.into();
            if let Some((under, tone)) = under.as_ref().and_then(|it| Some((it, it.underwear?))) {
                let shoulders = self.outfit.under["bare_face"].as_str().map(|donor| Shoulders {
                    donor,
                    face: &face.asset,
                    body: &under.whole,
                    material: &body.materials[0],
                    tint: vector(&self.outfit.under["body"]),
                });
                if let Some(painted) = self.store.face_under(name, skin, tone, shoulders)? {
                    face.materials[slot] = painted;
                }
            }
        }
        self.out.about.parts.extend([body, face]);
        Ok(())
    }

    fn clothes(&mut self) -> Result<()> {
        let model = self.model.filter(|it| it["clothing"].is_string() && self.outfit.garments.is_empty());
        let own = model.map(|it| json!({ "cloth": it["clothing"], "fabric": it["fabric"] }));
        // What is always worn goes before what comes and goes with a switch.
        let (always, switched): (Vec<&Value>, Vec<&Value>) = self.outfit.garments.iter().chain(&own).partition(|it| !it["when"].is_object());
        let mut parts = Vec::new();
        for garment in always.iter().chain(&switched) {
            let asset = text(garment, "cloth").context("a garment without cloth")?;
            // A boot and a trouser leg can hide every triangle of a sock. It still covered the skin in body(),
            // but there is no mesh left for the renderer or the measuring walk.
            if asset.starts_with(heaven_bake::wear::WORN) && self.store.raw(asset)?.get::<u32>("indices")?.is_empty() {
                continue;
            }
            let mut materials: Vec<String> = self.slots(asset)?.into_iter().map(|it| it.material).collect();
            for (slot, fabric) in materials.iter_mut().zip(words(&garment["fabric"])) {
                *slot = fabric;
            }
            let when = conditions(&garment["when"]);
            let visible = when.iter().all(|(switch, state)| self.outfit.profile["switches"][switch][0] == state.as_str());
            let name = if parts.is_empty() { "Outfit".into() } else { format!("Outfit_{}", parts.len() + 1) };
            parts.push(raw::Part {
                name,
                class: "ChaosClothComponent".into(),
                asset: asset.into(),
                materials,
                parent: "Body".into(),
                leader: "Body".into(),
                place: still(),
                visible,
                casts_shadow: true,
                when,
                ..Default::default()
            });
        }
        for (switch, states) in self.outfit.profile["switches"].as_object().into_iter().flatten() {
            self.out.about.dress["Switches"][switch] = json!({ "Names": states });
        }
        self.out.about.dress["Switched"] = switched.iter().map(|it| json!({ "Cloth": it["cloth"], "When": it["when"] })).collect();
        self.out.about.parts.extend(parts);
        Ok(())
    }

    /// Hair, brows and lashes that were assembled with the face.
    fn assembled(&mut self, name: &str, replaced: &BTreeSet<&str>) -> Result<()> {
        for slot in GROWS.into_iter().filter(|it| !replaced.contains(it)) {
            // A style that somebody else came with, with her dyes. The roots go over to this head when it is baked.
            let lent = self.outfit.lent.get(slot).map(|from| -> Result<raw::Part> {
                let other: raw::Person = self.store.raw(&crate::cast::blueprint(self.store, from))?.header()?;
                other.parts.into_iter().find(|it| it.name == slot).with_context(|| format!("{from} came without {slot}"))
            });
            let mut part = match (lent, self.given(slot)) {
                (Some(part), _) => part?,
                // Grown hair is all of it, unless its file names something to go below it.
                (None, Ok(_)) if slot == "Hair" && self.outfit.items.get("Hair").is_none() && self.outfit.parts.values().any(|it| it["groom"].is_string()) => {
                    continue;
                }
                (None, Ok(part)) => part.clone(),
                (None, Err(_)) => continue,
            };
            let item = self.outfit.items.get(slot).cloned().unwrap_or_default();
            if let Some(share) = number(&item, "thin").filter(|_| slot == "Hair") {
                (part.asset, part.binding) = thin(self.outfit.lent.get(slot).map_or(name, String::as_str), slot, share, true);
                part.hair = self.looks(&part.asset, None)?;
            }
            // Only the hair takes a finish here. In Unreal that makes a copy of every material.
            if slot == "Hair" && item["finish"].is_object() {
                part.materials = part
                    .materials
                    .iter()
                    .enumerate()
                    .map(|(index, own)| {
                        let from = self.parent(own)?;
                        self.tint(slot, index, &from, &item["finish"], color(&item["dye"]), color(&item["streaks"]))
                    })
                    .collect::<Result<_>>()?;
            }
            if let Some(from) = self.outfit.lent.get(slot) {
                part.properties = json!({ "LentBy": self.face_of(from)? });
            }
            self.out.about.parts.push(part);
        }
        Ok(())
    }

    /// What a copy that Unreal made was a copy of. Any other material is itself.
    fn parent(&self, material: &str) -> Result<String> {
        if !material.contains(".MID_") {
            return Ok(material.into());
        }
        let about: raw::Material = self.store.raw(material)?.header()?;
        Ok(about.parents.get(1).filter(|it| self.store.raw_path(it).exists()).cloned().unwrap_or_else(|| material.into()))
    }

    /// Hair of the face before it got a rig, stiff on the head or on the skin it was made for.
    fn neutral(&mut self, layer: &Value, slot: &str, taken: bool) -> Result<()> {
        let item = self.outfit.items.get(slot).cloned().unwrap_or_default();
        let (mut asset, binding) = (text(layer, "hair").context("a layer without hair")?.to_owned(), text(layer, "binding").unwrap_or_default());
        let mut part = raw::Part { class: "GroomComponent".into(), parent: "Face".into(), visible: true, casts_shadow: true, ..Default::default() };
        // The assembled face has a component of that name already.
        part.name = if taken { format!("{slot}_2") } else { slot.into() };
        match vector(&item["head_fit"]) {
            Some(at) => (part.socket, part.place) = ("head".into(), raw::Place { at, turn: turned(-90.0, 0.0, 0.0), scale: [1.0; 3] }),
            None => (part.binding, part.place) = (binding.into(), still()),
        }
        if let Some(share) = number(&item, "thin") {
            asset = thin(self.name(), slot, share, false).0;
        }
        part.hair = self.looks(&asset, None)?;
        part.materials = words(&layer["materials"]);
        if item["finish"].is_object() {
            part.materials = part
                .materials
                .clone()
                .iter()
                .enumerate()
                .map(|(index, own)| self.tint(&part.name, index, own, &item["finish"], color(&item["dye"]), None))
                .collect::<Result<_>>()?;
        }
        part.asset = asset;
        self.steady(slot, part.socket == "head");
        self.out.about.parts.push(part);
        Ok(())
    }

    fn name(&self) -> &str {
        self.source.rsplit("BP_").next().unwrap_or_default()
    }

    /// Whether the solver leaves a piece of hair alone.
    fn steady(&mut self, name: &str, still: bool) {
        self.remember(json!({ "Name": name, "bStill": still, "bHangs": false }));
    }

    fn remember(&mut self, fitting: Value) {
        if let Some(all) = self.out.about.dress["Fittings"].as_array_mut() { all.push(fitting) } else { self.out.about.dress["Fittings"] = json!([fitting]) }
    }

    /// Brows that were drawn on this very face, see tools/wardrobe/brows.py.
    fn brows(&mut self, name: &str) -> Result<()> {
        let folder = format!("/Game/Brows/{name}/{}", text(&self.outfit.profile, "brows").unwrap_or_default());
        let asset = format!("{folder}/G_Brows");
        let hair = self.looks(&asset, None)?;
        self.out.about.parts.push(raw::Part {
            name: "Brows".into(),
            class: "GroomComponent".into(),
            asset,
            binding: format!("{folder}/GB_Brows"),
            materials: vec![format!("{folder}/MI_Brows")],
            hair,
            parent: "Face".into(),
            place: still(),
            visible: true,
            casts_shadow: true,
            ..Default::default()
        });
        Ok(())
    }

    /// How each group of a hairstyle is drawn: as its file says, or as `part` of a wardrobe wants it.
    fn looks(&self, asset: &str, part: Option<&Value>) -> Result<Vec<raw::HairLook>> {
        let about: raw::Hair = self.store.raw(asset)?.header()?;
        Ok(about
            .groups
            .iter()
            .map(|group| {
                let shape = &group.rendering["GeometrySettings"];
                let slot = about.slots.iter().position(|it| Some(it.name.as_str()) == group.rendering["MaterialSlotName"].as_str()).unwrap_or(0) as u32;
                let own = raw::HairLook {
                    width: if shape["HairWidth_Override"] == true { group.width } else { 0.0 },
                    root_scale: group.root_scale,
                    tip_scale: group.tip_scale,
                    density: group.density,
                    length_scale: 1.0,
                    slot_index: slot,
                };
                let Some(part) = part else { return own };
                raw::HairLook {
                    width: number(part, "width").unwrap_or(0.0) / number(part, "thin").unwrap_or(1.0),
                    root_scale: number(part, "root").unwrap_or(own.root_scale),
                    tip_scale: number(part, "tip").unwrap_or(TIP),
                    density: SHADE,
                    ..own
                }
            })
            .collect())
    }

    /// Something from a wardrobe: a jewel, a nail or a layer of hair.
    fn fitting(&mut self, name: &str, key: &str, part: &Value) -> Result<()> {
        let socket = text(part, "socket").with_context(|| format!("{key} hangs nowhere"))?;
        let on_body = text(part, "component") == Some("Body");
        let (at, turn, scale) =
            (vector(&part["offset"]).unwrap_or_default(), |way: &str| number(part, way).unwrap_or(0.0), vector(&part["scale"]).unwrap_or([1.0; 3]));
        let (mut parent, mut joint) = ("Face", socket.to_owned());
        // A set with `"on": "rig"` was fitted on the face as she has it in the game, so it asks for no other.
        let fitted =
            self.model.filter(|_| self.outfit.profile["assembled"].is_string() && text(part, "on") != Some("rig")).and_then(|it| text(it, "face_mesh"));
        // The face without a rig never goes to a rented machine (`never` in BuildData/Away.json). There everything hangs where the
        // export has it.
        let exported = fitted.filter(|mesh| !self.store.raw_path(mesh).exists()).and_then(|_| self.base.parts.iter().find(|it| it.name == key));
        let place = if on_body {
            parent = "Body";
            raw::Place { at, turn: turned(turn("pitch"), turn("yaw"), turn("roll")), scale }
        } else if let Some(known) = exported {
            joint.clone_from(&known.socket);
            known.place
        } else {
            // The offset is in the space of the whole person, in the pose she was modelled in.
            let face = Head::read(self.store, &self.out.about.parts[1].asset, true)?;
            // It was fitted on the face without a rig when there is one. The joints there are elsewhere, and the skin is not.
            let from = match fitted {
                Some(mesh) => Head::read(self.store, mesh, false)?.rest.get(socket).copied(),
                None => face.rest.get(socket).copied(),
            };
            let middle = from.with_context(|| format!("{name} has no joint {socket}"))? + axes::point(at);
            joint = face.follow(socket, middle)?.to_owned();
            let stands = Affine3A::from_scale_rotation_translation(scale.into(), axes::turn(turned(0.0, turn("yaw"), 0.0)), middle);
            back(&(face.whole[&joint].inverse() * stands))
        };
        let when = conditions(&part["when"]);
        let visible = when.iter().all(|(switch, state)| self.outfit.profile["switches"][switch][0] == state.as_str());
        let mut it = raw::Part { name: key.into(), parent: parent.into(), socket: joint, place, visible, casts_shadow: true, when, ..Default::default() };
        if let Some(mesh) = text(part, "mesh") {
            it.asset = within("/Game/Wardrobe/Hardware", mesh);
            let about: raw::Skin = self.store.raw(&it.asset)?.header()?;
            it.class = "StaticMeshComponent".into();
            it.materials = about.slots.into_iter().map(|it| it.material).collect();
            let unit = if about.axes == "engine" { 1.0 / axes::UNIT } else { 1.0 };
            let hangs = part["hangs"] == true;
            it.casts_shadow = hangs || (0..3).any(|k| (about.bounds[1][k] - about.bounds[0][k]) * scale[k].abs() * unit >= SMALL);
            self.remember(json!({ "Name": key, "bHangs": hangs, "bStill": false }));
        } else {
            let bound = part["bound"].is_string();
            let moves = part["motion"]
                .as_str()
                .map(|it| &self.motion[it]["layers"][text(part, "groom").unwrap_or_default()])
                .and_then(Value::as_str)
                .map(str::to_owned);
            it.class = "GroomComponent".into();
            it.asset =
                moves.as_deref().map_or_else(|| within("/Game/Wardrobe/Grooms", text(part, "groom").unwrap_or_default()), |it| within("/Game/Motion", it));
            let lender = self.outfit.lent.get(key).map_or(name, String::as_str);
            if bound {
                (it.asset, it.binding) = (format!("/Game/Motion/{lender}/G_{key}"), format!("/Game/Motion/{lender}/GB_{key}"));
                (it.socket, it.place) = (String::new(), still());
            }
            // The copy that Unreal made has the same strands, and only says that fewer of them are drawn. Hair out of our own tools has none.
            if let Some(share) = number(part, "thin").filter(|_| !self.store.is_own(&it.asset)) {
                (it.asset, it.binding) = thin(lender, key, share, bound);
            }
            // Unreal forgets the width, the root and the tip of hair that grows on the skin, and that is how it was approved.
            it.hair = self.looks(&it.asset, (!bound).then_some(part))?;
            let mut finish = json!({ "hairMelanin": part["melanin"] });
            if part["redness"].as_f64().is_some_and(|it| it >= 0.0) {
                finish["hairRedness"] = part["redness"].clone();
            }
            finish.as_object_mut().expect("just made").extend(part["finish"].as_object().cloned().unwrap_or_default());
            it.materials = vec![self.tint(key, 0, HAIR, &finish, color(&part["dye"]), None)?];
            self.steady(key, !(moves.is_some() || part["moves"] == true || bound));
            if lender != name {
                it.properties = json!({ "LentBy": self.face_of(lender)? });
            }
        }
        self.out.about.parts.push(it);
        Ok(())
    }

    /// A copy of a hair material with other numbers and dyes. Returns its name.
    fn tint(&mut self, part: &str, slot: usize, from: &str, finish: &Value, dye: Option<[f32; 4]>, streaks: Option<[f32; 4]>) -> Result<String> {
        let mut material: raw::Material = self.store.raw(from)?.header()?;
        let name = format!("{}.MID_{part}_{slot}", self.source);
        material.source = name.clone();
        if material.parents.first() != Some(&name) {
            material.parents.insert(0, name.clone());
        }
        for (key, value) in finish.as_object().into_iter().flatten() {
            let value = value.as_f64().with_context(|| format!("{key} of {part} is no number"))? as f32;
            // Unreal only takes over what the material knows.
            if let Some(known) = material.scalars.get_mut(key) {
                *known = value;
            }
        }
        for (key, dye) in [("hairDye", dye), ("HighlightshairDye", streaks)] {
            // Black is how Unreal says that there is no dye.
            if let Some((known, dye)) = material.vectors.get_mut(key).zip(dye.filter(|it| *it != [0.0, 0.0, 0.0, 1.0])) {
                *known = dye;
            }
        }
        self.out.made.insert(name.clone(), material);
        Ok(name)
    }

    fn finish(mut self, source: &str) -> Result<Dressed> {
        if let Some((ink, knit)) = &self.outfit.ink {
            self.out.about.parts[0].overlay = ink.clone();
            if !knit {
                let mut bare: raw::Material = self.store.raw(ink)?.header()?;
                bare.source = format!("{source}.MID_Ink_Overlay");
                bare.parents.insert(0, bare.source.clone());
                bare.scalars.insert("Knit".into(), 0.0);
                self.out.about.parts[0].overlay = bare.source.clone();
                self.out.made.insert(bare.source.clone(), bare);
            }
        }
        // A copy with other numbers has another name, so whoever still wears the old one keeps its colour until she changes.
        for (old, material) in std::mem::take(&mut self.out.made) {
            let mut told = serde_json::to_string(&(&material.scalars, &material.vectors))?;
            if let Some(cloth) = material.parents.last().filter(|it| it.starts_with("/Heaven/Cloth/")) {
                told += cloth;
            }
            let name = format!("{old}_{:08x}", heaven_bake::short(&told) as u32);
            for part in &mut self.out.about.parts {
                part.materials.iter_mut().chain([&mut part.overlay]).filter(|it| **it == old).for_each(|it| it.clone_from(&name));
            }
            self.out.made.insert(name.clone(), raw::Material { source: name, ..material });
        }
        self.out.about.source = source.into();
        self.out.about.dress["BodyMesh"] = self.out.about.parts[0].asset.clone().into();
        // In the order of the export, so that a picture stays the same to the last bit. What is new stands behind that.
        let order = |part: &raw::Part| self.base.parts.iter().position(|it| it.name == part.name).unwrap_or(usize::MAX);
        self.out.about.parts.sort_by_key(order);
        Ok(self.out)
    }
}

/// Where hair with fewer strands lies, and what fastens it to the skin.
fn thin(name: &str, piece: &str, share: f32, bound: bool) -> (String, String) {
    let label = format!("{piece}_{}", (share * 100.0).round());
    (format!("/Game/Hair/Thin/{name}/G_{label}"), if bound { format!("/Game/Hair/Thin/{name}/GB_{label}") } else { String::new() })
}

fn still() -> raw::Place {
    raw::Place { at: [0.0; 3], turn: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outfit_brings_its_list_and_its_colours() {
        let folder = std::env::temp_dir().join(format!("heaven-dress-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Wardrobe/Work")).unwrap();
        for (name, what) in [
            ("Work/Winter", json!({"wardrobe": ["Coat", "Boots"], "colours": {"Coat.cloth": "green wool", "Boots.sole": "black"}, "steps": "Boot"})),
            ("Work/Evening", json!({"wardrobe": ["Dress"], "colours": {"Coat.cloth": "red wool"}})),
            ("Hat", json!({"kind": "hat", "steps": "Heel"})),
        ] {
            std::fs::write(folder.join(format!("Wardrobe/{name}.json")), what.to_string()).unwrap();
        }
        let dresser = Dresser::new(&folder);
        let of = |names: &[&str]| names.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
        let wish = dresser.wish(&of(&["Work/Winter", "Hat", "Work/Evening"])).unwrap();
        let steps = dresser.steps("Nobody", &of(&["Hat", "Work/Winter", "Work/Evening"]));
        let wrong = [of(&["../Hat"]), of(&["../Wardrobe/Hat"]), of(&["Gone"])].map(|it| dresser.wish(&it).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(wish.wardrobe, Some(of(&["Coat", "Boots", "Hat", "Dress"])), "one without a list is worn itself");
        assert_eq!(wish.colours.get("Coat.cloth").map(String::as_str), Some("red wool"), "the last one that says so counts");
        assert_eq!((wish.colours.len(), wish.accessories), (2, None));
        assert_eq!(steps.as_deref(), Some("Boot"));
        assert_eq!(wrong, [true; 3], "nobody reads outside of the wardrobe");
    }

    #[test]
    fn what_hangs_from_a_joint_goes_with_its_switch() {
        let folder = std::env::temp_dir().join(format!("heaven-hang-{}", std::process::id()));
        for (name, what) in [
            ("Characters/Ann", json!({"switches": {"visor": ["up", "down"]}})),
            ("Wardrobe/VisorUp", json!({"when": {"visor": "up"}, "layers": {"VisorUp": {"mesh": "/Game/Visor", "socket": "head"}}})),
            ("Wardrobe/Pin", json!({"layers": {"Pin": {"mesh": "/Game/Pin", "socket": "head"}}})),
        ] {
            let path = folder.join(format!("{name}.json"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, what.to_string()).unwrap();
        }
        let dresser = Dresser::new(&folder);
        let made = dresser.outfit("Ann", &dresser.wish(&["VisorUp".into(), "Pin".into()]).unwrap()).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(conditions(&made.parts["VisorUp"]["when"]), BTreeMap::from([("visor".to_owned(), "up".to_owned())]));
        assert!(conditions(&made.parts["Pin"]["when"]).is_empty(), "a pin is always worn");
    }

    #[test]
    fn who_is_somebody_else_with_a_scar_wears_the_same_clothes() {
        let folder = std::env::temp_dir().join(format!("heaven-wearer-{}", std::process::id()));
        for (name, what) in [
            ("Wardrobe/Crew", json!({"cloth": "/Game/Fitted/{wearer}Crew"})),
            ("Characters/Nora", json!({"wardrobe": ["Crew"]})),
            ("Characters/NoraHurt", json!({"wardrobe": ["Crew"], "wearer": "Nora"})),
        ] {
            let file = folder.join(format!("{name}.json"));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, what.to_string()).unwrap();
        }
        let dresser = Dresser::new(&folder);
        let worn = ["Nora", "NoraHurt"].map(|it| dresser.outfit(it, &Wish::default()).map(|it| it.garments[0]["cloth"].clone()));
        std::fs::remove_dir_all(&folder).unwrap();
        for cloth in worn {
            assert_eq!(cloth.unwrap(), "/Game/Fitted/NoraCrew");
        }
    }
}
