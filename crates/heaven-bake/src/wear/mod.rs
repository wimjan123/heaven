//! Fit garments from a reference body to a wearer, resolve layers and omit hidden faces.
//! Each result uses the same raw format as an exported garment.

pub mod around;
pub mod art;
pub mod edge;
mod fall;
pub mod faults;
mod hide;
mod layers;
mod near;
mod piece;
mod seams;
mod skin;
mod write;

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_asset::trail;
use rayon::prelude::*;

use crate::Store;
use layers::Laid;
pub use near::{Near, ways};
use piece::Piece;
pub use piece::Section;
use skin::{Base, Wearer};

/// Raise this when the same pieces should come out differently.
const VERSION: u32 = 33;
/// The same for what only cloth that one sees through has, and lace along an opening. Everything else keeps its files.
const OPEN: u32 = 2;
/// So many files of worn pieces stay. The oldest go first.
const STAY: usize = 600;
/// And whatever somebody put on in this time.
const WORN_NOW: Duration = Duration::from_secs(300);

/// What one part of a piece is made of, as far as its shape cares.
#[derive(Clone, Debug)]
pub struct Stuff {
    /// The name of the part in the piece, such as `Cloth`.
    pub part: String,
    /// 0 for cloth that spans every hollow, and 1 for one that follows the skin.
    pub stretch: f32,
    /// Metres.
    pub thick: f32,
    /// One looks through it, so nothing under it may go.
    pub clear: bool,
}

/// A piece with where it belongs between the others.
#[derive(Clone, Debug)]
pub struct Wears {
    pub piece: String,
    /// From the skin outwards.
    pub layer: u32,
    /// It lies close, and presses what is loose below it in.
    pub close: bool,
    /// For a shoe: how high its heel is, and how much of that the toes stand on as well, in centimetres.
    pub heel: Option<[f32; 2]>,
    pub stuff: Vec<Stuff>,
    /// Where artwork goes on what most of it is made of. Each has a material behind those of the parts, in this order.
    pub art: Vec<art::Place>,
    /// Lace along its openings, with materials behind those.
    pub edges: Vec<edge::Place>,
    /// Its pattern goes on over the seams: a stripe that lies level, or a knit with stitches that one can count.
    pub along: bool,
}

/// Where the files of worn pieces are, as names of the engine. Their names say everything that is in them.
pub const WORN: &str = "/Game/Worn/";

impl Store {
    /// The folder that worn pieces are written to.
    pub(crate) fn worn_root(&self) -> std::path::PathBuf {
        self.worn.as_deref().or(self.own.as_deref()).unwrap_or(&self.shared).join("raw")
    }

    /// The parts of a piece, in the order of the materials that its worn file asks for. Behind them comes one for each place with artwork.
    pub fn sections(&self, piece: &str) -> Result<Vec<Section>> {
        Ok(self.raw(&Piece::asset(piece))?.header::<piece::About>()?.sections)
    }

    /// The names of the raw files of these pieces on somebody, in the same order. Made when nobody wore them so before.
    pub fn worn(&self, who: &str, body: &str, face: &str, wears: &[Wears]) -> Result<Vec<String>> {
        let mut told = format!("{VERSION} {} {} {}", self.stamp(skin::SKIN)?, self.stamp(body)?, self.stamp(face)?);
        for it in wears {
            told += &format!(" {} {} {} {} {:?} {:?}", it.piece, self.stamp(&Piece::asset(&it.piece))?, it.layer, it.close, it.heel, it.stuff);
            // A piece without any keeps the name that it had.
            if !it.art.is_empty() {
                told += &format!(" art {} {:?}", art::VERSION, it.art);
            }
            if it.along {
                told += &format!(" along {}", seams::VERSION);
            }
            if !it.edges.is_empty() || it.stuff.iter().any(|it| it.clear) {
                told += &format!(" {OPEN} {:?}", it.edges);
            }
        }
        let key = format!("{:016x}", crate::short(&told));
        let names: Vec<String> = wears.iter().map(|it| format!("/Game/Worn/{who}/{}.{key}", it.piece)).collect();
        self.wears_now(who, &key);
        if names.iter().all(|it| self.raw_path(it).exists()) {
            return Ok(names);
        }
        let start = Instant::now();
        [skin::SKIN, body, face]
            .into_iter()
            .map(str::to_owned)
            .chain(wears.iter().map(|it| Piece::asset(&it.piece)))
            .for_each(|it| trail::whole(&self.raw_path(&it)));
        let base = Base::open(self)?;
        // On a heel her foot slopes, and her stockings with it.
        let heel = wears.iter().find_map(|it| it.heel).filter(|[lift, platform]| lift - platform > 0.3);
        let flat = Wearer::open(self, &base, body, face)?;
        let wearer = heel.map_or_else(|| flat.clone(), |heel| Arc::new(flat.on_heels(&base, heel)));
        let pieces: Vec<Arc<Piece>> = wears.par_iter().map(|it| Piece::open(self, &base, &it.piece)).collect::<Result<_>>()?;
        let read = start.elapsed();
        let mut laid: Vec<Laid> = pieces
            .par_iter()
            .zip(wears)
            .map(|(piece, wears)| self.alone(&base, &wearer, piece, wears, &format!("{} {} {heel:?}", self.stamp(body)?, self.stamp(face)?)))
            .collect::<Result<_>>()?;
        let shoes: Vec<&Laid> = laid.iter().filter(|it| it.firm).collect();
        let wearer = if shoes.is_empty() { wearer } else { Arc::new(wearer.in_shoes(&base, &shoes)) };
        let alone = start.elapsed();
        layers::sort(&wearer, &mut laid);
        let sorted = start.elapsed();
        let hidden = hide::hide(&base, &wearer, &laid);
        let seen = start.elapsed();
        let bones = skin::bones(self, body)?;
        let root = self.worn_root();
        laid.par_iter().zip(&names).enumerate().try_for_each(|(index, (it, name))| {
            let (file, about) = write::write(&base, &wearer, &flat, &laid, index, &hidden, &bones, name)?;
            file.save(&root.join(crate::file(name)), "cloth", &about).with_context(|| format!("putting {} on {who}", it.piece.name))
        })?;
        if std::env::var_os("HEAVEN_WEAR").is_some() {
            let [a, b, c, d, e] = [read, alone - read, sorted - alone, seen - sorted, start.elapsed() - seen].map(|it| it.as_secs_f32() * 1e3);
            println!("{who} puts on {} pieces: {a:.0} ms to read, {b:.0} to fit, {c:.0} to lay over each other, {d:.0} to hide, {e:.0} to write", wears.len());
        }
        sweep(&root.join("Game/Worn"), STAY);
        Ok(names)
    }

    /// Notes that somebody has the files with this key on from now. Their own time says when they were made and may not change, because
    /// what was baked from them goes by that. Where nothing can be written nothing is swept either.
    pub(crate) fn wears_now(&self, who: &str, key: &str) {
        let folder = self.worn_root().join("Game/Worn").join(who);
        let _ = std::fs::create_dir_all(&folder);
        if let Ok(mark) = std::fs::File::create(folder.join(format!(".{key}"))) {
            let _ = mark.set_modified(SystemTime::now());
        }
    }
}

/// Somebody's whole skin with the joints that carry it, without what is left out under some clothes.
pub struct Skin {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// What each point follows the most.
    pub joints: Vec<String>,
    base: Arc<Base>,
}

impl Skin {
    pub fn now(&self, joints: &HashMap<&str, glam::Affine3A>) -> Vec<Vec3> {
        let bones: Vec<glam::Affine3A> = self.base.bones.iter().map(|name| joints.get(name.as_str()).copied().unwrap_or_default()).collect();
        self.points
            .par_iter()
            .zip(&self.base.joints)
            .zip(&self.base.weights)
            .map(|((at, joints), weights)| {
                joints.iter().zip(weights).filter(|it| *it.1 > 0.0).map(|(joint, share)| bones[usize::from(*joint)].transform_point3(*at) * *share).sum()
            })
            .collect()
    }
}

impl Store {
    /// Clothed half-width and half-depth at hips, waist and chest, used for arm clearance.
    pub fn trunk(&self, body: &str) -> Result<[[f32; 2]; 3]> {
        // A skirt or the end of a jacket stands off the hips further than a shirt off the chest.
        const CLOTHES: [[f32; 2]; 3] = [[0.045, 0.030], [0.030, 0.022], [0.022, 0.018]];
        let it = crate::cloth::Body::open(&self.raw_path(body))?;
        let (low, high) = (it.at("pelvis")?, it.at("spine_05")?);
        let names = skin::limbs(&it.bones);
        Ok([(0.0, CLOTHES[0]), (0.45, CLOTHES[1]), (1.0, CLOTHES[2])].map(|(share, clothes)| {
            let middle = low.lerp(high, share);
            let near = it
                .points
                .iter()
                .enumerate()
                .filter(|(k, at)| (at.z - middle.z).abs() < 0.02 && skin::limb(&names, &it.joints[*k], &it.weights[*k])[..2].iter().sum::<f32>() < 0.3);
            let [wide, deep] = near.fold([0.0f32; 2], |[x, y], (_, at)| [x.max((at.x - middle.x).abs()), y.max((at.y - middle.y).abs())]);
            [wide + clothes[0], deep + clothes[1]]
        }))
    }

    /// Her skin under some of the files that [`Store::worn`] gave.
    pub fn skin_under(&self, body: &str, face: &str, files: &[String]) -> Result<Skin> {
        let base = Base::open(self)?;
        let wearer = Wearer::open(self, &base, body, face)?;
        let (mut gone, mut points) = (vec![false; base.points.len()], wearer.points.clone());
        for file in files {
            let file = self.raw(file)?;
            if file.has("foot") {
                file.get::<u32>("foot")?.iter().zip(file.get::<Vec3>("foot_at")?).for_each(|(k, at)| points[*k as usize] = *at);
            }
            if file.has("covers") {
                file.get::<u32>("covers")?.iter().for_each(|k| gone[wearer.body[*k as usize] as usize] = true);
                file.get::<u32>("covers_face")?.iter().filter_map(|k| wearer.face[*k as usize]).for_each(|k| gone[k as usize] = true);
            }
        }
        let joints = base.joints.iter().map(|it| base.bones[usize::from(it[0])].clone()).collect();
        Ok(Skin {
            points,
            normals: wearer.ways.clone(),
            triangles: base.triangles.iter().filter(|t| !t.iter().all(|k| gone[*k as usize])).copied().collect(),
            joints,
            base,
        })
    }
}

/// The cloth of a piece on somebody with nothing under it, by everything that decides about that. She keeps on most of what she
/// wears when she changes one thing.
static ALONE: LazyLock<Mutex<HashMap<String, Arc<Vec<Vec3>>>>> = LazyLock::new(Mutex::default);
/// So many of them stay in memory, at 60 kB each.
const KNOWN: usize = 512;

impl Store {
    fn alone(&self, base: &Base, wearer: &Wearer, piece: &Arc<Piece>, wears: &Wears, who: &str) -> Result<Laid> {
        let key = format!("{who} {} {:?}", self.stamp(&Piece::asset(&piece.name))?, wears.stuff.first());
        let all = || ALONE.lock().unwrap_or_else(|it| it.into_inner());
        let known = all().get(&key).cloned();
        let it = Laid::new(base, wearer, piece.clone(), wears, known.as_deref())?;
        if known.is_none() {
            let mut all = all();
            if all.len() >= KNOWN {
                all.clear();
            }
            all.insert(key, Arc::new(it.points.clone()));
        }
        Ok(it)
    }
}

/// Lets go of what nobody wore for the longest time, with what was baked from it. What somebody put on in the last minutes stays, however
/// much there is: between hearing that it is there and reading it, another one can put on a hundred things.
fn sweep(folder: &std::path::Path, stay: usize) {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().flat_map(|it| std::fs::read_dir(it.path()).into_iter().flatten().flatten());
    let (mut marks, mut all) = (HashMap::new(), Vec::new());
    for it in files {
        let (path, name) = (it.path(), it.file_name().to_string_lossy().into_owned());
        let Some(time) = it.metadata().ok().and_then(|it| it.modified().ok()) else { continue };
        // A mark is `.key`, and a file `Piece.key.heav`.
        match name.strip_prefix('.') {
            Some(key) => {
                marks.insert(path.with_file_name(key), time);
            }
            None => all.push((time, path)),
        }
    }
    let whose = |path: &std::path::Path| Some(path.with_file_name(path.file_stem()?.to_str()?.rsplit_once('.')?.1));
    for (time, path) in &mut all {
        if let Some(used) = whose(path).and_then(|it| marks.get(&it)) {
            *time = (*time).max(*used);
        }
    }
    all.sort();
    let gone = all.len().saturating_sub(stay);
    for (_, path) in all[..gone].iter().filter(|it| it.0.elapsed().is_ok_and(|it| it > WORN_NOW)) {
        let _ = std::fs::remove_file(path);
    }
    // And the marks of what is gone.
    let left: std::collections::HashSet<_> = all.iter().filter(|it| it.1.exists()).filter_map(|it| whose(&it.1)).collect();
    for (key, time) in marks {
        if !left.contains(&key) && time.elapsed().is_ok_and(|it| it > WORN_NOW) {
            let _ = std::fs::remove_file(key.with_file_name(format!(".{}", key.file_name().unwrap_or_default().to_string_lossy())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somebody put on an outfit that lay there for hours, and it went before she had it on, because its files were the oldest.
    #[test]
    fn what_somebody_puts_on_again_is_not_the_oldest_any_more() {
        let root = std::env::temp_dir().join(format!("heaven-worn-{}", std::process::id()));
        let store = Store::new(&root);
        let folder = root.join("raw/Game/Worn/Sample");
        std::fs::create_dir_all(&folder).unwrap();
        let old = |hours: u64, name: &str| {
            std::fs::File::create(folder.join(name)).unwrap().set_modified(SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap()
        };
        (old(9, "Clogs.aa.heav"), old(9, ".aa"), old(8, "Clogs.bb.heav"), old(8, "Tights.bb.heav"), old(8, ".bb"), old(7, "SK_Sample.cc.heav"));
        store.wears_now("Sample", "aa");
        let made = folder.join("Clogs.aa.heav").metadata().unwrap().modified().unwrap();
        assert!(made.elapsed().unwrap().as_secs() > 8 * 3600, "its own time changed, so everything would be baked again");
        let there = || {
            let mut all: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|it| it.unwrap().file_name().into_string().unwrap()).collect();
            all.sort();
            all
        };
        sweep(&root.join("raw/Game/Worn"), 2);
        assert_eq!(there(), [".aa", "Clogs.aa.heav", "SK_Sample.cc.heav"]);
        sweep(&root.join("raw/Game/Worn"), 0);
        assert_eq!(there(), [".aa", "Clogs.aa.heav"], "she has it on");
        std::fs::remove_dir_all(root).unwrap();
    }
}
