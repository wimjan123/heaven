use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Vec3};
use heaven_asset::{blob::Blobs, live::Kept, pack, raw, seen::Seen, trail};
use heaven_bake::{Found, Store, Translate, axes, plain};
use heaven_gpu::Gpu;
use heaven_render::{HairId, HairLook, HairParcel, MaterialId, Packer, Renderer, ShapeId, TextureParcel};
use rayon::prelude::*;

use crate::{
    change::{Change, Fresh, Goods, Load, Paints},
    dress::{Dresser, Wish},
    owned::{Left, Owned, Uses},
    surface::Surfaces,
};

/// Between a material and the drawing over it, in the name of the two together.
pub(crate) const OVER: &str = " + ";
/// Between a body and what lies on it, in the name of its shape.
pub(crate) const UNDER: &str = " under ";
/// In front of the name of a slot that has a look of its own.
pub(crate) const SLOT: &str = "slot ";

/// Bytes that are packed for the card at once, and the most that waits there before it leaves: see [`Renderer::unload_when_full`].
const GROUP: u64 = 256 << 20;
/// How wide a texture is at most when a [`Packer`] first brings it. Only an estimate for [`GROUP`] hangs on it.
const BEGINS: u32 = 1024;

/// A material, and how wide each of its pictures may be on the card.
type Look = (pack::Material, BTreeMap<String, u32>);

/// The folder where the room builder puts what came out of Blender. `root` is the checkout of the game.
pub fn own(root: &Path) -> PathBuf {
    std::env::var_os("HEAVEN_OWN").map_or_else(|| root.join("Saved/Heaven"), PathBuf::from)
}

/// The rules for materials, one file over the other, and when they were read.
struct Rules {
    files: Vec<(PathBuf, Seen)>,
}

impl Rules {
    fn read(&self) -> Result<Translate> {
        Translate::read_all(&self.files.iter().map(|it| it.0.as_path()).collect::<Vec<_>>())
    }

    fn is_still(&self) -> bool {
        self.files.iter().all(|(file, seen)| seen.is_still(file))
    }

    fn look(&mut self) {
        self.files.iter_mut().for_each(|(file, seen)| *seen = Seen::of(file));
    }
}

/// Everything that was asked for so far, once.
pub struct Library {
    pub store: Store,
    /// The folder where the room builder puts what came out of Blender.
    pub own: PathBuf,
    rules: Translate,
    surfaces: Surfaces,
    /// The checkout of the game.
    root: PathBuf,
    files: Rules,
    pub(crate) shapes: HashMap<String, ShapeId>,
    pub(crate) hairs: HashMap<String, HairId>,
    /// Who wears what, out of BuildData.
    pub dresser: Dresser,
    /// Materials that only one person has, such as hair with her dye.
    pub(crate) made: BTreeMap<String, raw::Material>,
    /// What each place, person and thing has on the card, as long as anybody holds on to it.
    owned: Owned,
    /// Shapes and hair that somebody may still draw, from before a material came or went.
    left: Vec<Left<(Vec<ShapeId>, Vec<HairId>)>>,
    /// The files that decided what each person wears, and when they were read.
    closets: HashMap<String, Vec<(PathBuf, Seen)>>,
    materials: HashMap<String, Option<MaterialId>>,
    /// Materials for one brightness of windows.
    bays: HashMap<(MaterialId, u32), MaterialId>,
    /// Every shape and texture on the card, as its file was then.
    stamps: HashMap<String, String>,
    /// Goes up when a shape was let go, so that whoever stands it fetches it again.
    pub round: u32,
    /// Goes up when BuildData dresses somebody differently, and who that is, for whoever lets her change while the game goes on.
    pub dressed: u32,
    pub redressed: BTreeSet<String>,
    /// What is wrong with the materials as they lie on the disk now. Whatever it is about looks as it looked before.
    broken: Option<String>,
    /// What went wrong since somebody last looked here.
    pub notes: Vec<String>,
}

/// One piece of a person, on the card.
#[derive(Clone, Debug)]
pub struct Worn {
    pub name: String,
    /// The raw file it came from.
    pub asset: String,
    pub shape: ShapeId,
    pub materials: Vec<MaterialId>,
    pub bones: Vec<String>,
    /// From the space of the person into that of each bone, as the mesh was made.
    pub back: Vec<Affine3A>,
    /// For a piece that hangs from a bone instead of bending with all of them.
    pub hangs: Option<(String, Affine3A)>,
    /// For a drop earring and the like: the hook it swings on, in its own space, and how far below that its weight is.
    pub drop: Option<(Vec3, f32)>,
    pub visible: bool,
    /// Which switches have to stand how, such as gloveLeft: on. Empty for what is always worn.
    pub when: Vec<(String, String)>,
    /// Above the collar.
    pub head: bool,
    /// What of it swings.
    pub cloth: Option<pack::Cloth>,
    /// Metres of its lowest point under the bare soles of her skeleton. Zero for a jewel.
    pub low: f32,
    /// The same for something hard that hangs from a bone, such as the shell of a boot. Her skeleton knows nothing of that one.
    pub hard: f32,
}

impl Worn {
    /// Whether she has it on while `switches` stand so, on top of those that she came in.
    pub fn is_on(&self, came: &BTreeMap<String, String>, switches: &HashMap<&str, &str>) -> bool {
        let stands = |switch: &str| switches.get(switch).copied().or_else(|| came.get(switch).map(String::as_str));
        if self.when.is_empty() { self.visible } else { self.when.iter().all(|(switch, state)| stands(switch) == Some(state)) }
    }
}

/// One hairstyle of a person, brows and lashes too.
#[derive(Clone, Debug)]
pub struct Grown {
    pub name: String,
    /// The same for the same hair on the same person over the same clothes.
    pub key: String,
    pub shape: HairId,
    pub looks: Vec<HairLook>,
    /// The bone it hangs from, or `head` for what grows on the face, and its place there at rest.
    pub bone: String,
    pub place: Affine3A,
    /// The piece in `worn` whose skin its short strands grow on.
    pub skin: Option<usize>,
    /// Its guides, for hair that hangs loose.
    pub swings: Option<(pack::Guides, pack::HairFeel)>,
    pub visible: bool,
    pub shadow: bool,
}

#[derive(Clone)]
pub struct Person {
    pub name: String,
    pub worn: Vec<Worn>,
    pub hair: Vec<Grown>,
    /// Bones at rest, in the space of the person.
    pub rest: BTreeMap<String, Affine3A>,
    pub body: Option<Arc<pack::Rig>>,
    pub face: Option<Arc<pack::Rig>>,
    /// Each switch with the state she comes in.
    pub switches: BTreeMap<String, String>,
    /// What of hers is on the card. When the last copy of her goes, what only she wore leaves with [`Library::tidy`].
    pub uses: Uses,
}

impl Person {
    /// How far her soles are above the ground in what she has on, for whoever makes her walk. As [`crate::Cast`] has it for the
    /// clothes of BuildData.
    pub fn lift(&self) -> f32 {
        self.worn.iter().filter(|it| it.visible).map(|it| it.low).fold(0.0, f32::max)
    }

    /// Metres from her bare soles down to what she really has on the ground, hard shells included.
    pub fn sole(&self) -> f32 {
        self.worn.iter().filter(|it| it.visible).map(|it| it.hard).fold(self.lift(), f32::max)
    }
}

/// The bones of a skeleton at rest, from the root down.
pub(crate) fn rest(bones: &[raw::Bone]) -> BTreeMap<String, Affine3A> {
    let mut whole: Vec<Affine3A> = Vec::with_capacity(bones.len());
    for bone in bones {
        let own = axes::whole(&bone.rest);
        whole.push(usize::try_from(bone.parent).ok().and_then(|parent| whole.get(parent)).map_or(own, |parent| *parent * own));
    }
    bones.iter().map(|bone| bone.name.clone()).zip(whole).collect()
}

pub(crate) fn parts(blobs: &Blobs) -> Result<Vec<pack::MeshPart>> {
    #[derive(serde::Deserialize)]
    struct Parts {
        parts: Vec<pack::MeshPart>,
    }
    Ok(blobs.header::<Parts>()?.parts)
}

/// Bytes of a texture that travel at first, when nobody wants it wider than `most`.
fn texture_size(blobs: &Blobs, most: u32) -> u64 {
    // Whoever packs a file that cannot be read says what is wrong with it.
    let Ok(about) = blobs.header::<pack::Texture>() else { return 0 };
    let sizes = || (0..about.mips).map(|mip| (about.width.checked_shr(mip).unwrap_or(0).max(1), about.height.checked_shr(mip).unwrap_or(0).max(1)));
    let skip = sizes().position(|(w, h)| w.max(h) <= most.min(BEGINS)).unwrap_or(0);
    sizes().skip(skip).map(|(w, h)| about.format.size(w, h) as u64).sum()
}

/// The same for a mesh. Blocks fetch themselves later.
fn mesh_size(blobs: &Blobs) -> u64 {
    if blobs.kind() == "blocks" { 0 } else { blobs.names().filter_map(|(name, _)| blobs.bytes(name).ok()).map(|it| it.len() as u64).sum() }
}

/// What is packed together next, in the same order: up to the one that fills [`GROUP`] together with what `waits` for the card
/// already. So everything leaves in the same trips as one by one, and no more of it is in memory at once.
fn group<T>(left: &mut VecDeque<T>, waits: u64, size: impl Fn(&T) -> u64) -> Vec<T> {
    let (mut out, mut sum) = (Vec::new(), waits);
    while out.is_empty() || sum <= GROUP {
        let Some(next) = left.pop_front() else { break };
        sum += size(&next);
        out.push(next);
    }
    out
}

impl Library {
    pub(crate) fn note(&mut self, what: String) {
        trail::lost(what.clone());
        if !self.notes.contains(&what) {
            self.notes.push(what);
        }
    }

    /// Let go of shapes and textures whose files changed. True when a texture did.
    fn compare(&mut self, gpu: &Gpu, renderer: &mut Renderer) -> bool {
        // A whole city has thousands of files, and somebody plays meanwhile.
        let old: Vec<String> = self
            .stamps
            .par_iter()
            .filter(|(name, stamp)| self.store.stamp(name.split(UNDER).next().unwrap_or_default()).ok().as_ref() != Some(*stamp))
            .map(|it| it.0.clone())
            .collect();
        let shapes: Vec<ShapeId> = old.iter().filter_map(|name| self.shapes.remove(name)).collect();
        self.round += u32::from(!shapes.is_empty());
        let textures: Vec<String> = old.iter().filter(|it| renderer.has_texture(it)).cloned().collect();
        self.stamps.retain(|name, _| !old.contains(name));
        renderer.forget(gpu, &shapes, &textures);
        !textures.is_empty()
    }

    /// Take over changed files: shapes, textures, materials.json and translate.json. True when a part has to appear or go, which
    /// only loading again can do.
    pub fn refresh(&mut self, gpu: &mut Gpu, renderer: &mut Renderer) -> Result<bool> {
        self.sweep(renderer);
        let texture = self.compare(gpu, renderer);
        // Somebody got other clothes in BuildData.
        let others: Vec<String> = self.closets.iter().filter(|it| it.1.iter().any(|(file, was)| !was.is_still(file))).map(|it| it.0.clone()).collect();
        if !others.is_empty() {
            self.closets.retain(|who, _| !others.contains(who));
            self.dressed += 1;
            self.redressed.extend(others);
        }
        let same = self.files.is_still();
        if !self.surfaces.refresh() && same && !texture {
            return self.broken.as_ref().map_or(Ok(false), |why| Err(anyhow::anyhow!("{why}")));
        }
        // The date is only kept when the file is right, so a mistake is told every time.
        if !same {
            let rules = self.files.read()?;
            self.files.look();
            self.rules = rules;
        }
        let known: Vec<(String, Option<MaterialId>)> =
            self.materials.iter().filter(|(name, _)| name.as_str() != "hidden").map(|(name, id)| (name.clone(), *id)).collect();
        let mut again = false;
        self.broken = None;
        for (name, id) in known {
            // A mixture of two is wrong when one of them is.
            if let Some(why) = name.split(OVER).find_map(|it| self.surfaces.find(it)?.err()) {
                self.broken.get_or_insert(format!("{why:#}"));
                continue;
            }
            match (id, self.look(&name)) {
                (Some(id), Some(look)) => {
                    // Nobody has to look at what stood in a scene that is over.
                    let placed = self.owned.is_held(&name);
                    if placed || renderer.painted(id).textures.values().any(|it| self.owned.is_held(it)) {
                        self.bring(gpu, renderer, &[&look])?;
                    }
                    if placed {
                        self.owned.brings(look.0.textures.values().cloned());
                    }
                    for (_, step, made) in self.bays.iter().filter(|(of, _)| of.0 == id).map(|(of, made)| (of.0, of.1, *made)).collect::<Vec<_>>() {
                        let mut lit = look.0.clone();
                        lit.values.insert("bay".into(), vec![step as f32 / 100.0]);
                        renderer.repaint(made, lit);
                    }
                    renderer.repaint(id, look.0);
                }
                (None, None) => {}
                _ => again = true,
            }
        }
        if again {
            self.materials.clear();
            let old = (self.shapes.drain().map(|it| it.1).collect(), self.hairs.drain().map(|it| it.1).collect());
            self.left.push(self.owned.leaves(old));
        }
        Ok(again)
    }

    /// Lets go of what stayed on the card without a name, as soon as nobody draws it any more.
    fn sweep(&mut self, renderer: &mut Renderer) {
        for old in self.left.extract_if(.., |it| it.is_free()) {
            let (shapes, hairs) = old.what;
            shapes.into_iter().for_each(|it| renderer.let_go(it));
            hairs.into_iter().for_each(|it| renderer.forget_hair(it));
        }
    }

    /// A colour that nothing else has, for what nobody described.
    fn strange() -> Look {
        (pack::Material { kind: "plain".into(), values: BTreeMap::from([("color".into(), vec![0.8, 0.0, 0.8])]), ..Default::default() }, BTreeMap::new())
    }

    /// How a material looks and how wide its pictures may be, or none for one that is hidden or missing.
    fn look(&mut self, name: &str) -> Option<Look> {
        match self.find(name) {
            Ok(Found::Look(material, widest)) => Some((material, widest)),
            Ok(Found::Hidden) => None,
            Ok(Found::Unknown(parent)) => {
                self.note(format!("no look for {name} ({parent}). Write it in the rules for materials of the game"));
                Some(Self::strange())
            }
            Err(error) => {
                self.note(format!("{name}: {error:#}"));
                None
            }
        }
    }

    /// The textures of some materials, baked and packed side by side.
    fn bring(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, looks: &[&Look]) -> Result<()> {
        let _span = heaven_asset::trace::span("library", "lib.bring_textures");
        // Who needs more of a picture than somebody else decides.
        let mut wanted: BTreeMap<&str, u32> = BTreeMap::new();
        for (material, widest) in looks {
            for name in material.textures.values() {
                let most = widest.get(name).copied().unwrap_or(u32::MAX);
                wanted.entry(name).and_modify(|it| *it = most.max(*it)).or_insert(most);
            }
        }
        let baked: Vec<_> = {
            let _s = heaven_asset::trace::span("library", "lib.bring_bake");
            wanted.into_par_iter().map(|(name, most)| (name, most, self.store.texture(name))).collect()
        };
        // One that is there already is not packed again, and only its stamp is new.
        let mut left: VecDeque<_> =
            baked.into_iter().map(|(name, most, blobs)| (name, most.min(renderer.sharpest), blobs, renderer.has_texture(name))).collect();
        let packer = Packer::new(gpu);
        let _s_pack = heaven_asset::trace::span("library", "lib.bring_pack_upload");
        while !left.is_empty() {
            let some = group(&mut left, renderer.waits(), |(_, most, blobs, there)| match blobs {
                Ok(blobs) if !there => texture_size(blobs, *most),
                _ => 0,
            });
            let packed: Vec<_> = some
                .into_par_iter()
                .map(|(name, most, blobs, there)| (name, blobs.map(|blobs| (!there).then(|| packer.texture(name, blobs, most)).transpose())))
                .collect();
            for (name, load) in packed {
                match load {
                    Ok(load) => {
                        self.texture_of(renderer, name, load?)?;
                        renderer.unload_when_full(gpu)?;
                    }
                    Err(error) => self.note(format!("{error:#}")),
                }
            }
        }
        Ok(())
    }

    /// `root` is the checkout of the game, with BuildData and Saved in it. `rules` are its tables for materials, on top of the ones of
    /// the engine.
    pub fn new(home: &Path, root: &Path, rules: &[PathBuf]) -> Result<Self> {
        let _span = heaven_asset::trace::span("library", "lib.new");
        let files = Rules { files: rules.iter().map(|it| (it.clone(), Seen::of(it))).collect() };
        let own = own(root);
        {
            let _s = heaven_asset::trace::span("library", "lib.basics_bring");
            crate::basics::bring(&Store::new(home).with_own(&own), &own)?;
        }
        let rules = {
            let _s = heaven_asset::trace::span("library", "lib.rules_read");
            files.read()?
        };
        Ok(Self {
            store: Store::new(home).with_own(&own),
            own,
            surfaces: Surfaces::new(&root.join("BuildData")),
            stamps: HashMap::new(),
            round: 0,
            dressed: 0,
            redressed: BTreeSet::new(),
            broken: None,
            notes: Vec::new(),
            root: root.into(),
            rules,
            files,
            shapes: HashMap::new(),
            hairs: HashMap::new(),
            dresser: Dresser::new(&root.join("BuildData")),
            made: BTreeMap::new(),
            owned: Owned::default(),
            left: Vec::new(),
            closets: HashMap::new(),
            materials: HashMap::new(),
            bays: HashMap::new(),
        })
    }

    /// The same rig, worn meshes and cloth cages as a drawn person. The measuring walk never draws her or uses
    /// facial movement, hair or materials, so a machine without a graphics card can run it too.
    pub fn for_measurement(&self, name: &str, wish: &Wish) -> Result<Person> {
        let about = self.dresser.dress(&self.store, name, wish)?.about;
        let whole = about.dress["WholeBody"].as_str().context("a piece needs a whole body")?;
        let body = Some(Arc::new(self.store.rig(whole)?));
        let mut worn = Vec::new();
        for part in about.parts.into_iter().filter(|part| part.asset.starts_with(heaven_bake::wear::WORN) && part.class == "ChaosClothComponent") {
            let skin: raw::Skin = self.store.raw(&part.asset)?.header()?;
            let mesh: pack::Mesh = self.store.mesh(&part.asset)?.header()?;
            let bones = rest(&skin.bones);
            let back = mesh.bones.iter().map(|bone| bones.get(bone).map_or(Affine3A::IDENTITY, |place| place.inverse())).collect();
            let cloth = self.store.cloth(&part.asset, whole)?;
            worn.push(Worn {
                name: part.name,
                asset: part.asset,
                visible: part.visible,
                bones: mesh.bones,
                back,
                cloth,
                low: -mesh.min[2],
                hard: 0.0,
                shape: ShapeId(0),
                materials: Vec::new(),
                hangs: None,
                drop: None,
                when: Vec::new(),
                head: false,
            });
        }
        Ok(Person { name: name.into(), body, worn, face: None, hair: Vec::new(), rest: BTreeMap::new(), switches: BTreeMap::new(), uses: Arc::default() })
    }

    /// Something without bones comes in blocks, and what bends in one piece.
    fn shape(&self, mesh: &str) -> Result<Blobs> {
        if self.store.raw(mesh)?.kind() == "mesh" { self.store.blocks(mesh) } else { self.store.mesh(mesh) }
    }

    /// Bake everything these meshes need, on all cores, and bring it to the card. It stays there as long as somebody holds the list
    /// that comes along.
    pub fn load(
        &mut self,
        gpu: &mut Gpu,
        renderer: &mut Renderer,
        meshes: &[(String, Vec<String>)],
    ) -> Result<(Vec<Option<(ShapeId, Vec<MaterialId>)>>, Uses)> {
        let _span = heaven_asset::trace::span_detail("library", "lib.load", || format!("{} meshes", meshes.len()));
        let new: Vec<_> =
            meshes.iter().map(|(mesh, _)| plain(mesh)).filter(|mesh| !self.shapes.contains_key(*mesh)).collect::<BTreeSet<_>>().into_iter().collect();
        let baked: Vec<_> = {
            let _s = heaven_asset::trace::span("library", "lib.load_bake_shapes");
            new.into_par_iter().map(|mesh| (mesh, self.shape(mesh))).collect()
        };
        let mut wanted = self.wears(meshes);
        for blobs in baked.iter().filter_map(|it| it.1.as_ref().ok()) {
            wanted.extend(parts(blobs)?.iter().map(|part| self.paint_of(&part.slot, &part.material)));
        }
        {
            let _s = heaven_asset::trace::span("library", "lib.load_paint");
            self.paint(gpu, renderer, wanted.iter().cloned())?;
        }
        let (packer, mut left) = (Packer::new(gpu), VecDeque::from(baked));
        {
            let _s = heaven_asset::trace::span("library", "lib.load_pack_upload");
            while !left.is_empty() {
                let some = group(&mut left, renderer.waits(), |(_, blobs)| blobs.as_ref().map_or(0, mesh_size));
                let pack = |mesh: &str, blobs: Blobs| -> Result<(Vec<String>, Goods)> {
                    let own = parts(&blobs)?.iter().map(|part| self.paint_of(&part.slot, &part.material)).collect();
                    Ok((own, if blobs.kind() == "blocks" { Goods::Blocks(blobs) } else { Goods::Shape(packer.shape(mesh, &blobs)?) }))
                };
                let packed: Vec<_> = some.into_par_iter().map(|(mesh, blobs)| (mesh, blobs.map(|blobs| pack(mesh, blobs)))).collect();
                for (mesh, load) in packed {
                    match load {
                        Ok(load) => {
                            let (own, goods) = load?;
                            self.shape_of(renderer, mesh, &own, Some(goods))?;
                            renderer.unload_when_full(gpu)?;
                        }
                        Err(error) => self.note(format!("{error:#}")),
                    }
                }
            }
        }
        // Its materials stand on the list, and each of them for its textures.
        let shapes = meshes.iter().map(|(mesh, _)| plain(mesh).to_owned());
        let painted = wanted.iter().filter_map(|name| self.materials.get(name).copied().flatten()).flat_map(|id| renderer.painted(id).textures.values());
        self.owned.brings(shapes.clone().chain(painted.cloned()));
        let uses = self.owned.holds(shapes.chain(wanted).collect());
        let hidden = self.hidden(renderer);
        let loaded = meshes
            .iter()
            .map(|(mesh, materials)| {
                let shape = *self.shapes.get(plain(mesh))?;
                Some((shape, materials.iter().map(|it| self.materials.get(plain(it)).copied().flatten().unwrap_or(hidden)).collect()))
            })
            .collect();
        Ok((loaded, uses))
    }

    /// The materials that these meshes are given, and those that the ones on the card were made with. Whoever comes to a place that is
    /// there already needs its paint as much as the first one did.
    fn wears(&self, meshes: &[(String, Vec<String>)]) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = meshes.iter().flat_map(|(_, materials)| materials).map(|it| plain(it).to_owned()).collect();
        for mesh in meshes.iter().map(|(mesh, _)| plain(mesh)).filter(|it| self.shapes.contains_key(*it)).collect::<BTreeSet<_>>() {
            // Whoever dresses it tells what is wrong with it.
            out.extend(self.painted(mesh, &[], "").into_iter().flatten());
        }
        out
    }

    /// Looks for the materials of props in these folders of BuildData first.
    pub fn near(&mut self, folders: Vec<String>) {
        self.surfaces.near = folders;
    }

    /// The checkout of the game.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A material that is never drawn, for parts Unreal hides as well.
    fn hidden(&mut self, renderer: &mut Renderer) -> MaterialId {
        *self
            .materials
            .entry("hidden".into())
            .or_insert_with(|| Some(renderer.material(pack::Material { kind: "hidden".into(), ..Default::default() })))
            .as_ref()
            .expect("just made")
    }

    /// What a part of a mesh is painted with: the look of its slot, or else its material.
    fn paint_of(&self, slot: &str, material: &str) -> String {
        if self.rules.slot(slot).is_some() { format!("{SLOT}{slot}") } else { plain(material).into() }
    }

    fn find(&mut self, name: &str) -> Result<Found> {
        if let Some(slot) = name.strip_prefix(SLOT) {
            return self.rules.slot(slot).context("a slot without a look");
        }
        if let Some((under, over)) = name.split_once(OVER) {
            return Ok(self.find(under)?.under(self.find(over)?));
        }
        // The reviewed numbers of a place go before what Unreal made of them, so a change counts at once.
        let mut about: raw::Material = match self.surfaces.find(name) {
            Some(Err(error)) => {
                self.note(format!("{error:#}"));
                let (material, widest) = Self::strange();
                return Ok(Found::Look(material, widest));
            }
            Some(found) => found?,
            None => match self.made.get(name) {
                Some(made) => made.clone(),
                None => self.store.raw(name)?.header()?,
            },
        };
        about.source = name.into();
        self.rules.find(&about)
    }

    fn paint(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, names: impl Iterator<Item = String>) -> Result<()> {
        // What was let go comes back as the material that it was, and only its pictures are new.
        let lacks = |id: &Option<MaterialId>| id.is_some_and(|id| renderer.painted(id).textures.values().any(|it| !renderer.has_texture(it)));
        let new: HashSet<String> = names.filter(|it| !it.is_empty() && self.materials.get(it).is_none_or(lacks)).collect();
        let found: Vec<_> = new.into_iter().map(|name| (self.look(&name), name)).map(|(look, name)| (name, look)).collect();
        self.bring(gpu, renderer, &found.iter().filter_map(|(_, it)| it.as_ref()).collect::<Vec<_>>())?;
        for (name, material) in found.into_iter().filter(|it| !self.materials.contains_key(&it.0)).collect::<Vec<_>>() {
            let id = material.map(|(it, _)| renderer.material(it));
            self.materials.insert(name, id);
        }
        Ok(())
    }

    /// A dressed character, such as `Anna`, with what BuildData gives her.
    pub fn person(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, name: &str) -> Result<Person> {
        self.person_in(gpu, renderer, name, &Wish::default())
    }

    /// The same for somebody who is too far away to see much of, so she begins with small textures.
    pub fn person_far(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, name: &str, wish: &Wish) -> Result<Person> {
        let packer = Packer::from_far(gpu);
        self.person_with(gpu, renderer, &packer, name, wish)
    }

    /// The same in other clothes.
    pub fn person_in(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, name: &str, wish: &Wish) -> Result<Person> {
        let packer = Packer::new(gpu);
        self.person_with(gpu, renderer, &packer, name, wish)
    }

    /// Dress several people (or alternate outfits) in parallel on CPU threads, then upload to the GPU in order.
    pub fn people_in(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, asks: &[(String, Wish)]) -> Result<Vec<Result<Person>>> {
        if asks.len() <= 1 {
            return Ok(asks.iter().map(|(name, wish)| self.person_in(gpu, renderer, name, wish)).collect());
        }
        for (name, wish) in asks {
            self.asked(name, wish);
        }
        let there = self.there(renderer);
        let paints = self.paints();
        let packer = Packer::new(gpu);
        let dresser = &self.dresser;
        let freshes: Vec<Result<Fresh>> = {
            let _s = heaven_asset::trace::span_detail("library", "lib.people_work_out_par", || format!("{} people", asks.len()));
            asks.par_iter().map(|(name, wish)| Fresh::work_out(&paints, &packer, there.clone(), dresser, name, wish)).collect()
        };
        let mut out = Vec::with_capacity(freshes.len());
        {
            let _s = heaven_asset::trace::span("library", "lib.people_upload");
            for fresh in freshes {
                match fresh {
                    Ok(fresh) => {
                        let mut load = Load::new(fresh);
                        let mut err = None;
                        while match load.step(gpu, renderer, self) {
                            Ok(more) => more,
                            Err(why) => {
                                err = Some(why);
                                false
                            }
                        } {
                            renderer.unload_when_full(gpu)?;
                        }
                        out.push(match err {
                            Some(why) => Err(why),
                            None => load.done(renderer, self),
                        });
                    }
                    Err(why) => out.push(Err(why)),
                }
            }
        }
        Ok(out)
    }

    fn person_with(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, packer: &Packer, name: &str, wish: &Wish) -> Result<Person> {
        self.asked(name, wish);
        let there = self.there(renderer);
        let fresh = {
            let _s = heaven_asset::trace::span_detail("library", "lib.person_work_out", || name.to_owned());
            Fresh::work_out(&self.paints(), packer, there, &self.dresser, name, wish)?
        };
        let mut load = Load::new(fresh);
        {
            let _s = heaven_asset::trace::span_detail("library", "lib.person_upload", || name.to_owned());
            while load.step(gpu, renderer, self)? {
                renderer.unload_when_full(gpu)?;
            }
        }
        load.done(renderer, self)
    }

    /// Looks from now on whether the files that dress her change.
    fn asked(&mut self, name: &str, wish: &Wish) {
        self.closets.insert(
            name.into(),
            self.dresser
                .files(name, wish)
                .into_iter()
                .map(|file| {
                    let seen = Seen::of(&file);
                    (file, seen)
                })
                .collect(),
        );
    }

    /// Other clothes for somebody who stands there, without holding up a picture. See [`Change`].
    pub fn change(&mut self, gpu: &Gpu, renderer: &mut Renderer, name: &str, wish: &Wish) -> Result<Change> {
        self.asked(name, wish);
        let there = self.there(renderer);
        Change::begin(self.paints(), Packer::new(gpu), there, self.dresser.clone(), name, wish)
    }

    /// Somebody who is not here yet and comes near, in the same way. She begins with small textures, because she is far away.
    pub fn fetch(&mut self, gpu: &Gpu, renderer: &mut Renderer, name: &str, wish: &Wish) -> Result<Change> {
        self.asked(name, wish);
        let there = self.there(renderer);
        Change::begin(self.paints(), Packer::from_far(gpu), there, self.dresser.clone(), name, wish)
    }

    /// Looks from now on whether these raw files of somebody change, or come from this checkout instead of the shared folder.
    pub(crate) fn watch(&mut self, who: &str, names: &[String]) {
        let files = names.iter().flat_map(|name| self.store.raw_paths(name)).map(|file| {
            let seen = Seen::of(&file);
            (file, seen)
        });
        self.closets.entry(who.into()).or_default().extend(files);
    }

    /// Whose muscles move a face that came without any, from BuildData/Motion/moves.json.
    fn muscles(&self) -> String {
        let moves = trail::read(self.root().join("BuildData/Motion/moves.json")).ok().and_then(|it| serde_json::from_slice::<serde_json::Value>(&it).ok());
        moves.and_then(|it| Some(it["muscles"].as_str()?.to_owned())).unwrap_or_default()
    }

    fn paints(&self) -> Paints {
        Paints { store: self.store.clone(), rules: self.rules.clone(), muscles: self.muscles() }
    }

    /// Takes a look for a material over. True when it is new.
    pub(crate) fn paint_with(&mut self, renderer: &mut Renderer, name: String, found: Found) {
        let look = match found {
            Found::Look(material, _) => Some(material),
            Found::Hidden => None,
            Found::Unknown(parent) => {
                self.note(format!("no look for {name} ({parent}). Write it in the rules for materials of the game"));
                Some(Self::strange().0)
            }
        };
        match (self.materials.get(&name).copied().flatten(), look) {
            (Some(id), Some(look)) => {
                if *renderer.painted(id) != look {
                    renderer.repaint(id, look)
                }
            }
            (None, Some(look)) => {
                let id = renderer.material(look);
                self.materials.insert(name, Some(id));
            }
            (_, None) => {
                self.materials.insert(name, None);
            }
        }
    }

    pub(crate) fn material_of(&mut self, renderer: &mut Renderer, name: &str) -> MaterialId {
        let hidden = self.hidden(renderer);
        self.materials.get(name).copied().flatten().unwrap_or(hidden)
    }

    /// Every shape and hairstyle on the card, by name.
    pub fn on_the_card(&self) -> impl Iterator<Item = &str> {
        self.shapes.keys().chain(self.hairs.keys()).map(String::as_str)
    }

    /// The names of what is on the card, so that nobody packs it again.
    /// Nothing of it leaves as long as somebody holds the list.
    fn there(&mut self, renderer: &mut Renderer) -> Uses {
        self.tidy(renderer);
        self.owned.holds(self.shapes.keys().chain(self.hairs.keys()).cloned().chain(renderer.texture_names().map(str::to_owned)).collect())
    }

    /// Each of these takes one thing over that somebody packed, and says whether it is new. When a file changed
    /// since the packing began, the change is refused and she keeps on what she wears.
    pub(crate) fn texture_of(&mut self, renderer: &mut Renderer, name: &str, load: Option<TextureParcel>) -> Result<bool> {
        let new = !renderer.has_texture(name);
        if new && let Some(load) = load {
            renderer.take_texture(name, load)?;
        }
        ensure!(renderer.has_texture(name), "{name} left the card meanwhile");
        self.stamps.insert(name.into(), self.store.stamp(name)?);
        Ok(new)
    }

    pub(crate) fn shape_of(&mut self, renderer: &mut Renderer, name: &str, own: &[String], load: Option<Goods>) -> Result<bool> {
        if self.shapes.contains_key(name) {
            return Ok(false);
        }
        let materials = own.iter().map(|it| self.material_of(renderer, it)).collect();
        let shape = match load.with_context(|| format!("{name} left the card meanwhile"))? {
            Goods::Blocks(blobs) => renderer.blocks(blobs, materials)?,
            Goods::Shape(parcel) => renderer.take_shape(name, parcel, materials)?,
        };
        self.shapes.insert(name.into(), shape);
        self.stamps.insert(name.into(), self.store.stamp(name.split(UNDER).next().unwrap_or_default())?);
        Ok(true)
    }

    pub(crate) fn hair_of(&mut self, renderer: &mut Renderer, key: &str, load: Option<HairParcel>) -> Result<bool> {
        if self.hairs.contains_key(key) {
            return Ok(false);
        }
        self.hairs.insert(key.into(), renderer.take_hair(load.with_context(|| format!("{key} left the card meanwhile"))?));
        Ok(true)
    }

    /// Notes what somebody has on the card now.
    pub(crate) fn belongs(&mut self, uses: BTreeSet<String>) -> Uses {
        self.owned.brings(uses.iter().cloned());
        self.owned.holds(uses)
    }

    /// Lets go of what somebody took off, and of what stood in a place that is gone. Call it as often as you like: as long as everybody
    /// keeps what they have it does nothing.
    pub fn tidy(&mut self, renderer: &mut Renderer) {
        self.sweep(renderer);
        let materials = &self.materials;
        let gone = self.owned.gone(|name| materials.get(name).copied().flatten().into_iter().flat_map(|id| renderer.painted(id).textures.values()));
        let mut textures = Vec::new();
        for name in gone {
            if let Some(id) = self.hairs.remove(&name) {
                renderer.forget_hair(id);
            } else if let Some(id) = self.shapes.remove(&name) {
                self.stamps.remove(&name);
                renderer.let_go(id);
            } else if renderer.has_texture(&name) {
                self.stamps.remove(&name);
                textures.push(name);
            }
        }
        renderer.let_go_of_textures(&textures);
    }

    /// Bring one texture to the card that no material asks for, such as the sky. It stays as long as somebody holds the list.
    pub fn texture(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, name: &str) -> Result<Uses> {
        renderer.texture(gpu, plain(name), 4096, || self.store.texture(name))?;
        Ok(self.belongs(BTreeSet::from([plain(name).to_owned()])))
    }

    /// As [`Library::dress`], for a thing that says itself how bright its windows are, from 0 to 1.
    pub fn dress_lit(&mut self, renderer: &mut Renderer, mesh: &str, slots: &[String], bay: Option<f32>) -> Result<Vec<MaterialId>> {
        let plain_ones = self.dress(mesh, slots)?;
        let Some(bay) = bay else { return Ok(plain_ones) };
        Ok(plain_ones
            .into_iter()
            .map(|id| {
                let look = renderer.painted(id);
                if !look.values.contains_key("bay") || look.values.get("glow_low") == look.values.get("glow_high") {
                    return id;
                }
                // A hundred steps are more than anybody sees, and keep the list short.
                let step = (bay * 100.0).round() as u32;
                if let Some(made) = self.bays.get(&(id, step)) {
                    return *made;
                }
                let mut look = look.clone();
                look.values.insert("bay".into(), vec![step as f32 / 100.0]);
                let made = renderer.material(look);
                self.bays.insert((id, step), made);
                made
            })
            .collect())
    }

    /// The materials of a mesh as they glow in some mood. `shares` says how much is left for the name of a material, and nothing is
    /// given back when all of them glow as usual.
    pub fn dimmed(&mut self, renderer: &mut Renderer, mesh: &str, slots: &[String], shares: &BTreeMap<String, f32>) -> Result<Option<Vec<MaterialId>>> {
        let ids = self.dress(mesh, slots)?;
        let names = self.painted(mesh, slots, "")?;
        let mut dims = false;
        let made = ids
            .into_iter()
            .zip(names)
            .map(|(id, name)| {
                let short = name.rsplit("/MI_").next().unwrap_or_default();
                let Some(share) = shares.get(short) else { return id };
                dims = true;
                // Beside the steps of windows and clocks.
                let key = (id, 10_000 + (share.max(0.0) * 100.0).round() as u32);
                if let Some(made) = self.bays.get(&key) {
                    return *made;
                }
                let mut look = renderer.painted(id).clone();
                for glow in ["glow", "glow_low", "glow_high", "gleam"] {
                    look.values.entry(glow.into()).and_modify(|it| it.iter_mut().for_each(|it| *it *= share));
                }
                let made = renderer.material(look);
                self.bays.insert(key, made);
                made
            })
            .collect();
        Ok(dims.then_some(made))
    }

    /// The same materials, but what glows goes by the clock: 1 for a lamp as a whole, and 2 for windows that each have their own hour.
    pub fn clocked(&mut self, renderer: &mut Renderer, ids: &[MaterialId], kind: f32) -> Vec<MaterialId> {
        ids.iter()
            .map(|id| {
                let look = renderer.painted(*id);
                if look.kind != "plain" || look.values.get("glow_high").is_none_or(|it| it[0] <= 0.0) || look.values.contains_key("by_clock") {
                    return *id;
                }
                // A step that no window has.
                let key = (*id, 1000 + kind as u32);
                if let Some(made) = self.bays.get(&key) {
                    return *made;
                }
                let mut look = look.clone();
                look.values.insert("by_clock".into(), vec![kind]);
                // How many windows its picture has across and up. A material says so itself in `panes`, and without that it is one light.
                look.values.entry("panes".into()).or_insert_with(|| vec![0.0; 2]);
                let made = renderer.material(look);
                self.bays.insert(key, made);
                made
            })
            .collect()
    }

    /// The material of each part of a mesh, when `slots` replaces the ones of its material slots.
    pub fn dress(&mut self, mesh: &str, slots: &[String]) -> Result<Vec<MaterialId>> {
        self.dress_over(mesh, slots, "")
    }

    fn dress_over(&mut self, mesh: &str, slots: &[String], over: &str) -> Result<Vec<MaterialId>> {
        let names = self.painted(mesh, slots, over)?;
        names
            .iter()
            .map(|name| {
                self.materials.get(name).copied().flatten().or(self.materials.get("hidden").copied().flatten()).with_context(|| format!("{name} is not loaded"))
            })
            .collect()
    }

    /// What each part of a mesh is painted with, with the drawing `over` it. An empty section was left out of the baked mesh.
    fn painted(&self, mesh: &str, slots: &[String], over: &str) -> Result<Vec<String>> {
        // A city asks for the same few hundred meshes two thousand times.
        static KNOWN: Kept<Vec<raw::Section>> = Kept::new();
        let about = KNOWN.of(&self.store.raw_path(mesh), || Ok(self.store.raw(mesh)?.header::<raw::Skin>()?.sections))?;
        let given = |section: &raw::Section| slots.get(section.slot_index as usize).filter(|it| !it.is_empty()).unwrap_or(&section.material).clone();
        let names = about.iter().filter(|section| section.count > 0).map(|section| self.paint_of(&section.slot, &given(section)));
        Ok(names.map(|name| if over.is_empty() || name.starts_with(SLOT) { name } else { format!("{name}{OVER}{}", plain(over)) }).collect())
    }
}

#[cfg(test)]
mod tests {
    use heaven_asset::blob::Writer;
    use heaven_render::Settle;

    use super::*;

    /// How many go to the card in each trip when they are packed in groups, and when each is packed by itself.
    fn trips(sizes: &[u64], mut waits: u64) -> [Vec<usize>; 2] {
        let mut alone = (Vec::new(), waits, 0);
        for size in sizes {
            alone = (alone.0, alone.1 + size, alone.2 + 1);
            if alone.1 > GROUP {
                alone.0.push(std::mem::take(&mut alone.2));
                alone.1 = 0;
            }
        }
        let (mut left, mut out, mut count) = (sizes.iter().copied().enumerate().collect::<VecDeque<_>>(), Vec::new(), 0);
        let mut next = 0;
        while !left.is_empty() {
            let some = group(&mut left, waits, |it| it.1);
            let most = some.iter().map(|it| it.1).max().unwrap();
            assert!(waits + some.iter().map(|it| it.1).sum::<u64>() <= GROUP.max(waits) + most, "too much in memory at once");
            for (index, size) in some {
                assert_eq!(index, next, "another order");
                (next, waits, count) = (next + 1, waits + size, count + 1);
                if waits > GROUP {
                    out.push(std::mem::take(&mut count));
                    waits = 0;
                }
            }
        }
        assert_eq!(next, sizes.len());
        [out, alone.0]
    }

    #[test]
    fn groups_leave_in_the_same_trips_as_one_by_one() {
        let mega = 1 << 20;
        for (sizes, waits, wanted) in [
            (vec![100 * mega; 8], 0, vec![3, 3]),
            (vec![100 * mega; 8], 200 * mega, vec![1, 3, 3]),
            (vec![mega, 700 * mega, 0, mega], 0, vec![2]),
            (vec![0; 5], 0, vec![]),
            (vec![mega; 3], 300 * mega, vec![1]),
            (vec![], 0, vec![]),
        ] {
            let [groups, alone] = trips(&sizes, waits);
            assert_eq!(groups, wanted);
            assert_eq!(groups, alone);
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("heaven-library-{name}-{}", std::process::id())))
        }

        /// Stripes of that size.
        fn texture(&self, name: &str, width: u32, height: u32) {
            let texels: Vec<u8> = (0..width * height).map(|it| (it % 251) as u8).collect();
            let about = raw::Texture { width, height, format: "r8".into(), ..Default::default() };
            let mut out = Writer::default();
            out.put("texels", "u8", &texels);
            out.save(&Store::new(&self.0).raw_path(name), "texture", &about).unwrap();
        }

        /// So many triangles that may bend.
        fn mesh(&self, name: &str, count: u32) {
            let mut out = Writer::default();
            let points: Vec<[f32; 3]> = (0..count).flat_map(|it| [[it as f32, 0.0, 0.0], [it as f32, 10.0, 0.0], [it as f32, 0.0, 10.0]]).collect();
            out.put("points", "f32x3", &points).put("normals", "f32x3", &vec![[1.0f32, 0.0, 0.0]; points.len()]);
            out.put("indices", "u32", &(0..3 * count).collect::<Vec<_>>());
            let about = raw::Skin { sections: vec![raw::Section { count: 3 * count, ..Default::default() }], ..Default::default() };
            out.save(&Store::new(&self.0).raw_path(name), "skin", &about).unwrap();
        }

        fn library(&self) -> Library {
            Library::new(&self.0, &self.0, &[]).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_texture_counts_as_wide_as_it_begins() {
        let folder = Folder::new("size");
        folder.texture("/Game/T_Wide", 2048, 8);
        let blobs = Store::new(&folder.0).texture("/Game/T_Wide").unwrap();
        let about: pack::Texture = blobs.header().unwrap();
        let from = |mip: u32| (mip..about.mips).map(|mip| about.format.size((2048 >> mip).max(1), (8 >> mip).max(1)) as u64).sum::<u64>();
        assert_eq!([4096, 1024, 300, 0].map(|most| texture_size(&blobs, most)), [from(1), from(1), from(3), from(0)], "what fits nowhere comes whole");
    }

    /// On a machine without a graphics card set HEAVEN_NO_CARD=1.
    #[test]
    fn what_is_packed_side_by_side_arrives_as_one_by_one() {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return;
        }
        let folder = Folder::new("card");
        let names = ["/Game/T_A", "/Game/T_B", "/Game/T_C", "/Game/T_D"];
        for (name, width) in names.into_iter().zip([2048, 512, 64, 1024]) {
            folder.texture(name, width, 16);
        }
        for (name, count) in [("/Game/SK_C", 5), ("/Game/SK_A", 9), ("/Game/SK_B", 2)] {
            folder.mesh(name, count);
        }
        let mut library = folder.library();
        let mut gpu = Gpu::new(None).unwrap();
        let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let [mut renderer, mut alone] = [(); 2].map(|()| Renderer::new(&mut gpu, &shaders, [64, 64], Settle::Patience(1)).unwrap());
        // One of them is there already, one is missing, one may never be wide, and the card is told to keep all of them small.
        let look = |names: &[&str], widest: &[(&str, u32)]| -> Look {
            let textures = names.iter().map(|it| ((*it).to_owned(), (*it).to_owned())).collect();
            (pack::Material { textures, ..Default::default() }, widest.iter().map(|(name, most)| ((*name).to_owned(), *most)).collect())
        };
        for sharpest in [4096, 256] {
            for it in [&mut renderer, &mut alone] {
                it.let_go_of_textures(&names.map(str::to_owned));
                it.sharpest = sharpest;
                it.texture(&mut gpu, names[2], u32::MAX, || library.store.texture(names[2])).unwrap();
            }
            (library.stamps, library.notes) = Default::default();
            let before = [renderer.waits(), alone.waits()];
            library.bring(&mut gpu, &mut renderer, &[&look(&["/Game/T_None", names[0], names[1], names[2], names[3]], &[(names[3], 128)])]).unwrap();
            for (name, most) in [(names[0], u32::MAX), (names[1], u32::MAX), (names[3], 128)] {
                alone.texture(&mut gpu, name, most, || library.store.texture(name)).unwrap();
            }
            assert!(names.iter().all(|it| renderer.has_texture(it)));
            assert_eq!(renderer.waits() - before[0], alone.waits() - before[1], "they begin as wide");
            assert_eq!(library.stamps.keys().map(String::as_str).collect::<BTreeSet<_>>(), BTreeSet::from(names));
            assert!(library.notes.len() == 1 && library.notes[0].contains("T_None"), "{:?}", library.notes);
        }
        library.notes.clear();
        let place = ["/Game/SK_C", "/Game/SK_None", "/Game/SK_B", "/Game/SK_A"].map(|it| (it.to_owned(), Vec::new()));
        let before = renderer.waits();
        let (loaded, _uses) = library.load(&mut gpu, &mut renderer, &place).unwrap();
        assert_eq!(loaded.iter().map(|it| it.as_ref().map(|it| it.0.0)).collect::<Vec<_>>(), [Some(2), None, Some(1), Some(0)], "numbered by name");
        assert!(library.notes.len() == 1 && library.notes[0].contains("SK_None"), "{:?}", library.notes);
        assert!(place.iter().all(|(name, _)| library.stamps.contains_key(name) == (name != "/Game/SK_None")));
        let paint = alone.material(pack::Material::default());
        let came = alone.waits();
        for name in ["/Game/SK_A", "/Game/SK_B", "/Game/SK_C"] {
            alone.shape(&mut gpu, name, &library.store.mesh(name).unwrap(), vec![paint]).unwrap();
        }
        assert_eq!(renderer.waits() - before, alone.waits() - came);
    }

    #[test]
    fn a_second_scene_in_a_place_needs_its_paint_as_well() {
        let folder = std::env::temp_dir().join(format!("heaven-library-{}", std::process::id()));
        let section = |material: &str| raw::Section { material: material.into(), count: 3, ..Default::default() };
        let about = raw::Skin { sections: vec![section("/Game/Hall/Materials/Paint.Paint")], ..Default::default() };
        Writer::default().save(&folder.join("raw/Game/Hall/Meshes/Walls.heav"), "mesh", &about).unwrap();
        let mut library = Library::new(&folder, &folder, &[]).unwrap();
        let place = [("/Game/Hall/Meshes/Walls.Walls".to_owned(), vec!["/Game/Hall/Materials/Glass".to_owned()])];
        let first = library.wears(&place);
        library.shapes.insert("/Game/Hall/Meshes/Walls".into(), ShapeId(0));
        let second = library.wears(&place);
        std::fs::remove_dir_all(&folder).unwrap();
        // The first one hears from the mesh itself, while it goes to the card.
        assert_eq!(first.into_iter().collect::<Vec<_>>(), ["/Game/Hall/Materials/Glass"]);
        assert_eq!(second.into_iter().collect::<Vec<_>>(), ["/Game/Hall/Materials/Glass", "/Game/Hall/Materials/Paint"]);
    }
}
