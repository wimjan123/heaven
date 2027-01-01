//! What the engine loads. Written by `heaven-bake`, in metres, right-handed, Z up.

mod blocks;
mod rig;
mod soft;

use std::collections::BTreeMap;

pub use blocks::*;
pub use rig::*;
pub use soft::*;

use serde::{Deserialize, Serialize};

/// `kind: "mesh"`. Blobs: `points` f32x3, `frames` u32x2 (see [`frame`]), `uv` f32x2, `uv1` f32x2 and `colors` u8x4 when it has
/// them, `keeps` u32x6 for cloth that stays outside the skin behind it (heaven-anim/src/keep.rs), `indices` u32, and for something on bones `joints` u16xN with `weights` u16xN, N being `influences`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mesh {
    pub stamp: String,
    pub parts: Vec<MeshPart>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// 0 for something that never bends.
    pub influences: u32,
    pub bones: Vec<String>,
}

/// Metres that the coarser shape for rays may be from what is drawn, see [`MeshPart::rays`].
pub const RAYS_OFF: f32 = 0.004;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeshPart {
    pub slot: String,
    pub material: String,
    pub first: u32,
    pub count: u32,
    pub casts_shadow: bool,
    /// The first and how many of the blob `rays`, a coarser shape on the same points. Nothing for a part that has none.
    #[serde(default)]
    pub rays: [u32; 2],
    /// How many of `count` come last and stand around the head of whoever wears it. Nobody sees those of the one he looks through.
    #[serde(default)]
    pub around: u32,
}

/// `kind: "texture"`. Blob `texels`: all mips behind each other, the finest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Texture {
    pub stamp: String,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub format: Texels,
    pub srgb: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Texels {
    /// One channel.
    Bc4,
    /// Two channels, for the X and Y of a normal.
    Bc5,
    /// Colour, or four masks.
    Bc7,
    /// Light beyond white, without alpha.
    Bc6h,
    /// Light beyond white.
    Rgba16f,
}

impl Texels {
    /// Bytes of a mip.
    pub fn size(self, width: u32, height: u32) -> usize {
        let blocks = width.div_ceil(4) as usize * height.div_ceil(4) as usize;
        match self {
            Self::Bc4 => blocks * 8,
            Self::Bc5 | Self::Bc6h | Self::Bc7 => blocks * 16,
            Self::Rgba16f => width as usize * height as usize * 8,
        }
    }
}

/// How a surface looks. `kind` selects `shaders/looks/<kind>.slang` (compiled via generated `kinds.slang`), which defines the fields it reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Material {
    pub kind: String,
    pub textures: BTreeMap<String, String>,
    pub values: BTreeMap<String, Vec<f32>>,
    pub two_sided: bool,
    /// Glass that is looked through. Its `color` is what comes through it.
    pub clear: bool,
    /// Holes where the texture says so, below this value. 0 for none.
    pub clip: f32,
    /// A thin layer of water. You see what lies under it, and rays pass it.
    pub film: bool,
}

/// A normal and a tangent in two numbers. The lowest bit of the second says which way the bitangent points.
pub fn frame(normal: glam::Vec3, tangent: glam::Vec4) -> [u32; 2] {
    let normal = normal.normalize_or(glam::Vec3::Z);
    let along = (tangent.truncate() - normal * normal.dot(tangent.truncate())).try_normalize().unwrap_or_else(|| normal.any_orthonormal_vector());
    [fold(normal), (fold(along) & !1) | u32::from(tangent.w < 0.0)]
}

/// A tangent as an angle around its normal, in 15 bits, and the way of the bitangent in the lowest bit. It turns from the first
/// of the two directions that `across` in shaders/table.slang gives, so both have to agree.
pub fn spin(normal: glam::Vec3, tangent: glam::Vec4) -> u32 {
    let normal = unfold(fold(normal.normalize_or(glam::Vec3::Z)));
    let side = if normal.z >= 0.0 { 1.0 } else { -1.0 };
    let (a, b) = (-1.0 / (side + normal.z), normal.x * normal.y * (-1.0 / (side + normal.z)));
    let one = glam::Vec3::new(1.0 + side * normal.x * normal.x * a, side * b, -side * normal.x);
    let two = glam::Vec3::new(b, side + normal.y * normal.y * a, -normal.y);
    let along = tangent.truncate();
    let turn = f32::atan2(along.dot(two), along.dot(one)) / std::f32::consts::TAU;
    ((turn.rem_euclid(1.0) * 32768.0).round() as u32 & 32767) << 1 | u32::from(tangent.w < 0.0)
}

pub fn unfold(packed: u32) -> glam::Vec3 {
    let flat = [packed & 0xffff, packed >> 16].map(|it| it as f32 / 65535.0 * 2.0 - 1.0);
    let z = 1.0 - flat[0].abs() - flat[1].abs();
    let under = (-z).clamp(0.0, 1.0);
    let bend = |it: f32| if it >= 0.0 { it - under } else { it + under };
    glam::Vec3::new(bend(flat[0]), bend(flat[1]), z).normalize()
}

/// A direction in 32 bits, folded onto an octahedron.
fn fold(direction: glam::Vec3) -> u32 {
    let flat = direction / (direction.x.abs() + direction.y.abs() + direction.z.abs());
    let sign = |value: f32| if value >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if flat.z >= 0.0 { (flat.x, flat.y) } else { ((1.0 - flat.y.abs()) * sign(flat.x), (1.0 - flat.x.abs()) * sign(flat.y)) };
    let pack = |value: f32| ((value * 0.5 + 0.5) * 65535.0).round() as u32;
    pack(x) | pack(y) << 16
}
