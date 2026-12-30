//! Raw cloth to a cage that [`heaven_asset::pack::Cloth`] describes, and the parts of a body that push it.

use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Vec2, Vec3};
use heaven_asset::{
    blob::Blobs,
    live::Kept,
    pack::{Cloth, ClothFeel, Limb, Link, Tie},
    raw,
};
use rayon::prelude::*;

use crate::{
    axes,
    wear::{Near, ways},
};

/// A drawn part smaller than this keeps its shape, such as a button or a link of a chain.
const HARD: f32 = 0.04;
/// A cage with more cloth than its way around hardly folds flat onto itself: both sides of a fold stay this share of their distance
/// apart. Three layers in one place would show through each other.
const HAIRPIN: f32 = 0.8;
/// Points of two layers closer than this push each other away.
const LAYER: f32 = 0.02;
/// What pushes a skirt or a coat: a joint, the next one, and how the bones that carry its skin begin.
const PUSHES: [([&str; 2], &[&str]); 7] = [
    (["pelvis", "spine_02"], &["pelvis", "spine"]),
    (["thigh_l", "calf_l"], &["thigh", "calf"]),
    (["calf_l", "foot_l"], &["thigh", "calf"]),
    (["thigh_r", "calf_r"], &["thigh", "calf"]),
    (["calf_r", "foot_r"], &["thigh", "calf"]),
    (["foot_l", "ball_l"], &["foot", "ball", "calf"]),
    (["foot_r", "ball_r"], &["foot", "ball", "calf"]),
];

/// Measure the trousers on the same grid as the bare legs. Around the crotch the closest
/// cloth can be on the other leg. Only a nearby surface facing the same way counts.
fn over_trousers(limbs: &mut [Limb], points: &[Vec3], triangles: &[[u32; 3]]) {
    let surface = Near::new(points, &ways(points, triangles), triangles);
    for limb in limbs {
        for i in 0..limb.radius.len() {
            let (at, out) = limb.look((i / Limb::AROUND) as f32, (i % Limb::AROUND) as f32);
            let radius = &mut limb.radius[i];
            if let Some(hit) = surface.closest(at + out * *radius, 0.08) {
                let facing = hit.way.dot(out);
                if facing > 0.4 && hit.front < 0.0 {
                    *radius += (-hit.front / facing).min(0.08);
                }
            }
        }
    }
}

#[test]
fn trousers_add_room_only_on_the_side_they_cover() {
    let leg = Limb { joint: 0, from: Vec3::ZERO.into(), to: Vec3::Z.into(), side: Vec3::X.into(), thick: 0.05, radius: [0.05; Limb::AROUND * Limb::ALONG] };
    let mut legs = [leg];
    let front = [Vec3::new(0.08, -0.2, 0.0), Vec3::new(0.08, 0.2, 0.0), Vec3::new(0.08, 0.0, 1.0)];
    over_trousers(&mut legs, &front, &[[0, 1, 2]]);
    let middle = Limb::ALONG / 2 * Limb::AROUND;
    assert!((legs[0].radius[middle] - 0.08).abs() < 1e-6);
    assert_eq!(legs[0].radius[middle + Limb::AROUND / 2], 0.05);
    let mut other = [leg];
    over_trousers(&mut other, &front, &[[0, 2, 1]]);
    assert_eq!(other[0].radius[middle], 0.05);
}

/// The skin of a body in the bind pose, in metres.
#[derive(Clone)]
pub struct Body {
    pub points: Vec<Vec3>,
    /// Counter-clockwise from outside, so the second and third corner are the other way around in the baked mesh.
    pub triangles: Vec<[u32; 3]>,
    pub bones: Vec<String>,
    /// Each bone in the bind pose.
    pub places: Vec<Affine3A>,
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[f32; 8]>,
    /// The name of each material slot with its triangles.
    pub parts: Vec<(String, std::ops::Range<u32>)>,
}

impl Body {
    pub fn open(path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        let head: raw::Skin = file.header()?;
        let points: Vec<Vec3> = file.get::<[f32; 3]>("points")?.iter().map(|p| axes::point(*p)).collect();
        let (joints, weights) = influences(&file, "", points.len())?;
        // Unreal's triangles run clockwise seen from outside, and after the mirror they do not. The baked mesh turns them back.
        let triangles = corners(&file, "indices")?.into_iter().map(axes::triangle).collect();
        let parts = head.sections.iter().map(|it| (it.slot.clone(), it.first / 3..(it.first + it.count) / 3)).collect();
        Ok(Self { triangles, parts, places: places(&head.bones), bones: head.bones.into_iter().map(|b| b.name).collect(), joints, weights, points })
    }

    /// With the skin that was taken away because clothes cover it.
    fn whole(mut self, path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        if file.has("whole") {
            self.triangles = corners(&file, "whole")?.into_iter().map(axes::triangle).collect();
            self.parts.clear();
        }
        Ok(self)
    }

    /// Where a bone is in the bind pose.
    pub fn at(&self, name: &str) -> Result<Vec3> {
        Ok(self.places[self.bone(name)?].translation.into())
    }

    /// Put another skin on the same person, such as a face on a body or a jacket over it.
    pub fn wear(&mut self, other: Self) {
        let start = self.points.len() as u32;
        let place: Vec<u16> = other
            .bones
            .into_iter()
            .zip(other.places)
            .map(|(name, bind)| {
                let known = self.bones.iter().position(|b| b.eq_ignore_ascii_case(&name));
                known.unwrap_or_else(|| {
                    self.bones.push(name);
                    self.places.push(bind);
                    self.bones.len() - 1
                }) as u16
            })
            .collect();
        self.points.extend(other.points);
        self.triangles.extend(other.triangles.iter().map(|t| t.map(|i| i + start)));
        self.joints.extend(other.joints.iter().map(|j| j.map(|i| place[i as usize])));
        self.weights.extend(other.weights);
    }

    pub fn bone(&self, name: &str) -> Result<usize> {
        self.bones.iter().position(|b| b.eq_ignore_ascii_case(name)).with_context(|| format!("the body has no {name}"))
    }

    /// How far each point is outside the skin. Below zero is inside.
    pub fn clear(&self, points: &[Vec3]) -> Vec<f32> {
        points.par_iter().map(|p| self.closest(*p).1).collect()
    }

    /// The closest triangle and the distance to it, below zero on the inside.
    pub fn closest(&self, p: Vec3) -> (u32, f32) {
        let mut best = (0, f32::INFINITY, 0.0f32);
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.map(|k| self.points[k as usize]);
            let away = p - on_triangle(p, a, b, c).0;
            let far = away.length_squared();
            let facing = away.dot((b - a).cross(c - a).normalize_or_zero());
            // On a shared edge the triangle that looks at the point the most knows which side it is on.
            if far < best.1 - 1e-12 || (far < best.1 + 1e-12 && facing.abs() > best.2.abs()) {
                best = (i as u32, far, facing);
            }
        }
        (best.0, best.1.sqrt().copysign(best.2))
    }

    /// Measure the skin around the bone from `from` to `to`, both in the bind pose. `joint` counts in `bones` of the pack.
    /// Skin that goes along with other bones than those that begin with one of `own` is not part of it: a leg that lifts
    /// would swing a piece of the hips around.
    pub fn limb(&self, joint: usize, from: Vec3, to: Vec3, own: &[&str]) -> Limb {
        let mine: Vec<bool> = self.bones.iter().map(|b| own.iter().any(|o| b.starts_with(o))).collect();
        let axis = (to - from).normalize();
        let mut limb = Limb {
            joint: joint as u32,
            from: from.into(),
            to: to.into(),
            side: axis.any_orthonormal_vector().into(),
            thick: 0.05,
            radius: [0.0; Limb::AROUND * Limb::ALONG],
        };
        let share = |i: u32| self.joints[i as usize].iter().zip(&self.weights[i as usize]).filter(|(j, _)| mine[**j as usize]).map(|(_, w)| w).sum::<f32>();
        let skin: Vec<[Vec3; 3]> =
            self.triangles.iter().filter(|t| t.iter().map(|i| share(*i)).sum::<f32>() > 1.5).map(|t| t.map(|i| self.points[i as usize])).collect();
        // From inside the body to its outside. Two layers close to each other, as where the bust of the face lies over the
        // body or a jacket over both, count as one.
        let outside = |at: Vec3, way: Vec3| -> Option<f32> {
            let mut hits: Vec<f32> = skin.iter().filter_map(|[a, b, c]| hit(at, way, *a, *b, *c)).collect();
            hits.sort_by(f32::total_cmp);
            let first = *hits.first()?;
            hits.into_iter().rfind(|far| *far < first + 0.02)
        };
        let measure = |limb: &mut Limb| {
            let found: Vec<Option<f32>> = (0..Limb::AROUND * Limb::ALONG)
                .into_par_iter()
                .map(|i| {
                    // Between two looks an ear or a chin would stay unseen, so each place looks around a little.
                    let near = |k: usize| (k % 3) as f32 / 3.0 - 1.0 / 3.0;
                    let looks = (0..9).map(|k| limb.look((i / Limb::AROUND) as f32 + near(k / 3), (i % Limb::AROUND) as f32 + near(k)));
                    looks.filter_map(|(at, way)| outside(at, way)).max_by(f32::total_cmp)
                })
                .collect();
            let mut sorted: Vec<f32> = found.iter().flatten().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let usual = sorted.get(sorted.len() / 2).copied().unwrap_or(0.05);
            let long = from.distance(to);
            let row = |r: usize| r as f32 / (Limb::ALONG - 1) as f32 * (2.0 * limb.thick + long);
            let straight = |r: usize| (limb.thick..=limb.thick + long).contains(&row(r));
            let (first, last) = ((0..Limb::ALONG).find(|r| straight(*r)).unwrap_or(0), (0..Limb::ALONG).rfind(|r| straight(*r)).unwrap_or(0));
            for i in 0..limb.radius.len() {
                let (at, around) = (i / Limb::AROUND, i % Limb::AROUND);
                let beside = found[at.clamp(first, last) * Limb::AROUND + around].unwrap_or(usual * 0.8).min(usual * 1.5);
                // Past the end the look may go on through the next part of the body, as from the chest up through the neck. The
                // limb closes there like a lid, and the next part does the rest.
                let lean = limb.look(at as f32, around as f32).1.dot(axis);
                let lid = beside * (1.0 - lean * lean).max(0.0).sqrt();
                limb.radius[i] = found[i].filter(|far| *far < beside * 1.35).unwrap_or(lid);
            }
            usual
        };
        limb.thick = measure(&mut limb);
        measure(&mut limb);
        limb
    }
}

/// Where a ray leaves through a triangle, seen from its back.
fn hit(at: Vec3, way: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let normal = ab.cross(ac);
    let facing = normal.dot(way);
    if facing <= 0.0 {
        return None;
    }
    let far = (a - at).dot(normal) / facing;
    let p = at + way * far - a;
    let (u, v) = (p.cross(ac).dot(normal), ab.cross(p).dot(normal));
    (far > 0.0 && u >= 0.0 && v >= 0.0 && u + v <= normal.length_squared()).then_some(far)
}

/// The closest point of a triangle, and the shares of its corners.
pub(crate) fn on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Vec3) {
    let (ab, ac) = (b - a, c - a);
    let normal = ab.cross(ac);
    let size = normal.length_squared();
    if size > 1e-24 {
        let (v, w) = ((p - a).cross(ac).dot(normal) / size, ab.cross(p - a).dot(normal) / size);
        if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
            return (a + ab * v + ac * w, Vec3::new(1.0 - v - w, v, w));
        }
    }
    let edge = |from: Vec3, to: Vec3, one: Vec3, other: Vec3| {
        let t = ((p - from).dot(to - from) / (to - from).length_squared().max(1e-18)).clamp(0.0, 1.0);
        (from.lerp(to, t), one.lerp(other, t))
    };
    [edge(a, b, Vec3::X, Vec3::Y), edge(b, c, Vec3::Y, Vec3::Z), edge(c, a, Vec3::Z, Vec3::X)]
        .into_iter()
        .min_by(|x, y| x.0.distance_squared(p).total_cmp(&y.0.distance_squared(p)))
        .expect("a triangle has three edges")
}

fn places(bones: &[raw::Bone]) -> Vec<Affine3A> {
    let mut world: Vec<Affine3A> = Vec::with_capacity(bones.len());
    for bone in bones {
        let above = usize::try_from(bone.parent).map_or(Affine3A::IDENTITY, |parent| world[parent]);
        world.push(above * axes::whole(&bone.rest));
    }
    world
}

pub(crate) fn corners(file: &Blobs, name: &str) -> Result<Vec<[u32; 3]>> {
    Ok(file.get::<u32>(name)?.as_chunks().0.iter().map(|t| axes::triangle(*t)).collect())
}

/// The eight strongest bones of each point. Raw files have as many as Unreal gave them, in whole numbers or not.
#[expect(clippy::type_complexity)]
fn influences(file: &Blobs, before: &str, count: usize) -> Result<(Vec<[u16; 8]>, Vec<[f32; 8]>)> {
    let joints: &[u16] = bytemuck::cast_slice(file.bytes(&format!("{before}joints"))?);
    let bytes = file.bytes(&format!("{before}weights"))?;
    let weights: Vec<f32> = if bytes.len() == joints.len() * 4 {
        bytemuck::cast_slice::<u8, f32>(bytes).to_vec()
    } else {
        bytemuck::cast_slice::<u8, u16>(bytes).iter().map(|w| f32::from(*w) / 65535.0).collect()
    };
    ensure!(count > 0 && joints.len().is_multiple_of(count) && weights.len() == joints.len(), "{before}joints do not fit {count} points");
    let each = joints.len() / count;
    Ok(joints
        .chunks_exact(each)
        .zip(weights.chunks_exact(each))
        .map(|(j, w)| {
            let mut own: Vec<(u16, f32)> = j.iter().copied().zip(w.iter().copied()).filter(|(_, w)| *w > 0.0).collect();
            own.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            own.truncate(8);
            let whole: f32 = own.iter().map(|(_, w)| w).sum();
            let at = |k: usize| own.get(k).copied().unwrap_or((0, 0.0));
            (std::array::from_fn(|k| at(k).0), std::array::from_fn(|k| at(k).1 / whole.max(1e-9)))
        })
        .unzip())
}

/// Keep only the bones that carry something, and let the joints count in those.
pub(crate) fn needed(bones: &[String], joints: &mut [[u16; 8]], weights: &[[f32; 8]], also: &[usize]) -> (Vec<String>, HashMap<usize, usize>) {
    let mut used = vec![false; bones.len()];
    also.iter().for_each(|i| used[*i] = true);
    for (j, w) in joints.iter().zip(weights) {
        j.iter().zip(w).filter(|(_, w)| **w > 0.0).for_each(|(j, _)| used[*j as usize] = true);
    }
    let kept: Vec<usize> = (0..bones.len()).filter(|i| used[*i]).collect();
    let place: HashMap<usize, usize> = kept.iter().enumerate().map(|(new, old)| (*old, new)).collect();
    for (j, w) in joints.iter_mut().zip(weights) {
        for (j, w) in j.iter_mut().zip(w) {
            *j = if *w > 0.0 { place[&(*j as usize)] as u16 } else { 0 };
        }
    }
    (kept.iter().map(|i| bones[*i].clone()).collect(), place)
}

/// The parts of a wearer that an outfit brings along itself, with the joint of each. Its own body does not have a head, for example.
fn brought(file: &Blobs, pushes: &[raw::Push]) -> Result<Vec<Limb>> {
    let one = |(i, push): (usize, &raw::Push)| {
        let points: Vec<Vec3> = file.get::<[f32; 3]>(&format!("push{i}_points"))?.iter().map(|p| axes::point(*p)).collect();
        let triangles: Vec<[u32; 3]> = corners(file, &format!("push{i}_indices"))?.into_iter().map(axes::triangle).collect();
        ensure!(
            !triangles.is_empty() && triangles.iter().flatten().all(|it| (*it as usize) < points.len()),
            "the skin of push {i} at {} is not whole",
            push.joint
        );
        let long = Vec3::from(push.from).distance(push.to.into());
        ensure!(long.is_finite() && long > 1e-3, "push {i} at {} needs a line from one point to another", push.joint);
        let whole = Body {
            joints: vec![[0; 8]; points.len()],
            weights: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]; points.len()],
            bones: vec![push.joint.clone()],
            places: vec![Affine3A::IDENTITY],
            parts: Vec::new(),
            points,
            triangles,
        };
        Ok(whole.limb(0, axes::point(push.from), axes::point(push.to), &[""]))
    };
    pushes.iter().enumerate().map(one).collect()
}

/// The settings of Unreal's solver for one pattern, under their own names.
struct Config<'a>(&'a serde_json::Value);

impl Config<'_> {
    /// The values where the weight map is 0 and where it is 1. Without a map both are the same.
    fn range(&self, name: &str) -> Option<[f32; 2]> {
        let value = self.0.get(name).filter(|value| value["enabled"].as_bool() != Some(false))?;
        let end = |end: &str| value[end][0].as_f64().map(|v| v as f32);
        Some([end("low")?, end("high")?])
    }

    fn get(&self, name: &str, otherwise: f32) -> f32 {
        self.range(name).map_or(otherwise, |r| r[1])
    }

    /// Chaos moves a point by this share of what is wrong, 120 times a second (`PBDStiffness.h`). As a rate for each second.
    fn rate(&self, name: &str, otherwise: f32) -> f32 {
        let share = (1000f32.powf(self.get(name, otherwise)) - 1.0) / 999.0;
        -120.0 * (1.0 - share.clamp(0.0, 0.999)).ln()
    }

    fn feel(&self) -> ClothFeel {
        ClothFeel {
            // A share of the way at each of 60 steps a second is a spring of that share times 60 squared.
            pull: self.rate("AnimDriveStiffness", 0.075) * 60.0,
            calm: self.rate("AnimDriveDamping", 0.12),
            drag: 2.0,
            // Unreal's outfits nearly float, because its solver lets the fitted shape sag. This one does not.
            weight: self.get("GravityScale", 1.0).max(0.3),
            fold: self.rate("BendingSpringStiffness", 0.45) * 60.0,
            friction: self.get("FrictionCoefficient", 0.2).clamp(0.0, 1.0),
        }
    }
}

/// `raw` is the outfit and `body` the skin of its wearer.
pub fn bake(raw: &Path, body_path: &Path) -> Result<Cloth> {
    let file = Blobs::open(raw)?;
    ensure!(file.kind() == "cloth", "{} holds {}, not cloth", raw.display(), file.kind());
    // Every skirt that somebody puts on asks for the same legs.
    static KNOWN: Kept<(Body, Near, Vec<Limb>)> = Kept::new();
    let known = KNOWN.of(body_path, || {
        let it = Body::open(body_path)?.whole(body_path)?;
        let limbs = PUSHES.iter().map(|([from, to], skin)| Ok(it.limb(0, it.at(from)?, it.at(to)?, skin))).collect::<Result<_>>()?;
        let near = Near::new(&it.points, &ways(&it.points, &it.triangles), &it.triangles);
        Ok((it, near, limbs))
    })?;
    let (body, surface, measured) = &*known;
    let head: raw::Cloth = file.header()?;
    let first = head.patterns.iter().position(|p| p.points > 0).with_context(|| format!("nothing swings in {}", raw.display()))?;
    let config = Config(&head.config[first]);
    let bones: Vec<String> = head.bones.iter().map(|b| b.name.clone()).collect();

    // Unreal simulates the same cage once for every piece of cloth on it. Here all pieces share one.
    let (mut points, mut outside, mut flat): (Vec<Vec3>, Vec<Vec3>, Vec<[f32; 2]>) = Default::default();
    let mut triangles: Vec<[u32; 3]> = vec![];
    let (mut joints, mut weights, mut free, mut full): (Vec<[u16; 8]>, Vec<[f32; 8]>, Vec<f32>, Vec<f32>) = Default::default();
    let mut same: HashMap<(Vec<u8>, Vec<u8>), usize> = HashMap::new();
    let mut place: Vec<Vec<u32>> = vec![];
    for (i, pattern) in head.patterns.iter().enumerate() {
        let name = |part: &str| format!("p{i}_{part}");
        let rest: &[[f32; 3]] = file.get(&name("rest_points"))?;
        if rest.is_empty() {
            place.push(vec![]);
            continue;
        }
        let map = if pattern.maps.iter().any(|m| m == "MaxDistance") { file.get::<f32>(&name("map_MaxDistance"))?.to_vec() } else { vec![1.0; rest.len()] };
        let key = (bytemuck::cast_slice(rest).to_vec(), bytemuck::cast_slice(&map).to_vec());
        let start = *same.entry(key).or_insert(points.len());
        place.push((0..rest.len()).map(|k| (start + k) as u32).collect());
        if start < points.len() {
            continue;
        }
        points.extend(rest.iter().map(|p| axes::point(*p)));
        outside.extend(file.get::<[f32; 3]>(&name("rest_normals"))?.iter().map(|n| axes::way(*n)));
        let (sewn, on): (&[[f32; 2]], &[u32]) = (file.get(&name("pattern"))?, file.get(&name("flat_points"))?);
        let mut own = vec![[f32::NAN; 2]; rest.len()];
        // Along a seam a point lies in the pattern twice. One place would give a wrong length there, so it counts as unknown.
        for (at, i) in sewn.iter().zip(on) {
            own[*i as usize] = if own[*i as usize][0].is_nan() { *at } else { [f32::INFINITY; 2] };
        }
        flat.extend(own);
        triangles.extend(corners(&file, &name("indices"))?.iter().map(|t| t.map(|k| k + start as u32)));
        let (j, w) = influences(&file, &name(""), rest.len())?;
        joints.extend(j);
        weights.extend(w);
        free.extend(map);
        // A cage that goes smoothly around pleats says how much more cloth there is than its own way around.
        if file.has(&name("map_Fullness")) { full.extend_from_slice(file.get::<f32>(&name("map_Fullness"))?) } else { full.resize(points.len(), 1.0) }
    }
    let facing = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|k| points[k as usize]);
        (b - a).cross(c - a).normalize_or_zero().dot(outside[t[0] as usize])
    };
    if triangles.iter().map(facing).sum::<f32>() < 0.0 {
        triangles.iter_mut().for_each(|t| t.swap(1, 2));
    }

    let [near, far] = config.range("MaxDistance").unwrap_or([0.0, 1.0]).map(|v| v * axes::UNIT);
    // Unreal holds a point still below a tenth of a millimetre, and so do we.
    let reach: Vec<f32> = free.iter().map(|f| near + (far - near) * f).map(|r| if r < 1e-4 { 0.0 } else { r }).collect();
    let loose = |i: u32| reach[i as usize] > 0.0;
    let (edges, over) = edges(&triangles);
    let coat_front = file.has("coat").then(|| {
        let mut openings = Vec::new();
        // swing.cage writes rows in order. A closed row has a thread from its last to its
        // first point. Split backs have an extra copy of the centre column after the rows.
        let width = flat.iter().take_while(|p| p[1] == flat[0][1]).count();
        for row in 0..flat.len() / width {
            let ends = [(row * width) as u32, ((row + 1) * width - 1) as u32];
            if ends.into_iter().all(loose) && !edges.contains(&ends) {
                openings.push(ends);
            }
        }
        openings
    });
    let edges: Vec<[u32; 2]> = edges.into_iter().filter(|e| e.iter().any(|i| loose(*i))).collect();
    let over: Vec<[u32; 2]> = over.into_iter().filter(|e| e.iter().any(|i| loose(*i))).collect();
    let link = |(ends, length): (&[u32; 2], f32)| Link { ends: *ends, length };
    // Only around the body, because pleats do not make a skirt longer.
    let fuller = |([a, b], long): (&[u32; 2], f32)| {
        let [from, to] = [points[*a as usize], points[*b as usize]];
        let level = 1.0 - ((to.z - from.z).abs() / from.distance(to).max(1e-6)).min(1.0);
        long * (1.0 + ((full[*a as usize] + full[*b as usize]) / 2.0 - 1.0).max(0.0) * level)
    };
    let long: Vec<f32> = edges.iter().zip(lengths(&edges, &points, &flat)).map(fuller).collect();
    let threads: Vec<Link> = edges.iter().zip(long).map(link).collect();
    let folds: Vec<Link> = over.iter().map(|e| link((e, points[e[0] as usize].distance(points[e[1] as usize])))).collect();
    let hairpins = folds.iter().filter(|it| it.ends.iter().any(|i| full[*i as usize] > 1.0)).map(|it| Link { ends: it.ends, length: it.length * HAIRPIN });

    let thickness = config.get("CollisionThickness", 1.0) * axes::UNIT;
    // Where the approved fit lies closer to the skin than the thickness of the cloth, it may stay as close as it is.
    // What was approved keeps every number it had. The library has the same to a hair, a hundred times quicker.
    let gap = if !head.pushes.is_empty() {
        // What pushes it is not in this body, so the solver holds it against that itself.
        vec![thickness; points.len()]
    } else if raw.components().any(|it| it.as_os_str() == "Worn") {
        points.par_iter().map(|at| surface.closest(*at, 1.0).map_or(thickness, |hit| hit.far.copysign(hit.front)).min(thickness)).collect()
    } else {
        body.clear(&points).into_iter().map(|c| c.min(thickness)).collect()
    };
    let deep = config.get("BackstopRadius", 0.0) * axes::UNIT;
    // Below zero it would push the approved fit outwards by itself.
    let backstop = vec![[config.get("BackstopDistance", 0.0).max(0.0) * axes::UNIT, deep]; points.len()];

    let own = |name: &str| bones.iter().position(|b| b.eq_ignore_ascii_case(name)).with_context(|| format!("the outfit does not know {name}"));
    let mut also: Vec<usize> = if head.pushes.is_empty() {
        PUSHES.iter().map(|([joint, _], _)| own(joint)).collect::<Result<_>>()?
    } else {
        head.pushes.iter().map(|it| own(&it.joint)).collect::<Result<_>>()?
    };
    let mut measured = if head.pushes.is_empty() { measured.clone() } else { brought(&file, &head.pushes)? };
    let palms = if file.has("coat") {
        // Only the hips and the legs lie under trousers, and what a coat brings along itself does not.
        if file.has("trousers") && head.pushes.is_empty() {
            over_trousers(&mut measured[..5], file.get("trousers")?, file.get("trouser_indices")?);
        }
        let mut palm = |from: &str, to: &str| -> Result<_> {
            let joint = own(from)?;
            also.push(joint);
            Ok((joint, body.at(from)?.lerp(body.at(to)?, 0.6).to_array()))
        };
        Some([palm("hand_l", "middle_03_l")?, palm("hand_r", "middle_03_r")?])
    } else {
        None
    };
    let (bones, kept) = needed(&bones, &mut joints, &weights, &also);
    let limbs = measured.iter().zip(&also).map(|(limb, joint)| Limb { joint: kept[joint] as u32, ..*limb }).collect();

    let ties = ties(&file, &place, &points, &reach)?;
    let slit: Vec<[u32; 2]> = if file.has("slit") { file.get("slit")?.to_vec() } else { Vec::new() };
    let mut held = tethers(points.len(), &threads, &reach);
    if let Some(&[first, _]) = slit.first() {
        // The two edges can fan apart by about 35 degrees. Otherwise a single step
        // can take a whole side of the skirt with it, up to the point of the slit.
        for &ends in &slit {
            let down = points[first as usize].z - points[ends[0] as usize].z;
            held.push(Link { ends, length: 0.045 + 0.60 * down.max(0.0) });
        }
    }
    Ok(Cloth {
        feel: config.feel(),
        tethers: held,
        slit,
        layers: layers(&points, &threads, &reach).into_iter().chain(hairpins).collect(),
        coat_front,
        palms: palms.map(|pair| pair.map(|(joint, point)| (kept[&joint] as u16, point))),
        points: points.iter().map(|p| (*p).into()).collect(),
        bones,
        triangles,
        joints,
        weights,
        reach,
        backstop,
        gap,
        threads,
        folds,
        limbs,
        yields: !head.pushes.is_empty(),
        ties,
    })
}

/// The lengths of the flat pattern, when that pattern is true to size. A cage that was drawn around a finished fit has a flat
/// side of its own that says nothing about the cloth, and then the fit itself is the measure.
fn lengths(edges: &[[u32; 2]], points: &[Vec3], flat: &[[f32; 2]]) -> Vec<f32> {
    let fitted: Vec<f32> = edges.iter().map(|[a, b]| points[*a as usize].distance(points[*b as usize])).collect();
    let sewn = |([a, b], fitted): (&[u32; 2], &f32)| {
        let long = Vec2::from(flat[*a as usize]).distance(flat[*b as usize].into()) * axes::UNIT;
        if long.is_finite() { long } else { *fitted }
    };
    let sewn: Vec<f32> = edges.iter().zip(&fitted).map(sewn).collect();
    let off = sewn.iter().zip(&fitted).filter(|(sewn, fitted)| (*sewn / fitted.max(1e-6) - 1.0).abs() > 0.1).count();
    if off * 20 < edges.len() { sewn } else { fitted }
}

/// Every edge once, and for two triangles that share one the corners on both sides of it.
fn edges(triangles: &[[u32; 3]]) -> (Vec<[u32; 2]>, Vec<[u32; 2]>) {
    let mut seen: HashMap<[u32; 2], u32> = HashMap::new();
    let (mut edges, mut over) = (vec![], vec![]);
    for t in triangles {
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let edge = [a.min(b), a.max(b)];
            match seen.insert(edge, c) {
                Some(other) => over.push([other.min(c), other.max(c)]),
                None => edges.push(edge),
            }
        }
    }
    (edges, over)
}

fn neighbours(count: usize, threads: &[Link]) -> Vec<Vec<(u32, f32)>> {
    let mut near = vec![vec![]; count];
    for Link { ends: [a, b], length } in threads {
        near[*a as usize].push((*b, *length));
        near[*b as usize].push((*a, *length));
    }
    near
}

#[derive(PartialEq)]
struct Step(f32, u32);
impl Eq for Step {}
impl PartialOrd for Step {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Step {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0).then(other.1.cmp(&self.1))
    }
}

/// The shortest way along the cloth from any of `starts`: how far, and from which one.
fn along(near: &[Vec<(u32, f32)>], starts: impl Iterator<Item = u32>, most: f32) -> Vec<(f32, u32)> {
    let mut best = vec![(f32::INFINITY, u32::MAX); near.len()];
    let mut open: BinaryHeap<Step> = starts
        .map(|i| {
            best[i as usize] = (0.0, i);
            Step(0.0, i)
        })
        .collect();
    while let Some(Step(far, i)) = open.pop() {
        if far > best[i as usize].0 || far > most {
            continue;
        }
        for (next, long) in &near[i as usize] {
            if far + long < best[*next as usize].0 {
                best[*next as usize] = (far + long, best[i as usize].1);
                open.push(Step(far + long, *next));
            }
        }
    }
    best
}

fn tethers(count: usize, threads: &[Link], reach: &[f32]) -> Vec<Link> {
    let fixed = (0..count as u32).filter(|i| reach[*i as usize] == 0.0);
    let best = along(&neighbours(count, threads), fixed, f32::INFINITY);
    let one = |(i, (far, from)): (usize, &(f32, u32))| (*far > 0.0 && far.is_finite()).then_some(Link { ends: [i as u32, *from], length: *far });
    best.iter().enumerate().filter_map(one).collect()
}

/// Points that lie on each other but are far apart along the cloth, such as both halves of an open front.
fn layers(points: &[Vec3], threads: &[Link], reach: &[f32]) -> Vec<Link> {
    let near = neighbours(points.len(), threads);
    (0..points.len())
        .flat_map(|i| {
            let way = along(&near, std::iter::once(i as u32), 6.0 * LAYER);
            let on = |k: &usize| reach[i] + reach[*k] > 0.0 && points[i].distance(points[*k]) < LAYER && way[*k].0 > 6.0 * LAYER;
            (i + 1..points.len()).filter(on).map(|k| Link { ends: [i as u32, k as u32], length: points[i].distance(points[k]) }).collect::<Vec<_>>()
        })
        .collect()
}

/// Give each drawn point the triangle of the cage that Unreal gave it. `place` brings a point of each pattern to the cage. A small part takes one tie as a whole.
fn ties(file: &Blobs, place: &[Vec<u32>], cage: &[Vec3], reach: &[f32]) -> Result<Vec<Tie>> {
    ensure!(file.has("proxy_points"), "the outfit does not say how the drawn cloth follows its cage. Export it again");
    let at: Vec<Vec3> = file.get::<[f32; 3]>("points")?.iter().map(|p| axes::point(*p)).collect();
    let on: &[[u32; 4]] = file.get("proxy_points")?;
    let shares: &[f32] = file.get("proxy_shares")?;
    ensure!(on.len() == at.len(), "a drawn point follows more than one triangle, which nobody needed yet");
    let part = parts(&at, file.get("indices")?);
    let mut boxes: HashMap<u32, (Vec3, Vec3)> = HashMap::new();
    for (p, part) in at.iter().zip(&part) {
        let b = boxes.entry(*part).or_insert((*p, *p));
        *b = (b.0.min(*p), b.1.max(*p));
    }
    Ok((0..at.len())
        .map(|i| {
            let pattern = &place[on[i][3] as usize];
            if pattern.is_empty() || shares[i] == 0.0 {
                return Tie::default();
            }
            let points = [0, 1, 2].map(|k| pattern[on[i][k] as usize]);
            let (low, high) = boxes[&part[i]];
            let p = if low.distance(high) < HARD { (low + high) / 2.0 } else { at[i] };
            let [a, b, c] = points.map(|k| cage[k as usize]);
            let share = on_triangle(p, a, b, c).1.to_array().map(|s| (s * 255.0).round() as u8);
            if points.iter().all(|k| reach[*k as usize] == 0.0) {
                return Tie::default();
            }
            let most = (0..3).max_by_key(|k| share[*k]).expect("three corners");
            let mut out = [share[0], share[1], share[2], 0];
            if file.has("coat") {
                out[3] = ((1.0 - shares[i]) * 255.0).round() as u8;
            }
            out[most] = (255 - share.iter().enumerate().filter(|(k, _)| *k != most).map(|(_, s)| u32::from(*s)).sum::<u32>()) as u8;
            Tie { points: points.map(|k| k as u16), shares: out }
        })
        .collect())
}

/// The connected part each point belongs to. A seam in the texture does not divide it.
pub(crate) fn parts(points: &[Vec3], indices: &[u32]) -> Vec<u32> {
    let mut seen: HashMap<[i32; 3], u32> = HashMap::new();
    let mut up: Vec<u32> = points.iter().enumerate().map(|(i, p)| *seen.entry((*p * 1e5).round().as_ivec3().to_array()).or_insert(i as u32)).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for t in indices.as_chunks::<3>().0 {
        for k in [1, 2] {
            let (a, b) = (root(&mut up, t[0]), root(&mut up, t[k]));
            up[a.max(b) as usize] = a.min(b);
        }
    }
    (0..points.len() as u32).map(|i| root(&mut up, i)).collect()
}
