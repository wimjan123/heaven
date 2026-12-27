//! Shapes and textures on the card.

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use ash::vk;
use glam::{Vec2, Vec3};
use heaven_asset::{blob::Blobs, pack};
use heaven_gpu::{Accel, Buffer, Cmd, Gpu, Image, ImageKind, Maker, Part, Reach, Shape as Triangles};

pub(crate) struct ShapePart {
    pub first: u32,
    pub count: u32,
    /// How many of those come last and are left out for whoever wears it, see [`pack::MeshPart::around`].
    pub around: u32,
    /// Metres of it that a texture covers from one side to the other, where it is stretched the widest. 0 for what never bends.
    pub span: f32,
    /// The same coarser, for rays, also counted from the first drawn triangle.
    pub rays: Option<[u32; 2]>,
}

impl ShapePart {
    /// What rays meet of it. A net or a leaf stays as it is drawn, because its pattern lies on every triangle.
    pub fn met(&self, solid: Option<bool>) -> [u32; 2] {
        match solid {
            Some(solid) => self.rays.filter(|_| solid).unwrap_or([self.first, self.count]),
            None => [self.first, 0],
        }
    }
}

/// See [`ShapePart::span`]. The most stretched two thousandths of the surface do not count, because there the texture is smeared anyway.
fn span(points: &[[f32; 3]], uv: &[[f32; 2]], indices: &[u32]) -> f32 {
    // How much of the surface has which stretch, in quarters of a doubling around one metre.
    let (mut areas, mut whole) = ([0.0f32; 128], 0.0);
    for corners in indices.chunks_exact(3) {
        let [a, b, c] = [corners[0], corners[1], corners[2]].map(|it| Vec3::from(points[it as usize]));
        let [s, t, u] = [corners[0], corners[1], corners[2]].map(|it| Vec2::from(uv[it as usize]));
        let (one, two) = (b - a, c - a);
        let long = one.length();
        let (along, off) = (two.dot(one) / long.max(1e-9), two.cross(one).length() / long.max(1e-9));
        let area = long * off / 2.0;
        if !(area > 1e-12) {
            continue;
        }
        // What one metre along the triangle is in the texture, in both directions, and from that the shorter and the longer side of a pixel.
        let (x, y) = ((t - s) / long, ((u - s) - (t - s) / long * along) / off);
        let (sum, turn) = (x.length_squared() + y.length_squared(), x.perp_dot(y).abs());
        let most = ((sum + (sum * sum - 4.0 * turn * turn).max(0.0).sqrt()) / 2.0).sqrt();
        // As `Tex::sample` in shaders/look.slang asks for it.
        let step = (turn / most.max(1e-9)).max(most / 8.0);
        areas[((-step.max(1e-9).log2() * 4.0 + 64.0) as usize).min(127)] += area;
        whole += area;
    }
    let mut left = whole * 0.002;
    let widest = (0..128)
        .rev()
        .find(|it| {
            left -= areas[*it];
            left < 0.0
        })
        .unwrap_or(0);
    ((widest as f32 + 1.0 - 64.0) / 4.0).exp2()
}

/// See [`Shape::edge`].
fn edge(points: &[[f32; 3]], indices: &[u32]) -> f32 {
    let (mut sum, mut whole) = (0.0f64, 0.0f64);
    for corners in indices.chunks_exact(3) {
        let [a, b, c] = [corners[0], corners[1], corners[2]].map(|it| Vec3::from(points[it as usize]));
        let area = f64::from((b - a).cross(c - a).length());
        sum += area * f64::from((b - a).length_squared().max((c - b).length_squared()).max((a - c).length_squared()).sqrt());
        whole += area;
    }
    if whole > 0.0 { (sum / whole) as f32 } else { f32::MAX }
}

/// Arrays that never change, in one buffer.
pub(crate) struct Shape {
    pub buffer: Arc<Buffer>,
    pub points: u64,
    pub frames: u64,
    pub uv: u64,
    pub uv1: u64,
    pub colors: u64,
    pub indices: u64,
    pub index_at: u64,
    pub joints: u64,
    pub weights: u64,
    /// For cloth that stays outside the skin that came along behind its points: where that is written, and how many points are cloth.
    pub keeps: u64,
    pub cloth: u32,
    pub influences: u32,
    pub bones: u32,
    pub count: u32,
    pub parts: Vec<ShapePart>,
    pub middle: Vec3,
    pub radius: f32,
    /// Half of its box.
    pub half: Vec3,
    /// Metres along a triangle of it, as a mean over its surface.
    pub edge: f32,
    /// For something that never bends. The rest has one for each person who wears it.
    pub accel: Option<Accel>,
}

impl Shape {
    /// What rays hit, with the points somewhere else for something that bends.
    pub fn triangles(&self, points: u64, solid: &[Option<bool>]) -> Vec<(Triangles, bool)> {
        self.parts
            .iter()
            .zip(solid)
            .map(|(part, solid)| {
                let [first, count] = part.met(*solid);
                (Triangles { points, stride: 12, point_count: self.count, indices: self.indices, parts: Part { first, count } }, solid.unwrap_or(true))
            })
            .collect()
    }

    /// How many triangles those are.
    pub fn met(&self, solid: &[Option<bool>]) -> u64 {
        self.parts.iter().zip(solid).map(|(part, solid)| u64::from(part.met(*solid)[1] / 3)).sum()
    }
}

/// Collects what has to go to the card, so that hundreds of files travel in a few trips.
#[derive(Default)]
pub(crate) struct Truck {
    waiting: Vec<Load>,
    pub size: u64,
}

enum Load {
    Shape(Buffer, Arc<Buffer>),
    Texture(Cargo),
}

impl Load {
    fn record(&self, cmd: &Cmd) {
        match self {
            Self::Shape(staging, buffer) => cmd.copy(staging, 0, buffer, 0, buffer.size.min(staging.size)),
            Self::Texture(cargo) => cargo.load(cmd),
        }
    }
}

/// How large each mip is.
pub(crate) fn wide(about: &pack::Texture) -> Vec<(u32, u32)> {
    (0..about.mips).map(|mip| ((about.width >> mip).max(1), (about.height >> mip).max(1))).collect()
}

/// A texture on its way to the card, without its first mips.
pub(crate) struct Cargo {
    staging: Buffer,
    pub image: Arc<Image>,
    /// Where each mip is in the file and in the memory that travels, and how long it is.
    mips: Vec<(usize, usize, usize)>,
}

impl Cargo {
    pub fn new(maker: &Maker, name: &str, blobs: &Blobs, skip: u32) -> Result<Self> {
        let about: pack::Texture = blobs.header()?;
        let format = match (about.format, about.srgb) {
            (pack::Texels::Bc4, _) => vk::Format::BC4_UNORM_BLOCK,
            (pack::Texels::Bc5, _) => vk::Format::BC5_UNORM_BLOCK,
            (pack::Texels::Bc7, true) => vk::Format::BC7_SRGB_BLOCK,
            (pack::Texels::Bc7, false) => vk::Format::BC7_UNORM_BLOCK,
            (pack::Texels::Bc6h, _) => vk::Format::BC6H_UFLOAT_BLOCK,
            (pack::Texels::Rgba16f, _) => vk::Format::R16G16B16A16_SFLOAT,
        };
        let sizes = wide(&about);
        let (mut mips, mut from, mut at) = (Vec::new(), 0, 0usize);
        for (mip, (w, h)) in sizes.iter().enumerate() {
            let bytes = about.format.size(*w, *h);
            if mip >= skip as usize {
                mips.push((from, at, bytes));
                at = (at + bytes).next_multiple_of(16);
            }
            from += bytes;
        }
        let (width, height) = sizes[skip as usize];
        let image = Arc::new(maker.blank(name, ImageKind::texture(format, width, height, about.mips - skip))?);
        Ok(Self { staging: maker.buffer("on its way", at as u64, Reach::Travel)?, image, mips })
    }

    pub fn fill(&mut self, blobs: &Blobs) -> Result<()> {
        let texels = blobs.bytes("texels")?;
        for (from, at, bytes) in &self.mips {
            self.staging.write(*at, &texels[*from..from + bytes]);
        }
        Ok(())
    }

    pub fn load(&self, cmd: &Cmd) {
        cmd.ready(&self.image);
        for (mip, (_, at, _)) in self.mips.iter().enumerate() {
            cmd.load(&self.staging, *at as u64, &self.image, mip as u32);
        }
    }

    pub fn bytes(&self) -> u64 {
        self.staging.size
    }
}

/// More than this at once only costs memory.
const FULL: u64 = 256 << 20;

impl Truck {
    pub fn full(&self) -> bool {
        self.size > FULL
    }

    pub fn shape(&mut self, gpu: &Gpu, name: &str, blobs: &Blobs) -> Result<Shape> {
        let (shape, staging) = Self::pack(&gpu.maker(), name, blobs)?;
        self.take(staging, shape.buffer.clone());
        Ok(shape)
    }

    /// Something that is packed already goes along.
    pub fn take(&mut self, staging: Buffer, to: Arc<Buffer>) {
        self.size += staging.size;
        self.waiting.push(Load::Shape(staging, to));
    }

    pub fn take_texture(&mut self, cargo: Cargo) {
        self.size += cargo.staging.size;
        self.waiting.push(Load::Texture(cargo));
    }

    /// A shape with its arrays in memory that travels. Any thread can do this.
    pub fn pack(gpu: &Maker, name: &str, blobs: &Blobs) -> Result<(Shape, Buffer)> {
        ensure!(blobs.kind() == "mesh", "{name} is no mesh");
        let about: pack::Mesh = blobs.header()?;
        let names = ["points", "frames", "uv", "uv1", "colors", "indices", "joints", "weights", "keeps", "rays"];
        let mut size = 0u64;
        let mut at = [None; 10];
        for (slot, array) in at.iter_mut().zip(names) {
            if blobs.has(array) {
                *slot = Some(size);
                size = (size + blobs.bytes(array)?.len() as u64).next_multiple_of(256);
            }
        }
        let buffer = Arc::new(gpu.buffer(&format!("mesh: {name}"), size, Reach::Card)?);
        let mut staging = gpu.buffer("on its way", size, Reach::Travel)?;
        for (at, array) in at.iter().zip(names) {
            if let Some(at) = at {
                staging.write(*at as usize, blobs.bytes(array)?);
            }
        }
        let find = |index: usize| at[index].map_or(0, |at| buffer.address + at);
        let (points, indices) = (blobs.get::<[f32; 3]>("points")?, blobs.get::<u32>("indices")?);
        let uv = if about.influences > 0 && blobs.has("uv") { Some(blobs.get::<[f32; 2]>("uv")?) } else { None };
        let (min, max) = (Vec3::from(about.min), Vec3::from(about.max));
        Ok((
            Shape {
                points: find(0),
                frames: find(1),
                uv: find(2),
                uv1: find(3),
                colors: find(4),
                indices: find(5),
                index_at: at[5].context("no triangles")?,
                joints: find(6),
                weights: find(7),
                keeps: find(8),
                cloth: if blobs.has("keeps") { blobs.get::<[u32; 6]>("keeps")?.len() as u32 } else { 0 },
                influences: about.influences,
                bones: about.bones.len() as u32,
                count: points.len() as u32,
                parts: about
                    .parts
                    .iter()
                    .map(|it| ShapePart {
                        first: it.first,
                        count: it.count,
                        around: it.around.min(it.count),
                        rays: at[9].zip(at[5]).filter(|_| it.rays[1] > 0).map(|(rays, drawn)| [((rays - drawn) / 4) as u32 + it.rays[0], it.rays[1]]),
                        span: uv.map_or(0.0, |uv| span(points, uv, &indices[it.first as usize..(it.first + it.count) as usize])),
                    })
                    .collect(),
                middle: (min + max) / 2.0,
                radius: (max - min).length() / 2.0,
                half: (max - min) / 2.0,
                edge: edge(points, indices),
                accel: None,
                buffer,
            },
            staging,
        ))
    }

    /// An array by itself.
    pub fn bytes(&mut self, gpu: &Gpu, name: &str, bytes: &[u8]) -> Result<Arc<Buffer>> {
        let buffer = Arc::new(gpu.buffer(name, bytes.len() as u64, Reach::Card)?);
        let mut staging = gpu.buffer("on its way", bytes.len() as u64, Reach::Travel)?;
        staging.write(0, bytes);
        self.size += bytes.len() as u64;
        self.waiting.push(Load::Shape(staging, buffer.clone()));
        Ok(buffer)
    }

    /// `most` leaves out mips that are wider.
    pub fn texture(&mut self, gpu: &Gpu, name: &str, blobs: &Blobs, most: u32) -> Result<Arc<Image>> {
        ensure!(blobs.kind() == "texture", "{name} is no texture");
        let skip = wide(&blobs.header()?).iter().position(|(w, h)| *w.max(h) <= most).unwrap_or(0);
        let mut cargo = Cargo::new(&gpu.maker(), name, blobs, skip as u32)?;
        cargo.fill(blobs)?;
        let image = cargo.image.clone();
        self.take_texture(cargo);
        Ok(image)
    }

    /// Everything goes over in one trip.
    pub fn unload(&mut self, gpu: &mut Gpu) -> Result<()> {
        let waiting = std::mem::take(&mut self.waiting);
        self.size = 0;
        if waiting.is_empty() {
            return Ok(());
        }
        gpu.once(|cmd| {
            waiting.iter().for_each(|load| load.record(cmd));
            cmd.after();
            Ok(())
        })
    }

    /// The same with the commands of a picture, so that nobody waits for it.
    pub fn ride(&mut self, cmd: &mut Cmd) {
        let waiting = std::mem::take(&mut self.waiting);
        self.size = 0;
        if !waiting.is_empty() {
            waiting.iter().for_each(|load| load.record(cmd));
            cmd.after();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So many metres wide and one high, with the whole texture on it.
    fn sheet(wide: f32) -> f32 {
        let points = [[0.0, 0.0, 0.0], [wide, 0.0, 0.0], [wide, 0.0, 1.0], [0.0, 0.0, 1.0]];
        span(&points, &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], &[0, 1, 2, 0, 2, 3])
    }

    /// Never less than the shader would ask for, and hardly more.
    #[test]
    fn a_texture_spans_what_it_is_stretched_over() {
        for wide in [0.03, 1.0, 2.0, 7.9] {
            let most = f32::max(wide, 1.0).min(8.0 * f32::min(wide, 1.0));
            assert!((most..most * 1.2).contains(&sheet(wide)), "{wide} metres span {}", sheet(wide));
        }
    }

    #[test]
    fn a_corner_that_smears_does_not_count() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [0.03, 0.0, 0.0], [0.0, 0.0, 0.03]];
        let uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.5, 0.5], [0.5, 0.5], [0.5, 0.5]];
        assert!((1.0..1.2).contains(&span(&points, &uv, &[0, 1, 2, 3, 4, 5])));
    }
}
