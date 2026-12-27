//! Which lamps reach which part of space, so that a pixel in a city does not ask hundreds of them.
//!
//! Three grids lie around the eye, each one four times as coarse as the one before. Every cell knows the lamps that reach into
//! it. Lamps that reach very far are asked everywhere. Nothing is left out, so light stays exactly the same.

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Vec3};
use heaven_gpu::{Buffer, Gpu, Reach};

use crate::{Lamp, LampKind};

const LEVELS: usize = 3;
/// Cells along each side. shaders/lamp.slang has the same numbers.
const SIDE: IVec3 = IVec3::new(32, 32, 16);
const CELLS: usize = (32 * 32 * 16) as usize;
/// Metres of the finest cell.
const FINEST: f32 = 4.0;
/// A lamp that reaches further is in nearly every cell anyway.
const FAR: f32 = 60.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Head {
    corners: [[i32; 3]; LEVELS],
    far: u32,
}

#[derive(Default)]
pub(crate) struct Lamps {
    buffer: Option<Buffer>,
    key: Vec<u32>,
    power: f32,
}

fn size(level: usize) -> f32 {
    FINEST * 4f32.powi(level as i32)
}

/// The cells that a ball touches, as places from `corner`.
fn touched(at: Vec3, reach: f32, corner: IVec3, size: f32, mut each: impl FnMut(usize)) {
    let low = ((at - reach) / size).floor().as_ivec3().max(corner) - corner;
    let high = ((at + reach) / size).floor().as_ivec3().min(corner + SIDE - 1) - corner;
    for z in low.z..=high.z {
        for y in low.y..=high.y {
            for x in low.x..=high.x {
                let begin = (corner + IVec3::new(x, y, z)).as_vec3() * size;
                if at.distance_squared(at.clamp(begin, begin + size)) <= reach * reach {
                    each((x + SIDE.x * (y + SIDE.y * z)) as usize);
                }
            }
        }
    }
}

fn sort(lamps: &[Lamp], corners: &[IVec3; LEVELS]) -> (Head, Vec<u32>, Vec<u32>) {
    let everywhere = |it: &Lamp| it.kind == LampKind::Sun || it.reach > FAR;
    let mut list: Vec<u32> = lamps.iter().enumerate().filter(|(_, it)| everywhere(it)).map(|(index, _)| index as u32).collect();
    let far = list.len() as u32;
    // Count first, so that every cell gets one stretch of the list.
    let mut first = vec![0u32; LEVELS * CELLS + 1];
    let near = || lamps.iter().enumerate().filter(|(_, it)| !everywhere(it));
    for level in 0..LEVELS {
        for (_, lamp) in near() {
            touched(lamp.at, lamp.reach, corners[level], size(level), |cell| first[level * CELLS + cell + 1] += 1);
        }
    }
    first[0] = far;
    for index in 1..first.len() {
        first[index] += first[index - 1];
    }
    list.resize(first[LEVELS * CELLS] as usize, 0);
    let mut next = first.clone();
    for level in 0..LEVELS {
        for (index, lamp) in near() {
            touched(lamp.at, lamp.reach, corners[level], size(level), |cell| {
                let place = &mut next[level * CELLS + cell];
                list[*place as usize] = index as u32;
                *place += 1;
            });
        }
    }
    (Head { corners: corners.map(|it| it.to_array()), far }, first, list)
}

impl Lamps {
    /// How much weight the old samples of bounced light still deserve. Compare the room as a whole,
    /// so a pilot lamp or a small ripple in the supply leaves the other lamps alone. `day` is what the sky gives here, as the power of a
    /// lamp. By day a lamp in the street changes next to nothing, and in the dark or indoors it does.
    pub fn history(&mut self, power: f32, day: f32) -> f32 {
        let before = std::mem::replace(&mut self.power, power);
        let high = before.max(power) + day;
        if high <= 0.0 {
            return 1.0;
        }
        let ratio = (before.min(power) + day) / high;
        // At a tenfold change even a full cell would keep only one old sample. Lose that one too.
        ((ratio - 0.1) / 0.8).clamp(0.0, 1.0).powi(2)
    }

    /// Where the lists are on the card. They are only made again when a lamp or the eye moved far enough.
    pub fn ready(&mut self, gpu: &Gpu, lamps: &[Lamp], eye: Vec3) -> Result<u64> {
        let corners = std::array::from_fn(|level| (eye / size(level)).round().as_ivec3() - SIDE / 2);
        let mut key: Vec<u32> = corners.iter().flat_map(|it: &IVec3| it.to_array()).map(|it| it as u32).collect();
        key.extend(lamps.iter().flat_map(|it| [it.at.x, it.at.y, it.at.z, it.reach].map(f32::to_bits)));
        if let Some(buffer) = self.buffer.as_ref().filter(|_| key == self.key) {
            return Ok(buffer.address);
        }
        let (head, first, list) = sort(lamps, &corners);
        let (head, first) = (bytemuck::bytes_of(&head), bytemuck::cast_slice::<u32, u8>(&first));
        let mut buffer = gpu.buffer("lists of lamps", (head.len() + first.len() + list.len() * 4) as u64, Reach::Write)?;
        buffer.write(0, head);
        buffer.write(head.len(), first);
        buffer.write(head.len() + first.len(), &list);
        self.key = key;
        Ok(self.buffer.insert(buffer).address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_changes_leave_the_light_alone() {
        let mut lamps = Lamps::default();
        let mut at = |power| lamps.history(power, 0.0);
        assert_eq!(at(0.0), 1.0);
        assert_eq!(at(10.0), 0.0);
        for power in [9.7, 10.1, 9.9, 10.0] {
            assert_eq!(at(power), 1.0);
        }
        assert!((at(5.0) - 0.25).abs() < 1e-6);
        assert_eq!(at(0.01), 0.0);
        assert_eq!(at(0.01), 1.0);
        assert_eq!(at(10.0), 0.0);
        assert_eq!(lamps.history(0.0, 200.0), 1.0, "a lamp that goes off by day");
        assert_eq!(lamps.history(10.0, 0.2), 0.0, "and one that goes on at night");
    }

    #[test]
    fn every_lamp_that_reaches_a_place_is_in_its_list() {
        let mut dice = 7u32;
        let mut next = || {
            dice = dice.wrapping_mul(747796405).wrapping_add(2891336453);
            (dice >> 8) as f32 / (1 << 24) as f32
        };
        let mut spot = |wide: f32| Vec3::new(next() - 0.5, next() - 0.5, next() * 0.2) * wide;
        let lamps: Vec<Lamp> = (0..300)
            .map(|index| Lamp {
                kind: LampKind::Sphere,
                at: spot(300.0),
                ahead: Vec3::NEG_Z,
                power: Vec3::ONE,
                radius: 0.1,
                reach: if index % 40 == 0 { 200.0 } else { 3.0 + index as f32 * 0.05 },
                shadow: true,
                people_only: false,
                mirrored: 1.0,
                housing: 0.0,
            })
            .collect();
        let eye = Vec3::new(12.0, -30.0, 1.6);
        let corners: [IVec3; LEVELS] = std::array::from_fn(|level| (eye / size(level)).round().as_ivec3() - SIDE / 2);
        let (head, first, list) = sort(&lamps, &corners);
        for _ in 0..2000 {
            let at = spot(400.0);
            for level in 0..LEVELS {
                let cell = (at / size(level)).floor().as_ivec3() - corners[level];
                if cell.cmplt(IVec3::ZERO).any() || cell.cmpge(SIDE).any() {
                    continue;
                }
                let place = level * CELLS + (cell.x + SIDE.x * (cell.y + SIDE.y * cell.z)) as usize;
                let known = [&list[..head.far as usize], &list[first[place] as usize..first[place + 1] as usize]].concat();
                for (index, lamp) in lamps.iter().enumerate() {
                    assert!(lamp.at.distance(at) > lamp.reach || known.contains(&(index as u32)), "lamp {index} is missing at {at}");
                }
                assert!(known.iter().collect::<std::collections::HashSet<_>>().len() == known.len(), "a lamp counts twice");
            }
        }
    }
}
