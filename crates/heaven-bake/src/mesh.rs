use std::path::Path;

use anyhow::{Result, ensure};
use glam::{Vec2, Vec3, Vec4};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack, raw,
};
use rayon::prelude::*;

use crate::axes;

/// What every kind of mesh begins with, on the axes of the engine.
pub struct Arrays {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uv: Vec<Vec2>,
    pub tangents: Vec<Vec4>,
    pub indices: Vec<u32>,
}

pub fn arrays(raw: &Blobs) -> Result<Arrays> {
    let from = axes::From::read(&raw.header::<raw::Skin>()?.axes);
    let points: Vec<Vec3> = raw.get::<[f32; 3]>("points")?.par_iter().map(|at| from.point(*at)).collect();
    ensure!(!points.is_empty(), "it has no points");
    let normals = raw.get::<[f32; 3]>("normals")?;
    let uv: Vec<Vec2> = if raw.has("uv0") { raw.get::<Vec2>("uv0")?.to_vec() } else { vec![Vec2::ZERO; points.len()] };
    ensure!(normals.len() == points.len() && uv.len() == points.len(), "its arrays differ in length");

    let mut indices = raw.get::<u32>("indices")?.to_vec();
    ensure!(indices.iter().all(|index| (*index as usize) < points.len()), "a triangle names a point that is not there");
    for corners in indices.chunks_exact_mut(3) {
        corners.swap(1, 2);
    }

    let given = if raw.has("tangents") { raw.get::<[f32; 4]>("tangents")? } else { &[] };
    let known = given.len() == points.len() && given.iter().any(|it| it[0] != 0.0 || it[1] != 0.0);
    let tangents: Vec<Vec4> =
        if known { given.par_iter().map(|it| Vec4::from(from.tangent(*it))).collect() } else { tangents(&points, normals, from, &uv, &indices) };
    Ok(Arrays { normals: normals.par_iter().map(|it| from.way(*it)).collect(), points, uv, tangents, indices })
}

pub fn bake(raw: &Blobs, stamp: &str, path: &Path) -> Result<()> {
    // A static mesh and one on bones share everything but the bones.
    let about: raw::Skin = raw.header()?;
    let Arrays { points, normals, uv, tangents, indices } = arrays(raw)?;
    let frames: Vec<[u32; 2]> = normals.par_iter().zip(&tangents).map(|(normal, tangent)| pack::frame(*normal, *tangent)).collect();

    let (min, max) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", &indices);
    if raw.has("uv1") {
        out.put("uv1", "f32x2", raw.get::<[f32; 2]>("uv1")?);
    }
    if raw.has("keeps") {
        out.put("keeps", "u32x6", raw.get::<[u32; 6]>("keeps")?);
    }
    if raw.has("colors") {
        out.put("colors", "u8x4", raw.get::<[u8; 4]>("colors")?);
    }
    let influences = if raw.has("joints") { fit(raw, about.influences as usize, points.len(), &mut out)? } else { 0 };
    // What comes out of the wardrobe library moves on everybody who wears it, so rays get a coarser shape of it on the same points.
    let mut rays: Vec<u32> = Vec::new();
    let mut coarser = |first: u32, count: u32| {
        // What swings folds another way with every step, so there it stays as it is drawn.
        if !raw.has("keeps") || raw.has("proxy_points") {
            return [0; 2];
        }
        let row = coarse(&points, &indices[first as usize..(first + count) as usize]);
        rays.extend(&row);
        [(rays.len() - row.len()) as u32, row.len() as u32]
    };
    let parts: Vec<_> = about
        .sections
        .iter()
        .filter(|part| part.count > 0)
        .map(|part| pack::MeshPart {
            slot: part.slot.clone(),
            material: part.material.clone(),
            first: part.first,
            count: part.count,
            rays: coarser(part.first, part.count),
            casts_shadow: part.casts_shadow,
            around: 0,
        })
        .collect();
    if !rays.is_empty() {
        out.put("rays", "u32", &rays);
    }
    let bones = about.bones.iter().map(|bone| bone.name.clone()).collect();
    out.save(path, "mesh", &pack::Mesh { stamp: stamp.into(), parts, min: min.into(), max: max.into(), influences, bones })
}

/// The share of the triangles that stays for rays.
const FEWER: f32 = 0.25;

/// The same shape with fewer triangles between points that it has already. Points that were split for a picture are one again.
fn coarse(points: &[Vec3], indices: &[u32]) -> Vec<u32> {
    let mut spots = std::collections::HashMap::new();
    let whole: Vec<u32> = indices.iter().map(|k| *spots.entry((points[*k as usize] * 1e5).round().as_ivec3().to_array()).or_insert(*k)).collect();
    let whole: Vec<u32> = whole.as_chunks::<3>().0.iter().filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]).flatten().copied().collect();
    let bytes = meshopt::typed_to_bytes(points);
    let Ok(at) = meshopt::VertexDataAdapter::new(bytes, size_of::<Vec3>(), 0) else { return whole };
    let most = pack::RAYS_OFF / meshopt::simplify_scale(&at).max(1e-6);
    let few = meshopt::simplify(&whole, &at, (whole.len() as f32 / 3.0 * FEWER) as usize * 3, most, meshopt::SimplifyOptions::empty(), None);
    if few.is_empty() { whole } else { few }
}

/// As few influences as the mesh really needs, 4, 8 or 12, with weights that add up to exactly 65535.
fn fit(raw: &Blobs, many: usize, count: usize, out: &mut Writer) -> Result<u32> {
    let joints: &[u16] = bytemuck::cast_slice(raw.bytes("joints")?);
    let weights: &[u16] = bytemuck::cast_slice(raw.bytes("weights")?);
    ensure!(many > 0 && joints.len() == count * many && weights.len() == joints.len(), "its weights do not fit its points");
    let used = weights.par_chunks_exact(many).map(|row| row.iter().filter(|it| **it > 0).count()).max().unwrap_or(1);
    let keep = used.next_multiple_of(4).clamp(4, 12);
    let rows: Vec<(Vec<u16>, Vec<u16>)> = joints
        .par_chunks_exact(many)
        .zip(weights.par_chunks_exact(many))
        .map(|(joints, weights)| {
            let mut pairs: Vec<(u16, u16)> = weights.iter().copied().zip(joints.iter().copied()).collect();
            pairs.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
            pairs.resize(keep, (0, 0));
            let total: u32 = pairs.iter().map(|it| u32::from(it.0)).sum::<u32>().max(1);
            let mut left = 65535;
            for pair in pairs.iter_mut().skip(1) {
                pair.0 = (u32::from(pair.0) * 65535 / total) as u16;
                left -= pair.0;
            }
            pairs[0].0 = left;
            pairs.into_iter().map(|(weight, joint)| (joint, weight)).unzip()
        })
        .collect();
    let (joints, weights): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    let kind = format!("u16x{keep}");
    let (joints, weights) = (joints.concat(), weights.concat());
    match keep {
        4 => out.put("joints", &kind, bytemuck::cast_slice::<_, [u16; 4]>(&joints)).put("weights", &kind, bytemuck::cast_slice::<_, [u16; 4]>(&weights)),
        8 => out.put("joints", &kind, bytemuck::cast_slice::<_, [u16; 8]>(&joints)).put("weights", &kind, bytemuck::cast_slice::<_, [u16; 8]>(&weights)),
        _ => out.put("joints", &kind, bytemuck::cast_slice::<_, [u16; 12]>(&joints)).put("weights", &kind, bytemuck::cast_slice::<_, [u16; 12]>(&weights)),
    };
    Ok(keep as u32)
}

/// Tangents along U, averaged over the triangles around a point.
fn tangents(points: &[Vec3], normals: &[[f32; 3]], from: axes::From, uv: &[Vec2], indices: &[u32]) -> Vec<Vec4> {
    let mut along = vec![(Vec3::ZERO, Vec3::ZERO); points.len()];
    for corners in indices.chunks_exact(3) {
        let [a, b, c] = [corners[0] as usize, corners[1] as usize, corners[2] as usize];
        let (e, f) = (points[b] - points[a], points[c] - points[a]);
        let (s, t) = (uv[b] - uv[a], uv[c] - uv[a]);
        let area = s.perp_dot(t);
        if area.abs() < 1e-12 {
            continue;
        }
        let (u, v) = ((e * t.y - f * s.y) / area, (f * s.x - e * t.x) / area);
        for index in [a, b, c] {
            along[index].0 += u;
            along[index].1 += v;
        }
    }
    along.iter().zip(normals).map(|((u, v), normal)| u.extend(if from.way(*normal).cross(*u).dot(*v) < 0.0 { -1.0 } else { 1.0 })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wavy sheet that was split down its middle for a picture, as a garment is at a seam.
    #[test]
    fn rays_get_far_fewer_triangles_that_lie_as_good_as_where_the_cloth_is() {
        const SIDE: u32 = 61;
        let at = |x: u32, y: u32| Vec3::new(x as f32 * 0.01, y as f32 * 0.01, (x as f32 * 0.12).sin() * 0.03);
        let (mut points, mut indices) = (Vec::new(), Vec::new());
        for half in 0..2 {
            let first = points.len() as u32;
            let wide = SIDE / 2 + 1;
            points.extend((0..wide * SIDE).map(|i| at(i % wide + half * (SIDE / 2), i / wide)));
            indices.extend((0..(wide - 1) * (SIDE - 1)).flat_map(|i| {
                let a = first + i / (wide - 1) * wide + i % (wide - 1);
                [a, a + 1, a + wide, a + 1, a + wide + 1, a + wide]
            }));
        }
        let few = coarse(&points, &indices);
        assert!(!few.is_empty() && few.len() * 3 < indices.len(), "{} of {} are left", few.len(), indices.len());
        let area = |some: &[u32]| {
            some.as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|k| points[k as usize]);
                    (b - a).cross(c - a).length() / 2.0
                })
                .sum::<f32>()
        };
        assert!((area(&few) / area(&indices) - 1.0).abs() < 0.02, "no hole along the seam and nothing twice");
        for t in few.as_chunks::<3>().0 {
            let middle = t.iter().map(|k| points[*k as usize]).sum::<Vec3>() / 3.0;
            let there = (middle.x / 0.01 * 0.12).sin() * 0.03;
            assert!((middle.z - there).abs() < 1.6 * pack::RAYS_OFF, "{} m off", middle.z - there);
        }
    }
}
