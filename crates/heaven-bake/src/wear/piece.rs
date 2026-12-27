//! One piece of the library as it lies in its file, with everything about it that is the same for whoever wears it.

use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Mat3, Vec2, Vec3, Vec4};
use heaven_asset::{blob::Blobs, live::Kept};
use rayon::prelude::*;

use super::{
    near::{Near, ways},
    skin::{Base, Carry, limb, limbs},
};
use crate::Store;

/// Base fabric layer. Higher numbers are hems, trims and linings.
pub const CLOTH: u8 = 0;
/// Something sewn on that is smaller than this keeps its shape, such as a button. In metres.
const HARD: f32 = 0.042;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Section {
    /// The name of its finish, such as `Cloth` or `Buttons`.
    pub part: String,
    pub first: u32,
    pub count: u32,
    /// Whether it lies on the sheets of the piece.
    pub sheet: bool,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct About {
    pub kind_of: String,
    pub sections: Vec<Section>,
    #[serde(default)]
    pub cage: Option<Cage>,
    bones: Vec<String>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Cage {
    pub pattern: heaven_asset::raw::ClothPattern,
    pub config: serde_json::Value,
}

/// The cloth of a piece as one surface: points that were split for the sheet are one here.
pub struct Shell {
    pub points: Vec<Vec3>,
    pub ways: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// The part that each triangle belongs to, by its place in the sections.
    pub part: Vec<u8>,
    /// The neighbours of each point, one after the other, and where those of each begin.
    pub first: Vec<u32>,
    pub links: Vec<u32>,
    /// Points where the cloth ends.
    pub rim: Vec<bool>,
    /// Points where one could look in. A buttoned front is a rim and no opening.
    pub open: Vec<bool>,
    /// Pairs of neighbours that lie opposite each other, for how hollow the cloth is each way.
    pub across: Vec<[[u32; 2]; 3]>,
    pub arm: Vec<bool>,
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    pub meets: Vec<[u16; 8]>,
    /// How far each of them is from the skin of the base.
    pub clear: Vec<f32>,
}

impl Shell {
    pub fn around(&self, point: usize) -> &[u32] {
        &self.links[self.first[point] as usize..self.first[point + 1] as usize]
    }

    /// A value of each point evened out with its neighbours.
    pub fn even(&self, values: &mut Vec<Vec3>, share: f32) {
        let next = values
            .iter()
            .enumerate()
            .map(|(index, own)| {
                let near = self.around(index);
                if near.is_empty() { *own } else { own.lerp(near.iter().map(|it| values[*it as usize]).sum::<Vec3>() / near.len() as f32, share) }
            })
            .collect();
        *values = next;
    }
}

/// Where a point that is no cloth itself sits on the cloth.
#[derive(Clone, Copy)]
pub struct Tied {
    pub triangle: u32,
    pub share: Vec3,
    /// From there to the point, along the frame of that spot.
    pub away: Vec3,
    /// It is part of something small that goes along as a whole.
    pub small: bool,
}

pub struct Piece {
    pub name: String,
    pub about: About,
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub tangents: Vec<Vec4>,
    pub uv: Vec<Vec2>,
    pub grain: Vec<Vec2>,
    pub triangles: Vec<[u32; 3]>,
    pub shell: Shell,
    /// How high something sewn on stands on each triangle of the shell, such as a placket. Buttons do not count.
    pub height: Vec<f32>,
    /// For each drawn point its place in the shell, or how it is tied to it.
    pub of: Vec<Result<u32, Tied>>,
    pub carry: Carry,
    /// The cage of a skirt that swings, and how that goes over.
    pub cage: Option<(Vec<Vec3>, Carry)>,
    pub file: Arc<Blobs>,
}

/// Along the first side of a triangle, across it and out of the cloth.
pub fn frame(points: &[Vec3], ways: &[Vec3], triangle: [u32; 3], share: Vec3) -> (Vec3, Mat3) {
    let [a, b, c] = triangle.map(|i| points[i as usize]);
    let way = (ways[triangle[0] as usize] * share.x + ways[triangle[1] as usize] * share.y + ways[triangle[2] as usize] * share.z)
        .normalize_or((b - a).cross(c - a).normalize_or(Vec3::Z));
    let along = (b - a) - way * (b - a).dot(way);
    let along = along.normalize_or(way.any_orthonormal_vector());
    (a * share.x + b * share.y + c * share.z, Mat3::from_cols(along, way.cross(along), way))
}

impl Piece {
    pub fn asset(name: &str) -> String {
        format!("/Game/Pieces/{name}/P_{name}")
    }

    pub fn open(store: &Store, base: &Base, name: &str) -> Result<Arc<Self>> {
        static KNOWN: Kept<Piece> = Kept::new();
        let asset = Self::asset(name);
        ensure!(store.raw_path(&asset).exists(), "missing garment {name} at {}", store.raw_path(&asset).display());
        KNOWN.of(&store.raw_path(&asset), || Self::read(name, base, store.raw(&asset)?).with_context(|| format!("reading {name}")))
    }

    fn read(name: &str, base: &Base, file: Blobs) -> Result<Self> {
        let about: About = file.header()?;
        ensure!(about.bones == base.bones, "it was made on other joints");
        let points = file.get::<Vec3>("points")?.to_vec();
        let many = points.len();
        let normals = file.get::<Vec3>("normals")?.to_vec();
        let sort = file.get::<u8>("sort")?.to_vec();
        let arms = file.get::<u8>("arm")?;
        let mut triangles = file.get::<u32>("indices")?.as_chunks::<3>().0.to_vec();
        ensure!(
            many > 0 && triangles.iter().flatten().all(|it| (*it as usize) < many) && [normals.len(), sort.len(), arms.len()] == [many; 3],
            "its arrays do not fit each other"
        );
        // The tools do not mind which way around a triangle runs. The card does.
        for t in &mut triangles {
            let [a, b, c] = t.map(|i| points[i as usize]);
            if (b - a).cross(c - a).dot(t.iter().map(|i| normals[*i as usize]).sum()) < 0.0 {
                t.swap(1, 2);
            }
        }
        let empty = |name: &str| -> Result<Vec<Vec2>> { if file.has(name) { Ok(file.get::<Vec2>(name)?.to_vec()) } else { Ok(vec![Vec2::ZERO; many]) } };
        let tangents = if file.has("tangents") {
            file.get::<Vec4>("tangents")?.to_vec()
        } else {
            normals.iter().map(|it| it.any_orthonormal_vector().extend(1.0)).collect()
        };
        let (joints, weights, meets) = (file.get::<[u16; 8]>("joints")?, file.get::<[u16; 8]>("weights")?, file.get::<[u16; 8]>("meets")?);
        ensure!(meets.iter().flatten().all(|it| usize::from(*it) < base.points.len()), "it was made on another skin");

        // One point for each spot of the cloth.
        let is_cloth: Vec<bool> = triangles.iter().map(|t| t.iter().all(|i| sort[*i as usize] == CLOTH)).collect();
        let mut spots: HashMap<[i32; 3], u32> = HashMap::new();
        let mut chosen = Vec::new();
        let mut of: Vec<Option<u32>> = vec![None; many];
        for index in triangles.iter().zip(&is_cloth).filter(|it| *it.1).flat_map(|it| *it.0) {
            of[index as usize] = Some(*spots.entry((points[index as usize] * 1e5).round().as_ivec3().to_array()).or_insert_with(|| {
                chosen.push(index);
                chosen.len() as u32 - 1
            }));
        }
        let part_of = |index: usize| about.sections.iter().position(|it| (it.first..it.first + it.count).contains(&(index as u32 * 3))).unwrap_or(0) as u8;
        let (own, part): (Vec<[u32; 3]>, Vec<u8>) = triangles
            .iter()
            .enumerate()
            .zip(&is_cloth)
            .filter(|it| *it.1)
            .map(|((index, t), _)| (t.map(|i| of[i as usize].expect("just given")), part_of(index)))
            .filter(|(t, _)| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
            .unzip();
        ensure!(!own.is_empty(), "it has no cloth");
        let at: Vec<Vec3> = chosen.iter().map(|i| points[*i as usize]).collect();
        let mut edges: HashMap<[u32; 2], u32> = HashMap::new();
        for t in &own {
            for [a, b] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
                *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        let (mut near, mut rim) = (vec![Vec::new(); at.len()], vec![false; at.len()]);
        for ([a, b], count) in edges {
            near[a as usize].push(b);
            near[b as usize].push(a);
            if count == 1 {
                (rim[a as usize], rim[b as usize]) = (true, true);
            }
        }
        near.iter_mut().for_each(|it| it.sort_unstable());
        let mut first = vec![0u32];
        near.iter().for_each(|it| first.push(first[first.len() - 1] + it.len() as u32));
        let way = ways(&at, &own);
        let shell = Shell {
            open: Self::openings(&at, &near, &rim),
            across: Self::across(&at, &near),
            clear: at.par_iter().map(|it| base.near.closest(*it, 1.0).map_or(1.0, |hit| hit.front)).collect(),
            ways: way,
            rim,
            first,
            links: near.concat(),
            arm: chosen.iter().map(|i| arms[*i as usize] > 0).collect(),
            joints: chosen.iter().map(|i| joints[*i as usize]).collect(),
            weights: chosen.iter().map(|i| weights[*i as usize].map(|it| f32::from(it) / 65535.0)).collect(),
            meets: chosen.iter().map(|i| meets[*i as usize]).collect(),
            points: at,
            triangles: own,
            part,
        };
        let of = Self::ties(&points, &triangles, &of, &shell);
        let mut heights = vec![0.0f32; shell.points.len()];
        for tied in of.iter().filter_map(|it| it.as_ref().err()).filter(|it| !it.small && it.away.z < 0.012) {
            shell.triangles[tied.triangle as usize].iter().for_each(|k| heights[*k as usize] = heights[*k as usize].max(tied.away.z));
        }
        let height = shell.triangles.iter().map(|t| t.iter().map(|k| heights[*k as usize]).fold(0.0, f32::max)).collect();
        let names = limbs(&base.bones);
        let own: Vec<_> = shell.joints.iter().zip(&shell.weights).map(|(j, w)| limb(&names, j, w)).collect();
        let far: Vec<f32> = shell.clear.iter().map(|it| it.abs()).collect();
        let carry = base.carry(&shell.points, &own, &far);
        let cage = if about.cage.is_some() {
            let rest: Vec<Vec3> = file.get::<[f32; 3]>("p0_rest_points")?.iter().map(|it| crate::axes::point(*it)).collect();
            let far: Vec<f32> = rest.iter().map(|it| base.near.closest(*it, 1.0).map_or(1.0, |hit| hit.far)).collect();
            let carry = base.carry(&rest, &vec![[0.0; 4]; rest.len()], &far);
            Some((rest, carry))
        } else {
            None
        };
        Ok(Self {
            name: name.into(),
            uv: empty("uv0")?,
            grain: empty("grain")?,
            about,
            normals,
            tangents,
            triangles,
            shell,
            height,
            of,
            carry,
            cage,
            points,
            file: Arc::new(file),
        })
    }

    /// Where a rim lies on another part of the same cloth it is closed.
    fn openings(at: &[Vec3], near: &[Vec<u32>], rim: &[bool]) -> Vec<bool> {
        /// Metres between two halves of a closed front.
        const SHUT: f32 = 0.012;
        let mut boxes: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (index, at) in at.iter().enumerate() {
            boxes.entry((*at / SHUT).floor().as_ivec3().to_array()).or_default().push(index as u32);
        }
        (0..at.len())
            .into_par_iter()
            .map(|index| {
                if !rim[index] {
                    return false;
                }
                // Everything a few steps away along the cloth is the same side.
                let (mut own, mut last) = (std::collections::HashSet::from([index as u32]), vec![index as u32]);
                for _ in 0..6 {
                    last = last.iter().flat_map(|it| &near[*it as usize]).copied().filter(|it| own.insert(*it)).collect();
                }
                let middle = (at[index] / SHUT).floor().as_ivec3();
                let other = |k: &u32| at[*k as usize].distance_squared(at[index]) < SHUT * SHUT && !own.contains(k);
                !(-1..=1).any(|x| (-1..=1).any(|y| (-1..=1).any(|z| boxes.get(&[middle.x + x, middle.y + y, middle.z + z]).into_iter().flatten().any(other))))
            })
            .collect()
    }

    fn across(at: &[Vec3], near: &[Vec<u32>]) -> Vec<[[u32; 2]; 3]> {
        near.par_iter()
            .enumerate()
            .map(|(index, near)| {
                let way = |k: u32| (at[k as usize] - at[index]).normalize_or_zero();
                let mut pairs: Vec<(f32, [u32; 2])> =
                    near.iter().enumerate().flat_map(|(i, a)| near[..i].iter().map(move |b| (*a, *b))).map(|(a, b)| (way(a).dot(way(b)), [a, b])).collect();
                pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
                // Without a straight way through, such as at a rim, it is as flat as it can be.
                std::array::from_fn(|k| pairs.get(k).filter(|it| it.0 < -0.7).map_or([index as u32; 2], |it| it.1))
            })
            .collect()
    }

    /// Everything that is no cloth goes along with the cloth it lies on, and what is small as a whole with one spot of it.
    fn ties(points: &[Vec3], triangles: &[[u32; 3]], of: &[Option<u32>], shell: &Shell) -> Vec<Result<u32, Tied>> {
        let near = Near::new(&shell.points, &shell.ways, &shell.triangles);
        let part = crate::cloth::parts(points, triangles.as_flattened());
        let mut boxes: HashMap<u32, (Vec3, Vec3, bool)> = HashMap::new();
        for ((at, part), of) in points.iter().zip(&part).zip(of) {
            let it = boxes.entry(*part).or_insert((*at, *at, true));
            *it = (it.0.min(*at), it.1.max(*at), it.2 && of.is_none());
        }
        points
            .par_iter()
            .zip(&part)
            .zip(of)
            .map(|((at, part), of)| {
                if let Some(own) = of {
                    return Ok(*own);
                }
                let (low, high, alone) = boxes[part];
                let from = if alone && low.distance(high) < HARD { (low + high) / 2.0 } else { *at };
                let hit = near.closest(from, 1.0).expect("a piece has cloth");
                let (spot, turn) = frame(&shell.points, &shell.ways, shell.triangles[hit.triangle as usize], hit.share);
                Err(Tied { triangle: hit.triangle, share: hit.share, away: turn.transpose() * (*at - spot), small: alone && low.distance(high) < HARD })
            })
            .collect()
    }
}
