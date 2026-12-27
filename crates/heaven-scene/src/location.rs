//! A place as BuildData describes it: what stands where, its lamps and how its light becomes a picture.
//!
//! Lamps, exposure and mist come from montage.json at the moment somebody asks, so changing a number there is enough to see it.
//! tools/editor/pieces.py builds the same thing in Unreal from the same files.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use glam::{Affine3A, Quat, Vec3};
use heaven_asset::{seen::Seen, trail};
use heaven_render::{Curve, Finish, Haze, Lamp, LampKind};
use serde_json::Value;

use crate::{mood, place::PANEL, weather::Weather};

/// Files that something was made from, as they were then.
pub type Files = Vec<(PathBuf, Seen)>;

pub fn changed(files: &[(PathBuf, Seen)]) -> bool {
    files.iter().any(|(path, then)| !then.is_still(path))
}

/// One mesh in a place.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Such as `HisChair` for something that moves, and `Walls_0` for the rest.
    pub actor: String,
    /// Such as `/Game/Hall/Meshes/Walls`.
    pub mesh: String,
    /// Material for each slot. Empty for the ones the mesh was made with.
    pub materials: Vec<String>,
    pub place: Affine3A,
    pub seen: bool,
    pub shadow: bool,
    /// How brightly its windows are lit, from 0 to 1, for a house that says so itself.
    pub bay: Option<f32>,
    /// How strong its surfaces glow in each mood, by the name of their material.
    pub glow: Glows,
}

/// Shares of the usual glow, by mood and material.
pub type Glows = std::sync::Arc<BTreeMap<String, BTreeMap<String, f32>>>;

/// A lamp, with the piece it hangs on.
#[derive(Clone, Debug)]
pub struct Shining {
    /// Its kind and a number, such as `Niche_4`.
    pub name: String,
    pub lamp: Lamp,
    pub on: Option<usize>,
    /// How strong it burns in each mood that says something about it.
    pub moods: BTreeMap<String, f32>,
}

/// Everything a place has, before its meshes are loaded.
#[derive(Clone, Default)]
pub struct Described {
    pub pieces: Vec<Piece>,
    pub lamps: Vec<Shining>,
    pub finish: Finish,
    pub hazes: Vec<Haze>,
    pub weather: Weather,
    /// How bright the picture is in each mood that says so.
    pub exposures: BTreeMap<String, f32>,
    /// The sky of each mood, and the usual one.
    pub skies: BTreeMap<String, mood::Sky>,
    pub sky: Option<mood::Sky>,
}

/// A folder in BuildData.
#[derive(Clone, Debug)]
pub struct Location {
    data: PathBuf,
    pub name: String,
}

/// Where one location stands in another, turned around Z.
#[derive(Clone, Debug)]
struct Joined {
    here: Location,
    about: Value,
    at: Vec3,
    yaw: f32,
}

pub(crate) fn floats(from: &Value) -> Vec<f32> {
    from.as_array().into_iter().flatten().filter_map(Value::as_f64).map(|it| it as f32).collect()
}

fn vector(from: &[f32]) -> Option<Vec3> {
    from.get(..3).map(Vec3::from_slice)
}

fn number(from: &Value, name: &str) -> Option<f32> {
    from[name].as_f64().map(|it| it as f32)
}

fn names(from: &Value) -> Vec<&str> {
    // One name, or a list of them.
    from.as_str().into_iter().chain(from.as_array().into_iter().flatten().filter_map(Value::as_str)).collect()
}

fn upright(at: Vec3, degrees: f32) -> Affine3A {
    Affine3A::from_rotation_translation(Quat::from_rotation_z(degrees.to_radians()), at)
}

/// What of each mesh stands somewhere already, so that nobody walks over all pieces again to number the next one.
#[derive(Default)]
struct Standing(HashMap<String, (usize, HashMap<[u32; 12], usize>)>);

/// The same for two places that are equal, and none for one that equals nothing, not even itself.
fn spot(place: &Affine3A) -> Option<[u32; 12]> {
    let numbers = place.to_cols_array();
    // There are two zeros, and they are equal. Adding a zero gives the same one for both.
    numbers.iter().all(|it| !it.is_nan()).then(|| numbers.map(|it| (it + 0.0).to_bits()))
}

impl Standing {
    fn add(&mut self, mesh: &str, place: &Affine3A) {
        if !self.0.contains_key(mesh) {
            self.0.insert(mesh.to_owned(), Default::default());
        }
        if let Some((all, spots)) = self.0.get_mut(mesh) {
            *all += 1;
            if let Some(spot) = spot(place) {
                *spots.entry(spot).or_default() += 1;
            }
        }
    }

    /// How many of this mesh stand in another place than this one.
    fn elsewhere(&self, mesh: &str, place: &Affine3A) -> usize {
        self.0.get(mesh).map_or(0, |(all, spots)| all - spot(place).and_then(|it| spots.get(&it)).copied().unwrap_or(0))
    }
}

impl Location {
    pub fn new(data: &Path, name: &str) -> Self {
        Self { data: data.into(), name: name.into() }
    }

    pub fn beside(&self, name: &str) -> Self {
        Self::new(&self.data, name)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.data.join(&self.name).join(format!("{name}.json"))
    }

    /// The file about its spots, where a place without a folder of its own says which folders it has.
    fn spots(&self) -> PathBuf {
        self.data.join(format!("Places/{}.json", self.name))
    }

    /// It has no folder of its own and consists of others.
    fn is_joined(&self) -> bool {
        !trail::exists(self.file("export"))
            && trail::read(self.spots()).ok().and_then(|it| serde_json::from_slice::<Value>(&it).ok()).is_some_and(|it| it["joined"].is_object())
    }

    /// This folder and every one that is joined to it.
    pub fn folders(&self) -> Vec<String> {
        let joined = self.read("export").ok().map(|it| it["joined"].as_object().into_iter().flatten().map(|it| it.0.clone()).collect::<Vec<_>>());
        std::iter::once(self.name.clone()).chain(joined.into_iter().flatten()).collect()
    }

    pub fn read(&self, name: &str) -> Result<Value> {
        let path = if matches!(name, "export" | "montage") && self.is_joined() { self.spots() } else { self.file(name) };
        let text = trail::read(&path).with_context(|| format!("{}", path.display()))?;
        serde_json::from_slice(&text).with_context(|| format!("{}", path.display()))
    }

    /// A file of this location and the ones it borrows from.
    pub fn files_of(&self, name: &str) -> Files {
        let borrowed = self
            .read(name)
            .ok()
            .map(|it| names(&it["from"]).into_iter().chain(names(&it["with"])).map(|it| self.beside(it).file(name)).collect::<Vec<_>>())
            .unwrap_or_default();
        std::iter::once(self.file(name)).chain(borrowed).map(|path| (path.clone(), Seen::of(&path))).collect()
    }

    fn joined(&self, export: &Value) -> Vec<Joined> {
        let mut all = Vec::new();
        for (name, places) in export["joined"].as_object().into_iter().flatten() {
            for about in places.as_array().map_or(std::slice::from_ref(places), Vec::as_slice) {
                all.push(Joined {
                    here: self.beside(name),
                    at: vector(&floats(&about["at"])).unwrap_or_default(),
                    yaw: number(about, "yaw").unwrap_or(0.0),
                    about: about.clone(),
                });
            }
        }
        all
    }

    /// Where things stand: as the room builder wrote it, or as somebody reviewed it. The first one that is there counts.
    fn layouts(&self, own: &Path) -> [PathBuf; 2] {
        [own.join(format!("raw/Game/{}/layout.json", self.name)), self.file("layout")]
    }

    /// `own` is the folder that the room builder writes to.
    pub fn describe(&self, own: &Path) -> Result<Described> {
        let (export, montage) = (self.read("export")?, self.read("montage")?);
        let mut out = Described::default();
        let mut count = 0;
        // A place without a folder of its own has nothing but what is joined in it.
        let own_part = (!self.is_joined()).then(|| (self.clone(), None));
        let mut first = own_part.is_some().then(|| montage.clone());
        for (here, part) in own_part.into_iter().chain(self.joined(&export).into_iter().map(|part| (part.here.clone(), Some(part)))) {
            let [brought, reviewed] = here.layouts(own);
            let layout = if trail::exists(&brought) { brought } else { reviewed };
            let layout: Value = serde_json::from_slice(
                &trail::read(&layout).with_context(|| format!("nobody brought {} yet. The command `bring {}` does it", here.name, here.name))?,
            )
            .with_context(|| format!("{}", layout.display()))?;
            here.stand(&layout, part.as_ref(), &mut count, &mut out)?;
            here.shine(&layout, part.as_ref(), &mut out)?;
            let own = here.read("montage")?;
            for (name, about) in moods(&own).with_context(|| format!("`moods` of {}", here.name))? {
                if let Some(stops) = about.exposure {
                    out.exposures.entry(name.clone()).or_insert(stops.exp2());
                }
                if let Some(sky) = about.sky {
                    out.skies.entry(name).or_insert(sky);
                }
            }
            first.get_or_insert(own);
        }
        // How light becomes a picture. A place of several folders can say it itself, or else the first of them does.
        let montage = if picture(&montage).is_null() { first.unwrap_or(montage) } else { montage };
        let picture = picture(&montage);
        out.weather = Weather::of(picture);
        if picture["sky"].is_object() {
            out.sky = Some(serde_json::from_value(picture["sky"].clone()).with_context(|| format!("`sky` of {}", self.name))?);
        }
        out.finish.exposure = number(picture, "exposure").unwrap_or(0.0).exp2();
        out.finish.bloom = number(picture, "bloom").unwrap_or(0.5) * 0.08;
        out.finish.vignette = number(picture, "vignette").unwrap_or(0.0);
        out.finish.curve = if picture["curve"] == "film" { Curve::Film } else { Curve::Agx };
        // The rooms from before the engine only had mist in an earlier study, and the approved picture has none.
        out.hazes = picture.get("haze").and_then(haze).into_iter().collect();
        Ok(out)
    }

    fn stand(&self, layout: &Value, part: Option<&Joined>, count: &mut usize, out: &mut Described) -> Result<()> {
        let export = self.read("export")?;
        let distant: Vec<String> = if part.is_none() {
            self.read("backdrop").ok().and_then(|it| Some(it.as_object()?.keys().cloned().collect())).unwrap_or_default()
        } else {
            Vec::new()
        };
        let dark: Vec<&str> = names(&export["noShadow"]).into_iter().chain(names(&layout["dark"])).collect();
        let movable = &export["movable"];
        let glow = Glows::new(moods(&self.read("montage")?)?.into_iter().filter(|it| !it.1.glow.is_empty()).map(|(name, it)| (name, it.glow)).collect());
        let latches: Vec<&str> = movable.as_object().into_iter().flatten().filter_map(|(_, it)| it["latch"].as_str()).collect();
        // Another part can have brought pieces of this same folder.
        let folder = format!("/Game/{}/Meshes/", self.name);
        let mut standing = Standing::default();
        out.pieces.iter().filter(|it| it.mesh.starts_with(&folder)).for_each(|it| standing.add(&it.mesh, &it.place));
        for row in layout["placements"].as_array().context("a layout without placements")? {
            let name = row[0].as_str().context("a placement without a mesh")?;
            let shown = movable[name]["shown"].as_bool().unwrap_or(true);
            if latches.contains(&name) || !shown || part.is_some_and(|it| !it.brings(name)) {
                continue;
            }
            let at = floats(&Value::from(row.as_array().context("a placement is a list")?[1..].to_vec()));
            let mut place = upright(vector(&at).context("a placement without a place")?, at.get(3).copied().unwrap_or(0.0));
            if let Some(part) = part {
                place = upright(part.at, part.yaw) * place * Affine3A::from_rotation_y(number(&part.about["tilt"], name).unwrap_or(0.0).to_radians());
            }
            let moves = movable.get(name).is_some();
            // The second of a kind that moves is `LiftLongSide_2`, as Unreal called it and scenes know it.
            let same = if moves { 1 + standing.elsewhere(&format!("{folder}{name}"), &place) } else { 1 };
            let actor = match (moves, same) {
                (false, _) => format!("{name}_{count}"),
                (true, 1) => name.to_owned(),
                (true, same) => format!("{name}_{same}"),
            };
            *count += 1;
            // A bolt belongs to its door and stands where that stands.
            for mesh in std::iter::once(name).chain(movable[name]["latch"].as_str()) {
                let far = distant.iter().any(|it| it == mesh);
                let shadow = !far && !dark.contains(&mesh);
                let mesh = format!("{folder}{mesh}");
                standing.add(&mesh, &place);
                out.pieces.push(Piece {
                    actor: actor.clone(),
                    mesh,
                    materials: Vec::new(),
                    place,
                    seen: true,
                    shadow,
                    bay: at.get(4).copied(),
                    glow: glow.clone(),
                });
            }
        }
        Ok(())
    }

    fn shine(&self, layout: &Value, part: Option<&Joined>, out: &mut Described) -> Result<()> {
        let (export, montage) = (self.read("export")?, self.read("montage")?);
        let picture = picture(&montage);
        let moods = moods(&montage)?;
        let burns = |kind: &str| moods.iter().filter_map(|(name, it)| Some((name.clone(), *it.lamps.get(kind)?))).collect::<BTreeMap<_, _>>();
        let rows = match lamps(&self.read("form").unwrap_or_default(), &montage) {
            Some(rows) => rows,
            None => layout["lights"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| Some((row[0].as_str()?.to_owned(), floats(&Value::from(row.as_array()?[1..].to_vec())))))
                .collect(),
        };
        let rows: Vec<_> = rows.into_iter().filter(|(kind, _)| part.is_none_or(|it| kind != "moon" && it.brings(kind))).collect();
        let dark = Self::dark(&rows, picture, montage.get("engine").is_some());
        for (index, (kind, row)) in rows.iter().enumerate() {
            let (mut at, mut ahead) = (vector(row).context("a lamp without a place")?, row.get(3..).and_then(vector));
            if let Some(part) = part {
                let there = upright(part.at, part.yaw);
                (at, ahead) = (there.transform_point3(at), ahead.map(|it| there.transform_vector3(it)));
            }
            let ahead = ahead.map(Vec3::normalize);
            let shadow = !dark.contains(&index);
            if kind == "moon" {
                let moon = &picture["moon"];
                let power = vector(&floats(&moon["color"])).unwrap_or(Vec3::ONE) * number(moon, "lux").unwrap_or(0.0);
                out.lamps.push(Shining {
                    name: "Moon".into(),
                    lamp: Lamp {
                        kind: LampKind::Sun,
                        at,
                        ahead: ahead.context("a moon that shines nowhere")?,
                        power,
                        radius: number(moon, "angle").unwrap_or(0.5).to_radians() / 2.0,
                        reach: 1e4,
                        shadow,
                        people_only: false,
                        mirrored: 1.0,
                        housing: 0.0,
                    },
                    on: None,
                    moods: burns(kind),
                });
                continue;
            }
            let about = &montage["lights"][kind.as_str()];
            let missing = || format!("montage.json of {} has a lamp {kind}, and `lights` does not say [colour, watts, size] for it", self.name);
            let (color, watts, size) = (
                vector(&floats(&about[0])).with_context(missing)?,
                about[1].as_f64().with_context(missing)? as f32,
                about[2].as_f64().with_context(missing)? as f32,
            );
            // Unreal counted them as one row, over all that is joined.
            let name = format!("{}{}_{}", kind[..1].to_uppercase(), kind[1..].to_lowercase(), out.lamps.len() + 1);
            let gain = number(&picture["gain"], kind).unwrap_or(1.0) * part.and_then(|it| number(&it.about, "gain")).unwrap_or(1.0);
            let reach = number(&picture["reach"], kind).unwrap_or(1e4);
            // The watts of Blender are lumens for a bulb and half of that for a panel, measured on a white card.
            let strength = color * watts * gain;
            let mirrored = number(&picture["mirrored"], kind).unwrap_or(1.0);
            let lamp = match ahead {
                None => Lamp {
                    kind: LampKind::Sphere,
                    at,
                    ahead: Vec3::X,
                    power: strength / (4.0 * std::f32::consts::PI),
                    radius: size.max(0.005),
                    reach,
                    shadow,
                    people_only: false,
                    mirrored,
                    housing: 0.0,
                },
                Some(ahead) => {
                    let right = ahead.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::NEG_Y);
                    let kind = LampKind::Panel { across: right * size / 2.0, up: right.cross(ahead) * size / 2.0 };
                    Lamp { kind, at, ahead, power: strength / 2.0 / PANEL, radius: 0.005, reach, shadow, people_only: false, mirrored, housing: 0.0 }
                }
            };
            let holder = export["movable"].as_object().into_iter().flatten().find(|(_, it)| names(&it["lamp"]).contains(&kind.as_str())).map(|(name, _)| name);
            let near = |piece: &Piece| Vec3::from(piece.place.translation).distance_squared(at);
            let on = holder.and_then(|name| {
                out.pieces.iter().enumerate().filter(|(_, it)| it.actor == *name).min_by(|a, b| near(a.1).total_cmp(&near(b.1))).map(|it| it.0)
            });
            out.lamps.push(Shining { name, lamp, on, moods: burns(&rows[index].0) });
        }
        Ok(())
    }

    /// Lamps without a shadow. In Unreal a shadow is so dear that `shadows` gives it to the few nearest to the `focus`, and nobody
    /// has one when it says nothing. A place of the engine has them all.
    fn dark(rows: &[(String, Vec<f32>)], picture: &Value, ours: bool) -> Vec<usize> {
        if picture["shadows"].is_null() && ours {
            return Vec::new();
        }
        let focus = vector(&floats(&picture["focus"])).unwrap_or_default();
        let mut dark = Vec::new();
        let kinds: std::collections::BTreeSet<&str> = rows.iter().map(|it| it.0.as_str()).filter(|it| *it != "moon").collect();
        for kind in kinds {
            let mut same: Vec<usize> = (0..rows.len()).filter(|index| rows[*index].0 == kind).collect();
            let far = |index: &usize| vector(&rows[*index].1).unwrap_or_default().distance(focus);
            same.sort_by(|a, b| far(a).total_cmp(&far(b)));
            dark.extend(same.into_iter().skip(picture["shadows"][kind].as_u64().unwrap_or(0) as usize));
        }
        dark
    }
}

impl Joined {
    /// Whether this mesh, or this kind of lamp, stands here.
    fn brings(&self, name: &str) -> bool {
        !names(&self.about["without"]).contains(&name) && (self.about["only"].is_null() || names(&self.about["only"]).contains(&name))
    }
}

/// Every mood that a montage names.
fn moods(montage: &Value) -> Result<BTreeMap<String, mood::About>> {
    if montage["moods"].is_null() { Ok(BTreeMap::new()) } else { Ok(serde_json::from_value(montage["moods"].clone())?) }
}

/// How light becomes a picture. A place that never saw Unreal keeps it under `engine`.
fn picture(montage: &Value) -> &Value {
    montage.get("engine").unwrap_or(&montage["unreal"])
}

fn haze(from: &Value) -> Option<Haze> {
    Some(Haze {
        at: vector(&floats(&from["at"]))?,
        radius: number(from, "radius")?,
        height: number(from, "height")?,
        density: number(from, "density")?,
        color: vector(&floats(&from["color"])).unwrap_or(Vec3::ONE),
    })
}

/// `lamps` and `lampsIn` of a room, as rows of place and direction, or none when its lamps only stand in its scene. The same as
/// tools/world/rooms/sets.py.
fn lamps(form: &Value, montage: &Value) -> Option<Vec<(String, Vec<f32>)>> {
    if montage["lamps"].is_null() && montage["lampsIn"].is_null() {
        return None;
    }
    let mut out = Vec::new();
    let mut hang = |rows: &Value, floor: Affine3A| {
        for row in rows.as_array().into_iter().flatten() {
            let Some(kind) = row[0].as_str() else { continue };
            let numbers = floats(&Value::from(row.as_array().map(|it| it[1..].to_vec()).unwrap_or_default()));
            let Some(at) = vector(&numbers).map(|it| floor.transform_point3(it)) else { continue };
            let ahead = numbers.get(3..).and_then(vector).map(|it| (floor.transform_point3(it) - at).normalize_or(Vec3::NEG_Z));
            out.push((kind.to_owned(), at.to_array().into_iter().chain(ahead.into_iter().flat_map(|it| it.to_array())).collect()));
        }
    };
    hang(&montage["lamps"], Affine3A::IDENTITY);
    for (set, rows) in montage["lampsIn"].as_object().into_iter().flatten() {
        for floor in floors(form, set) {
            hang(rows, floor);
        }
    }
    Some(out)
}

/// Every spot where the set `name` stands.
fn floors(form: &Value, name: &str) -> Vec<Affine3A> {
    let Some(set) = form["sets"].as_array().into_iter().flatten().find(|it| it["name"] == name) else { return Vec::new() };
    let spot = |it: &Value| {
        let it = floats(it);
        upright(vector(&it).unwrap_or_default(), it.get(3).copied().unwrap_or(0.0))
    };
    let own: Vec<Affine3A> = match set["places"].as_array() {
        Some(places) => places.iter().map(spot).collect(),
        None => vec![spot(&set["at"])],
    };
    match set["in"].as_str() {
        Some(other) => floors(form, other).into_iter().flat_map(|floor| own.iter().map(move |it| floor * *it).collect::<Vec<_>>()).collect(),
        None => own,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// How a piece got its name before there was a [`Standing`]: by a walk over everything that was there.
    fn by_walking(before: &[Piece], count: usize, mesh: &str, place: Affine3A, moves: bool) -> String {
        let name = mesh.rsplit('/').next().unwrap();
        let same = 1 + before.iter().filter(|it| moves && it.place != place && it.mesh == mesh).count();
        match (moves, same) {
            (false, _) => format!("{name}_{count}"),
            (true, 1) => name.to_owned(),
            (true, same) => format!("{name}_{same}"),
        }
    }

    #[test]
    fn a_piece_has_the_name_that_a_walk_over_all_of_them_gives() {
        let data = std::env::temp_dir().join(format!("heaven-location-{}", std::process::id()));
        let write = |name: &str, what: Value| {
            std::fs::create_dir_all(data.join(name).parent().unwrap()).unwrap();
            std::fs::write(data.join(name), what.to_string()).unwrap();
        };
        // The hall stands there twice, the second time where the first one is, and a third time elsewhere.
        write("Places/All.json", json!({"joined": {"Hall": [{}, {}, {"at": [50, 0, 0], "yaw": 90}], "Cellar": {"at": [0, 9, 0]}}}));
        let mut rows = vec![
            json!(["Wall", 0, 0, 0]),
            json!(["Door", 1, 0, 0]),
            json!(["Door", 2, 0, 0]),
            // On the same spot as the first, also with the other zero.
            json!(["Door", 1, 0, 0]),
            json!(["Door", 1, -0.0, 0]),
            json!(["Bolt", 7, 7, 7]),
            json!(["Door", 3, 0, 0, 45]),
            json!(["Wall", 0, 0, 0]),
        ];
        rows.extend((0..300).map(|it| json!([(["Post", "Tree", "Wall"][it % 3]), (it * 7 % 90), (it / 90), 0])));
        for name in ["Hall", "Cellar"] {
            write(&format!("{name}/layout.json"), json!({ "placements": rows }));
            write(&format!("{name}/montage.json"), json!({}));
            write(&format!("{name}/export.json"), json!({"movable": {"Door": {"latch": "Bolt"}, "Post": {}, "Tree": {}}}));
        }
        let [alone, all] = ["Hall", "All"].map(|it| Location::new(&data, it).describe(&data).unwrap().pieces);
        std::fs::remove_dir_all(&data).unwrap();
        let names: Vec<_> = alone.iter().take(11).map(|it| (it.mesh.rsplit('/').next().unwrap(), it.actor.as_str())).collect();
        // With every door comes its bolt, under the name of the door.
        let doors = ["Door", "Door_2", "Door_2", "Door_2", "Door_5"].into_iter().flat_map(|it| [("Door", it), ("Bolt", it)]);
        assert_eq!(names[0], ("Wall", "Wall_0"));
        assert_eq!(names[1..], doors.collect::<Vec<_>>());
        assert_eq!((alone.len(), all.len()), (312, 4 * 312));
        for pieces in [alone, all] {
            let mut count = 0;
            for (index, it) in pieces.iter().enumerate() {
                if it.mesh.ends_with("/Bolt") {
                    assert_eq!(it.actor, pieces[index - 1].actor);
                    continue;
                }
                assert_eq!(it.actor, by_walking(&pieces[..index], count, &it.mesh, it.place, !it.mesh.ends_with("/Wall")), "piece {index}");
                count += 1;
            }
        }
    }

    #[test]
    fn a_place_that_is_no_number_equals_none() {
        let [here, nowhere] = [0.0, f32::NAN].map(|it| Affine3A::from_translation(Vec3::X * it));
        let mut standing = Standing::default();
        [here, here, nowhere].iter().for_each(|it| standing.add("post", it));
        assert_eq!([here, nowhere].map(|it| standing.elsewhere("post", &it)), [1, 3]);
        assert_eq!(standing.elsewhere("tree", &here), 0);
    }
}
