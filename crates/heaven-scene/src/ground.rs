//! A place for somebody who walks in it: what is solid, which doors he can use and where he begins. It reads the same files as
//! [`crate::place`] and never touches the card.

use std::{
    collections::{HashMap, hash_map::Entry},
    path::Path,
    sync::Arc,
};

use anyhow::{Context, Result};
use glam::{Affine3A, Quat, Vec3};
use heaven_asset::{live::Kept, raw};
use heaven_bake::{Store, axes};
use serde_json::Value;

use crate::{
    atlas::{Atlas, Home, Lies},
    location::Location,
    solid::{Fetch, Origin, Shape, Solids, Triangle},
};

/// Something that somebody can use, such as a door.
#[derive(Clone, Debug, Default)]
pub struct Control {
    /// The name of its actor, such as `Door`.
    pub name: String,
    pub mesh: String,
    /// Such as `DoorBolt`.
    pub latch: String,
    pub place: Affine3A,
    pub prompt: String,
    /// Degrees to the left that a door on a hinge turns, and metres along its X that one slides.
    pub swing: f32,
    pub slide: f32,
    /// How far the bolt goes to free the door.
    pub throw: Vec3,
    pub locked: bool,
    /// Half of its size as it stands, and the middle of that.
    pub half: Vec3,
    pub middle: Vec3,
    /// Its parts among the solids: the leaf, and the bolt on it.
    pub pieces: Vec<usize>,
}

impl Control {
    /// Whether a scene means this one. A plan numbers the things that it moves, such as `Door_0`, and somebody who uses a door knows it
    /// without a number.
    pub fn is(&self, name: &str) -> bool {
        let short = self.mesh.rsplit('/').next().and_then(|it| it.split('.').next()).unwrap_or_default();
        self.name == name || (!self.name.ends_with(|last: char| last.is_ascii_digit()) && name.strip_suffix("_0") == Some(short))
    }
}

/// Everything about a place that matters to somebody in it.
pub struct Ground {
    pub name: String,
    pub solids: Solids,
    pub controls: Vec<Control>,
    /// What only a scene moves, such as the doors of a lift: the actor, its shape and its number among the solids.
    pub loose: Vec<(String, String, usize)>,
    /// Pieces that stand elsewhere than their map has them, such as an open door.
    pub arranged: Vec<(String, Affine3A)>,
    /// Where the player begins when nothing else says so.
    pub start: Option<Lies>,
}

fn number(from: &Value) -> f32 {
    from.as_f64().unwrap_or(0.0) as f32
}

fn text(from: &Value) -> String {
    from.as_str().unwrap_or_default().to_owned()
}

/// The bounds of a mesh on its own axes, without its triangles.
fn bounds(store: &Store, mesh: &str) -> Result<(Vec3, Vec3)> {
    static KNOWN: Kept<(Vec3, Vec3)> = Kept::new();
    KNOWN
        .of(&store.raw_path(mesh), || {
            let blobs = store.raw(mesh)?;
            let about: raw::Skin = blobs.header()?;
            let from = axes::From::read(&about.axes);
            let [a, b] = about.bounds.map(|it| from.point(it));
            Ok((a.min(b), a.max(b)))
        })
        .map(|it| *it)
}

pub(crate) fn triangles(store: &Store, mesh: &str) -> Result<Vec<Triangle>> {
    let blobs = store.solid(mesh)?;
    let about: raw::Skin = blobs.header()?;
    let from = axes::From::read(&about.axes);
    let points: Vec<Vec3> = blobs.get::<[f32; 3]>("points")?.iter().map(|it| from.point(*it)).collect();
    Ok(blobs
        .get::<[u32; 3]>("indices")
        .map(<[_]>::to_vec)
        .or_else(|_| blobs.get::<u32>("indices").map(|it| it.chunks_exact(3).map(|it| [it[0], it[1], it[2]]).collect()))?
        .iter()
        .filter_map(|it| Some([*points.get(it[0] as usize)?, *points.get(it[1] as usize)?, *points.get(it[2] as usize)?]))
        .collect())
}

fn fetch(store: &Store) -> Fetch {
    let store = store.clone();
    Arc::new(move |mesh| triangles(&store, mesh).inspect_err(|why| eprintln!("nobody bumps into {mesh}: {why:#}")).ok())
}

/// The file of a mesh as it is now. One that is not there has no source, and nobody else gets what came of it.
fn origin(store: &Store) -> Origin {
    let store = store.clone();
    Arc::new(move |mesh| Some((store.raw_path(mesh), store.stamp(mesh).ok()?)))
}

impl Ground {
    /// `data` is the folder BuildData, and `own` the one that the room builder writes to.
    pub fn open(store: &Store, data: &Path, own: &Path, atlas: &Atlas, name: &str) -> Result<Self> {
        let home =
            atlas.find(name).with_context(|| format!("there is no place {name}. There is {}", atlas.places.keys().cloned().collect::<Vec<_>>().join(", ")))?;
        let mut made = if home.boxes.is_empty() { location(store, &Location::new(data, name), own)? } else { technical(name, home) };
        for moved in &home.moved {
            let found = (0..made.solids.len()).find(|it| {
                let last = made.solids.name(*it).rsplit('/').next().and_then(|it| it.split('#').next()).unwrap_or_default();
                last == moved.piece && Vec3::from(made.solids.place(*it).translation).distance(moved.at) < 0.3
            });
            if let Some(piece) = found {
                let place = Affine3A::from_translation(moved.by) * made.solids.place(piece);
                made.solids.shift(piece, place);
                made.arranged.push((moved.piece.clone(), place));
            }
        }
        made.start = home.spots.get("start").or(home.spots.values().next()).map(|it| it.lies);
        made.solids.ready();
        Ok(made)
    }

    fn empty(name: &str, solids: Solids) -> Self {
        Self { name: name.into(), solids, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None }
    }

    /// Puts down something that a scene brings along and that carries people, such as fresh snow. It is hidden until somebody says that it is
    /// there. Gives its number among the solids.
    pub fn bring(&mut self, store: &Store, mesh: &str) -> Result<usize> {
        let piece = self.solids.stand(mesh, Affine3A::IDENTITY, bounds(store, mesh)?, true);
        self.solids.hide(piece, true);
        Ok(piece)
    }

    /// The actor with this shape that stands nearest to a spot, for a thing of a scene that means a piece of its place.
    pub fn called(&self, shape: &str, near: Vec3) -> Option<&str> {
        let last = |mesh: &str| mesh.rsplit('/').next().and_then(|it| it.split('.').next()).map(str::to_owned);
        let doors = self.controls.iter().filter(|it| last(&it.mesh).as_deref() == Some(shape)).map(|it| (it.name.as_str(), Vec3::from(it.place.translation)));
        let loose = self.loose.iter().filter(|it| it.1 == shape).map(|it| (it.0.as_str(), Vec3::from(self.solids.place(it.2).translation)));
        doors.chain(loose).min_by(|a, b| a.1.distance(near).total_cmp(&b.1.distance(near))).map(|it| it.0)
    }
}

/// Only boxes, out of BuildData/Places. For a place that has no shape yet, and for tests of how somebody walks.
fn technical(name: &str, home: &Home) -> Ground {
    let sizes: Vec<Vec3> = home.boxes.iter().map(|it| it.size).collect();
    // Another place has a `box#0` too, of another size, so these shapes are never common.
    let fetch: Fetch = Arc::new(move |mesh| mesh.rsplit('#').next()?.parse::<usize>().ok().map(|it| Shape::block(Vec3::ZERO, sizes[it])));
    let mut made = Ground::empty(name, Solids::new(fetch));
    for (index, block) in home.boxes.iter().enumerate() {
        let place = Affine3A::from_rotation_translation(Quat::from_rotation_z(block.lies.yaw), block.lies.point(block.at));
        // A piece that somebody can move goes by its name, and only such a piece may move.
        let mesh = if block.piece.is_empty() { format!("box#{index}") } else { format!("box/{}#{index}", block.piece) };
        made.solids.stand(&mesh, place, (-block.size / 2.0, block.size / 2.0), !block.piece.is_empty());
    }
    made
}

/// A place that BuildData describes piece by piece.
fn location(store: &Store, here: &Location, own: &Path) -> Result<Ground> {
    let mut made = Ground::empty(&here.name, Solids::common(fetch(store), origin(store)));
    // A thousand pieces come from a few folders, and each of those says once what is far away and what of it moves.
    let mut folders: HashMap<String, (Value, Value)> = HashMap::new();
    for piece in here.describe(own)?.pieces {
        let last = piece.mesh.rsplit('/').next().unwrap_or_default();
        // What stands here can come from another folder, which says itself what of it moves.
        let from = piece.mesh.split('/').nth(2).unwrap_or(&here.name);
        let (backdrop, export) = match folders.entry(from.to_owned()) {
            Entry::Occupied(it) => it.into_mut(),
            Entry::Vacant(it) => {
                let from = here.beside(from);
                it.insert((from.read("backdrop").unwrap_or_default(), from.read("export")?))
            }
        };
        if backdrop.get(last).is_some() {
            continue;
        }
        let movable = &export["movable"];
        let Ok(bounds) = bounds(store, &piece.mesh).inspect_err(|why| eprintln!("{why:#}")) else { continue };
        let about = &movable[last];
        let holder = movable.as_object().into_iter().flatten().find(|(_, it)| it["latch"] == last);
        // Whoever packs the game takes the triangles along, also of what nobody walks past now.
        if heaven_asset::trail::is_on() {
            store.bake_solid(&piece.mesh)?;
        }
        let index = made.solids.stand(&piece.mesh, piece.place, bounds, about.is_object() || holder.is_some());
        if about["swing"].is_number() || about["slide"].is_number() {
            let throw: Vec<f32> = about["throw"].as_array().into_iter().flatten().map(number).collect();
            made.controls.push(Control {
                name: piece.actor.clone(),
                mesh: piece.mesh.clone(),
                latch: text(&about["latch"]),
                place: piece.place,
                prompt: text(&about["prompt"]),
                swing: number(&about["swing"]),
                slide: number(&about["slide"]),
                throw: if throw.len() == 3 { Vec3::from_slice(&throw) } else { Vec3::ZERO },
                locked: about["locked"].as_bool().unwrap_or(false),
                half: (bounds.1 - bounds.0) / 2.0,
                middle: piece.place.transform_point3((bounds.0 + bounds.1) / 2.0),
                pieces: vec![index],
            });
        } else if let Some((holder, _)) = holder {
            // A bolt rides on its door and stops nobody.
            made.solids.hide(index, true);
            if let Some(door) = made.controls.iter_mut().rfind(|it| it.name == *holder || it.name == piece.actor) {
                door.pieces.push(index);
            }
        } else if about.is_object() {
            made.loose.push((piece.actor.clone(), last.split('.').next().unwrap_or_default().into(), index));
        }
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use heaven_asset::blob::Writer;
    use serde_json::json;

    use super::*;

    /// Two folders in one place, of which the second stands a quarter turned and says itself what of it moves.
    #[test]
    fn each_folder_says_what_of_it_moves_and_what_is_far_away() {
        let folder = std::env::temp_dir().join(format!("heaven-ground-{}", std::process::id()));
        let data = folder.join("BuildData");
        let write = |name: &str, what: Value| {
            std::fs::create_dir_all(data.join(name).parent().unwrap()).unwrap();
            std::fs::write(data.join(name), what.to_string()).unwrap();
        };
        write("Places/Both.json", json!({"joined": {"Hall": {}, "Cellar": {"at": [0, 0, -3], "yaw": 90}}, "spots": {"start": {"at": [1, 2, 0]}}}));
        for (name, rows, export) in [
            ("Hall", json!([["Walls", 0, 0, 0], ["Hill", 0, 90, 0], ["Door", 2, 0, 0]]), json!({"movable": {"Door": {"rides": "Walls"}}})),
            ("Cellar", json!([["Door", 1, 0, 0]]), json!({"movable": {"Door": {"swing": 90, "latch": "Bolt"}}})),
        ] {
            write(&format!("{name}/layout.json"), json!({ "placements": rows }));
            write(&format!("{name}/montage.json"), json!({}));
            write(&format!("{name}/export.json"), export);
            for mesh in ["Walls", "Hill", "Door", "Bolt"] {
                let mut writer = Writer::default();
                writer.put("points", "f32x3", &[[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.1, 2.0]]).put("indices", "u32x3", &[[0u32, 1, 2]]);
                let about = raw::Skin { axes: "engine".into(), bounds: [[0.0; 3], [1.0, 0.1, 2.0]], ..Default::default() };
                writer.save(&folder.join(format!("raw/Game/{name}/Meshes/{mesh}.heav")), "mesh", &about).unwrap();
            }
        }
        write("Hall/backdrop.json", json!({"Hill": {}}));
        let ground = Ground::open(&Store::new(&folder), &data, &folder, &Atlas::open(&data).unwrap(), "Both").unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let mut stands: Vec<_> = (0..ground.solids.len()).map(|it| ground.solids.name(it)).collect();
        stands.sort_unstable();
        assert_eq!(stands, ["/Game/Cellar/Meshes/Bolt", "/Game/Cellar/Meshes/Door", "/Game/Hall/Meshes/Door", "/Game/Hall/Meshes/Walls"]);
        let [door] = &ground.controls[..] else { panic!("only the door of the cellar opens: {:?}", ground.controls) };
        assert_eq!((door.mesh.as_str(), door.latch.as_str(), door.pieces.len()), ("/Game/Cellar/Meshes/Door", "Bolt", 2));
        assert_eq!((ground.loose.len(), ground.loose[0].1.as_str()), (1, "Door"), "a scene moves the one in the hall");
        assert_eq!(ground.called("Door", Vec3::new(2.0, 0.0, 0.0)), Some(ground.loose[0].0.as_str()));
        assert_eq!(ground.called("Door", Vec3::new(0.0, 1.0, -3.0)), Some(door.name.as_str()));
        let at = Vec3::from(door.place.translation);
        assert!(at.abs_diff_eq(Vec3::new(0.0, 1.0, -3.0), 1e-4), "it stands at {at}");
    }

    #[test]
    fn two_grounds_have_one_shape_until_its_file_changes() {
        let folder = std::env::temp_dir().join(format!("heaven-ground-common-{}", std::process::id()));
        let data = folder.join("BuildData");
        let write = |name: &str, what: Value| {
            std::fs::create_dir_all(data.join(name).parent().unwrap()).unwrap();
            std::fs::write(data.join(name), what.to_string()).unwrap();
        };
        write("Places/Hall.json", json!({"spots": {"start": {"at": [0, 0, 0]}}}));
        for (name, size) in [("BoxA", 2.0), ("BoxB", 4.0)] {
            write(&format!("Places/{name}.json"), json!({"spots": {"start": {"at": [0, 0, 0]}}, "boxes": [{"at": [0, 0, 0], "size": [size, size, size]}]}));
        }
        write("Hall/layout.json", json!({"placements": [["Floor", 0, 0, 0]]}));
        write("Hall/montage.json", json!({}));
        write("Hall/export.json", json!({}));
        let floor = |high: f32| {
            let mut writer = Writer::default();
            writer.put("points", "f32x3", &[[-1.0f32, -1.0, high], [1.0, -1.0, high], [0.0, 1.0, high]]).put("indices", "u32x3", &[[0u32, 1, 2]]);
            let about = raw::Skin { axes: "engine".into(), bounds: [[-1.0, -1.0, high], [1.0, 1.0, high]], ..Default::default() };
            writer.save(&folder.join("raw/Game/Hall/Meshes/Floor.heav"), "mesh", &about).unwrap();
        };
        let open = |name: &str| Ground::open(&Store::new(&folder), &data, &folder, &Atlas::open(&data).unwrap(), name).unwrap();
        let high = |ground: &Ground| ground.solids.floor(Vec3::ZERO, 5.0, 5.0, 0.1).unwrap().high;
        floor(0.0);
        let first = open("Hall");
        assert!(!first.solids.is_here(0));
        assert_eq!(high(&first), 0.0);
        let second = open("Hall");
        assert!(second.solids.is_here(0), "the first one read it already");
        floor(1.0);
        let edited = open("Hall");
        assert!(!edited.solids.is_here(0));
        assert_eq!([&first, &second, &edited].map(high), [0.0, 0.0, 1.0]);
        // Both have a `box#0`.
        let boxes = [open("BoxA"), open("BoxB")];
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!([boxes[0].solids.name(0), boxes[1].solids.name(0)], ["box#0"; 2]);
        assert_eq!(boxes.each_ref().map(high), [1.0, 2.0]);
    }
}
