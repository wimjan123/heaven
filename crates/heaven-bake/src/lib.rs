//! Turns raw exports into packs, once for every content.
//!
//! Ask [`Store`] for what you need. It looks whether the pack is there and still belongs to the raw file, and bakes it otherwise.

#![forbid(unsafe_code)]

pub mod axes;
pub mod blocks;
pub mod cloth;
mod fit;
pub mod hair;
mod mesh;
pub mod rig;
mod texture;
pub mod translate;
mod tuck;
mod undress;
pub mod wear;

pub use translate::{Found, Translate};
pub use undress::{Shoulders, Under};

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack, raw, trail,
};

/// Raise this when baking the same file should give something else.
const VERSION: u32 = 1;

/// Raise this when the same cloth or hair should give something else. Textures and meshes then stay as they are.
const SOFT: u32 = 6;
/// The same for hair alone.
const STRANDS: u32 = 11;

/// In the folder of a packed game: what [`Store::stamp`] said of each raw file.
pub const STAMPS: &str = "stamps.json";

/// In the folder of a packed game: `{"Game/Room/B.heav": "Game/Room/A.heav"}` for each baked file that has the content of another one and
/// did not come along itself. See [`alike`].
pub const SAME: &str = "same.json";

/// Centimetres above the ground. No hair reaches lower.
const HIPS: f32 = 85.0;

/// Pairs the local stamp of each copied export with its original stamp. A later edit invalidates both.
const CARRIED: &str = "carried.json";

/// The same for skin under clothes.
const TUCK: u32 = 3;

#[derive(Clone, Debug)]
pub struct Store {
    /// What this checkout made itself goes before what all of them share.
    own: Option<PathBuf>,
    shared: PathBuf,
    /// The stamps of every raw file, in a packed game. Nothing is baked there, and of the raw files only the headers came along.
    sealed: Option<Arc<BTreeMap<String, String>>>,
    carried: Option<Arc<BTreeMap<String, [String; 2]>>>,
    /// By the paths of baked files, see [`SAME`].
    same: Option<Arc<BTreeMap<PathBuf, PathBuf>>>,
    /// Where pieces go that somebody puts on. A packed game may not write into its own folder.
    worn: Option<PathBuf>,
}

/// Something that a piece became on somebody. Its name says everything that is in it, so nobody has to look at the file.
fn is_worn(name: &str) -> bool {
    name.starts_with(wear::WORN)
}

/// `/Game/Room/Meshes/Walls.Walls` and `/Game/Room/Meshes/Walls` are the same thing.
pub fn plain(name: &str) -> &str {
    let (folder, last) = name.rsplit_once('/').unwrap_or(("", name));
    match last.split_once('.') {
        Some((package, object)) if package == object => &name[..folder.len() + 1 + package.len()],
        _ => name,
    }
}

/// `/Game/Room/Meshes/Walls` lies in `Game/Room/Meshes/Walls.heav`.
fn file(name: &str) -> String {
    format!("{}.heav", plain(name).trim_start_matches('/'))
}

/// Everything a bake looks at, in one short number.
pub fn short(about: impl AsRef<[u8]>) -> u64 {
    about.as_ref().iter().copied().fold(0xcbf2_9ce4_8422_2325, |key, byte| (key ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

fn last(name: &str) -> &str {
    plain(name).rsplit('/').next().unwrap_or_default()
}

/// Baked files that hold the same as an earlier one, with that one. Only what they were baked from is another file, and in a packed game nobody
/// asks that any more: teeth, eyes and glass that many wear need to be there once. A match is compared byte by byte.
pub fn alike(files: &[PathBuf]) -> Result<Vec<(PathBuf, PathBuf)>> {
    use rayon::prelude::*;
    use std::hash::{DefaultHasher, Hash, Hasher};
    let about = |file: &Blobs| -> Result<String> {
        let mut about: serde_json::Value = file.header()?;
        about.as_object_mut().context("a header is a struct")?.remove("stamp");
        Ok(about.to_string())
    };
    let arrays = |file: &Blobs| file.names().map(|it| it.0.to_owned()).collect::<Vec<_>>();
    let key = |path: &PathBuf| -> Result<u64> {
        let (file, mut hash) = (Blobs::open(path)?, DefaultHasher::new());
        about(&file)?.hash(&mut hash);
        for name in arrays(&file) {
            file.bytes(&name)?.hash(&mut hash);
        }
        Ok(hash.finish())
    };
    let keys = files.par_iter().map(key).collect::<Result<Vec<_>>>()?;
    let (mut first, mut out) = (BTreeMap::new(), Vec::new());
    for (path, key) in files.iter().zip(keys) {
        let Some(one) = first.insert(key, path) else { continue };
        first.insert(key, one);
        let (a, b) = (Blobs::open(one)?, Blobs::open(path)?);
        // The header says how long every array is and of what, so equal headers have the same ones.
        let same = about(&a)? == about(&b)? && arrays(&a).iter().all(|name| a.bytes(name).ok() == b.bytes(name).ok());
        if same {
            out.push((path.clone(), one.clone()));
        }
    }
    Ok(out)
}

/// Who wears hair that hangs loose, by the names of their raw files.
#[derive(Clone, Copy, Debug)]
pub struct Wearer<'a> {
    pub face: &'a str,
    pub body: &'a str,
    /// What else the hair falls on, such as a jacket.
    pub clothes: &'a [&'a str],
    /// She wears pieces of the library. Those change all the time, and her hair does not grow again for a shirt: it falls on her
    /// body as thick as she is with something on.
    pub thick: f32,
}

/// A hairstyle and where it hangs: on a joint of the face, or grown on the skin itself without one.
#[derive(Clone, Copy, Debug)]
pub struct Hangs<'a> {
    pub hair: &'a str,
    pub socket: &'a str,
    pub place: raw::Place,
    /// The mesh of the head it was grown on, when that is not her own.
    pub from: &'a str,
    /// It hangs from the joint of that head too, instead of being modelled around the whole of it.
    pub off: bool,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        fn read<T: serde::de::DeserializeOwned>(path: PathBuf) -> Option<Arc<T>> {
            std::fs::read(path).ok().and_then(|text| serde_json::from_slice(&text).ok()).map(Arc::new)
        }
        let sealed = read(home.join(STAMPS));
        let worn_dir = std::env::temp_dir().join(format!("{}-worn", heaven_asset::app().id));
        Self {
            own: None,
            shared: home.into(),
            worn: sealed.as_ref().map(|_: &Arc<BTreeMap<String, String>>| worn_dir),
            same: read::<BTreeMap<PathBuf, PathBuf>>(home.join(SAME)).filter(|_| sealed.is_some()),
            sealed,
            carried: read(home.join(CARRIED)),
        }
    }

    /// Override the writable folder used for runtime-fitted worn garments in sealed builds.
    pub fn with_worn_dir(mut self, worn: &Path) -> Self {
        self.worn = Some(worn.into());
        self
    }

    /// Look in `own` first for assets exported for this checkout.
    pub fn with_own(self, own: &Path) -> Self {
        Self { own: Some(own.into()), ..self }
    }

    /// The folder that has this file, with `raw` and `baked` in it.
    fn root(&self, name: &str) -> &Path {
        // What the staging wears came along in the pack. Something that somebody puts on there does not go into its folder.
        if let Some(worn) = self.worn.as_deref().filter(|_| is_worn(name) && !self.shared.join("raw").join(file(name)).exists()) {
            return worn;
        }
        self.own.as_deref().filter(|own| own.join("raw").join(file(name)).exists()).unwrap_or(&self.shared)
    }

    pub fn raw_path(&self, name: &str) -> PathBuf {
        self.root(name).join("raw").join(file(name))
    }

    /// Every place where a raw file can lie, the first one first. Whoever waits for a change has to look at all of them, because
    /// the first export of a checkout makes a file where none was.
    pub fn raw_paths(&self, name: &str) -> Vec<PathBuf> {
        self.own.iter().chain([&self.shared]).map(|root| root.join("raw").join(file(name))).collect()
    }

    /// Where the baked one goes. `kind` tells several from one raw file apart.
    fn baked_path(&self, name: &str, kind: &str) -> PathBuf {
        let mut path = PathBuf::from(file(name));
        if !kind.is_empty() {
            path = path.with_file_name(format!("{}.{kind}.heav", path.file_stem().unwrap_or_default().to_string_lossy()));
        }
        let folder = self.root(name).join(format!("baked/{VERSION}"));
        folder.join(self.same.as_ref().and_then(|it| it.get(&path)).unwrap_or(&path))
    }

    /// The triangles that somebody bumps into and walks on, as `points` and `indices` of a mesh. A packed game has them baked.
    pub fn solid(&self, name: &str) -> Result<Blobs> {
        if self.sealed.is_some() {
            return Blobs::open(&self.solid_path(name)?);
        }
        // Whoever packs the game takes along what is asked for, such as a thing that belongs to no place.
        if trail::is_on() {
            self.bake_solid(name)?;
        }
        self.raw(name)
    }

    fn solid_path(&self, name: &str) -> Result<PathBuf> {
        Ok(self.baked_path(name, &format!("{}.solid", self.stamp(name)?)))
    }

    /// Bakes them for a pack: nothing but the triangles, on the axes of the mesh.
    pub fn bake_solid(&self, name: &str) -> Result<()> {
        let path = self.solid_path(name)?;
        if !path.exists() {
            let file = self.raw(name)?;
            let about: raw::Skin = file.header()?;
            let mut out = Writer::default();
            out.put("points", "f32x3", file.get::<[f32; 3]>("points")?);
            match file.get::<[u32; 3]>("indices") {
                Ok(indices) => out.put("indices", "u32x3", indices),
                Err(_) => out.put("indices", "u32", file.get::<u32>("indices")?),
            };
            out.save(&path, "solid", &raw::Skin { axes: about.axes, bounds: about.bounds, ..Default::default() })?;
        }
        trail::note(&path);
        Ok(())
    }

    /// Whether this is the store of a packed game, in which nothing is baked.
    pub fn is_sealed(&self) -> bool {
        self.sealed.is_some()
    }

    /// Whether this checkout made it itself.
    pub fn is_own(&self, name: &str) -> bool {
        self.own.as_deref().is_some_and(|own| self.root(name) == own)
    }

    pub fn raw(&self, name: &str) -> Result<Blobs> {
        Blobs::open(&self.raw_path(name))
    }

    /// The raw file is the same as long as its size, its time and its number on the disk are. Whoever writes one makes a new
    /// file and moves it in place, so the number is another one even when two follow each other within a tick of the clock.
    pub fn stamp(&self, name: &str) -> Result<String> {
        self.stamps(name).map(|[now, _]| now)
    }

    /// The stamp, and how it was written before the number was in it. Checkouts with older code still write those, and packs
    /// that two versions take turns to bake again would never be done.
    fn stamps(&self, name: &str) -> Result<[String; 2]> {
        if is_worn(name) {
            return Ok([plain(name).to_owned(), plain(name).to_owned()]);
        }
        if let Some(stamps) = &self.sealed {
            let stamp = stamps.get(plain(name)).with_context(|| format!("{name} was not packed"))?;
            return Ok([stamp.clone(), stamp.clone()]);
        }
        let path = self.raw_path(name);
        let about = path.metadata().with_context(|| format!("missing export of {name} at {}", path.display()))?;
        let time = about.modified()?.duration_since(std::time::UNIX_EPOCH)?;
        #[cfg(unix)]
        let number = std::os::unix::fs::MetadataExt::ino(&about);
        #[cfg(not(unix))]
        let number = 0;
        let mut stamp = format!("{}-{}-{number}", about.len(), time.as_nanos());
        if let Some([_, there]) =
            self.carried.as_ref().filter(|_| path.starts_with(&self.shared)).and_then(|it| it.get(&file(name))).filter(|[here, _]| *here == stamp)
        {
            stamp = there.clone();
        }
        let mut parts = stamp.split('-');
        let older = parts.next().zip(parts.next().and_then(|it| it.parse::<u128>().ok())).map(|(size, nanos)| format!("{size}-{}", nanos / 1_000_000));
        trail::stamped(plain(name), &stamp);
        Ok([stamp, older.unwrap_or_default()])
    }

    fn baked(&self, name: &str, bake: impl FnOnce(&Blobs, &str, &Path) -> Result<()>) -> Result<Blobs> {
        self.kept(name, "", bake)
    }

    /// `kind` keeps two things apart that are baked from the same raw file.
    fn kept(&self, name: &str, kind: &str, bake: impl FnOnce(&Blobs, &str, &Path) -> Result<()>) -> Result<Blobs> {
        let path = self.baked_path(name, kind);
        if self.sealed.is_some() && !is_worn(name) {
            return Blobs::open(&path);
        }
        let [stamp, older] = self.stamps(name)?;
        if let Ok(blobs) = Blobs::open(&path) {
            let about: serde_json::Value = blobs.header()?;
            if about["stamp"] == stamp.as_str() || about["stamp"] == older.as_str() {
                return Ok(blobs);
            }
        }
        let raw = self.raw(name)?;
        ensure!(raw.header::<serde_json::Value>()?["lean"] != true, "baking {name} requires a full export at {}", self.raw_path(name).display());
        bake(&raw, &stamp, &path).with_context(|| format!("baking {name}"))?;
        Blobs::open(&path)
    }

    /// A mesh, with bones or without.
    pub fn mesh(&self, name: &str) -> Result<Blobs> {
        self.baked(name, mesh::bake)
    }

    /// A mesh that never bends, with all its levels of detail.
    pub fn blocks(&self, name: &str) -> Result<Blobs> {
        self.kept(name, &format!("blocks{}", blocks::VERSION), blocks::bake)
    }

    /// Bones and muscles of something that bends.
    pub fn rig(&self, name: &str) -> Result<pack::Rig> {
        pack::Rig::open(&self.beside(name, "rig", rig::bake)?)
    }

    /// The rig of a face. One that came without muscles gets those of `like`.
    pub fn face(&self, name: &str, like: &str) -> Result<pack::Rig> {
        if like.is_empty() || self.raw(name)?.had("dna") {
            return self.rig(name);
        }
        let path = self.baked_path(name, &format!("{:016x}.like", short(format!("{} {} 1", self.stamp(name)?, self.stamp(like)?))));
        // The raw file in a pack has no muscles for anybody. There whoever borrowed some has the baked file that says so.
        if self.sealed.is_some() && !path.exists() {
            return self.rig(name);
        }
        if !path.exists() {
            rig::bake_like(&self.raw_path(name), &self.raw_path(like), &path).with_context(|| format!("baking {name} with the muscles of {like}"))?;
        }
        pack::Rig::open(&path)
    }

    /// The simulated cage of an outfit on the skin of its wearer, or none when nothing of it swings.
    pub fn cloth(&self, outfit: &str, body: &str) -> Result<Option<pack::Cloth>> {
        let file = self.raw(outfit)?;
        let about: raw::Cloth = file.header()?;
        if !about.patterns.iter().any(|pattern| pattern.points > 0) {
            return Ok(None);
        }
        // An engine from before pleats had a cage of their own bakes another one from the same file.
        let pleats = if (0..about.patterns.len()).any(|it| file.had(&format!("p{it}_map_Fullness"))) { " pleats 2" } else { "" };
        let skin = self.raw_path(body);
        // Several people have a body with the same last name, and the cage lies on the skin of this one.
        let path = self.baked_path(
            outfit,
            &format!("on-{}.{:016x}.cage", last(body), short(format!("{} {} {} {SOFT}{pleats}", self.stamp(outfit)?, plain(body), self.stamp(body)?))),
        );
        if !path.exists() {
            cloth::bake(&self.raw_path(outfit), &skin).with_context(|| format!("baking {outfit} on {body}"))?.save(&path)?;
        }
        Ok(Some(pack::Cloth::open(&path)?))
    }

    /// How much each point of a body gives way under what is worn `over` it, from 0 to 255. With every outfit come the slots that
    /// one can look through, because skin behind lace stays where it is.
    pub fn tucked(&self, body: &str, over: &[(&str, Vec<String>)]) -> Result<Vec<u8>> {
        let mut about = format!("{TUCK} {}", self.stamp(body)?);
        for (outfit, clear) in over {
            about += &format!(" {} {clear:?}", self.stamp(outfit)?);
        }
        let path = self.baked_path(body, &format!("under-{:016x}.tuck", short(&about)));
        if let Ok(known) = Blobs::open(&path) {
            return Ok(known.get::<u8>("tuck")?.to_vec());
        }
        let clothes = over.iter().map(|(outfit, clear)| {
            let mut it = cloth::Body::open(&self.raw_path(outfit))?;
            let shut: Vec<_> = it.parts.iter().filter(|(slot, _)| !clear.contains(slot)).map(|(_, part)| part.clone()).collect();
            let mut index = 0;
            it.triangles.retain(|_| {
                index += 1;
                shut.iter().any(|part| part.contains(&(index - 1)))
            });
            Ok(it)
        });
        let made = tuck::tuck(&cloth::Body::open(&self.raw_path(body))?, clothes.collect::<Result<_>>()?);
        let mut file = Writer::default();
        file.put("tuck", "u8", &made).save(&path, "tuck", &serde_json::json!({}))?;
        Ok(made)
    }

    /// The same for the bust that comes with a face. `over` are garments that say themselves which points of it they cover.
    pub fn bust(&self, face: &str, over: &[&str]) -> Result<Vec<u8>> {
        let mut about = self.stamp(face)?;
        for outfit in over {
            about += &format!(" {}", self.stamp(outfit)?);
        }
        // Beside what she wears, because a packed game has no room beside her face.
        let path = self.baked_path(over.first().filter(|it| is_worn(it)).unwrap_or(&face), &format!("bust-{:016x}.tuck", short(&about)));
        if let Ok(known) = Blobs::open(&path) {
            return Ok(known.get::<u8>("tuck")?.to_vec());
        }
        let mut made = vec![0u8; self.raw(face)?.get::<[f32; 3]>("points")?.len()];
        for outfit in over {
            for at in self.raw(outfit)?.get::<u32>("covers_face")? {
                *made.get_mut(*at as usize).with_context(|| format!("{outfit} was made on another face"))? = 255;
            }
        }
        let mut file = Writer::default();
        file.put("tuck", "u8", &made).save(&path, "tuck", &serde_json::json!({}))?;
        Ok(made)
    }

    /// Recorded motion, such as the face of a spoken line.
    pub fn clip(&self, name: &str) -> Result<pack::Clip> {
        pack::Clip::open(&self.beside(name, "clip", rig::bake_clip)?)
    }

    /// Something that is baked into a file without a stamp in it, so it gets the time of the raw one instead. A raw file that
    /// changes while somebody bakes it then has another time than the pack.
    fn beside(&self, name: &str, kind: &str, bake: impl FnOnce(&Path, &Path) -> Result<()>) -> Result<PathBuf> {
        let from = self.raw_path(name);
        let path = self.baked_path(name, kind);
        if self.sealed.is_some() {
            ensure!(path.exists(), "{} was not packed", path.display());
            return Ok(path);
        }
        let time = |path: &Path| path.metadata().and_then(|it| it.modified()).ok();
        let raw = time(&from).with_context(|| format!("{name} was never exported ({})", from.display()))?;
        if time(&path) != Some(raw) {
            bake(&from, &path)?;
            std::fs::File::options().write(true).open(&path)?.set_modified(raw)?;
        }
        Ok(path)
    }

    pub fn texture(&self, name: &str) -> Result<Blobs> {
        self.baked(name, texture::bake)
    }

    /// A hairstyle. Its pack has no room for a stamp, so the name of the file carries it.
    pub fn hair(&self, name: &str) -> Result<pack::Hair> {
        let path = self.baked_path(name, &format!("{}.{STRANDS}.strands", self.stamp(name)?));
        if path.exists() {
            return pack::Hair::open(&path);
        }
        let hair = hair::bake(&self.raw(name)?).with_context(|| format!("baking {name}"))?;
        hair.save(&path)?;
        Ok(hair)
    }

    /// One number for the part of a garment that hair can lie on. It lies beside what was baked, because a packed game has no
    /// points to count again.
    fn above(&self, name: &str) -> Result<u64> {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Above {
            above: String,
        }
        let path = self.baked_path(name, &format!("{}.above", self.stamp(name)?));
        if !path.exists() {
            let file = self.raw(name)?;
            let points = file.get::<[f32; 3]>("points")?;
            let key = points
                .iter()
                .filter(|at| at[2] > HIPS)
                .flatten()
                .fold(0xcbf2_9ce4_8422_2325u64, |key, it| (key ^ u64::from(it.to_bits())).wrapping_mul(0x0100_0000_01b3));
            Writer::default().save(&path, "above", &Above { above: format!("{key:016x}") })?;
        }
        Ok(u64::from_str_radix(&Blobs::open(&path)?.header::<Above>()?.above, 16)?)
    }

    /// All hair of one person, with the skin under every root and the guides that swing. The head is measured once for all
    /// of it, and only when something is not baked yet. With each comes a name that no other hair, head or clothes give.
    pub fn hair_on(&self, wearer: &Wearer, styles: &[Hangs]) -> Result<Vec<(String, pack::Hair)>> {
        let stamps = |names: &[&str]| -> Result<String> { Ok(names.iter().map(|name| self.stamp(name)).collect::<Result<Vec<_>>>()?.join("+")) };
        let path = |style: &Hangs, person: &str| -> Result<PathBuf> {
            let raw::Place { at, turn, scale } = style.place;
            let from = if style.from.is_empty() { String::new() } else { format!(" from {}", self.stamp(style.from)?) };
            let off = if style.off { " off" } else { "" };
            let key = short(format!("{person} {} {} {at:?} {turn:?} {scale:?} {STRANDS}{from}{off}", self.stamp(style.hair)?, style.socket));
            Ok(self.baked_path(style.hair, &format!("on-{}.{key:016x}.strands", last(wearer.body))))
        };
        let thick = if wearer.thick > 0.0 { format!(" thick {}", wearer.thick) } else { String::new() };
        let person = stamps(&[&[wearer.face, wearer.body], wearer.clothes].concat())? + &thick;
        let mut paths = styles.iter().map(|style| path(style, &person)).collect::<Result<Vec<_>>>()?;
        if paths.iter().any(|path| !path.exists()) {
            // Other boots are no other hair. Only what somebody wears above her hips counts.
            let mut above = stamps(&[wearer.face, wearer.body])? + &thick;
            for name in wearer.clothes {
                above += &format!("+{:016x}", self.above(name)?);
            }
            paths = styles.iter().map(|style| path(style, &above)).collect::<Result<Vec<_>>>()?;
        }
        if paths.iter().any(|path| !path.exists()) {
            let open = |name: &str| cloth::Body::open(&self.raw_path(name)).with_context(|| format!("reading {name}"));
            let face = open(wearer.face)?;
            let mut whole = open(wearer.body)?;
            if wearer.thick > 0.0 {
                let ways = wear::ways(&whole.points, &whole.triangles);
                whole.points.iter_mut().zip(ways).for_each(|(at, way)| *at += way * wearer.thick);
            }
            whole.wear(face.clone());
            for name in wearer.clothes {
                whole.wear(open(name)?);
            }
            let places = styles.iter().map(|style| face.socket(style.socket, &style.place)).collect::<Result<Vec<_>>>()?;
            let measured = hair::Wearer::new(face, whole)?;
            for ((style, path), place) in styles.iter().zip(&paths).zip(places).filter(|((_, path), _)| !path.exists()) {
                let fit = if style.from.is_empty() { None } else { Some(fit::Fit::new(&self.raw_path(style.from), &self.raw_path(wearer.face))?) };
                // Where it hung on that other head, so that its roots are found on the skin there.
                let there = if style.off { open(style.from)?.socket(style.socket, &style.place)? } else { glam::Affine3A::IDENTITY };
                hair::bake_fit(&self.raw(style.hair)?, &measured, place, fit.as_ref().map(|it| (it, there)))
                    .with_context(|| format!("baking {}", style.hair))?
                    .save(path)?;
            }
        }
        let key = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        styles.iter().zip(&paths).map(|(style, path)| Ok((format!("{} {}", plain(style.hair), key(path)), pack::Hair::open(path)?))).collect()
    }
}

#[cfg(test)]
pub(crate) fn comparison_exports() -> PathBuf {
    std::env::var_os("HEAVEN_TEST_EXPORTS")
        .map(PathBuf::from)
        .expect("set HEAVEN_TEST_EXPORTS to the directory containing optional reference exports under raw/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A packed game has only the headers of raw files, and nobody there can bake.
    #[test]
    fn a_sealed_store_opens_what_was_packed_and_bakes_nothing() {
        let home = std::env::temp_dir().join(format!("heaven-sealed-{}", std::process::id()));
        let store = Store::new(&home);
        let path = store.baked_path("/Game/Room/Wall", "");
        heaven_asset::blob::Writer::default().save(&path, "mesh", &serde_json::json!({ "stamp": "another" })).unwrap();
        std::fs::write(home.join(STAMPS), r#"{"/Game/Room/Wall": "1-2-3"}"#).unwrap();
        let store = Store::new(&home);
        assert_eq!(store.stamp("/Game/Room/Wall.Wall").unwrap(), "1-2-3");
        assert_eq!(store.mesh("/Game/Room/Wall").unwrap().kind(), "mesh");
        assert!(store.stamp("/Game/Room/Floor").unwrap_err().to_string().contains("not packed"));
        std::fs::remove_dir_all(home).unwrap();
    }
    /// Many things have the same teeth or glass, and a packed game carries those once.
    #[test]
    fn a_sealed_store_finds_what_is_the_same_as_another() {
        let home = std::env::temp_dir().join(format!("heaven-same-{}", std::process::id()));
        let names = ["/Game/A", "/Game/B", "/Game/C", "/Game/D"];
        let store = Store::new(&home);
        let paths = names.map(|name| store.baked_path(name, "rig"));
        for (path, (stamp, wide, texel)) in paths.iter().zip([("1", 4, 7u8), ("2", 4, 7), ("3", 4, 8), ("4", 5, 7)]) {
            Writer::default().put("texels", "u8", &[texel; 100]).save(path, "texture", &serde_json::json!({ "stamp": stamp, "width": wide })).unwrap();
        }
        assert_eq!(alike(&paths).unwrap(), [(paths[1].clone(), paths[0].clone())], "another texel or header is another file");
        std::fs::remove_file(&paths[1]).unwrap();
        std::fs::write(home.join(SAME), r#"{"Game/B.rig.heav": "Game/A.rig.heav"}"#).unwrap();
        assert_eq!(Store::new(&home).baked_path("/Game/B", "rig"), paths[1], "whoever bakes has its own");
        std::fs::write(home.join(STAMPS), "{}").unwrap();
        let store = Store::new(&home);
        assert_eq!([names[1], names[2]].map(|name| store.baked_path(name, "rig")), [paths[0].clone(), paths[2].clone()]);
        assert_eq!(store.beside(names[1], "rig", |_, _| unreachable!()).unwrap(), paths[0]);
        std::fs::remove_dir_all(home).unwrap();
    }
    /// Work that goes to another computer takes its baked files along, and what changes there is baked there.
    #[test]
    fn a_carried_file_keeps_its_stamp_until_it_changes() {
        let home = std::env::temp_dir().join(format!("heaven-carried-{}", std::process::id()));
        let raw = home.join("raw/Game/Room/Wall.heav");
        std::fs::create_dir_all(raw.parent().unwrap()).unwrap();
        std::fs::write(&raw, "wall").unwrap();
        let here = Store::new(&home).stamp("/Game/Room/Wall").unwrap();
        std::fs::write(home.join(CARRIED), serde_json::json!({ "Game/Room/Wall.heav": [here, "1-2000000-3"] }).to_string()).unwrap();
        let store = Store::new(&home);
        assert_eq!(store.stamps("/Game/Room/Wall").unwrap(), ["1-2000000-3", "1-2"]);
        std::fs::write(&raw, "another wall").unwrap();
        assert!(store.stamp("/Game/Room/Wall").unwrap().starts_with("12-"));
        Writer::default().save(&raw, "texture", &serde_json::json!({ "lean": true })).unwrap();
        assert!(store.texture("/Game/Room/Wall").err().unwrap().to_string().contains("requires a full export"));
        std::fs::remove_dir_all(home).unwrap();
    }
}
