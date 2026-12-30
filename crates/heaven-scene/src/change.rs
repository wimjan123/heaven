//! Somebody on her way to the card. [`Fresh`] is everything about her that takes the disk or a processor, and any thread can
//! work it out. [`Load`] then brings it over in small steps, so that a change of clothes never holds up a picture.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{
        Arc, OnceLock,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use anyhow::{Context, Result};
use glam::{Affine3A, Vec3};
use heaven_asset::{blob::Blobs, pack, raw, trail};
use heaven_bake::{Found, Hangs, Store, Translate, Wearer, axes, plain};
use heaven_gpu::Gpu;
use heaven_render::{HairLook, HairParcel, Packer, Renderer, ShapeParcel, TextureParcel};
use rayon::prelude::*;

use crate::{
    collar::Collar,
    dress::{Dressed, Dresser, Wish},
    library::{Grown, Library, OVER, Person, SLOT, UNDER, Worn, parts, rest},
};

/// Bytes that travel to the card with one picture. More would be felt.
const TRAVELS: u64 = 9 << 20;

/// Metres of cloth that the hair of somebody in pieces of the library falls on.
const THICK: f32 = 0.006;

/// How materials are looked up without a library: by the rules, for one person.
#[derive(Clone)]
pub(crate) struct Paints {
    pub store: Store,
    pub rules: Translate,
    /// Whose muscles move a face that came without any.
    pub muscles: String,
}

impl Paints {
    /// What a part of a mesh is painted with: the look of its slot, or else its material.
    fn paint_of(&self, slot: &str, material: &str) -> String {
        if self.rules.slot(slot).is_some() { format!("{SLOT}{slot}") } else { plain(material).into() }
    }

    fn find(&self, made: &BTreeMap<String, raw::Material>, name: &str) -> Result<Found> {
        if let Some(slot) = name.strip_prefix(SLOT) {
            return self.rules.slot(slot).context("a slot without a look");
        }
        if let Some((under, over)) = name.split_once(OVER) {
            return Ok(self.find(made, under)?.under(self.find(made, over)?));
        }
        let mut about: raw::Material = match made.get(name) {
            Some(known) => known.clone(),
            None => self.store.raw(name)?.header()?,
        };
        about.source = name.into();
        self.rules.find(&about)
    }

    /// What each part of a mesh is painted with, with the drawing `over` it. An empty section was left out of the baked mesh.
    fn painted(&self, about: &raw::Skin, slots: &[String], over: &str) -> Vec<String> {
        let given = |section: &raw::Section| slots.get(section.slot_index as usize).filter(|it| !it.is_empty()).unwrap_or(&section.material).clone();
        let names = about.sections.iter().filter(|section| section.count > 0).map(|section| self.paint_of(&section.slot, &given(section)));
        names.map(|name| if over.is_empty() || name.starts_with(SLOT) { name } else { format!("{name}{OVER}{}", plain(over)) }).collect()
    }
}

/// A mesh on its way. What never bends comes in blocks, which fetch themselves.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Goods {
    Blocks(Blobs),
    Shape(ShapeParcel),
}

/// One mesh of her, ready to go.
struct Piece {
    part: raw::Part,
    /// Its name on the card.
    key: String,
    /// Until it is on the card.
    load: Option<Goods>,
    about: pack::Mesh,
    /// What its parts are painted with when nobody says otherwise, and what they are painted with on her.
    own: Vec<String>,
    names: Vec<String>,
    back: Vec<Affine3A>,
    hangs: Option<(String, Affine3A)>,
    drop: Option<(Vec3, f32)>,
    cloth: Option<pack::Cloth>,
}

/// One hairstyle of her.
struct Style {
    part: raw::Part,
    hair: pack::Hair,
    load: Option<HairParcel>,
    /// Another name for the same hair on somebody else, or over other clothes.
    key: String,
}

/// Everything about somebody that is worked out before the card hears of her.
pub struct Fresh {
    name: String,
    dressed: Dressed,
    skeleton: BTreeMap<String, Affine3A>,
    body: Option<Arc<pack::Rig>>,
    face: Option<Arc<pack::Rig>>,
    pieces: Vec<Piece>,
    styles: Vec<Style>,
    looks: Vec<(String, Found)>,
    textures: Vec<(String, Option<TextureParcel>)>,
    tuck: Vec<u8>,
    /// The same for the bust that belongs to her face, out of clothes that say which skin lies under them.
    bust: Vec<u8>,
    /// The materials and the hair of hers. A shape or a picture says itself when its file changes, and these do not.
    pub(crate) watch: Vec<String>,
    /// What went wrong and left something out.
    notes: Vec<String>,
    _claimed: Arc<BTreeSet<String>>,
}

impl Fresh {
    /// `claimed` are the names of what the card has already. It stays there until she is.
    pub(crate) fn work_out(paints: &Paints, packer: &Packer, claimed: Arc<BTreeSet<String>>, dresser: &Dresser, name: &str, wish: &Wish) -> Result<Self> {
        let there = &*claimed;
        let store = &paints.store;
        let (start, told) = (std::time::Instant::now(), std::env::var_os("HEAVEN_WEAR").is_some());
        let clock = |what: &str| {
            if told {
                println!("  {what} after {:.0} ms", start.elapsed().as_secs_f32() * 1e3)
            }
        };
        // Somebody whom BuildData does not know comes as Unreal dressed him.
        let dressed = {
            let _s = heaven_asset::trace::span("fresh", "fresh.dress");
            if dresser.knows(name) {
                dresser.dress(store, name, wish)?
            } else {
                Dressed { about: store.raw(&crate::cast::blueprint(store, name))?.header()?, ..Default::default() }
            }
        };
        clock("she is dressed");
        let about = &dressed.about;
        let mut notes = Vec::new();
        let mut skeleton = BTreeMap::new();
        let (mut body, mut face) = (None, None);
        {
            let _s = heaven_asset::trace::span("fresh", "fresh.rigs");
            for part in about.parts.iter().filter(|part| part.class == "SkeletalMeshComponent") {
                let skin: raw::Skin = store.raw(&part.asset)?.header()?;
                // Whoever wears the library has the joints of her whole body, whatever is cut away under it.
                let whole = about.dress["WholeBody"].as_str().unwrap_or(&part.asset);
                let rig = Some(Arc::new(if part.name == "Face" { store.face(&part.asset, &paints.muscles)? } else { store.rig(whole)? }));
                if part.name == "Face" {
                    face = rig
                } else {
                    body = rig
                }
                // The body knows best where its own bones are. The face adds the ones only it has.
                for (bone, place) in rest(&skin.bones) {
                    skeleton.entry(bone).or_insert(place);
                }
            }
        }
        let collar = Collar::of(&skeleton);
        let drawn: Vec<&raw::Part> =
            about.parts.iter().filter(|part| ["SkeletalMeshComponent", "ChaosClothComponent", "StaticMeshComponent"].contains(&part.class.as_str())).collect();
        let fittings =
            |name: &str, what: &str| about.dress["Fittings"].as_array().into_iter().flatten().any(|it| it[what] == true && it["Name"].as_str() == Some(name));
        let body_mesh = about.dress["WholeBody"].as_str().or(about.dress["BodyMesh"].as_str()).unwrap_or_default();
        let made: Vec<Result<Piece>> = {
            let _s = heaven_asset::trace::span("fresh", "fresh.pieces_par");
            drawn
                .par_iter()
                .map(|part| {
                    let made: raw::Skin = store.raw(&part.asset)?.header()?;
                    // A jewel never bends, and stands on somebody as a whole.
                    let blobs = if store.raw(&part.asset)?.kind() == "mesh" { store.blocks(&part.asset)? } else { store.mesh(&part.asset)? };
                    let mesh: pack::Mesh = store.mesh(&part.asset)?.header()?;
                    let bones = rest(&made.bones);
                    let back = mesh.bones.iter().map(|bone| bones.get(bone).map_or(Affine3A::IDENTITY, |place| place.inverse())).collect();
                    let hangs = (mesh.influences == 0).then(|| (part.socket.clone(), axes::whole(&part.place)));
                    let drop = hangs.as_ref().filter(|_| fittings(&part.name, "bHangs")).map(|(_, place)| {
                        let (low, high) = (Vec3::from(mesh.min), Vec3::from(mesh.max));
                        let scale = place.to_scale_rotation_translation().0.z;
                        (((low + high) / 2.0).with_z(high.z), ((high.z - low.z) * scale * 0.6).max(0.005))
                    });
                    let cloth = if part.class == "ChaosClothComponent" {
                        store.cloth(&part.asset, body_mesh).unwrap_or_else(|error| {
                            trail::lost(format!("{} hangs still: {error:#}", part.asset));
                            None
                        })
                    } else {
                        None
                    };
                    let own: Vec<String> = parts(&blobs)?.iter().map(|part| paints.paint_of(&part.slot, &part.material)).collect();
                    let load = match blobs.kind() {
                        // The body has to wait for what lies on it.
                        _ if part.name == "Body" => None,
                        _ if there.contains(plain(&part.asset)) => None,
                        "blocks" => Some(Goods::Blocks(blobs)),
                        _ => {
                            let apart = match &collar {
                                Some(collar) if part.class == "ChaosClothComponent" => collar.apart(&blobs)?,
                                _ => None,
                            };
                            Some(Goods::Shape(packer.shape(plain(&part.asset), apart.as_ref().unwrap_or(&blobs))?))
                        }
                    };
                    Ok(Piece {
                        names: paints.painted(&made, &part.materials, &part.overlay),
                        part: (*part).clone(),
                        key: plain(&part.asset).into(),
                        load,
                        about: mesh,
                        own,
                        back,
                        hangs,
                        drop,
                        cloth,
                    })
                })
                .collect()
        };
        clock("her shapes are baked");
        let mut pieces = Vec::new();
        for piece in made {
            match piece {
                Ok(piece) => pieces.push(piece),
                Err(error) => notes.push(format!("{error:#}")),
            }
        }
        let has_face = pieces.iter().any(|it| it.part.name == "Face");
        let styles = {
            let _s = heaven_asset::trace::span("fresh", "fresh.styles");
            Self::styles(store, packer, there, about, has_face, &mut notes)
        };
        clock("her hair is done");
        let mut wanted: BTreeSet<String> = pieces.iter().flat_map(|it| it.own.iter().chain(&it.names)).cloned().collect();
        wanted.extend(styles.iter().flat_map(|it| &it.part.materials).map(|it| plain(it).to_owned()));
        let mut looks = Vec::new();
        {
            let _s = heaven_asset::trace::span("fresh", "fresh.looks");
            for name in wanted.into_iter().filter(|it| !it.is_empty()) {
                match paints.find(&dressed.made, &name) {
                    Ok(found) => looks.push((name, found)),
                    Err(error) => notes.push(format!("{name}: {error:#}")),
                }
            }
        }
        let watch = looks
            .iter()
            .map(|it| it.0.clone())
            .chain(about.parts.iter().filter(|it| it.class == "GroomComponent").map(|it| it.asset.clone()))
            .filter(|it| it.starts_with('/') && !it.contains(OVER))
            .collect();
        let tuck = {
            let _s = heaven_asset::trace::span("fresh", "fresh.tuck");
            Self::tuck(store, &pieces, &looks)?
        };
        // The same body gives way in other places under other clothes, and stays another one as long as somebody stands there in it.
        if let Some(body) = pieces.iter_mut().find(|it| it.part.name == "Body") {
            if !tuck.is_empty() {
                body.key += &format!("{UNDER}{:016x}", heaven_bake::short(&tuck));
            }
            if !there.contains(&body.key) {
                body.load = Some(Goods::Shape(packer.shape(&body.key, &store.mesh(&body.part.asset)?)?));
            }
        }
        let bust = Self::bust(store, &pieces)?;
        if let Some(face) = pieces.iter_mut().find(|it| it.part.name == "Face" && !bust.is_empty()) {
            face.key += &format!("{UNDER}{:016x}", heaven_bake::short(&bust));
            face.load = if there.contains(&face.key) { None } else { Some(Goods::Shape(packer.shape(&face.key, &store.mesh(&face.part.asset)?)?)) };
        }
        clock("her skin gives way");
        // Who needs more of a picture than somebody else decides.
        let mut wide: BTreeMap<&str, u32> = BTreeMap::new();
        for (material, widest) in looks.iter().filter_map(|(_, it)| if let Found::Look(material, widest) = it { Some((material, widest)) } else { None }) {
            for name in material.textures.values() {
                let most = widest.get(name).copied().unwrap_or(u32::MAX);
                wide.entry(name).and_modify(|it| *it = most.max(*it)).or_insert(most);
            }
        }
        let mut textures = Vec::new();
        let load = |name: &str, most: u32| if there.contains(name) { Ok(None) } else { packer.texture(name, store.texture(name)?, most).map(Some) };
        let packed_textures = {
            let _s = heaven_asset::trace::span("fresh", "fresh.textures_par");
            wide.into_par_iter().map(|(name, most)| (name.to_owned(), load(name, most))).collect::<Vec<_>>()
        };
        for (name, load) in packed_textures {
            match load {
                Ok(load) => textures.push((name, load)),
                Err(error) => notes.push(format!("{error:#}")),
            }
        }
        clock("everything is packed");
        Ok(Self { name: name.into(), skeleton, body, face, pieces, styles, looks, textures, tuck, bust, watch, notes, dressed, _claimed: claimed })
    }

    fn styles(store: &Store, packer: &Packer, there: &BTreeSet<String>, about: &raw::Person, face: bool, notes: &mut Vec<String>) -> Vec<Style> {
        let grooms: Vec<&raw::Part> = about.parts.iter().filter(|part| part.class == "GroomComponent").collect();
        let of = |name: &str| about.parts.iter().find(|part| part.name == name).map(|part| part.asset.as_str());
        let library = about.dress["WholeBody"].as_str();
        let clothes: Vec<&str> = about
            .parts
            .iter()
            .filter(|part| part.class == "ChaosClothComponent" && part.visible && library.is_none())
            .map(|part| part.asset.as_str())
            .collect();
        // The binding says on which head it was grown, unless that is her own.
        let from = |part: &&raw::Part| -> String {
            if let Some(lender) = part.properties["LentBy"].as_str() {
                return lender.into();
            }
            let read = || store.raw(plain(&part.binding)).ok()?.header::<raw::Object>().ok();
            (!part.binding.is_empty())
                .then(read)
                .flatten()
                .and_then(|it| it.properties["SourceSkeletalMesh"].as_str().map(|it| plain(it).to_owned()))
                .unwrap_or_default()
        };
        let from: Vec<String> = grooms.iter().map(from).collect();
        // Hair falls on what somebody wears, so it is worked out for her. Without a face or body it only hangs there.
        let alone =
            || -> Vec<Result<(String, pack::Hair)>> { grooms.par_iter().map(|part| Ok((plain(&part.asset).to_owned(), store.hair(&part.asset)?))).collect() };
        let baked: Vec<Result<(String, pack::Hair)>> = match (of("Face").filter(|_| face), library.or(of("Body"))) {
            (Some(face), Some(body)) => match store.hair_on(
                &Wearer { face, body, clothes: &clothes, thick: if library.is_some() { THICK } else { 0.0 } },
                &grooms
                    .iter()
                    .zip(&from)
                    .map(|(part, from)| Hangs {
                        hair: &part.asset,
                        socket: &part.socket,
                        place: part.place,
                        from,
                        off: !part.socket.is_empty() && !from.is_empty(),
                    })
                    .collect::<Vec<_>>(),
            ) {
                Ok(all) => all.into_iter().map(Ok).collect(),
                Err(error) => {
                    notes.push(format!("the hair of {} hangs still: {error:#}", about.source));
                    alone()
                }
            },
            _ => alone(),
        };
        let mut out = Vec::new();
        for (part, hair) in grooms.into_iter().zip(baked) {
            match hair {
                // `hair_on` already keys by hair, face, body, and upper clothes; share identical GPU strand buffers.
                Ok((key, hair)) => match (!there.contains(&key)).then(|| packer.hair(&key, &hair)).transpose() {
                    Ok(load) => out.push(Style { part: part.clone(), hair, load, key }),
                    Err(error) => notes.push(format!("{} has no {}: {error:#}", about.source, part.name)),
                },
                Err(error) => notes.push(format!("{} has no {}: {error:#}", about.source, part.name)),
            }
        }
        out
    }

    /// Nobody can cut a face to fit, so where clothes cover its bust at every moment the skin gives way.
    fn bust(store: &Store, pieces: &[Piece]) -> Result<Vec<u8>> {
        let Some(face) = pieces.iter().find(|it| it.part.name == "Face") else { return Ok(Vec::new()) };
        let mut cloths = Vec::new();
        for piece in pieces.iter().filter(|it| it.part.visible && it.part.when.is_empty() && it.part.class == "ChaosClothComponent") {
            if store.raw(&piece.part.asset)?.has("covers_face") {
                cloths.push(piece.part.asset.as_str());
            }
        }
        if cloths.is_empty() { Ok(Vec::new()) } else { store.bust(&face.part.asset, &cloths) }
    }

    /// Skin gives way under what is always worn and hides it.
    fn tuck(store: &Store, pieces: &[Piece], looks: &[(String, Found)]) -> Result<Vec<u8>> {
        let Some(body) = pieces.iter().find(|it| it.part.name == "Body") else { return Ok(Vec::new()) };
        // Pieces of the library stay outside her skin by themselves.
        if body.part.asset.starts_with(heaven_bake::wear::WORN) {
            return Ok(Vec::new());
        }
        let looks: HashMap<&str, &Found> = looks.iter().map(|(name, it)| (name.as_str(), it)).collect();
        let mut over = Vec::new();
        for piece in pieces.iter().filter(|it| it.part.visible && it.part.when.is_empty() && it.part.class == "ChaosClothComponent") {
            let made: raw::Skin = store.raw(&piece.part.asset)?.header()?;
            let slots = made.sections.iter().filter(|section| section.count > 0).map(|section| section.slot.clone());
            let seen_through = |name: &String| match looks.get(name.as_str()) {
                Some(Found::Look(it, _)) => it.kind == "net" || it.kind == "hidden" || it.textures.contains_key("alpha"),
                Some(Found::Unknown(_)) => false,
                Some(Found::Hidden) | None => true,
            };
            over.push((piece.part.asset.as_str(), slots.zip(&piece.names).filter(|(_, name)| seen_through(name)).map(|(slot, _)| slot).collect()));
        }
        if over.is_empty() { Ok(Vec::new()) } else { store.tucked(&body.part.asset, &over) }
    }

    /// Everything on the card that belongs to her, by name.
    fn uses(&self) -> BTreeSet<String> {
        let shapes = self.pieces.iter().map(|it| it.key.clone());
        shapes.chain(self.styles.iter().map(|it| it.key.clone())).chain(self.textures.iter().map(|it| it.0.clone())).collect()
    }
}

enum Step {
    Texture(usize),
    Paint,
    Shape(usize),
    Hair(usize),
    Tuck,
}

/// Brings somebody to the card, one thing at a time.
pub struct Load {
    fresh: Fresh,
    left: VecDeque<Step>,
}

impl Load {
    pub fn new(fresh: Fresh) -> Self {
        let textures = (0..fresh.textures.len()).map(Step::Texture);
        let rest = [Step::Paint].into_iter().chain((0..fresh.pieces.len()).map(Step::Shape)).chain((0..fresh.styles.len()).map(Step::Hair)).chain([Step::Tuck]);
        Self { left: textures.chain(rest).collect(), fresh }
    }

    /// One thing more, without what is there already. False when nothing is left.
    pub fn step(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library) -> Result<bool> {
        let fresh = &mut self.fresh;
        while let Some(step) = self.left.pop_front() {
            let new = match step {
                Step::Texture(index) => {
                    let (name, load) = &mut fresh.textures[index];
                    library.texture_of(renderer, name, load.take())?
                }
                Step::Paint => {
                    library.made.extend(std::mem::take(&mut fresh.dressed.made));
                    fresh.notes.drain(..).for_each(|it| library.note(it));
                    for (name, found) in fresh.looks.drain(..) {
                        library.paint_with(renderer, name, found);
                    }
                    false
                }
                Step::Shape(index) => {
                    let piece = &mut fresh.pieces[index];
                    let new = library.shape_of(renderer, &piece.key, &piece.own, piece.load.take())?;
                    if let Some(cloth) = &piece.cloth {
                        renderer.hang(gpu, library.shapes[&piece.key], bytemuck::cast_slice(&cloth.ties))?;
                    }
                    new
                }
                Step::Hair(index) => {
                    let style = &mut fresh.styles[index];
                    library.hair_of(renderer, &style.key, style.load.take())?
                }
                Step::Tuck => {
                    if let Some(body) = fresh.pieces.iter().find(|it| it.part.name == "Body") {
                        renderer.tuck(gpu, library.shapes[&body.key], &fresh.tuck)?;
                    }
                    if let Some(face) = fresh.pieces.iter().find(|it| it.part.name == "Face" && !fresh.bust.is_empty()) {
                        renderer.tuck(gpu, library.shapes[&face.key], &fresh.bust)?;
                    }
                    false
                }
            };
            if new {
                break;
            }
        }
        Ok(!self.left.is_empty())
    }

    /// Her, once [`Load::step`] has nothing left.
    pub fn done(self, renderer: &mut Renderer, library: &mut Library) -> Result<Person> {
        let fresh = self.fresh;
        library.watch(&fresh.name, &fresh.watch);
        let uses = library.belongs(fresh.uses());
        let dress = &fresh.dressed.about.dress;
        let switches =
            dress["Switches"].as_object().into_iter().flatten().filter_map(|(name, it)| Some((name.clone(), it["Names"][0].as_str()?.to_owned()))).collect();
        // Somebody who got dressed by an older export has the states only in her dress.
        let when = |part: &raw::Part| {
            // Two of one shape can hang there, each for another state.
            if !part.when.is_empty() {
                return part.when.clone().into_iter().collect();
            }
            dress["Switched"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|it| it["Cloth"].as_str().map(plain) == Some(plain(&part.asset)))
                .filter_map(|it| it["When"].as_object())
                .flatten()
                .filter_map(|(switch, state)| Some((switch.clone(), state.as_str()?.to_owned())))
                .collect()
        };
        let mut worn = Vec::new();
        for piece in fresh.pieces {
            let part = piece.part;
            let hard = piece
                .hangs
                .as_ref()
                .and_then(|(bone, place)| Some(reaches(*fresh.skeleton.get(bone)? * *place, [piece.about.min, piece.about.max].map(Vec3::from))))
                .unwrap_or(0.0);
            worn.push(Worn {
                shape: *library.shapes.get(&piece.key).with_context(|| format!("{} left the card meanwhile", part.asset))?,
                materials: piece.names.iter().map(|name| library.material_of(renderer, name)).collect(),
                bones: piece.about.bones,
                back: piece.back,
                hangs: piece.hangs,
                drop: piece.drop,
                visible: part.visible,
                when: when(&part),
                head: part.name == "Face" || part.parent == "Face",
                cloth: piece.cloth,
                low: if part.class == "StaticMeshComponent" { 0.0 } else { -piece.about.min[2] },
                hard,
                name: part.name,
                asset: part.asset,
            });
        }
        let skin = worn.iter().position(|it| it.name == "Face");
        let mut hair = Vec::new();
        for Style { part, hair: made, key, .. } in fresh.styles {
            let looks = made
                .groups
                .iter()
                .enumerate()
                .map(|(index, group)| {
                    let look = part.hair.get(index).cloned().unwrap_or(raw::HairLook { root_scale: 1.0, tip_scale: 1.0, ..Default::default() });
                    let material = part.materials.get(look.slot_index as usize).map_or_else(String::new, |it| plain(it).into());
                    HairLook {
                        material: library.material_of(renderer, &material),
                        width: if look.width > 0.0 { look.width * axes::UNIT } else { group.width },
                        root: look.root_scale,
                        tip: look.tip_scale,
                    }
                })
                .collect();
            // What has no socket was modelled around the whole person, and still moves with the head.
            let (bone, place) = if part.socket.is_empty() {
                ("head".to_owned(), fresh.skeleton.get("head").context("a person without a head")?.inverse())
            } else {
                (part.socket.clone(), axes::whole(&part.place))
            };
            // `bStill` is about Unreal's solver. In ours the shape of a style says what of it hangs, see `hangs` in heaven-bake.
            let swings = (made.guides.each > 0).then_some((made.guides, made.feel));
            // What hangs from a socket was modelled around that, and has no skin of its own.
            hair.push(Grown {
                shape: *library.hairs.get(&key).with_context(|| format!("{key} left the card meanwhile"))?,
                looks,
                bone,
                place,
                skin: skin.filter(|_| part.socket.is_empty()),
                swings,
                visible: part.visible,
                shadow: part.casts_shadow,
                name: part.name,
                key,
            });
        }
        Ok(Person { name: fresh.name, worn, hair, rest: fresh.skeleton, body: fresh.body, face: fresh.face, switches, uses })
    }
}

/// Metres that something goes down under the origin when it stands here. It is as large as this on its own axes.
fn reaches(place: Affine3A, [low, high]: [Vec3; 2]) -> f32 {
    (0..8).map(|it| -place.transform_point3(Vec3::select(glam::BVec3::new(it & 1 > 0, it & 2 > 0, it & 4 > 0), high, low)).z).fold(f32::NEG_INFINITY, f32::max)
}

/// Other clothes for somebody who stands there already, from [`Library::change`]. Call [`Change::step`] once for every picture until
/// it gives her, and hand her to [`crate::Body::wear`]. Until then she keeps on what she wears.
pub struct Change {
    coming: Receiver<Result<Fresh>>,
    load: Option<Load>,
}

/// Threads that only get people ready. In the pool that makes the pictures, a picture would wait for them.
fn workers() -> &'static rayon::ThreadPool {
    static WORKERS: OnceLock<rayon::ThreadPool> = OnceLock::new();
    WORKERS.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads((std::thread::available_parallelism().map_or(8, usize::from) / 4).clamp(2, 4))
            .thread_name(|it| format!("wardrobe {it}"))
            .build()
            .expect("threads for the wardrobe")
    })
}

impl Change {
    pub(crate) fn begin(paints: Paints, packer: Packer, there: Arc<BTreeSet<String>>, dresser: Dresser, name: &str, wish: &Wish) -> Result<Self> {
        let (done, coming) = channel();
        let (name, wish) = (name.to_owned(), wish.clone());
        std::thread::Builder::new().name("wardrobe".into()).spawn(move || {
            // Nobody listens any more when he changed his mind.
            let _ = done.send(workers().install(|| Fresh::work_out(&paints, &packer, there, &dresser, &name, &wish)));
        })?;
        Ok(Self { coming, load: None })
    }

    /// None as long as something is still on its way.
    pub fn step(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library) -> Result<Option<Person>> {
        if self.load.is_none() {
            match self.coming.try_recv() {
                Ok(fresh) => self.load = Some(Load::new(fresh?)),
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => anyhow::bail!("nobody works on these clothes any more"),
            }
        }
        let load = self.load.as_mut().context("just made")?;
        while load.step(gpu, renderer, library)? {
            if renderer.waits() > TRAVELS {
                return Ok(None);
            }
        }
        self.load.take().map(|it| it.done(renderer, library)).transpose()
    }
}
