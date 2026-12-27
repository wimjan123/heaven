//! Levels of detail for everything that never bends. See [`pack::Blocks`] for what comes out.

use std::{collections::HashMap, path::Path};

use anyhow::{Result, ensure};
use glam::{UVec3, Vec2, Vec3, Vec4};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack::{self, Block, BlockPoint, Cluster, Cut, Group, Level, Rows},
    raw,
};
use meshopt::{ClodMesh, SimplifyVertex, VertexDataAdapter, clod_build, clod_default_config, clod_local_indices, typed_to_bytes};
use rayon::prelude::*;

use crate::mesh;

mod lost;

/// Raise this when the same file should give other blocks.
pub const VERSION: u32 = 10;

/// Points are numbered in 16 bits.
const MOST_POINTS: usize = 60_000;
/// Smaller blocks load in smaller bites, and larger ones simplify further.
const MOST_TRIANGLES: usize = 48_000;
/// The first step from the finest shape, in metres. Every next one is twice as large.
const FINEST: f32 = 0.0005;
const STEPS: i32 = 18;
/// How far rays may be off, in metres. Each block picks one by its distance.
const CUTS: [f32; 9] = [0.0, 0.002, 0.008, 0.03, 0.12, 0.5, 2.0, 8.0, 32.768];

/// What a group loses at its worst spot counts for half. The simplifier says how much a whole group changes, which is less than that.
const LOST: f32 = 0.5;

/// The whole shape before it is cut.
pub struct Whole {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub tangents: Vec<Vec4>,
    pub uv: Vec<Vec2>,
    /// Three points for each triangle, and its part.
    pub triangles: Vec<([u32; 3], u8)>,
}

pub fn bake(raw: &Blobs, stamp: &str, path: &Path) -> Result<()> {
    let about: raw::Skin = raw.header()?;
    let mesh::Arrays { points, normals, uv, tangents, indices } = mesh::arrays(raw)?;
    let sections: Vec<_> = about.sections.iter().filter(|part| part.count > 0).collect();
    ensure!(sections.len() <= 255, "it has {} parts, and there is room for 255", sections.len());
    let mut triangles = Vec::with_capacity(indices.len() / 3);
    for (part, section) in sections.iter().enumerate() {
        let rows = &indices[section.first as usize..(section.first + section.count) as usize];
        triangles.extend(rows.chunks_exact(3).map(|it| ([it[0], it[1], it[2]], part as u8)));
    }
    let mut whole = Whole { points, normals, tangents, uv, triangles };
    turn_right_side_out(&mut whole);
    let (min, max) = whole.points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let parts = sections
        .iter()
        .map(|part| pack::MeshPart {
            slot: part.slot.clone(),
            material: part.material.clone(),
            first: part.first,
            count: part.count,
            casts_shadow: part.casts_shadow,
            rays: [0; 2],
            around: 0,
        })
        .collect();
    save(&cut(&whole), path, pack::Blocks { stamp: stamp.into(), parts, min: min.into(), max: max.into(), blocks: vec![] })
}

pub fn save(made: &[Made], path: &Path, mut about: pack::Blocks) -> Result<()> {
    let mut at = Rows::default();
    for block in made {
        about.blocks.push(Block { first: at, ..block.about.clone() });
        at.points += block.points.len() as u32;
        at.clusters += block.clusters.len() as u32;
        at.groups += block.groups.len() as u32;
        at.refs += block.refs.len() as u32;
        at.triangles += block.triangles.len() as u32;
        at.rays += block.rays.len() as u32;
    }
    let mut out = Writer::default();
    out.put("points", "u32x5", &made.iter().flat_map(|it| &it.points).copied().collect::<Vec<_>>());
    out.put("clusters", "u32x8", &made.iter().flat_map(|it| &it.clusters).copied().collect::<Vec<_>>());
    out.put("groups", "f32x5", &made.iter().flat_map(|it| &it.groups).copied().collect::<Vec<_>>());
    out.put("refs", "u16", &made.iter().flat_map(|it| &it.refs).copied().collect::<Vec<_>>());
    out.put("triangles", "u8x4", &made.iter().flat_map(|it| &it.triangles).copied().collect::<Vec<_>>());
    out.put("rays", "u16", &made.iter().flat_map(|it| &it.rays).copied().collect::<Vec<_>>());
    out.save(path, "blocks", &about)
}

pub struct Made {
    pub about: Block,
    pub points: Vec<BlockPoint>,
    pub clusters: Vec<Cluster>,
    pub groups: Vec<Group>,
    pub refs: Vec<u16>,
    pub triangles: Vec<[u8; 4]>,
    pub rays: Vec<u16>,
}

/// Slabs thicker than this, in metres, may be a room that is looked at from the inside.
const SLAB: f32 = 0.05;

/// Some cloth was given its thickness to the wrong side, and all its faces look inwards. Unreal draws the far side of it, and its
/// lamps pass through the near one, so nobody saw that. Rays stop at both. So turn such a slab right side out.
fn turn_right_side_out(whole: &mut Whole) {
    // Triangles that share a place belong to one piece.
    let mut number: HashMap<[u32; 3], u32> = HashMap::new();
    let at: Vec<u32> = whole
        .points
        .iter()
        .map(|it| {
            let next = number.len() as u32;
            *number.entry(place(*it)).or_insert(next)
        })
        .collect();
    let mut piece: Vec<u32> = (0..number.len() as u32).collect();
    fn root(piece: &mut [u32], mut it: u32) -> u32 {
        while piece[it as usize] != it {
            piece[it as usize] = piece[piece[it as usize] as usize];
            it = piece[it as usize];
        }
        it
    }
    for (corners, _) in &whole.triangles {
        let [a, b, c] = corners.map(|it| root(&mut piece, at[it as usize]));
        let least = a.min(b).min(c);
        (piece[a as usize], piece[b as usize], piece[c as usize]) = (least, least, least);
    }
    let own: Vec<u32> = whole.triangles.iter().map(|(corners, _)| root(&mut piece, at[corners[0] as usize])).collect();
    #[derive(Default)]
    struct Sum {
        origin: Option<Vec3>,
        volume: f32,
        area: f32,
        way: Vec3,
    }
    let mut sums: HashMap<u32, Sum> = HashMap::new();
    for ((corners, _), own) in whole.triangles.iter().zip(&own) {
        let sum = sums.entry(*own).or_default();
        let [a, b, c] = corners.map(|it| whole.points[it as usize]);
        let origin = *sum.origin.get_or_insert(a);
        // Its normals say which side is out, whichever way the corners go around.
        let way = (b - a).cross(c - a) / 2.0;
        let out: Vec3 = corners.iter().map(|it| whole.normals[*it as usize]).sum();
        let way = if way.dot(out) < 0.0 { -way } else { way };
        sum.volume += (a - origin).dot(way) / 3.0;
        sum.area += way.length();
        sum.way += way;
    }
    // A sheet looks one way, and a slab as much one way as the other.
    let wrong =
        |sum: &Sum| sum.volume < 0.0 && sum.way.length() < sum.area * 0.1 && -2.0 * sum.volume < sum.area * SLAB && -2.0 * sum.volume > sum.area * 0.0005;
    let turned: Vec<bool> = own.iter().map(|it| wrong(&sums[it])).collect();
    let mut done = vec![false; whole.points.len()];
    for ((corners, _), _) in whole.triangles.iter_mut().zip(turned).filter(|(_, turned)| *turned) {
        corners.swap(1, 2);
        for index in corners.map(|it| it as usize) {
            if !std::mem::replace(&mut done[index], true) {
                whole.normals[index] = -whole.normals[index];
                whole.tangents[index].w = -whole.tangents[index].w;
            }
        }
    }
}

/// Points of one place count as one, whatever their normals say.
fn place(at: Vec3) -> [u32; 3] {
    (at + 0.0).to_array().map(f32::to_bits)
}

pub fn cut(whole: &Whole) -> Vec<Made> {
    let mut blocks = Vec::new();
    halve(whole, (0..whole.triangles.len() as u32).collect(), &mut blocks);
    // A point that two blocks share stays where it is in both.
    let mut owner: HashMap<[u32; 3], u32> = HashMap::new();
    let mut shared: std::collections::HashSet<[u32; 3]> = Default::default();
    if blocks.len() > 1 {
        for (number, block) in blocks.iter().enumerate() {
            for corner in block.iter().flat_map(|it| whole.triangles[*it as usize].0) {
                let at = place(whole.points[corner as usize]);
                if *owner.entry(at).or_insert(number as u32) != number as u32 {
                    shared.insert(at);
                }
            }
        }
    }
    blocks.par_iter().map(|block| detail(whole, block, &|at| shared.contains(&place(at)))).collect()
}

/// Cut along the longest side until every block is small enough.
fn halve(whole: &Whole, mut some: Vec<u32>, out: &mut Vec<Vec<u32>>) {
    let middle = |index: u32| whole.triangles[index as usize].0.iter().map(|it| whole.points[*it as usize]).sum::<Vec3>();
    if some.len() <= MOST_TRIANGLES {
        let mut points: Vec<u32> = some.iter().flat_map(|it| whole.triangles[*it as usize].0).collect();
        points.sort_unstable();
        points.dedup();
        if points.len() <= MOST_POINTS {
            out.push(some);
            return;
        }
    }
    let (low, high) = some.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(middle(*it)), high.max(middle(*it))));
    let axis = (high - low).max_position();
    let half = some.len() / 2;
    some.select_nth_unstable_by(half, |a, b| middle(*a)[axis].total_cmp(&middle(*b)[axis]));
    let rest = some.split_off(half);
    halve(whole, some, out);
    halve(whole, rest, out);
}

fn detail(whole: &Whole, block: &[u32], shared: &dyn Fn(Vec3) -> bool) -> Made {
    // Its own points and parts.
    let (mut own, mut number) = (Vec::new(), HashMap::new());
    let (mut parts, mut part_of) = (Vec::<u32>::new(), Vec::new());
    let mut indices = Vec::with_capacity(block.len() * 3);
    for index in block {
        let (corners, part) = whole.triangles[*index as usize];
        let part = parts.iter().position(|it| *it == u32::from(part)).unwrap_or_else(|| {
            parts.push(part.into());
            parts.len() - 1
        }) as u8;
        // Two parts never share a point, so that a simplified triangle still knows its own.
        for corner in corners {
            indices.push(*number.entry((corner, part)).or_insert_with(|| {
                own.push(corner as usize);
                part_of.push(part);
                own.len() as u32 - 1
            }));
        }
    }
    let points: Vec<Vec3> = own.iter().map(|it| whole.points[*it]).collect();
    // A leaf is two faces back to back. Every edge of it then goes both ways, as in a closed body, so the simplifier finds no rim
    // and lets a flat leaf shrink to nothing as if that did not show. Its rim is where the surface turns straight back on itself.
    let mut edges: HashMap<[[u32; 3]; 2], Vec3> = HashMap::new();
    let mut rim: std::collections::HashSet<[u32; 3]> = Default::default();
    for corners in indices.chunks_exact(3) {
        let [a, b, c] = [corners[0], corners[1], corners[2]].map(|it| points[it as usize]);
        let way = (b - a).cross(c - a).normalize_or_zero();
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let mut edge = [place(from), place(to)];
            edge.sort_unstable();
            if edges.insert(edge, way).is_some_and(|other| other.dot(way) < -0.999) {
                rim.extend(edge);
            }
        }
    }
    let locks: Vec<SimplifyVertex> =
        points.iter().map(|at| if rim.contains(&place(*at)) || shared(*at) { SimplifyVertex::Lock } else { SimplifyVertex::None }).collect();
    // What should survive: the normal by weight, and jumps in the texture and between parts as they are.
    let attributes: Vec<[f32; 6]> = own
        .iter()
        .zip(&part_of)
        .map(|(it, part)| {
            let (n, uv) = (whole.normals[*it], whole.uv[*it]);
            [n.x, n.y, n.z, uv.x, uv.y, f32::from(*part)]
        })
        .collect();
    let vertices = VertexDataAdapter::new(typed_to_bytes(&points), size_of::<Vec3>(), 0).expect("three floats a point");
    let mesh = ClodMesh {
        vertex_attributes: attributes.as_flattened(),
        vertex_attributes_stride: size_of::<[f32; 6]>(),
        vertex_lock: Some(&locks),
        attribute_weights: &[0.5, 0.5, 0.5],
        attribute_protect_mask: 0b111000,
        ..ClodMesh::new(&indices, &vertices)
    };

    struct Piece {
        group: u16,
        from: u16,
        middle: Vec3,
        radius: f32,
        indices: Vec<u32>,
    }
    // Something thin, such as paving, lies in or under something else that is thin. When it loses a good part of its thickness
    // that shows from far away, as stones that sink under the water on them.
    let (low, high) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let mut sides = (high - low).to_array();
    sides.sort_by(f32::total_cmp);
    let thin = if sides[0] > 1e-4 && sides[0] * 20.0 < sides[1] { sides[0] / 8.0 } else { f32::MAX };
    // On something small, a print lies a millimetre before its board, and little is won by making it simpler.
    let small = if block.len() < 16_384 && sides[2] < 4.0 { 0.001 } else { f32::MAX };
    let strict = |error: f32, most: f32, much: f32| if error > most && error < f32::MAX { error * (1.0 + much * (error / most - 1.0)) } else { error };
    let shows = |error: f32| strict(error, thin, 100.0).max(strict(error, small, 8.0));
    let (mut groups, mut pieces) = (Vec::<Group>::new(), Vec::<Piece>::new());
    clod_build(clod_default_config(128), &mesh, |group, clusters| {
        for it in clusters {
            let bounds = meshopt::compute_cluster_bounds(it.indices, &vertices);
            pieces.push(Piece {
                group: groups.len() as u16,
                from: u16::try_from(it.refined).unwrap_or(Cluster::ORIGINAL),
                middle: bounds.center.into(),
                radius: bounds.radius,
                indices: it.indices.to_vec(),
            });
        }
        groups.push(Group { middle: group.simplified.center, radius: group.simplified.radius, error: shows(group.simplified.error) });
        groups.len() as i32 - 1
    });
    assert!(groups.len() < usize::from(Cluster::ORIGINAL), "a block of {} triangles has too many groups", block.len());
    // Whatever a group loses when it gets simpler shows as well, and never before what was lost on the way to it.
    let losses: Vec<f32> = (0..groups.len() as u16)
        .into_par_iter()
        .map(|group| {
            if groups[usize::from(group)].error == f32::MAX {
                return 0.0;
            }
            let of = |part: u8, there: &dyn Fn(&Piece) -> bool| -> Vec<[Vec3; 3]> {
                let rows = pieces.iter().filter(|it| there(it)).flat_map(|it| it.indices.chunks_exact(3));
                rows.filter(|it| part_of[it[0] as usize] == part).map(|it| [it[0], it[1], it[2]].map(|it| points[it as usize])).collect()
            };
            let lost = |part| lost::lost(&of(part, &|it| it.group == group), &of(part, &|it| it.from == group));
            (0..parts.len() as u8).map(lost).fold(0.0, f32::max)
        })
        .collect();
    for (group, lost) in losses.into_iter().enumerate() {
        let before = pieces.iter().filter(|it| usize::from(it.group) == group && it.from != Cluster::ORIGINAL).map(|it| groups[usize::from(it.from)].error);
        groups[group].error = before.fold(groups[group].error.max(lost * LOST), f32::max);
    }

    // The coarsest first. A cluster is needed as long as making its group simpler would show, so whoever leaves out the ones
    // behind some error still has a whole shape.
    let need = |it: &Piece| groups[usize::from(it.group)].error;
    pieces.sort_by(|a, b| need(b).total_cmp(&need(a)));
    let mut order = vec![u32::MAX; points.len()];
    let mut used = Vec::new();
    let (mut clusters, mut refs, mut triangles) = (Vec::new(), Vec::<u16>::new(), Vec::new());
    let mut levels: Vec<Level> = Vec::new();
    let mut at = 0;
    for error in (0..STEPS).rev().map(|step| if step == 0 { 0.0 } else { FINEST * 2f32.powi(step - 1) }) {
        while let Some(piece) = pieces.get(at).filter(|it| need(it) > error) {
            let (corners, local) = clod_local_indices(&piece.indices);
            clusters.push(Cluster {
                middle: piece.middle.into(),
                radius: piece.radius,
                refs: refs.len() as u32,
                triangles: triangles.len() as u32,
                counts: [corners.len() as u8, local.chunks_exact(3).len() as u8, 0, 0],
                group: piece.group,
                from: piece.from,
            });
            for corner in &corners {
                if order[*corner as usize] == u32::MAX {
                    order[*corner as usize] = used.len() as u32;
                    used.push(*corner as usize);
                }
                refs.push(order[*corner as usize] as u16);
            }
            triangles.extend(local.chunks_exact(3).map(|it| [it[0], it[1], it[2], part_of[corners[usize::from(it[0])] as usize]]));
            at += 1;
        }
        // Two steps that differ little are one, the better of both.
        if levels.last().is_some_and(|it| triangles.len() as f32 <= it.rows.triangles as f32 * 1.25 && error > 0.0) {
            continue;
        }
        if levels.last().is_some_and(|it| it.rows.triangles == triangles.len() as u32) {
            levels.pop();
        }
        levels.push(Level {
            error,
            rows: Rows {
                points: used.len() as u32,
                clusters: clusters.len() as u32,
                groups: groups.len() as u32,
                refs: refs.len() as u32,
                triangles: triangles.len() as u32,
                rays: 0,
            },
        });
    }
    levels.reverse();

    let ordered_points: Vec<Vec3> = used.iter().map(|&it| points[it]).collect();
    let block_scale =
        meshopt::simplify_scale(&VertexDataAdapter::new(typed_to_bytes(&ordered_points), size_of::<Vec3>(), 0).expect("three floats a point")).max(1e-6);

    let mut rays = Vec::<u16>::new();
    let mut cuts: Vec<Cut> = Vec::new();
    for error in CUTS {
        let clod_level = levels.iter().rposition(|it| it.error <= error).unwrap_or(0);
        let mut rows = vec![Vec::<u16>::new(); parts.len()];
        for piece in &pieces {
            if groups[usize::from(piece.group)].error > error && (piece.from == Cluster::ORIGINAL || groups[usize::from(piece.from)].error <= error) {
                for corners in piece.indices.chunks_exact(3) {
                    rows[usize::from(part_of[corners[0] as usize])].extend(corners.iter().map(|it| order[*it as usize] as u16));
                }
            }
        }
        // Very far cuts for rays may join loose pieces onto a grid half as fine as the allowed error, keeping every material apart
        // and only using vertices that already belong to this level.
        if error >= 2.0 && error * 0.5 / block_scale >= 1e-3 {
            let count = levels[clod_level].rows.points as usize;
            let cut_vertices = VertexDataAdapter::new(typed_to_bytes(&ordered_points[..count]), size_of::<Vec3>(), 0).expect("three floats a point");
            let cut_scale = meshopt::simplify_scale(&cut_vertices).max(1e-6);
            let rel = (error * 0.5 / cut_scale).clamp(1e-3, 1.0);
            for part_rows in &mut rows {
                if part_rows.len() <= 36 {
                    continue;
                }
                let input: Vec<u32> = part_rows.iter().map(|&it| u32::from(it)).collect();
                let simplified = meshopt::simplify_sloppy(&input, &cut_vertices, 0, rel, None);
                if simplified.len() < part_rows.len() {
                    if !simplified.is_empty() {
                        *part_rows = simplified.into_iter().map(|it| it as u16).collect();
                    } else {
                        let area: f32 = part_rows
                            .chunks_exact(3)
                            .map(|t| {
                                let [a, b, c] = [ordered_points[usize::from(t[0])], ordered_points[usize::from(t[1])], ordered_points[usize::from(t[2])]];
                                (b - a).cross(c - a).length() * 0.5
                            })
                            .sum();
                        if area < error * error {
                            part_rows.clear();
                        }
                    }
                }
            }
        }
        let total: usize = rows.iter().map(Vec::len).sum();
        if total == 0 && !cuts.is_empty() {
            continue;
        }
        let level = match rows.iter().flatten().copied().max() {
            Some(highest) => levels.iter().rposition(|it| it.rows.points > u32::from(highest)).unwrap_or(clod_level),
            None => levels.len() - 1,
        } as u32;
        // A step that saves little is not worth another structure, unless it lets the shape itself drop to a coarser level.
        let old: u32 = cuts.last().map_or(u32::MAX, |cut| cut.parts.iter().map(|it| it[1]).sum());
        let prev_level = cuts.last().map_or(u32::MAX, |cut| cut.level);
        if total as f32 > old as f32 * 0.7 && (error <= 2.0 || level <= prev_level) {
            continue;
        }
        let ranges = rows
            .iter()
            .scan(rays.len() as u32, |first, it| {
                let row = [*first, it.len() as u32];
                *first += row[1];
                Some(row)
            })
            .collect();
        cuts.push(Cut { error, level, parts: ranges });
        rays.extend(rows.into_iter().flatten());
    }

    // Whole numbers for the points, on a grid that neighbours share.
    let (min, max) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let far = whole.points.iter().fold(Vec3::ZERO, |far, at| far.max(at.abs())).max_element();
    let step = (far.max(0.01) / ((1 << 20) - 1) as f32).log2().ceil().exp2();
    let origin = (min / step).floor() * step;
    let (uv_min, uv_max) = own.iter().map(|it| whole.uv[*it]).fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
    let uv_step = ((uv_max - uv_min) / 65535.0).max(Vec2::splat(1e-12));
    let pack = |index: &usize| {
        let it = own[*index];
        let at: UVec3 = ((points[*index] - origin) / step).round().as_uvec3().min(UVec3::splat((1 << 21) - 1));
        let at = u64::from(at.x) | u64::from(at.y) << 21 | u64::from(at.z) << 42;
        let uv = ((whole.uv[it] - uv_min) / uv_step).round().as_uvec2();
        let [normal, _] = pack::frame(whole.normals[it], Vec4::X);
        BlockPoint { at: [at as u32, (at >> 32) as u32], normal, uv: uv.x | uv.y << 16, tangent: pack::spin(whole.normals[it], whole.tangents[it]) }
    };
    let packed = used.iter().map(pack).collect();
    let about = Block {
        origin: origin.into(),
        step,
        uv_at: uv_min.into(),
        uv_step: uv_step.into(),
        min: min.into(),
        max: max.into(),
        parts,
        first: Rows::default(),
        levels,
        cuts,
    };
    Made { about, points: packed, clusters, groups, refs, triangles, rays }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hilly field of squares with two materials.
    fn field(side: u32) -> Whole {
        let at = |x: u32, y: u32| Vec3::new(x as f32 * 0.1, y as f32 * 0.1, (x as f32 * 0.07).sin() * (y as f32 * 0.05).cos());
        let points: Vec<Vec3> = (0..=side).flat_map(|y| (0..=side).map(move |x| at(x, y))).collect();
        let row = side + 1;
        let triangles = (0..side)
            .flat_map(|y| {
                (0..side).flat_map(move |x| {
                    let a = y * row + x;
                    let part = u8::from(x > side / 3);
                    [([a, a + 1, a + row + 1], part), ([a, a + row + 1, a + row], part)]
                })
            })
            .collect();
        Whole {
            normals: vec![Vec3::Z; points.len()],
            tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); points.len()],
            uv: points.iter().map(|it| it.truncate()).collect(),
            points,
            triangles,
        }
    }

    fn spot(block: &Block, point: &BlockPoint) -> [i64; 3] {
        let at = u64::from(point.at[0]) | u64::from(point.at[1]) << 32;
        [0, 1, 2].map(|axis| (block.origin[axis] / block.step) as i64 + (at >> (21 * axis) & 0x1fffff) as i64)
    }

    /// Edges that only one triangle has. A closed field has them along its outside and nowhere else.
    fn open(made: &[Made], show: impl Fn(&Made, &Cluster) -> bool) -> (usize, usize) {
        let mut edges: HashMap<[[i64; 3]; 2], i32> = HashMap::new();
        let mut count = 0;
        for block in made {
            for it in block.clusters.iter().filter(|it| show(block, it)) {
                for corners in &block.triangles[it.triangles as usize..][..usize::from(it.counts[1])] {
                    let at = [0, 1, 2].map(|c| spot(&block.about, &block.points[usize::from(block.refs[it.refs as usize + usize::from(corners[c])])]));
                    count += 1;
                    for (a, b) in [(at[0], at[1]), (at[1], at[2]), (at[2], at[0])] {
                        if a < b { *edges.entry([a, b]).or_default() += 1 } else { *edges.entry([b, a]).or_default() -= 1 }
                    }
                }
            }
        }
        let side = |edge: &[[i64; 3]; 2]| [0, 1].iter().any(|axis| edge[0][*axis] == edge[1][*axis]);
        (edges.iter().filter(|(edge, sum)| **sum != 0 && !side(edge)).count(), count)
    }

    #[test]
    fn a_leaf_with_two_sides_stays() {
        // Eight hundred flat leaves of two squares back to back, each with corners of its own.
        let mut whole = Whole { points: vec![], normals: vec![], tangents: vec![], uv: vec![], triangles: vec![] };
        for leaf in 0..800u32 {
            let at = Vec3::new((leaf % 30) as f32 * 0.3, (leaf / 30) as f32 * 0.3, (leaf as f32 * 0.7).sin());
            let square = [Vec3::ZERO, Vec3::X * 0.2, Vec3::new(0.2, 0.2, 0.0), Vec3::Y * 0.2].map(|it| it + at);
            for (corners, way) in [(square, Vec3::Z), ([square[3], square[2], square[1], square[0]], Vec3::NEG_Z)] {
                let first = whole.points.len() as u32;
                whole.points.extend(corners);
                whole.normals.extend([way; 4]);
                whole.tangents.extend([Vec4::new(1.0, 0.0, 0.0, 1.0); 4]);
                whole.uv.extend(corners.map(|it| it.truncate()));
                whole.triangles.extend([([first, first + 1, first + 2], 0), ([first, first + 2, first + 3], 0)]);
            }
        }
        // What somebody sees who does not mind a millimetre.
        let area: f32 = cut(&whole)
            .iter()
            .flat_map(|block| {
                let error = |group: u16| block.groups[usize::from(group)].error;
                block.clusters.iter().filter(move |it| error(it.group) > 0.001 && (it.from == Cluster::ORIGINAL || error(it.from) <= 0.001)).flat_map(
                    move |it| {
                        block.triangles[it.triangles as usize..][..usize::from(it.counts[1])].iter().map(move |corners| {
                            let [a, b, c] = [0, 1, 2].map(|c| {
                                Vec3::from(
                                    spot(&block.about, &block.points[usize::from(block.refs[it.refs as usize + usize::from(corners[c])])])
                                        .map(|it| it as f32 * block.about.step),
                                )
                            });
                            (b - a).cross(c - a).length() / 2.0
                        })
                    },
                )
            })
            .sum();
        assert!((area - 64.0).abs() < 1.0, "{area} square metres are left of 64");
    }

    /// Strokes of letters two and a half centimetres thick before a board, their corners finely rounded, and heads of screws of
    /// five millimetres on which every row lies somewhere else in the texture.
    fn sign(strokes: u32, turns: u32, heads: u32) -> Whole {
        let mut whole = Whole { points: vec![], normals: vec![], tangents: vec![], uv: vec![], triangles: vec![] };
        let around = |turn: u32, turns: u32| {
            let (up, along) = (turn as f32 / turns as f32 * std::f32::consts::TAU).sin_cos();
            Vec3::new(along, 0.0, up)
        };
        let points = |whole: &mut Whole, corners: &[Vec3], ways: &[Vec3], aside: f32| {
            let first = whole.points.len() as u32;
            whole.points.extend(corners);
            whole.normals.extend(ways);
            whole.tangents.extend(ways.iter().map(|it| it.any_orthonormal_vector().extend(1.0)));
            whole.uv.extend(corners.iter().map(|it| Vec2::new(it.x + aside, it.z)));
            first
        };
        let wide = strokes as f32 * 0.14 + 0.3;
        let board = [Vec3::ZERO, Vec3::X * wide, Vec3::new(wide, 0.0, 0.76), Vec3::Z * 0.76];
        points(&mut whole, &board, &[-Vec3::Y; 4], 0.0);
        whole.triangles.extend([([0, 1, 2], 0), ([0, 2, 3], 0)]);

        for stroke in 0..strokes {
            let ways: Vec<Vec3> = (0..turns).map(|it| around(it, turns)).collect();
            let corner = |turn: u32| [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][(turn * 4 / turns) as usize];
            let rim: Vec<Vec3> = (0..turns)
                .map(|turn| {
                    let ((x, z), middle) = (corner(turn), Vec3::new(0.2 + stroke as f32 * 0.14, -0.03, 0.38));
                    middle + Vec3::new(x * 0.03, 0.0, z * 0.2) + ways[turn as usize] * 0.006
                })
                .collect();
            let first = points(&mut whole, &rim, &vec![-Vec3::Y; rim.len()], 0.0);
            // From side to side, as somebody who cuts a shape into triangles does it.
            whole.triangles.extend((0..turns - 2).map(|it| {
                let (low, high) = (it / 2 + it % 2, turns - 1 - it / 2);
                (if it % 2 == 0 { [low, low + 1, high] } else { [low, high - 1, high] }.map(|it| first + it), 1)
            }));
            let first = points(&mut whole, &rim, &ways, 0.0);
            points(&mut whole, &rim.iter().map(|it| *it + Vec3::Y * 0.025).collect::<Vec<_>>(), &ways, 0.0);
            whole.triangles.extend((0..turns).flat_map(|turn| {
                let (a, b) = (first + turn, first + (turn + 1) % turns);
                [([a, a + turns, b + turns], 2), ([a, b + turns, b], 2)]
            }));
        }

        for head in 0..heads {
            let along = (head / 2) as f32 / (heads / 2) as f32;
            let middle = Vec3::new(0.1 + (wide - 0.2) * along, -0.005, if head % 2 == 0 { 0.03 } else { 0.73 });
            for row in 0..6 {
                let way = |it: u32| {
                    let (up, out) = ((row + it / 10) as f32 / 6.0 * std::f32::consts::FRAC_PI_2).sin_cos();
                    around(it % 10, 10) * out - Vec3::Y * up
                };
                let ways: Vec<Vec3> = (0..20).map(way).collect();
                let aside = whole.points.len() as f32 / 1000.0;
                let first = points(&mut whole, &ways.iter().map(|it| middle + *it * 0.0025).collect::<Vec<_>>(), &ways, aside);
                whole.triangles.extend((0..10).flat_map(|turn| {
                    let (a, b) = (first + turn, first + (turn + 1) % 10);
                    [([a, b, b + 10], 3), ([a, b + 10, a + 10], 3)]
                }));
            }
        }
        whole
    }

    #[test]
    fn a_letter_among_tiny_things_keeps_its_shape() {
        for (strokes, turns) in [(10, 32), (30, 16)] {
            let whole = sign(strokes, turns, 40);
            let mut full = [0.0; 4];
            for (corners, part) in &whole.triangles {
                let [a, b, c] = corners.map(|it| whole.points[it as usize]);
                full[usize::from(*part)] += (b - a).cross(c - a).length();
            }
            let made = cut(&whole);
            for error in [0.001, 0.002, 0.004, 0.008] {
                let mut seen = [0.0; 4];
                for block in &made {
                    let group = |index: u16| block.groups[usize::from(index)].error;
                    let there = |it: &&Cluster| group(it.group) > error && (it.from == Cluster::ORIGINAL || group(it.from) <= error);
                    for it in block.clusters.iter().filter(there) {
                        for corners in &block.triangles[it.triangles as usize..][..usize::from(it.counts[1])] {
                            let [a, b, c] = [0, 1, 2].map(|corner| {
                                let point = block.refs[it.refs as usize + usize::from(corners[corner])];
                                Vec3::from(spot(&block.about, &block.points[usize::from(point)]).map(|it| it as f32 * block.about.step))
                            });
                            seen[block.about.parts[usize::from(corners[3])] as usize] += (b - a).cross(c - a).length();
                        }
                    }
                }
                for part in 0..3 {
                    let share = seen[part] / full[part];
                    assert!((share - 1.0).abs() < 0.05, "{share} of part {part} of {strokes} strokes is there where {error} metres do not show");
                }
            }
        }
    }

    #[test]
    fn every_cut_is_closed() {
        let made = cut(&field(400));
        assert!(made.len() > 4, "large enough to be cut");
        let finest = open(&made, |_, it| it.from == Cluster::ORIGINAL);
        assert_eq!(finest, (0, 320_000));
        for error in [0.0005, 0.004, 0.05] {
            for least in [0.0f32, 0.002, 0.03] {
                let (holes, count) = open(&made, |block, it| {
                    let group = |index: u16| block.groups[usize::from(index)].error;
                    let there = group(it.group) > least;
                    there && group(it.group) > error && (it.from == Cluster::ORIGINAL || group(it.from) <= least || group(it.from) <= error)
                });
                assert_eq!(holes, 0, "error {error} and nothing finer than {least}");
                assert!(error < 0.001 || count < 100_000, "{count} triangles at {error}");
            }
        }
    }

    #[test]
    fn a_slab_turns_right_side_out_and_a_room_stays() {
        let block = |size: Vec3, inwards: bool| {
            let corner = |it: u32| Vec3::new((it & 1) as f32, (it >> 1 & 1) as f32, (it >> 2) as f32);
            let faces: [[u32; 4]; 6] = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
            let points: Vec<Vec3> = faces.iter().flatten().map(|it| corner(*it) * size).collect();
            let normals = faces
                .iter()
                .flat_map(|it| {
                    let [a, b, c] = [it[0], it[1], it[2]].map(corner);
                    [(b - a).cross(c - a).normalize() * if inwards { -1.0 } else { 1.0 }; 4]
                })
                .collect();
            let triangles = (0..6).flat_map(|it| [[0, 1, 2], [0, 2, 3]].map(|corners| (corners.map(|corner| it * 4 + corner), 0))).collect();
            Whole { normals, tangents: vec![Vec4::X; 24], uv: vec![Vec2::ZERO; 24], points, triangles }
        };
        let after = |size, inwards| {
            let mut it = block(size, inwards);
            let before = it.triangles.clone();
            turn_right_side_out(&mut it);
            it.triangles != before
        };
        let (towel, room) = (Vec3::new(0.5, 0.01, 0.7), Vec3::new(4.0, 5.0, 2.8));
        assert!(after(towel, true), "a towel that was inside out");
        assert!(!after(towel, false), "a towel that was right");
        assert!(!after(room, true), "a room that is looked at from the inside");
    }

    #[test]
    fn the_first_rows_are_a_whole_level() {
        for block in cut(&field(200)) {
            for level in &block.about.levels {
                let rows = level.rows;
                for it in &block.clusters[..rows.clusters as usize] {
                    let refs = &block.refs[it.refs as usize..][..usize::from(it.counts[0])];
                    assert!(refs.iter().all(|it| u32::from(*it) < rows.points));
                    assert!(it.triangles + u32::from(it.counts[1]) <= rows.triangles);
                }
            }
            for cut in &block.about.cuts {
                let points = block.about.levels[cut.level as usize].rows.points;
                assert!(cut.parts.iter().flat_map(|it| &block.rays[it[0] as usize..][..it[1] as usize]).all(|it| u32::from(*it) < points));
            }
        }
    }
}
