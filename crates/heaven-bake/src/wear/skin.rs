//! Body and bust as one skin with the same points for everybody, and how that of one differs from that of another.

use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::Vec3;
use heaven_asset::{blob::Blobs, live::Kept, raw};
use rayon::prelude::*;

use super::{
    layers::Laid,
    near::{Near, ways},
};
use crate::{Store, axes};

/// The reference body on which garments are cut.
pub const SKIN: &str = "/Game/Pieces/Skin";
/// Metres between the points that carry cloth along, for cloth close to the skin and further away.
const CELLS: [f32; 4] = [0.010, 0.020, 0.040, 0.080];

/// How far a point of cloth or skin belongs to the left arm, the right one, the left leg and the right one.
pub type Limb = [f32; 4];

pub fn limb(names: &[Limb], joints: &[u16; 8], weights: &[f32; 8]) -> Limb {
    let mut out = [0.0; 4];
    for (joint, weight) in joints.iter().zip(weights) {
        (0..4).for_each(|k| out[k] += names[usize::from(*joint)][k] * weight);
    }
    out
}

pub fn limbs(bones: &[String]) -> Vec<Limb> {
    let arms = ["upperarm", "lowerarm", "hand", "wrist", "thumb", "index_", "middle_", "ring_", "pinky"];
    let legs = ["thigh", "calf", "foot", "ankle", "ball", "bigtoe", "indextoe", "middletoe", "ringtoe", "littletoe"];
    let one = |name: &String| {
        let of = |some: &[&str]| some.iter().any(|it| name.starts_with(it));
        let left = name.ends_with("_l") || name.contains("_l_");
        std::array::from_fn(|k| f32::from(u8::from((if k < 2 { of(&arms) } else { of(&legs) }) && (k % 2 == 0) == left)))
    };
    bones.iter().map(one).collect()
}

/// The skin that pieces are cut on.
pub struct Base {
    pub points: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub near: Near,
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    pub bones: Vec<String>,
    pub limbs: Vec<Limb>,
    /// How many of the points belong to the body. The rest is the bust of a face, and these are its points there.
    pub body: usize,
    pub bust: Vec<u32>,
    cells: [Cells; 4],
}

/// Some points of the skin that stand for all, with how much skin each of them has.
struct Cells {
    size: f32,
    chosen: Vec<(u32, f32)>,
    boxes: HashMap<[i32; 3], Vec<u32>>,
}

impl Cells {
    fn new(points: &[Vec3], area: &[f32], size: f32) -> Self {
        let mut all: HashMap<[i32; 3], (Vec3, f32, Vec<u32>)> = HashMap::new();
        for (index, (at, area)) in points.iter().zip(area).enumerate() {
            let it = all.entry((*at / size).floor().as_ivec3().to_array()).or_default();
            it.0 += *at * *area;
            it.1 += area;
            it.2.push(index as u32);
        }
        let mut chosen: Vec<(u32, f32)> = all
            .into_values()
            .filter(|it| it.1 > 0.0)
            .map(|(sum, area, some)| {
                let middle = sum / area;
                (
                    some.into_iter()
                        .min_by(|a, b| points[*a as usize].distance_squared(middle).total_cmp(&points[*b as usize].distance_squared(middle)).then(a.cmp(b)))
                        .expect("a box is only there for a point"),
                    area,
                )
            })
            .collect();
        chosen.sort_by_key(|it| it.0);
        let mut boxes: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (index, (at, _)) in chosen.iter().enumerate() {
            boxes.entry((points[*at as usize] / (size * 2.0)).floor().as_ivec3().to_array()).or_default().push(index as u32);
        }
        Self { size, chosen, boxes }
    }

    /// Everything within `reach`, by its place in `chosen`.
    fn around(&self, at: Vec3, reach: f32, mut each: impl FnMut(u32, f32)) {
        let size = self.size * 2.0;
        let [low, high] = [(at - reach) / size, (at + reach) / size].map(|it| it.floor().as_ivec3());
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    self.boxes.get(&[x, y, z]).into_iter().flatten().for_each(|it| {
                        let (point, area) = self.chosen[*it as usize];
                        each(point, area)
                    });
                }
            }
        }
    }
}

/// How cloth on the base goes over to somebody: which points of the skin carry each point of it, and by how much.
pub struct Carry(Vec<Vec<(u32, f32)>>);

impl Base {
    pub fn open(store: &Store) -> Result<Arc<Self>> {
        static KNOWN: Kept<Base> = Kept::new();
        KNOWN.of(&store.raw_path(SKIN), || Self::read(&store.raw(SKIN)?))
    }

    fn read(file: &Blobs) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct About {
            body: usize,
            bones: Vec<String>,
        }
        let about: About = file.header()?;
        let points = file.get::<Vec3>("points")?.to_vec();
        let triangles = file.get::<u32>("indices")?.as_chunks::<3>().0.to_vec();
        ensure!(triangles.iter().flatten().all(|it| (*it as usize) < points.len()), "the skin names a point that is not there");
        let mut area = vec![0.0f32; points.len()];
        for t in &triangles {
            let [a, b, c] = t.map(|i| points[i as usize]);
            t.iter().for_each(|i| area[*i as usize] += (b - a).cross(c - a).length() / 6.0);
        }
        let joints = file.get::<[u16; 8]>("joints")?.to_vec();
        let weights: Vec<[f32; 8]> = file.get::<[u16; 8]>("weights")?.iter().map(|it| it.map(|it| f32::from(it) / 65535.0)).collect();
        let names = limbs(&about.bones);
        Ok(Self {
            near: Near::new(&points, &ways(&points, &triangles), &triangles),
            limbs: joints.iter().zip(&weights).map(|(j, w)| limb(&names, j, w)).collect(),
            cells: CELLS.map(|size| Cells::new(&points, &area, size)),
            points,
            triangles,
            joints,
            weights,
            bones: about.bones,
            body: about.body,
            bust: file.get::<u32>("bust")?.to_vec(),
        })
    }

    /// `far` is how loose each point hangs, so that a wide skirt goes along with the whole hip and a cuff with the wrist alone.
    pub fn carry(&self, points: &[Vec3], limbs: &[Limb], far: &[f32]) -> Carry {
        let one = |((at, limb), far): ((&Vec3, &Limb), &f32)| {
            let wide = (0.75 * far).clamp(0.016, 0.12);
            // Between two sizes of boxes both count, so that no edge shows where one takes over.
            let level = (wide / 1.6 / CELLS[0]).log2().clamp(0.0, 2.999);
            let mut out: Vec<(u32, f32)> = Vec::with_capacity(160);
            for (cells, share) in [(level as usize, 1.0 - level.fract()), (level as usize + 1, level.fract())] {
                if share < 1e-3 {
                    continue;
                }
                let (first, mut sum) = (out.len(), 0.0);
                let reach = (far * far + 7.4 * wide * wide).sqrt();
                self.cells[cells].around(*at, reach, |point, area| {
                    let much = self.points[point as usize].distance_squared(*at) - far * far;
                    // Skin of another limb is close by and says nothing about this cloth.
                    let other: f32 = self.limbs[point as usize].iter().zip(limb).map(|(a, b)| (a - b).abs()).sum();
                    let weight = area * (-much / (2.0 * wide * wide) - 4.0 * other).exp();
                    if weight > 0.0 {
                        out.push((point, weight));
                        sum += weight;
                    }
                });
                out[first..].iter_mut().for_each(|it| it.1 *= share / sum.max(1e-30));
            }
            out.retain(|it| it.1 > 2e-4);
            let sum: f32 = out.iter().map(|it| it.1).sum();
            out.iter_mut().for_each(|it| it.1 /= sum.max(1e-30));
            out
        };
        Carry(points.par_iter().zip(limbs).zip(far).map(one).collect())
    }
}

impl Carry {
    pub fn to(&self, base: &Base, wearer: &Wearer, points: &[Vec3]) -> Vec<Vec3> {
        let moved: Vec<Vec3> = wearer.points.iter().zip(&base.points).map(|(there, here)| *there - *here).collect();
        points.par_iter().zip(&self.0).map(|(at, some)| *at + some.iter().map(|(point, share)| moved[*point as usize] * *share).sum::<Vec3>()).collect()
    }
}

/// Somebody's skin with the points of [`Base`].
pub struct Wearer {
    pub points: Vec<Vec3>,
    pub ways: Vec<Vec3>,
    pub near: Near,
    /// Which point of the skin each point of her raw body and of her raw face is. The face has more than its bust.
    pub body: Vec<u32>,
    pub face: Vec<Option<u32>>,
}

impl Wearer {
    /// Rotate the foot to follow a raised shoe bed.
    pub fn on_heels(&self, base: &Base, [lift, platform]: [f32; 2]) -> Self {
        let ease = |at: f32, from: f32, to: f32| {
            let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let mut points = self.points.clone();
        for side in 0..2 {
            let foot: Vec<usize> = (0..base.body).filter(|k| base.limbs[*k][2 + side] > 0.5 && self.points[*k].z < 0.16).collect();
            let low: Vec<Vec3> = foot.iter().map(|k| self.points[*k]).filter(|at| at.z < 0.06).collect();
            let joint = |name: &str| {
                let mine: Vec<Vec3> = foot.iter().filter(|k| base.bones[usize::from(base.joints[**k][0])].starts_with(name)).map(|k| self.points[*k]).collect();
                mine.iter().sum::<Vec3>() / mine.len().max(1) as f32
            };
            let ahead = (joint("ball") - joint("foot")).with_z(0.0).normalize_or(Vec3::NEG_Y);
            let (heel, toe) = low.iter().map(|at| at.dot(ahead)).fold((f32::MAX, f32::MIN), |(low, high), it| (low.min(it), high.max(it)));
            let long = toe - heel;
            for k in foot {
                let s = self.points[k].dot(ahead) - heel;
                let bed = (platform - lift) * 0.01 * ease(s, 0.2 * long, 0.68 * long)
                    + 0.005 * ease(s, 0.82 * long, long + 0.012) * if lift - platform < 4.0 { 1.0 } else { 0.3 };
                points[k].z += bed * (1.0 - ease(self.points[k].z, 0.085, 0.13));
            }
        }
        let ways = ways(&points, &base.triangles);
        Self { near: Near::new(&points, &ways, &base.triangles), ways, points, body: self.body.clone(), face: self.face.clone() }
    }

    /// Skin at the edge of a shoe gives way to it, by a few millimetres.
    pub fn in_shoes(&self, base: &Base, shoes: &[&Laid]) -> Self {
        /// How far under the leather it goes, and how far it may stand out of it to belong in there.
        const UNDER: f32 = 0.0015;
        const OUT: f32 = 0.012;
        let points: Vec<Vec3> = self
            .points
            .par_iter()
            .zip(&self.ways)
            .zip(&base.limbs)
            .map(|((at, way), limb)| {
                if at.z > 0.25 || limb[2] + limb[3] < 0.5 {
                    return *at;
                }
                let hit = shoes.iter().filter_map(|it| it.near.closest(*at, OUT)).min_by(|a, b| a.far.total_cmp(&b.far));
                // Only where the leather faces the way she does. Its upper edge pushes nobody down, and its inside nobody out.
                hit.filter(|hit| hit.front > -UNDER && hit.way.z.abs() < 0.8 && hit.way.dot(*way) > 0.5).map_or(*at, |hit| *at - hit.way * (hit.front + UNDER))
            })
            .collect();
        Self { near: Near::new(&points, &self.ways, &base.triangles), ways: self.ways.clone(), points, body: self.body.clone(), face: self.face.clone() }
    }

    /// Takes in what is wider than where her hands hang, beside her hips and as far down as her fingers reach. Wider cloth would
    /// have her hands in it whenever she stands still.
    pub fn beside_her_hands(&self, base: &Base, points: &mut [Vec3], sleeve: impl Fn(usize) -> bool) {
        /// Between her hip and her hand, and what is left of anything beyond it.
        const ROOM: f32 = 0.030;
        const LEFT: f32 = 0.2;
        let hips = base.bones.iter().position(|it| it == "pelvis").map_or(0, |k| k as u16);
        let own: Vec<Vec3> = (0..base.body).filter(|k| base.joints[*k][0] == hips && base.weights[*k][0] > 0.5).map(|k| self.points[k]).collect();
        let middle = own.iter().sum::<Vec3>() / own.len().max(1) as f32;
        let wide = own.iter().map(|it| (it.x - middle.x).abs()).fold(0.0, f32::max) + ROOM;
        let soft = |from: f32, to: f32, at: f32| {
            let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for (_, at) in points.iter_mut().enumerate().filter(|it| !sleeve(it.0)) {
            let x = at.x - middle.x;
            let more = x.abs() - wide;
            if more > 0.0 {
                let share = soft(middle.z - 0.44, middle.z - 0.26, at.z) * soft(middle.z + 0.16, middle.z + 0.06, at.z);
                at.x -= x.signum() * more * (1.0 - LEFT) * share;
            }
        }
    }
}

/// The points of a raw mesh in the order of the shape it came from, and which of them each raw point is.
fn whole(file: &Blobs) -> Result<(Vec<Vec3>, Vec<u32>)> {
    let imported = file.get::<u32>("imported").context("a skin that does not say which points are one")?;
    let raw = file.get::<[f32; 3]>("points")?;
    let mut names = imported.to_vec();
    names.sort_unstable();
    names.dedup();
    let place: Vec<u32> = imported.iter().map(|it| names.binary_search(it).expect("it is in there") as u32).collect();
    let mut points = vec![Vec3::ZERO; names.len()];
    place.iter().zip(raw).for_each(|(at, it)| points[*at as usize] = axes::point(*it));
    Ok((points, place))
}

impl Wearer {
    pub fn open(store: &Store, base: &Base, body: &str, face: &str) -> Result<Arc<Self>> {
        static KNOWN: Kept<HashMap<String, Arc<Wearer>>> = Kept::new();
        // Two people never share a body, but the same body can come with another face.
        let made = KNOWN
            .of(&store.raw_path(body), || Ok(HashMap::from([(format!("{face} {}", store.stamp(face)?), Arc::new(Self::read(store, base, body, face)?))])))?;
        match made.get(&format!("{face} {}", store.stamp(face)?)) {
            Some(known) => Ok(known.clone()),
            None => Ok(Arc::new(Self::read(store, base, body, face)?)),
        }
    }

    fn read(store: &Store, base: &Base, body: &str, face: &str) -> Result<Self> {
        let (mut points, own) = whole(&store.raw(body)?)?;
        ensure!(points.len() == base.body, "{body} is no body that clothes of the library fit, with {} points instead of {}", points.len(), base.body);
        let (all, at) = whole(&store.raw(face)?)?;
        let mut place = vec![None; all.len()];
        for (index, point) in base.bust.iter().enumerate() {
            points.push(*all.get(*point as usize).with_context(|| format!("{face} has no such neck"))?);
            place[*point as usize] = Some((base.body + index) as u32);
        }
        let ways = ways(&points, &base.triangles);
        Ok(Self { near: Near::new(&points, &ways, &base.triangles), ways, points, body: own, face: at.into_iter().map(|it| place[it as usize]).collect() })
    }
}

/// The joints of somebody's body at rest, for the file of what she wears.
pub fn bones(store: &Store, body: &str) -> Result<Vec<raw::Bone>> {
    Ok(store.raw(body)?.header::<raw::Skin>()?.bones)
}
