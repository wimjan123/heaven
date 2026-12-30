//! Cloth and hair that move.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::blob::{Blobs, Writer};

/// A part of the body that pushes cloth and hair away: a bone with the measured distance to the skin all around it.
/// `radius` has [`Limb::ALONG`] rows of [`Limb::AROUND`]. The first row looks straight out of the end at `from`, the last one
/// out of the end at `to`, and those between go evenly along the outside, over the round ends too.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Limb {
    /// Counts in the `bones` of the pack.
    pub joint: u32,
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Where the first column looks, at a right angle to the bone.
    pub side: [f32; 3],
    /// The radius of the round ends. It only spreads the rows, the real distance is in the table.
    pub thick: f32,
    pub radius: [f32; Limb::AROUND * Limb::ALONG],
}

impl Limb {
    pub const AROUND: usize = 16;
    pub const ALONG: usize = 16;

    /// Where the distance of a place in the table is measured, and between two places: a point on the bone and the way it looks, in the bind pose.
    /// The solver turns this around with cheap steps instead of angles, so both only agree through this function.
    pub fn look(&self, along: f32, around: f32) -> (Vec3, Vec3) {
        let (from, to, side) = (Vec3::from(self.from), Vec3::from(self.to), Vec3::from(self.side));
        let long = from.distance(to);
        let axis = (to - from) / long;
        let at = (along / (Self::ALONG - 1) as f32).clamp(0.0, 1.0) * (2.0 * self.thick + long);
        let (up, lean) = if at < self.thick {
            (0.0, at / self.thick - 1.0)
        } else if at > self.thick + long {
            (long, (at - self.thick - long) / self.thick)
        } else {
            (at - self.thick, 0.0)
        };
        // A walk around a square instead of a circle: |x| + |y| = 1.
        let turn = (around / Self::AROUND as f32).rem_euclid(1.0) * 4.0;
        let (x, y) = if turn < 2.0 { (1.0 - turn, 1.0 - (1.0 - turn).abs()) } else { (turn - 3.0, (turn - 3.0).abs() - 1.0) };
        let out = (side * x + axis.cross(side) * y).normalize();
        (from + axis * up, axis * lean + out * (1.0 - lean * lean).max(0.0).sqrt())
    }
}

/// Keeps two points at a distance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Link {
    pub ends: [u32; 2],
    pub length: f32,
}

/// Which points of the cage carry a drawn point. The first three shares add up to 255, or to 0 for a point that only follows
/// the bones. The last share gives some of the movement back to the bones at the top of a swinging coat.
/// A small hard part, such as a button, has the same tie everywhere and therefore keeps its shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct Tie {
    pub points: [u16; 3],
    pub shares: [u8; 4],
}

/// How a cloth moves. Everything is for each kilogram, so the weight of the cloth does not matter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClothFeel {
    /// Pull towards the fitted shape, in 1/s².
    pub pull: f32,
    /// How fast a movement against the body dies out, in 1/s.
    pub calm: f32,
    /// How fast it takes over the speed of the air, in 1/s. For cloth that faces the air: along itself it feels a tenth.
    pub drag: f32,
    /// How hard it hangs, against a free fall.
    pub weight: f32,
    /// How stiff a fold is, in 1/s².
    pub fold: f32,
    /// Share of the sliding speed that the body takes away.
    pub friction: f32,
}

/// The simulated cloth of one outfit: a coarse cage that carries the drawn cloth.
#[derive(Clone, Debug)]
pub struct Cloth {
    pub feel: ClothFeel,
    /// The bones it needs, by name. All `joints` count in this list.
    pub bones: Vec<String>,
    pub points: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    /// How far a point may leave the fitted shape. A point with 0 follows the bones.
    pub reach: Vec<f32>,
    /// How far a point may go inwards from the fitted shape: a ball of `backstop[1]` metres that lies `backstop[0]` below it.
    pub backstop: Vec<[f32; 2]>,
    /// How close a point may come to the skin.
    pub gap: Vec<f32>,
    /// Along the cloth and across it. They never give way.
    pub threads: Vec<Link>,
    /// Distances over a fold, between the far corners of two triangles.
    pub folds: Vec<Link>,
    /// From a loose point to the closest fixed one along the cloth. Only pulls when it is longer.
    pub tethers: Vec<Link>,
    /// Points of two layers that lie on each other. Only pushes when it is shorter.
    pub layers: Vec<Link>,
    /// For coats, the matching ends of each open row. Empty for a closed coat.
    pub coat_front: Option<Vec<[u32; 2]>>,
    /// Matching edges below the tip of a skirt vent, in order from top to bottom.
    pub slit: Vec<[u32; 2]>,
    /// Hands brush the outside of a coat. The joint and the middle of the palm at rest.
    pub palms: Option<[(u16, [f32; 3]); 2]>,
    pub limbs: Vec<Limb>,
    /// It gives way to `limbs` also where the fitted shape already lies in them, as a collar under a chin does.
    pub yields: bool,
    /// One for each drawn point of the outfit, in the order of the raw file.
    pub ties: Vec<Tie>,
}

#[derive(Serialize, Deserialize)]
struct ClothHead {
    feel: ClothFeel,
    bones: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    palms: Option<[(u16, [f32; 3]); 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    yields: bool,
}

impl Cloth {
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut out = Writer::default();
        out.put("points", "f32x3", &self.points)
            .put("triangles", "u32x3", &self.triangles)
            .put("joints", "u16x8", &self.joints)
            .put("weights", "f32x8", &self.weights)
            .put("reach", "f32", &self.reach)
            .put("backstop", "f32x2", &self.backstop)
            .put("gap", "f32", &self.gap)
            .put("threads", "u32x3", &self.threads)
            .put("folds", "u32x3", &self.folds)
            .put("tethers", "u32x3", &self.tethers)
            .put("layers", "u32x3", &self.layers)
            .put("limbs", LIMB, &self.limbs)
            .put("ties", "u8x10", &self.ties);
        if let Some(front) = &self.coat_front {
            out.put("coat_front", "u32x2", front);
        }
        if !self.slit.is_empty() {
            out.put("slit", "u32x2", &self.slit);
        }
        out.save(path, "loose cloth", &ClothHead { feel: self.feel, bones: self.bones.clone(), palms: self.palms, yields: self.yields })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        ensure!(file.kind() == "loose cloth", "{} holds {}, not cloth", path.display(), file.kind());
        let ClothHead { feel, bones, palms, yields } = file.header()?;
        Ok(Self {
            feel,
            bones,
            palms,
            yields,
            points: file.get("points")?.to_vec(),
            triangles: file.get("triangles")?.to_vec(),
            joints: file.get("joints")?.to_vec(),
            weights: file.get("weights")?.to_vec(),
            reach: file.get("reach")?.to_vec(),
            backstop: file.get("backstop")?.to_vec(),
            gap: file.get("gap")?.to_vec(),
            threads: file.get("threads")?.to_vec(),
            folds: file.get("folds")?.to_vec(),
            tethers: file.get("tethers")?.to_vec(),
            layers: file.get("layers")?.to_vec(),
            coat_front: if file.has("coat_front") { Some(file.get("coat_front")?.to_vec()) } else { None },
            slit: if file.has("slit") { file.get("slit")?.to_vec() } else { Vec::new() },
            limbs: file.get("limbs")?.to_vec(),
            ties: file.get("ties")?.to_vec(),
        })
    }
}

/// A [`Limb`] in 4-byte words: joint, two ends, a side, the thickness and the table.
const LIMB: &str = "f32x267";
const _: () = assert!(size_of::<Limb>() == 267 * 4);

/// How hair moves. Everything is for each kilogram.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HairFeel {
    /// How strongly a strand goes back to its own shape at the root, in 1/s². It fades to a third at the tip.
    pub shape: f32,
    /// How fast a change of that shape dies out, in 1/s.
    pub calm: f32,
    /// How fast it takes over the speed of the air, in 1/s.
    pub drag: f32,
    /// How fast neighbours take over each other's speed, in 1/s. This keeps a lock together.
    pub cling: f32,
    pub friction: f32,
    /// How hard it hangs, against a free fall.
    pub weight: f32,
}

/// The strands that are simulated. All have the same number of points, evenly along their length, and the first is the root.
/// Without a wearer there are only points, and nothing can move them.
#[derive(Clone, Debug, Default)]
pub struct Guides {
    /// The bones they need, by name. All `joints` count in this list.
    pub bones: Vec<String>,
    /// From the space of the hair to the bind pose of its wearer, as three rows.
    pub place: [[f32; 4]; 3],
    /// Points of one guide.
    pub each: usize,
    /// All points of guide 0 first.
    pub points: Vec<[f32; 3]>,
    /// The skin under each root.
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    /// The closest other guides. A guide that has fewer names itself.
    pub near: Vec<[u16; 4]>,
    /// How close each point may come to the skin.
    pub gap: Vec<f32>,
    pub limbs: Vec<Limb>,
}

/// One drawn strand.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Strand {
    /// The root in the bind pose. The points of the strand count from here.
    pub root: [f32; 3],
    /// Metres in the largest step of a point.
    pub span: f32,
    /// The triangle of the skin mesh it grows on, and the place on it: the shares of the second and third corner.
    pub triangle: u32,
    pub place: [u16; 2],
    pub first: u32,
    pub root_uv: [u16; 2],
    pub guides: [u16; 3],
    /// The same strand has the same number in every bake, for differences in colour.
    pub seed: u16,
    /// Shares of the guides, out of 255.
    pub shares: [u8; 3],
    /// Its number of points.
    pub count: u8,
}

/// A point of a drawn strand.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct StrandPoint {
    /// From the root of its strand, in 32767ths of its `span`.
    pub step: [i16; 3],
    /// How far along the guides, out of 255.
    pub along: u8,
    /// Out of 255 of the width of its group.
    pub width: u8,
}

/// Strands with one material. Their order is shuffled, so the first tenth of them is an even tenth of the hair.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrandGroup {
    pub name: String,
    pub material: String,
    pub first: u32,
    pub count: u32,
    /// Thickness in metres.
    pub width: f32,
}

/// One hairstyle.
#[derive(Clone, Debug)]
pub struct Hair {
    pub feel: HairFeel,
    pub groups: Vec<StrandGroup>,
    pub strands: Vec<Strand>,
    pub points: Vec<StrandPoint>,
    pub guides: Guides,
}

#[derive(Serialize, Deserialize)]
struct HairHead {
    feel: HairFeel,
    groups: Vec<StrandGroup>,
    bones: Vec<String>,
    place: [[f32; 4]; 3],
    each: usize,
}

impl Hair {
    /// Bytes on the card.
    pub fn drawn_bytes(&self) -> usize {
        size_of_val(&self.strands[..]) + size_of_val(&self.points[..])
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut out = Writer::default();
        out.put("strands", "u32x11", &self.strands)
            .put("points", "u8x8", &self.points)
            .put("guide_points", "f32x3", &self.guides.points)
            .put("joints", "u16x8", &self.guides.joints)
            .put("weights", "f32x8", &self.guides.weights)
            .put("near", "u16x4", &self.guides.near)
            .put("gap", "f32", &self.guides.gap)
            .put("limbs", LIMB, &self.guides.limbs);
        let Guides { bones, place, each, .. } = &self.guides;
        let head = HairHead { feel: self.feel, groups: self.groups.clone(), bones: bones.clone(), place: *place, each: *each };
        out.save(path, "loose hair", &head)
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::read(&Blobs::open(path)?).with_context(|| format!("reading {}", path.display()))
    }

    pub fn read(file: &Blobs) -> Result<Self> {
        ensure!(file.kind() == "loose hair", "it holds {}, not hair", file.kind());
        let HairHead { feel, groups, bones, place, each } = file.header()?;
        let guides = Guides {
            bones,
            place,
            each,
            points: file.get("guide_points")?.to_vec(),
            joints: file.get("joints")?.to_vec(),
            weights: file.get("weights")?.to_vec(),
            near: file.get("near")?.to_vec(),
            gap: file.get("gap")?.to_vec(),
            limbs: file.get("limbs")?.to_vec(),
        };
        Ok(Self { feel, groups, strands: file.get("strands")?.to_vec(), points: file.get("points")?.to_vec(), guides })
    }
}
