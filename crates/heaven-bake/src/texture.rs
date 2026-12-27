use std::path::Path;

use anyhow::{Result, bail, ensure};
use half::f16;
use heaven_asset::{
    blob::{Blobs, Writer},
    pack::{self, Texels},
    raw,
};
use intel_tex_2::{RSurface, RgSurface, RgbaSurface, bc4, bc5, bc6h, bc7};
use rayon::prelude::*;

/// Four numbers for each point, linear, whatever came in.
struct Level {
    width: u32,
    height: u32,
    texels: Vec<[f32; 4]>,
}

fn linear(value: u8) -> f32 {
    let value = f32::from(value) / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn display(value: f32) -> f32 {
    if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

pub fn bake(raw: &Blobs, stamp: &str, path: &Path) -> Result<()> {
    let about: raw::Texture = raw.header()?;
    let bytes = raw.bytes("texels")?;
    let count = about.width as usize * about.height as usize;
    ensure!(count > 0, "it is empty");
    let normal = about.compression.contains("Normal");
    let curve: Vec<f32> = (0..=255).map(linear).collect();
    let half = |at: &[u8]| f16::from_le_bytes([at[0], at[1]]).to_f32();
    let sixteen = |at: &[u8]| f32::from(u16::from_le_bytes([at[0], at[1]])) / 65535.0;
    let read = |wide: usize, one: &(dyn Fn(&[u8]) -> [f32; 4] + Sync)| -> Result<Vec<[f32; 4]>> {
        ensure!(bytes.len() == count * wide, "{} bytes are not {}x{} of {}", bytes.len(), about.width, about.height, about.format);
        Ok(bytes.par_chunks_exact(wide).map(one).collect())
    };
    let texels = match about.format.as_str() {
        "r8" if about.srgb => read(1, &|at| [curve[at[0] as usize]; 4])?,
        "r8" => read(1, &|at| [f32::from(at[0]) / 255.0; 4])?,
        "rgba8" if about.srgb => read(4, &|at| [curve[at[0] as usize], curve[at[1] as usize], curve[at[2] as usize], f32::from(at[3]) / 255.0])?,
        "rgba8" => read(4, &|at| [0, 1, 2, 3].map(|index| f32::from(at[index]) / 255.0))?,
        "r16" => read(2, &|at| [sixteen(at); 4])?,
        "rgba16" => read(8, &|at| [0, 2, 4, 6].map(|index| sixteen(&at[index..])))?,
        "r16f" => read(2, &|at| [half(at); 4])?,
        "rgba16f" => read(8, &|at| [0, 2, 4, 6].map(|index| half(&at[index..])))?,
        other => bail!("nobody knows the format {other}"),
    };
    let format = match about.format.as_str() {
        _ if normal => Texels::Bc5,
        "rgba16f" if about.compression.contains("HDR") => Texels::Bc6h,
        "rgba16f" => Texels::Rgba16f,
        "r8" | "r16" | "r16f" if !about.srgb => Texels::Bc4,
        _ => Texels::Bc7,
    };
    // Green points down in Unreal's normal maps and the mirror of the axes turns it once more, so it stays as it is.
    let mut level = Level { width: about.width, height: about.height, texels };
    if about.flip_green && normal {
        level.texels.par_iter_mut().for_each(|it| it[1] = 1.0 - it[1]);
    }
    let mips = about.width.max(about.height).ilog2() + 1;
    let mut out = Vec::new();
    for mip in 0..mips {
        if mip > 0 {
            level = shrink(&level, normal);
        }
        out.extend(squeeze(&level, format, about.srgb));
    }
    let mut file = Writer::default();
    file.put("texels", "u8", &out);
    file.save(
        path,
        "texture",
        &pack::Texture { stamp: stamp.into(), width: about.width, height: about.height, mips, format, srgb: about.srgb && format == Texels::Bc7 },
    )
}

fn shrink(from: &Level, normal: bool) -> Level {
    let (width, height) = ((from.width / 2).max(1), (from.height / 2).max(1));
    let at = |x: u32, y: u32| from.texels[(y.min(from.height - 1) * from.width + x.min(from.width - 1)) as usize];
    let texels = (0..height)
        .into_par_iter()
        .flat_map_iter(|y| {
            (0..width).map(move |x| {
                let four = [at(x * 2, y * 2), at(x * 2 + 1, y * 2), at(x * 2, y * 2 + 1), at(x * 2 + 1, y * 2 + 1)];
                let mut mean = [0, 1, 2, 3].map(|c| four.iter().map(|it| it[c]).sum::<f32>() / 4.0);
                if normal {
                    // Averaged as directions, or a rough wall turns flat in the distance.
                    let direction = four
                        .iter()
                        .map(|it| {
                            let (x, y) = (it[0] * 2.0 - 1.0, it[1] * 2.0 - 1.0);
                            glam::Vec3::new(x, y, (1.0 - x * x - y * y).max(0.0).sqrt())
                        })
                        .sum::<glam::Vec3>()
                        .normalize_or(glam::Vec3::Z);
                    (mean[0], mean[1]) = (direction.x * 0.5 + 0.5, direction.y * 0.5 + 0.5);
                }
                mean
            })
        })
        .collect();
    Level { width, height, texels }
}

/// Compress in strips, so that every core has something to do.
fn squeeze(level: &Level, format: Texels, srgb: bool) -> Vec<u8> {
    if format == Texels::Rgba16f {
        return level.texels.iter().flat_map(|it| it.map(f16::from_f32)).flat_map(f16::to_le_bytes).collect();
    }
    // Blocks are 4 by 4. A smaller mip repeats its last row and column.
    let (width, height) = (level.width.next_multiple_of(4), level.height.next_multiple_of(4));
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let texel = |x: u32, y: u32| level.texels[(y.min(level.height - 1) * level.width + x.min(level.width - 1)) as usize];
    const STRIP: u32 = 64;
    (0..height.div_ceil(STRIP))
        .into_par_iter()
        .flat_map_iter(|strip| {
            let (top, bottom) = (strip * STRIP, ((strip + 1) * STRIP).min(height));
            let rows = bottom - top;
            let points = (top..bottom).flat_map(|y| (0..width).map(move |x| (x, y)));
            match format {
                Texels::Bc4 => {
                    bc4::compress_blocks(&RSurface { data: &points.map(|(x, y)| byte(texel(x, y)[0])).collect::<Vec<_>>(), width, height: rows, stride: width })
                }
                Texels::Bc5 => bc5::compress_blocks(&RgSurface {
                    data: &points
                        .flat_map(|(x, y)| {
                            let it = texel(x, y);
                            [byte(it[0]), byte(it[1])]
                        })
                        .collect::<Vec<_>>(),
                    width,
                    height: rows,
                    stride: width * 2,
                }),
                Texels::Bc6h => {
                    let data: Vec<u8> = points.flat_map(|(x, y)| texel(x, y).map(|it| f16::from_f32(it.max(0.0)))).flat_map(f16::to_le_bytes).collect();
                    bc6h::compress_blocks(&bc6h::fast_settings(), &RgbaSurface { data: &data, width, height: rows, stride: width * 8 })
                }
                _ => {
                    let shown = |value: f32| byte(if srgb { display(value.clamp(0.0, 1.0)) } else { value });
                    let data: Vec<u8> = points
                        .flat_map(|(x, y)| {
                            let it = texel(x, y);
                            [shown(it[0]), shown(it[1]), shown(it[2]), byte(it[3])]
                        })
                        .collect();
                    bc7::compress_blocks(&bc7::alpha_fast_settings(), &RgbaSurface { data: &data, width, height: rows, stride: width * 4 })
                }
            }
        })
        .collect()
}
