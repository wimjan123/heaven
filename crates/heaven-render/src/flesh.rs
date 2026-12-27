//! Flesh that gives way to what it touches: hands to whatever they hold, lips to a rod, and somebody's seat to a chair.
//!
//! Flesh is thicker than the simple shapes that a grip is worked out with, so drawn skin ends some millimetres inside what it holds, and behind
//! a thin wall it shows on the other side. [`Flesh`] says what is firm, and shaders/flesh.slang holds the skin back while it follows its bones,
//! so rays and the picture see the same points.
//!
//! What counts is what stands between the skin and its bone, and not the shortest way out. So every point has a core: [`cores`] works them out
//! once for a mesh, and [`crate::Renderer::flesh`] takes them. Without that a core lies straight below the skin, eight millimetres deep, which does
//! for a seat and not for lips or fingers.

use std::collections::HashMap;

use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, IVec3, Vec3, Vec4};
use heaven_asset::{
    blob::Blobs,
    pack,
    prop::{Hull, JointId, Prop},
};
use heaven_gpu::Cmd;

use crate::rows;

/// Something that does not give way, and where it is in the world. Its place may turn and move, and may not stretch.
#[derive(Clone, Debug, PartialEq)]
pub struct Firm {
    pub hull: Hull,
    pub place: Affine3A,
}

/// What presses against the skin of one [`crate::Thing`] in this picture, [`FIRM`] hulls at most. Name only what is within reach.
/// What somebody wears over that skin gets the same list, and goes along with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Flesh {
    /// The number of the thing that gives way. It has to have bones.
    pub on: u64,
    pub firm: Vec<Firm>,
}

/// All hulls of a prop. `place` says where the prop itself is, or one of its parts, or a piece of something limp by its number.
pub fn firm(prop: &Prop, place: impl Fn(Option<JointId>, Option<usize>) -> Affine3A) -> Vec<Firm> {
    if prop.is_limp() {
        let pieces = prop.pieces().iter().enumerate();
        return pieces.map(|(index, it)| Firm { hull: it.hull.clone(), place: place(None, Some(index)) * Affine3A::from_translation(it.middle) }).collect();
    }
    let solids = prop.solids().iter();
    solids.map(|(it, joint)| Firm { hull: it.hull.clone(), place: place(*joint, None) * Affine3A::from_rotation_translation(it.turn, it.at) }).collect()
}

/// So many hulls around one thing.
pub const FIRM: usize = 32;

/// Metres from the skin to its core: at most, at least below the skin, and where no bone says anything.
const MOST: f32 = 0.015;
const LEAST: f32 = 0.006;
const CORE: f32 = 0.008;
/// How far aside of the skin a core may lie, for each metre that it is deep.
const ASIDE: f32 = 0.35;
/// No flesh is thinner than twice this.
const THIN: f32 = 0.0012;

/// All points of a mesh by where they are, to find how thick flesh is.
struct Skin<'a> {
    points: &'a [[f32; 3]],
    normals: Vec<Vec3>,
    /// Point numbers by cell, in the order of the cells.
    cells: Vec<(IVec3, u32)>,
}

impl<'a> Skin<'a> {
    const CELL: f32 = 0.004;

    fn of(points: &'a [[f32; 3]], frames: &[[u32; 2]]) -> Self {
        let mut cells: Vec<(IVec3, u32)> = points.iter().enumerate().map(|(index, at)| (Self::cell(Vec3::from(*at)), index as u32)).collect();
        cells.sort_unstable_by_key(|it| (it.0.to_array(), it.1));
        Self { points, normals: frames.iter().map(|it| pack::unfold(it[0])).collect(), cells }
    }

    fn cell(at: Vec3) -> IVec3 {
        (at / Self::CELL).floor().as_ivec3()
    }

    /// Metres from a point to the middle of the flesh below it, [`CORE`] at most: as large as a ball can be that touches the skin there and
    /// has no skin of the other side in it.
    fn middle(&self, index: usize) -> f32 {
        let (at, normal) = (Vec3::from(self.points[index]), self.normals[index]);
        let mut radius = CORE;
        for _ in 0..8 {
            let middle = at - normal * radius;
            let (low, high) = (Self::cell(middle - radius), Self::cell(middle + radius));
            let mut least = radius;
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    let from = self.cells.partition_point(|it| it.0.to_array() < [x, y, low.z]);
                    for (_, other) in self.cells[from..].iter().take_while(|it| it.0.to_array() <= [x, y, high.z]) {
                        let other = *other as usize;
                        let off = at - Vec3::from(self.points[other]);
                        let along = off.dot(normal);
                        if along > 1e-5 && self.normals[other].dot(normal) < -0.2 {
                            least = least.min(off.length_squared() / (2.0 * along));
                        }
                    }
                }
            }
            if least > radius * 0.999 {
                break;
            }
            radius = least;
        }
        radius.max(THIN)
    }
}

/// The core of every point of a mesh. `bones` has the line of each bone in the space of the mesh, from its own joint to the next one, or nothing
/// for a bone without one, such as a skull or the many small ones of a face. There the core lies in the middle of the flesh, and lips are thin.
pub fn cores(mesh: &Blobs, bones: &[Option<[Vec3; 2]>]) -> Result<Vec<Vec3>> {
    let about: pack::Mesh = mesh.header()?;
    ensure!(about.bones.len() == bones.len(), "{} lines for {} bones", bones.len(), about.bones.len());
    let (points, frames) = (mesh.get::<[f32; 3]>("points")?, mesh.get::<[u32; 2]>("frames")?);
    let many = about.influences as usize;
    ensure!(many > 0, "only skin on bones has cores");
    // As many numbers in a row as a point has bones.
    let [joints, weights] = [mesh.bytes("joints")?, mesh.bytes("weights")?].map(bytemuck::pod_collect_to_vec::<u8, u16>);
    ensure!(joints.len() == points.len() * many && weights.len() == joints.len(), "every point has {many} bones");
    ensure!(frames.len() == points.len(), "every point looks somewhere");
    let skin = Skin::of(points, frames);
    let core = |(index, at): (usize, &[f32; 3])| {
        let (at, normal) = (Vec3::from(*at), skin.normals[index]);
        let row = index * many..(index + 1) * many;
        let middle = skin.middle(index);
        let (mut sum, mut whole) = (Vec3::ZERO, 0.0);
        for (bone, share) in joints[row.clone()].iter().zip(&weights[row]).filter(|it| *it.1 > 0) {
            let there = match bones.get(usize::from(*bone)).copied().flatten() {
                Some([from, to]) => {
                    let long = to - from;
                    from + long * ((at - from).dot(long) / long.length_squared().max(1e-12)).clamp(0.0, 1.0)
                }
                None => at - normal * middle,
            };
            sum += there * f32::from(*share);
            whole += f32::from(*share);
        }
        let off = if whole > 0.0 { sum / whole - at } else { normal * -middle };
        // How deep the bone lies, but never through to the other side where the flesh is thin.
        let through = if middle < CORE { middle * 1.6 } else { MOST };
        let deep = (-off.dot(normal)).clamp(LEAST.min(through), through);
        // A palm hangs on a bone that is far aside. From there a thing beside the skin would seem to be before it.
        let aside = (off - normal * off.dot(normal)).clamp_length_max(deep * ASIDE);
        at - normal * deep + aside
    };
    Ok(points.iter().enumerate().map(core).collect())
}

/// Whether a metre stays a metre there, in every way.
fn is_rigid(place: &Affine3A) -> bool {
    const LEAST: f32 = 1e-3;
    let [x, y, z] = [place.matrix3.x_axis, place.matrix3.y_axis, place.matrix3.z_axis];
    [x, y, z].iter().all(|it| (it.length() - 1.0).abs() < LEAST) && [x.dot(y), y.dot(z), z.dot(x)].iter().all(|it| it.abs() < LEAST)
}

/// `Firm` in shaders/flesh.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Row {
    to: [[f32; 4]; 3],
    from: [[f32; 4]; 3],
    size: [f32; 3],
    kind: u32,
    around: f32,
    count: u32,
    sides: u64,
}

/// `Press` in shaders/flesh.slang.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Press {
    firm: u64,
    cores: u64,
    posed: u64,
    middle: [f32; 3],
    around: f32,
    count: u32,
    spare: u32,
}

/// The sides of hulls that are tight around points, because finding them takes a while. By the points, bit for bit.
#[derive(Default)]
pub(crate) struct Sides {
    known: HashMap<Vec<u32>, (Vec<[f32; 4]>, u64)>,
}

impl Sides {
    fn of(&mut self, points: &[Vec3], number: u64) -> &[[f32; 4]] {
        let key = points.iter().flat_map(|it| it.to_array()).map(f32::to_bits).collect();
        let row = self.known.entry(key).or_insert_with(|| (sides(points), number));
        row.1 = number;
        &row.0
    }

    /// Everything that is firm around a thing, for the card, with its cores and room for them as they are in this picture. Nothing when that is
    /// nothing, or when the thing itself has no size.
    pub fn ready(&mut self, cmd: &mut Cmd, flesh: &Flesh, place: &Affine3A, [cores, posed]: [u64; 2], number: u64) -> Result<u64> {
        if number % 512 == 0 {
            self.known.retain(|_, it| it.1 + 512 > number);
        }
        ensure!(flesh.firm.len() <= FIRM, "{} hulls around one thing are more than {FIRM}", flesh.firm.len());
        if place.matrix3.determinant().abs() < 1e-12 {
            return Ok(0);
        }
        let mut all = Vec::with_capacity(flesh.firm.len());
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for it in &flesh.firm {
            ensure!(it.place.is_finite(), "something firm lies nowhere");
            ensure!(is_rigid(&it.place), "the place of something firm may turn and move and not stretch, and this one does: {}", it.place.matrix3);
            let to = it.place.inverse() * *place;
            let from = to.inverse();
            let half = it.hull.half();
            let (kind, size, sides, count) = match &it.hull {
                Hull::Box(half) => (0, *half, 0, 0),
                Hull::Round(radius, half) => (1, Vec3::new(*radius, *half, 0.0), 0, 0),
                Hull::Pill(radius, half) => (2, Vec3::new(*radius, *half, 0.0), 0, 0),
                Hull::Ball(radius) => (2, Vec3::new(*radius, 0.0, 0.0), 0, 0),
                Hull::Tight(points) => {
                    let sides = self.of(points, number);
                    if sides.is_empty() {
                        continue;
                    }
                    (3, half, cmd.give(sides)?, sides.len() as u32)
                }
            };
            let around = half.length();
            // Its ball where the points are.
            let middle = Vec3::from(from.translation);
            let wide = around * from.matrix3.x_axis.length().max(from.matrix3.y_axis.length()).max(from.matrix3.z_axis.length());
            (low, high) = (low.min(middle - wide), high.max(middle + wide));
            all.push(Row { to: rows(&to), from: rows(&from), size: size.into(), kind, around, count, sides });
        }
        if all.is_empty() {
            return Ok(0);
        }
        let firm = cmd.give(&all)?;
        let press = Press { firm, cores, posed, middle: ((low + high) / 2.0).into(), around: (high - low).length() / 2.0, count: all.len() as u32, spare: 0 };
        cmd.give(&[press])
    }
}

/// Which way each side of the tightest shape around some points looks, and how far it is from zero. It tries every plane through three of them,
/// which is fine for the few that a sheet has.
fn sides(points: &[Vec3]) -> Vec<[f32; 4]> {
    let near = points.iter().fold(0.0f32, |most, it| most.max(it.abs().max_element())) * 1e-4;
    let mut out: Vec<Vec4> = Vec::new();
    for a in 0..points.len() {
        for b in a + 1..points.len() {
            for c in b + 1..points.len() {
                let Some(way) = (points[b] - points[a]).cross(points[c] - points[a]).try_normalize() else { continue };
                for way in [way, -way] {
                    let far = way.dot(points[a]);
                    let known = |it: &Vec4| it.truncate().dot(way) > 0.99999 && (it.w - far).abs() < 2.0 * near;
                    if points.iter().all(|it| it.dot(way) < far + near) && !out.iter().any(known) {
                        out.push(way.extend(far));
                    }
                }
            }
        }
    }
    out.iter().map(|it| it.to_array()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_out_of_points_has_six_sides() {
        let corners: Vec<Vec3> = (0..8).map(|it| Vec3::new([-0.1, 0.1][it & 1], [-0.02, 0.02][it >> 1 & 1], [-0.3, 0.3][it >> 2])).collect();
        let sides = sides(&corners);
        assert_eq!(sides.len(), 6);
        assert!(sides.iter().all(|it| [0.1, 0.02, 0.3].iter().any(|far| (it[3] - far).abs() < 1e-6)));
    }

    #[test]
    fn the_structs_are_as_long_as_the_card_reads_them() {
        assert_eq!((size_of::<Row>(), size_of::<Press>()), (128, 48));
    }

    #[test]
    fn everything_of_a_prop_is_firm_where_its_part_is() {
        let door = Prop::read(
            r#"{"weight": 1, "solids": [{"hull": {"box": [0.1, 0.1, 0.1]}, "at": [1, 0, 0]}, {"hull": {"ball": 0.1}, "at": [0, 1, 0], "part": "lid"}],
                "joints": {"lid": {"way": "turns", "at": [0, 0, 0], "axis": [0, 0, 1], "heavy": 0.1}}}"#,
        )
        .unwrap();
        let up = |by: f32| Affine3A::from_translation(Vec3::Z * by);
        let all = firm(&door, |joint, _| up(if joint.is_some() { 5.0 } else { 2.0 }));
        let at: Vec<Vec3> = all.iter().map(|it| it.place.translation.into()).collect();
        assert_eq!(at, [Vec3::new(1.0, 0.0, 2.0), Vec3::new(0.0, 1.0, 5.0)]);
    }
}
