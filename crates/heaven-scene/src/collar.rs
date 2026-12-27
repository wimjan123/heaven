//! What stands around the head of whoever wears it: a collar, a hood, the flap at the chin. Nobody sees those of the one he looks
//! through, any more than her head.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use glam::{Affine3A, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};

/// The share of the way from her head to her shoulders that such a piece fills.
const REACH: f32 = 0.8;
/// Metres from her head towards the flap at her chin, and from her neck towards the hood on her back.
const CHIN: f32 = 0.06;
const HOOD: f32 = 0.155;
/// A piece that comes at most this much further out belongs to it as a whole. The collars of a winter jacket come 1.13 out, and its pockets 1.5.
const HEM: f32 = 1.3;

/// Where it stands on somebody at rest.
pub(crate) struct Collar {
    from: Vec3,
    to: Vec3,
    far: f32,
    /// What ends below this has no collar around the eyes. A shirt stays whole, or one would look into an empty coat.
    high: f32,
}

impl Collar {
    pub fn of(rest: &BTreeMap<String, Affine3A>) -> Option<Self> {
        let at = |name| rest.get(name).map(|it| Vec3::from(it.translation));
        let (head, shoulder) = (at("head")?, at("upperarm_l")?);
        Some(Self {
            from: head + heaven_anim::AHEAD * CHIN,
            to: at("neck_01")? - heaven_anim::AHEAD * HOOD,
            far: head.distance(shoulder) * REACH,
            high: at("neck_02")?.z,
        })
    }

    fn beside(&self, at: Vec3) -> f32 {
        let along = self.to - self.from;
        at.distance(self.from + along * ((at - self.from).dot(along) / along.length_squared()).clamp(0.0, 1.0))
    }

    /// The same garment with the triangles of its collar behind the others of each part. None for one without a collar.
    ///
    /// A collar and a hood are pieces of their own in a garment. A piece that goes around her shoulders as well stays whole, because a
    /// hole in that would show an empty coat. Of what is narrow and runs on, such as a zip, only the end goes.
    pub fn apart(&self, garment: &Blobs) -> Result<Option<Blobs>> {
        let mut about: pack::Mesh = garment.header()?;
        if about.max[2] < self.high {
            return Ok(None);
        }
        let points = garment.get::<[f32; 3]>("points")?;
        let mut indices = garment.get::<u32>("indices")?.to_vec();
        for part in &mut about.parts {
            let triangles = &mut indices[part.first as usize..(part.first + part.count) as usize];
            part.around = self.last(points, triangles);
        }
        if about.parts.iter().all(|it| it.around == 0) {
            return Ok(None);
        }
        let mut out = Writer::default();
        for (name, it) in garment.names().filter(|(name, _)| *name != "indices") {
            out.copy(name, &it.kind, garment.bytes(name)?);
        }
        out.put("indices", "u32", &indices);
        out.memory("mesh", &about).map(Some)
    }

    /// Moves what goes to the end, and says how many indices that are.
    fn last(&self, points: &[[f32; 3]], indices: &mut [u32]) -> u32 {
        let at = |k: u32| Vec3::from(points[k as usize]);
        // Points that were split for a picture are one again.
        let mut spots = HashMap::new();
        let whole: Vec<usize> = indices
            .iter()
            .map(|k| {
                let next = spots.len();
                *spots.entry((at(*k) * 1e5).round().as_ivec3()).or_insert(next)
            })
            .collect();
        let mut over: Vec<usize> = (0..spots.len()).collect();
        fn top(over: &mut [usize], mut k: usize) -> usize {
            while over[k] != k {
                over[k] = over[over[k]];
                k = over[k];
            }
            k
        }
        for t in whole.as_chunks::<3>().0 {
            let first = top(&mut over, t[0]);
            for k in &t[1..] {
                let other = top(&mut over, *k);
                over[other] = first;
            }
        }
        // How far each piece goes from the collar, and how wide it is from her left to her right.
        let mut pieces: HashMap<usize, (f32, f32, f32)> = HashMap::new();
        let piece: Vec<usize> = whole.iter().map(|k| top(&mut over, *k)).collect();
        for (k, piece) in indices.iter().zip(&piece) {
            let at = at(*k);
            let it = pieces.entry(*piece).or_insert((0.0, f32::INFINITY, f32::NEG_INFINITY));
            *it = (it.0.max(self.beside(at)), it.1.min(at.x), it.2.max(at.x));
        }
        let (mut stays, mut goes) = (Vec::with_capacity(indices.len()), Vec::new());
        for (t, piece) in indices.as_chunks::<3>().0.iter().zip(piece.iter().step_by(3)) {
            let (furthest, left, right) = pieces[piece];
            let ends = || right - left < self.far && self.beside(t.iter().map(|k| at(*k)).sum::<Vec3>() / 3.0) < self.far;
            if furthest < self.far * HEM || ends() { goes.extend(t) } else { stays.extend(t) }
        }
        let count = goes.len() as u32;
        stays.append(&mut goes);
        indices.copy_from_slice(&stays);
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tube around the Z axis, wide and high as asked.
    fn tube(points: &mut Vec<[f32; 3]>, indices: &mut Vec<u32>, middle: Vec3, wide: f32, high: f32) {
        let first = points.len() as u32;
        for k in 0..16u32 {
            let way = std::f32::consts::TAU * k as f32 / 16.0;
            points.extend([0.0, high].map(|up| (middle + Vec3::new(way.cos() * wide, way.sin() * wide, up)).to_array()));
            let [a, b, c, d] = [2 * k, 2 * k + 1, (2 * k + 2) % 32, (2 * k + 3) % 32].map(|it| first + it);
            indices.extend([a, b, c, c, b, d]);
        }
    }

    fn garment(tubes: &[(Vec3, f32, f32)]) -> Blobs {
        let (mut points, mut indices) = (Vec::new(), Vec::new());
        tubes.iter().for_each(|(middle, wide, high)| tube(&mut points, &mut indices, *middle, *wide, *high));
        let high = points.iter().map(|it| it[2]).fold(0.0, f32::max);
        let part = pack::MeshPart { count: indices.len() as u32, ..Default::default() };
        let mut out = Writer::default();
        out.put("points", "f32x3", &points).put("indices", "u32", &indices);
        out.memory("mesh", &pack::Mesh { parts: vec![part], max: [1.0, 1.0, high], ..Default::default() }).unwrap()
    }

    fn collar() -> Collar {
        let bones = [("head", [0.0, 0.0, 1.52]), ("neck_02", [0.0, 0.0, 1.47]), ("neck_01", [0.0, 0.0, 1.42]), ("upperarm_l", [0.17, 0.0, 1.38])];
        Collar::of(&bones.map(|(name, at)| (name.to_owned(), Affine3A::from_translation(at.into()))).into()).unwrap()
    }

    #[test]
    fn a_collar_comes_last_and_the_coat_under_it_stays_whole() {
        let coat = (Vec3::Z * 0.9, 0.25, 0.5);
        let out = collar().apart(&garment(&[(Vec3::Z * 1.38, 0.12, 0.12), coat])).unwrap().expect("a coat with a collar");
        let about: pack::Mesh = out.header().unwrap();
        assert_eq!((about.parts[0].count, about.parts[0].around), (192, 96));
        let (points, indices) = (out.get::<[f32; 3]>("points").unwrap(), out.get::<u32>("indices").unwrap());
        assert!(indices[..96].iter().all(|k| points[*k as usize][2] < 1.41), "a piece of the coat went along");
        assert!(indices[96..].iter().all(|k| points[*k as usize][2] > 1.37), "a piece of the collar stayed");
    }

    #[test]
    fn a_zip_only_loses_its_end() {
        let zips: Vec<_> = (0..10).map(|k| (Vec3::new(0.0, 0.0, 0.9) + heaven_anim::AHEAD * 0.12 + Vec3::Z * 0.06 * k as f32, 0.01, 0.06)).collect();
        let out = collar().apart(&garment(&zips)).unwrap().expect("a zip up to her chin");
        let about: pack::Mesh = out.header().unwrap();
        let (points, indices) = (out.get::<[f32; 3]>("points").unwrap(), out.get::<u32>("indices").unwrap());
        let from = (about.parts[0].count - about.parts[0].around) as usize;
        assert!(from > 0 && from < indices.len(), "{from} of {}", indices.len());
        let top = |k: &[u32]| k.iter().map(|k| points[*k as usize][2]).fold(0.0, f32::max);
        assert!(top(&indices[..from]) < 1.45 && top(&indices[from..]) > 1.49);
    }

    #[test]
    fn a_shirt_that_ends_at_her_neck_is_left_alone() {
        assert!(collar().apart(&garment(&[(Vec3::Z * 1.35, 0.1, 0.1)])).unwrap().is_none());
    }
}
