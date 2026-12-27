//! A person walking as she did in Unreal, for the tests of what hangs on her.
#![allow(dead_code)]

use std::{env, path::PathBuf};

use glam::{Affine3A, Mat3, Quat, Vec3};
use heaven_asset::{blob::Blobs, raw};
use heaven_bake::cloth::Body;
use rayon::prelude::*;
use serde::Deserialize;

pub fn cache() -> PathBuf {
    env::var_os("HEAVEN_TEST_EXPORTS").map(PathBuf::from).unwrap_or_default()
}

/// Raw exports. `HEAVEN_RAW` names another folder.
pub fn raw_folder() -> PathBuf {
    env::var("HEAVEN_RAW").map_or_else(|_| cache().join("raw"), PathBuf::from)
}

#[derive(Deserialize)]
struct Head {
    fps: f32,
    frames: usize,
    rest: f32,
    bones: Vec<String>,
}

/// A recorded stretch of a scene. `tests/from_unreal.py` writes it.
pub struct Motion {
    pub fps: f32,
    pub frames: usize,
    /// She stands still this long before she moves, in seconds.
    pub rest: f32,
    bones: Vec<String>,
    /// All bones of picture 0 first, each to the world, in metres.
    places: Vec<Affine3A>,
    /// Where Chaos put the points of the first cage.
    pub chaos: Vec<Vec<Vec3>>,
}

fn metres(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], -p[1], p[2]) * 0.01
}

fn place(row: &[f32]) -> Affine3A {
    // The other hand turns the other way around X and Z.
    let turn = Quat::from_xyzw(-row[3], row[4], -row[5], row[6]).normalize();
    Affine3A::from_scale_rotation_translation(Vec3::new(row[7], row[8], row[9]), turn, metres([row[0], row[1], row[2]]))
}

impl Motion {
    pub fn path(name: &str) -> PathBuf {
        cache().join(format!("motion/{name}.heav"))
    }

    pub fn open(name: &str) -> Self {
        let path = Self::path(name);
        let file = Blobs::open(&path).expect("record it with tests/from_unreal.py");
        let head: Head = file.header().unwrap();
        let rows: &[[f32; 10]] = file.get("bones").unwrap();
        let root: &[[f32; 10]] = file.get("root").unwrap();
        let each = head.bones.len();
        let places = rows.iter().enumerate().map(|(i, r)| place(&root[i / each]) * place(r)).collect();
        let cloth: &[[f32; 3]] = file.get("cloth").unwrap();
        let points = cloth.len() / head.frames;
        // Two pieces of cloth lie on the same cage in both outfits, and Chaos moves it once for each.
        let chaos = (0..head.frames)
            .map(|f| cloth[f * points..f * points + points / 2].iter().map(|p| place(&root[f]).transform_point3(metres(*p))).collect())
            .collect();
        Self { fps: head.fps, frames: head.frames, rest: head.rest, bones: head.bones, places, chaos }
    }

    pub fn seconds(&self) -> f32 {
        (self.frames - 1) as f32 / self.fps
    }

    /// The matrices for some bones at a second: from the bind pose to the world.
    pub fn joints(&self, wearer: &Wearer, second: f32) -> Vec<Affine3A> {
        let at = (second * self.fps).clamp(0.0, (self.frames - 1) as f32);
        let (low, share) = (at as usize, at.fract());
        let high = (low + 1).min(self.frames - 1);
        let each = self.bones.len();
        wearer
            .order
            .iter()
            .zip(&wearer.back)
            .map(|(i, back)| {
                let (a, b) = (self.places[low * each + i], self.places[high * each + i]);
                let (sa, ra, ta) = a.to_scale_rotation_translation();
                let (sb, rb, tb) = b.to_scale_rotation_translation();
                Affine3A::from_scale_rotation_translation(sa.lerp(sb, share), ra.slerp(rb, share), ta.lerp(tb, share)) * *back
            })
            .collect()
    }
}

/// Which bones of a [`Motion`] some pack asks for, and the way back from their bind pose.
pub struct Wearer {
    order: Vec<usize>,
    back: Vec<Affine3A>,
}

impl Wearer {
    /// `skeleton` are the bones of a raw file, which hold the bind pose.
    pub fn new(motion: &Motion, skeleton: &[raw::Bone], wanted: &[String]) -> Self {
        let mut world: Vec<Affine3A> = vec![];
        for bone in skeleton {
            let own = &bone.rest;
            let row = [own.at[0], own.at[1], own.at[2], own.turn[0], own.turn[1], own.turn[2], own.turn[3], own.scale[0], own.scale[1], own.scale[2]];
            let above = usize::try_from(bone.parent).map_or(Affine3A::IDENTITY, |p| world[p]);
            world.push(above * place(&row));
        }
        let (order, back) = wanted
            .iter()
            .map(|name| {
                // The recording has no joints of the face. They go with the head.
                let name = if name.starts_with("FACIAL") { "head" } else { name };
                let bind = skeleton.iter().position(|b| b.name.eq_ignore_ascii_case(name)).unwrap();
                (motion.bones.iter().position(|b| b.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("the motion has no {name}")), world[bind].inverse())
            })
            .unzip();
        Self { order, back }
    }
}

/// The part of the skin that something can touch, moving with the bones.
pub struct Skin {
    points: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    bones: Vec<([u16; 8], [f32; 8])>,
    pub wearer: Wearer,
    names: Vec<String>,
}

impl Skin {
    pub fn open(motion: &Motion, name: &str, keep: impl Fn(Vec3) -> bool) -> Self {
        let path = raw_folder().join(format!("Game/Cast/Bodies/SK_{name}.heav"));
        let head: raw::Skin = Blobs::open(&path).unwrap().header().unwrap();
        Self::of(motion, Body::open(&path).unwrap(), &head.bones, keep)
    }

    pub fn of(motion: &Motion, mut body: Body, skeleton: &[raw::Bone], keep: impl Fn(Vec3) -> bool) -> Self {
        body.triangles.retain(|t| t.iter().all(|i| keep(body.points[*i as usize])));
        Self {
            wearer: Wearer::new(motion, skeleton, &body.bones),
            bones: body.joints.into_iter().zip(body.weights).collect(),
            triangles: body.triangles,
            points: body.points,
            names: body.bones,
        }
    }

    pub fn bone(&self, name: &str) -> usize {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name)).unwrap()
    }

    /// Every point as it was modelled.
    pub fn modelled(&self) -> &[Vec3] {
        &self.points
    }

    pub fn posed(&self, joints: &[Affine3A]) -> Vec<Vec3> {
        skinned(&self.points, &self.bones, joints)
    }

    /// How deep each point is inside the skin, in metres, looking at skin within 8 cm. 0 when it is outside.
    pub fn deep(&self, posed: &[Vec3], points: &[Vec3]) -> Vec<f32> {
        self.clear(posed, points).into_iter().map(|it| (-it).max(0.0)).collect()
    }

    /// How far each point is outside the skin, in metres, and 8 cm for whatever is further away. Below zero is inside.
    pub fn clear(&self, posed: &[Vec3], points: &[Vec3]) -> Vec<f32> {
        let cell = |p: Vec3| (p / 0.04).floor().as_ivec3();
        // Only the boxes that some point looks into.
        let around = |at: glam::IVec3| (0..125).map(move |k| at + glam::IVec3::new(k % 5 - 2, k / 5 % 5 - 2, k / 25 - 2));
        let mut grid: std::collections::HashMap<glam::IVec3, Vec<u32>> = points.iter().flat_map(|p| around(cell(*p))).map(|at| (at, vec![])).collect();
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.map(|k| posed[k as usize]);
            let (low, high) = (cell(a.min(b).min(c)), cell(a.max(b).max(c)));
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    for z in low.z..=high.z {
                        if let Some(inside) = grid.get_mut(&glam::IVec3::new(x, y, z)) {
                            inside.push(i as u32);
                        }
                    }
                }
            }
        }
        points
            .par_iter()
            .map(|p| {
                let (mut best, mut facing) = (0.08f32.powi(2), 1.0f32);
                let at = cell(*p);
                for x in -2..=2 {
                    for y in -2..=2 {
                        for z in -2..=2 {
                            for t in grid.get(&(at + glam::IVec3::new(x, y, z))).into_iter().flatten() {
                                let [a, b, c] = self.triangles[*t as usize].map(|k| posed[k as usize]);
                                let away = *p - closest(*p, a, b, c);
                                let far = away.length_squared();
                                let looks = away.dot((b - a).cross(c - a).normalize_or_zero());
                                if far < best - 1e-12 || (far < best + 1e-12 && looks.abs() > facing.abs()) {
                                    (best, facing) = (far, looks);
                                }
                            }
                        }
                    }
                }
                if facing < 0.0 { -best.sqrt() } else { best.sqrt() }
            })
            .collect()
    }
}

pub fn skinned(points: &[Vec3], bones: &[([u16; 8], [f32; 8])], joints: &[Affine3A]) -> Vec<Vec3> {
    let one = |(p, (j, w)): (&Vec3, &([u16; 8], [f32; 8]))| {
        j.iter().zip(w).filter(|(_, w)| **w > 0.0).map(|(j, w)| joints[*j as usize].transform_point3(*p) * *w).sum()
    };
    points.par_iter().zip(bones).map(one).collect()
}

fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac) = (b - a, c - a);
    let n = ab.cross(ac);
    let size = n.length_squared();
    let (v, w) = ((p - a).cross(ac).dot(n) / size, ab.cross(p - a).dot(n) / size);
    if size > 0.0 && v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
        return a + ab * v + ac * w;
    }
    let edge = |a: Vec3, b: Vec3| a.lerp(b, ((p - a).dot(b - a) / (b - a).length_squared().max(1e-18)).clamp(0.0, 1.0));
    [edge(a, b), edge(b, c), edge(c, a)].into_iter().min_by(|x, y| x.distance_squared(p).total_cmp(&y.distance_squared(p))).unwrap()
}

/// A picture of triangles from the side `look`, to check by eye. Greys only, with one light over the left shoulder.
pub struct Sheet {
    pub wide: usize,
    pub high: usize,
    pub pixels: Vec<[u8; 3]>,
    far: Vec<f32>,
}

/// Where a picture looks: its middle, the way in, and how many metres high it is.
#[derive(Clone, Copy)]
pub struct View {
    pub middle: Vec3,
    pub into: Vec3,
    pub tall: f32,
}

impl Sheet {
    pub fn new(wide: usize, high: usize) -> Self {
        Self { wide, high, pixels: vec![[236, 236, 240]; wide * high], far: vec![f32::INFINITY; wide * high] }
    }

    fn eye(view: &View) -> Mat3 {
        let into = view.into.normalize();
        let right = into.cross(Vec3::Z).normalize();
        Mat3::from_cols(right, right.cross(into), into).transpose()
    }

    /// `at` is the left upper corner of a tile of `size` by `size` pixels.
    pub fn draw(&mut self, at: [usize; 2], size: [usize; 2], view: &View, points: &[Vec3], triangles: &[[u32; 3]], colour: Vec3) {
        let eye = Self::eye(view);
        let scale = size[1] as f32 / view.tall;
        let middle = Vec3::new(size[0] as f32 / 2.0, size[1] as f32 / 2.0, 0.0);
        let light = Vec3::new(-0.5, 0.6, -0.65).normalize();
        for t in triangles {
            let [a, b, c] = t.map(|i| (eye * (points[i as usize] - view.middle)) * Vec3::new(scale, -scale, 1.0) + middle);
            let [wa, wb, wc] = t.map(|i| eye * (points[i as usize] - view.middle));
            let mut normal = (wb - wa).cross(wc - wa).normalize_or_zero();
            let behind = normal.z > 0.0;
            if behind {
                normal = -normal;
            }
            let shade = (0.25 + 0.75 * normal.dot(light).max(0.0)) * if behind { 0.6 } else { 1.0 };
            let area = (b - a).truncate().perp_dot((c - a).truncate());
            if area.abs() < 1e-9 {
                continue;
            }
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            for y in low.y.max(0.0) as usize..=(high.y.max(-1.0).min(size[1] as f32 - 1.0)).max(0.0) as usize {
                for x in low.x.max(0.0) as usize..=(high.x.max(-1.0).min(size[0] as f32 - 1.0)).max(0.0) as usize {
                    let p = glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let u = (b.truncate() - p).perp_dot(c.truncate() - p) / area;
                    let v = (c.truncate() - p).perp_dot(a.truncate() - p) / area;
                    if u < 0.0 || v < 0.0 || u + v > 1.0 {
                        continue;
                    }
                    let far = a.z * u + b.z * v + c.z * (1.0 - u - v);
                    self.dot([at[0] + x, at[1] + y], far, colour * shade);
                }
            }
        }
    }

    /// Strands as thin lines.
    pub fn line(&mut self, at: [usize; 2], size: [usize; 2], view: &View, points: &[Vec3], colour: Vec3) {
        let eye = Self::eye(view);
        let scale = size[1] as f32 / view.tall;
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]].map(|p| eye * (p - view.middle));
            let way = (b - a).normalize_or_zero();
            // Hair shines where it lies across the light.
            let shine = (1.0 - way.dot(Vec3::new(-0.5, 0.6, -0.65).normalize()).powi(2)).max(0.0).sqrt();
            let count = ((b - a).truncate().length() * scale).ceil().max(1.0) as usize;
            for i in 0..count {
                let p = a.lerp(b, i as f32 / count as f32);
                let (x, y) = (p.x * scale + size[0] as f32 / 2.0, -p.y * scale + size[1] as f32 / 2.0);
                if x >= 0.0 && y >= 0.0 && x < size[0] as f32 && y < size[1] as f32 {
                    self.dot([at[0] + x as usize, at[1] + y as usize], p.z, colour * (0.3 + 0.7 * shine.powi(4)));
                }
            }
        }
    }

    fn dot(&mut self, [x, y]: [usize; 2], far: f32, colour: Vec3) {
        let i = y * self.wide + x;
        if x < self.wide && y < self.high && far < self.far[i] {
            self.far[i] = far;
            self.pixels[i] = (colour * 255.0).to_array().map(|v| v.clamp(0.0, 255.0) as u8);
        }
    }

    pub fn save(&self, name: &str) {
        let folder = env::var("HEAVEN_SHEETS").map_or_else(|_| env::temp_dir(), PathBuf::from);
        let mut data = format!("P6 {} {} 255\n", self.wide, self.high).into_bytes();
        data.extend(self.pixels.iter().flatten());
        std::fs::write(folder.join(format!("{name}.ppm")), data).unwrap();
    }
}
