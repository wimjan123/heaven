//! What is solid around everything that moves, in cells of half a metre. Large ground has many triangles, and a small thing needs a few.

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};

use crate::{
    hull::vector,
    solid::{Solids, Triangle},
};
use glam::{IVec3, Vec3};
use rapier3d::prelude::{ColliderBuilder, ColliderSet, SharedShape, TriMeshFlags};

const SIZE: f32 = 0.5;
/// Cells reach this far into each other, so nothing trips over the edge of one.
const OVER: f32 = 0.03;
/// Smaller than this it holds nothing up, in square metres.
const LEAST: f32 = 1e-8;

/// Cells that were cut before, for the next one who needs the same.
pub(crate) type Cut = Arc<Mutex<BTreeMap<[i32; 3], Option<SharedShape>>>>;

/// How well everything solid holds on to what slides over it.
const GRIP: f32 = 0.6;

pub(crate) struct Cells {
    known: HashSet<[i32; 3]>,
    cut: Cut,
}

/// The part of a triangle in a box, as triangles.
fn clip(triangle: Triangle, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
    let mut from: Vec<Vec3> = triangle.to_vec();
    for axis in 0..3 {
        for (edge, sign) in [(low[axis], 1.0), (high[axis], -1.0)] {
            let mut kept = Vec::with_capacity(from.len() + 1);
            for (index, a) in from.iter().enumerate() {
                let b = from[(index + 1) % from.len()];
                let (over, under) = (sign * (a[axis] - edge), sign * (b[axis] - edge));
                if over >= 0.0 {
                    kept.push(*a);
                }
                if (over >= 0.0) != (under >= 0.0) {
                    kept.push(a.lerp(b, over / (over - under)));
                }
            }
            from = kept;
            if from.len() < 3 {
                return;
            }
        }
    }
    for index in 1..from.len() - 1 {
        let made = [from[0], from[index], from[index + 1]];
        if (made[1] - made[0]).cross(made[2] - made[0]).length() > 2.0 * LEAST {
            each(made);
        }
    }
}

/// The triangles of one cell as a shape. None when nothing is in it.
fn shape(own: &[Triangle]) -> Option<SharedShape> {
    if own.is_empty() {
        return None;
    }
    let points: Vec<_> = own.iter().flatten().map(|it| vector(*it)).collect();
    let corners: Vec<[u32; 3]> = (0..own.len() as u32).map(|it| [3 * it, 3 * it + 1, 3 * it + 2]).collect();
    // Floors have two sides here, because nobody knows which side of a sheet is its front.
    SharedShape::trimesh_with_flags(points, corners, TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED).ok()
}

impl Cells {
    /// Shared by everybody who has the same `cut`.
    pub fn of(cut: Cut) -> Self {
        Self { known: HashSet::new(), cut }
    }

    /// Everything solid that this box may touch is there after this.
    pub fn want(&mut self, solids: &Solids, low: Vec3, high: Vec3, colliders: &mut ColliderSet) {
        let (first, last) = ((low / SIZE).floor().as_ivec3(), (high / SIZE).floor().as_ivec3());
        for x in first.x..=last.x {
            for y in first.y..=last.y {
                for z in first.z..=last.z {
                    let at = IVec3::new(x, y, z);
                    if !self.known.insert(at.to_array()) {
                        continue;
                    }
                    let known = self.cut.lock().unwrap_or_else(|it| it.into_inner()).get(&at.to_array()).cloned();
                    let made = known.unwrap_or_else(|| {
                        let low = at.as_vec3() * SIZE - OVER;
                        let high = low + SIZE + 2.0 * OVER;
                        let mut own = Vec::new();
                        solids.triangles(low, high, |it| clip(it, low, high, |it| own.push(it)));
                        let made = shape(&own);
                        self.cut.lock().unwrap_or_else(|it| it.into_inner()).insert(at.to_array(), made.clone());
                        made
                    });
                    if let Some(it) = made {
                        colliders.insert(ColliderBuilder::new(it).friction(GRIP).restitution(0.0));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_floor_in_cells_is_as_large_as_the_floor() {
        let floor = [Vec3::new(-3.0, -2.0, 0.1), Vec3::new(4.0, -2.0, 0.1), Vec3::new(0.0, 3.0, 0.4)];
        let size = |it: &Triangle| (it[1] - it[0]).cross(it[2] - it[0]).length() / 2.0;
        let mut sum = 0.0;
        for x in -8..9 {
            for y in -8..9 {
                let low = Vec3::new(x as f32, y as f32, 0.0) * SIZE;
                clip(floor, low, low + SIZE, |it| sum += size(&it));
            }
        }
        assert!((sum - size(&floor)).abs() < 1e-3 * sum, "{sum}");
    }
}
