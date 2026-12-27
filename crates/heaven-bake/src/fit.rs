//! Hair that was grown on another head. Every MetaHuman has the same picture for its skin, so a spot on one head is known on
//! every other, and a strand goes along with the skin that it grows out of.

use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result};
use glam::{IVec2, Mat3, Vec2, Vec3};
use heaven_asset::{blob::Blobs, raw};

use crate::{
    axes,
    cloth::{corners, on_triangle},
};

/// Boxes to find a triangle in: in metres on a head, and as a share of its picture.
const BOX: f32 = 0.006;
const TILE: f32 = 1.0 / 128.0;
/// No hair grows further than this from its skin, in boxes.
const FAR: i32 = 4;

/// The skin of a head without its eyes and teeth, with where it lies in its picture.
struct Skin(Vec<([Vec3; 3], [Vec2; 3])>);

impl Skin {
    fn open(path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        let about: raw::Skin = file.header()?;
        let points: Vec<Vec3> = file.get::<[f32; 3]>("points")?.iter().map(|it| axes::point(*it)).collect();
        let uv: &[[f32; 2]] = file.get("uv0")?;
        let head = about.sections.iter().find(|it| it.slot.contains("head")).with_context(|| format!("{} has no head", about.source))?;
        let range = head.first as usize / 3..(head.first + head.count) as usize / 3;
        Ok(Self(corners(&file, "indices")?[range].iter().map(|t| (t.map(|k| points[k as usize]), t.map(|k| Vec2::from(uv[k as usize])))).collect()))
    }

    /// Along the picture, and out of the skin.
    fn frame(&self, triangle: usize) -> Mat3 {
        let ([a, b, c], [ua, ub, uc]) = self.0[triangle];
        let (p, q, up, uq) = (b - a, c - a, ub - ua, uc - ua);
        let out = p.cross(q).normalize_or(Vec3::Z);
        let across = (p * uq.y - q * up.y) * up.perp_dot(uq).signum();
        let across = (across - out * across.dot(out)).normalize_or(out.any_orthonormal_vector());
        Mat3::from_cols(across, out.cross(across), out)
    }
}

pub struct Fit {
    from: Skin,
    to: Skin,
    near: HashMap<glam::IVec3, Vec<u32>>,
    tiles: HashMap<IVec2, Vec<u32>>,
}

impl Fit {
    /// From the head it was grown on to somebody else's.
    pub fn new(from: &Path, to: &Path) -> Result<Self> {
        let (from, to) = (Skin::open(from)?, Skin::open(to)?);
        let mut near: HashMap<_, Vec<u32>> = HashMap::new();
        for (index, (at, _)) in from.0.iter().enumerate() {
            let [low, high] = [at[0].min(at[1]).min(at[2]), at[0].max(at[1]).max(at[2])].map(|it| (it / BOX).floor().as_ivec3());
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    for z in low.z..=high.z {
                        near.entry(glam::IVec3::new(x, y, z)).or_default().push(index as u32);
                    }
                }
            }
        }
        let mut tiles: HashMap<_, Vec<u32>> = HashMap::new();
        for (index, (_, uv)) in to.0.iter().enumerate() {
            let [low, high] = [uv[0].min(uv[1]).min(uv[2]), uv[0].max(uv[1]).max(uv[2])].map(|it| (it / TILE).floor().as_ivec2());
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    tiles.entry(IVec2::new(x, y)).or_default().push(index as u32);
                }
            }
        }
        Ok(Self { from, to, near, tiles })
    }

    /// Puts the points of a strand, the root first, on the other head. False when its root is on no skin.
    pub fn strand(&self, points: &mut [Vec3]) -> bool {
        let root = points[0];
        let Some((under, on, uv)) = self.under(root) else { return false };
        let Some((there, lands)) = self.spot(uv) else { return false };
        let turn = self.to.frame(there) * self.from.frame(under).transpose();
        points.iter_mut().for_each(|it| *it = lands + turn * (*it - on));
        true
    }

    /// The skin under a point: which triangle, where on it, and where in the picture.
    fn under(&self, at: Vec3) -> Option<(usize, Vec3, Vec2)> {
        let middle = (at / BOX).floor().as_ivec3();
        let mut best: Option<(f32, usize, Vec3, Vec3)> = None;
        for reach in 0..=FAR {
            for x in -reach..=reach {
                for y in -reach..=reach {
                    for z in -reach..=reach {
                        if x.abs().max(y.abs()).max(z.abs()) < reach {
                            continue;
                        }
                        for index in self.near.get(&(middle + glam::IVec3::new(x, y, z))).into_iter().flatten() {
                            let [a, b, c] = self.from.0[*index as usize].0;
                            let (on, share) = on_triangle(at, a, b, c);
                            if best.is_none_or(|it| on.distance(at) < it.0) {
                                best = Some((on.distance(at), *index as usize, on, share));
                            }
                        }
                    }
                }
            }
            if best.is_some_and(|it| it.0 < reach as f32 * BOX) {
                break;
            }
        }
        best.map(|(_, index, on, share)| {
            let uv = self.from.0[index].1;
            (index, on, uv[0] * share.x + uv[1] * share.y + uv[2] * share.z)
        })
    }

    /// Where a spot of the picture is on the other head. Beside a seam it is on the nearest triangle.
    fn spot(&self, uv: Vec2) -> Option<(usize, Vec3)> {
        let middle = (uv / TILE).floor().as_ivec2();
        let mut best: Option<(f32, usize, Vec3)> = None;
        for reach in 0..3 {
            for x in -reach..=reach {
                for y in -reach..=reach {
                    for index in self.tiles.get(&(middle + IVec2::new(x, y))).into_iter().flatten() {
                        let (at, [a, b, c]) = self.to.0[*index as usize];
                        let (on, share) = on_triangle(uv.extend(0.0), a.extend(0.0), b.extend(0.0), c.extend(0.0));
                        let far = on.truncate().distance(uv);
                        if best.is_none_or(|it| far < it.0) {
                            best = Some((far, *index as usize, at[0] * share.x + at[1] * share.y + at[2] * share.z));
                        }
                    }
                }
            }
            if best.is_some_and(|it| it.0 < 1e-5) {
                break;
            }
        }
        best.map(|it| (it.1, it.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strand_follows_a_rotated_patch_and_can_be_put_back() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("heaven-fit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder)?;
        let save = |name: &str, points: [[f32; 3]; 4]| -> Result<_> {
            let path = folder.join(name);
            let skin = raw::Skin { sections: vec![raw::Section { slot: "head".into(), count: 6, ..Default::default() }], ..Default::default() };
            heaven_asset::blob::Writer::default()
                .put("points", "f32x3", &points)
                .put("indices", "u32", &[0u32, 2, 1, 1, 2, 3])
                .put("uv0", "f32x2", &[[0.0f32, 0.0], [0.1, 0.0], [0.0, 0.1], [0.1, 0.1]])
                .save(&path, "skin", &skin)?;
            Ok(path)
        };
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, -1.0, 0.0]];
        let a = save("flat.heav", points)?;
        let b = save("turned.heav", points.map(|[x, y, _]| [0.0, y, x + 5.0]))?;
        let (there, back) = (Fit::new(&a, &b)?, Fit::new(&b, &a)?);
        std::fs::remove_dir_all(&folder)?;
        for root in [Vec3::new(0.002, 0.003, 0.0), Vec3::new(0.008, 0.006, 0.0)] {
            let original = [root, root + Vec3::X * 0.004];
            let mut strand = original;
            assert!(there.strand(&mut strand));
            assert!(strand[0].distance(Vec3::new(0.0, root.y, root.x + 0.05)) < 1e-6);
            assert!(strand[1].distance(strand[0] + Vec3::Z * 0.004) < 1e-6);
            assert!(back.strand(&mut strand));
            assert!(original.iter().zip(strand).all(|(a, b)| a.distance(b) < 1e-6));
        }
        assert!(!there.strand(&mut [Vec3::splat(1.0)]));
        Ok(())
    }

    #[test]
    #[ignore = "requires reference head exports under HEAVEN_TEST_EXPORTS"]
    fn a_strand_comes_back_from_another_head() {
        let home = crate::comparison_exports();
        let head = |name: &str| home.join(format!("raw{name}.heav"));
        let (made, hers) = (head("/MetaHumanCharacter/Optional/Grooms/GroomMesh/SKM_Groom_Head_Legacy01"), head("/Game/Reference/A/SK_Face"));
        let (there, back) = (Fit::new(&made, &hers).unwrap(), Fit::new(&hers, &made).unwrap());
        let (mut far, mut moved) = (Vec::new(), 0.0f32);
        for (corners, _) in there.from.0.iter().step_by(97) {
            let root = (corners[0] + corners[1] + corners[2]) / 3.0;
            let mut strand = [root, root + Vec3::X * 0.004];
            assert!(there.strand(&mut strand));
            moved = moved.max(strand[0].distance(root));
            assert!((strand[0].distance(strand[1]) - 0.004).abs() < 1e-5);
            assert!(back.strand(&mut strand));
            far.push(strand[0].distance(root));
        }
        far.sort_by(f32::total_cmp);
        assert!(moved > 0.03, "these heads are not at the same height, and it moved {moved}");
        assert!(far[far.len() * 95 / 100] < 0.0005, "it comes back {} m beside where it began", far[far.len() * 95 / 100]);
    }
}
