//! Bakes a skeleton, and the rules out of its DNA that move the bones nobody animates.

mod dna;

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use glam::{EulerRot, Quat, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack::{self, Driver, Kernel, MaskRow, Metric, Moved, Product, Push, Rules, Shape, Solver, Spread, Target, Turns},
    raw,
};

use crate::axes;
use dna::{Axes, Dna};

/// Further than this from the skeleton a DNA belongs to somebody else. In centimetres.
const FITS: f32 = 0.05;

/// Reads a raw `skin` and writes its rig.
pub fn bake(from: &Path, to: &Path) -> Result<()> {
    let file = Blobs::open(from)?;
    ensure!(file.kind() == "skin", "{} is a {}, not a skin", from.display(), file.kind());
    let dna = if file.has("dna") { Some(file.bytes("dna")?) } else { None };
    let sources = if file.has("imported") { file.get::<u32>("imported")? } else { &[] };
    make(&file.header()?, dna, sources).with_context(|| format!("the rig of {}", from.display()))?.save(to)
}

/// The rig of a skin without a DNA, with the muscles of somebody who has one. Everybody's face has the same joints, so what moves
/// those of one moves the other's from where they are at rest. The shapes of the skin stay out, because they belong to the other.
pub fn bake_like(from: &Path, like: &Path, to: &Path) -> Result<()> {
    let (file, other) = (Blobs::open(from)?, Blobs::open(like)?);
    let own: raw::Skin = file.header()?;
    let sources = if other.has("imported") { other.get::<u32>("imported")? } else { &[] };
    let mut made = make(&other.header()?, Some(other.bytes("dna")?), sources).with_context(|| format!("the rig of {}", like.display()))?;
    let bones: Vec<pack::Bone> =
        own.bones.iter().map(|bone| pack::Bone { name: bone.name.clone(), parent: u16::try_from(bone.parent).ok(), rest: place(&bone.rest) }).collect();
    let theirs = std::mem::replace(&mut made.skeleton.bones, bones);
    let find = |bone: u16| -> Result<u16> {
        let name = &theirs[usize::from(bone)].name;
        made.skeleton.bones.iter().position(|it| it.name == *name).map(|it| it as u16).with_context(|| format!("{} has no {name}", from.display()))
    };
    let rules = &mut made.skeleton.rules;
    for moved in &mut rules.moved {
        moved.bone = find(moved.bone)?;
        moved.rest = made.skeleton.bones[usize::from(moved.bone)].rest;
    }
    for driver in &mut rules.drivers {
        driver.bone = find(driver.bone)?;
        driver.rest = made.skeleton.bones[usize::from(driver.bone)].rest.turn;
    }
    rules.shapes.clear();
    made.shapes = Shapes { from: vec![0], ..Shapes::default() };
    made.skeleton.source.clone_from(&own.source);
    let sockets = own
        .sockets
        .iter()
        .filter_map(|socket| {
            Some(pack::Socket {
                name: socket.name.clone(),
                bone: made.skeleton.bones.iter().position(|it| it.name == socket.bone)? as u16,
                place: place(&socket.place),
            })
        })
        .collect();
    made.skeleton.sockets = sockets;
    made.save(to)
}

/// Reads a raw `clip` and writes it on our axes.
pub fn bake_clip(from: &Path, to: &Path) -> Result<()> {
    let file = Blobs::open(from)?;
    ensure!(file.kind() == "clip", "{} is a {}, not a clip", from.display(), file.kind());
    let clip: raw::Clip = file.header()?;
    let track = pack::Track { source: clip.source, fps: clip.fps, frames: clip.frames, bones: clip.bones, curves: clip.curves, rest: Vec::new() };
    let places: Vec<_> = file.get::<[f32; 3]>("places")?.iter().map(|at| axes::point(*at).to_array()).collect();
    let turns: Vec<_> = file.get::<[f32; 4]>("turns")?.iter().map(|turn| axes::turn(*turn).to_array()).collect();
    let mut out = Writer::default();
    out.put("places", "f32x3", &places).put("turns", "f32x4", &turns);
    out.put("scales", "f32x3", file.get::<[f32; 3]>("scales")?).put("curves", "f32", file.get::<f32>("curves")?);
    out.save(to, pack::Clip::KIND, &track)
}

/// A rig in memory, ready to be written.
pub struct Baked {
    pub skeleton: pack::Skeleton,
    push: Vec<Push>,
    push_bone: Vec<u16>,
    shapes: Shapes,
}

/// How far each shape moves the points of the skin, one shape after the other.
#[derive(Default)]
struct Shapes {
    from: Vec<u32>,
    points: Vec<u32>,
    moves: Vec<[f32; 3]>,
}

impl Baked {
    pub fn save(&self, to: &Path) -> Result<()> {
        let mut out = Writer::default();
        out.put("push", "f32x12", &self.push).put("push_bone", "u16", &self.push_bone);
        out.put("shape_from", "u32", &self.shapes.from).put("shape_point", "u32", &self.shapes.points).put("shape_move", "f32x3", &self.shapes.moves);
        out.save(to, pack::Rig::KIND, &self.skeleton)
    }
}

/// `sources` says for each point of the skin which vertex of the DNA it came from. Only shapes need it.
pub fn make(skin: &raw::Skin, dna: Option<&[u8]>, sources: &[u32]) -> Result<Baked> {
    let find = |name: &str| skin.bones.iter().position(|bone| bone.name == name).map(|bone| bone as u16);
    let bones = skin.bones.iter().map(|bone| pack::Bone { name: bone.name.clone(), parent: u16::try_from(bone.parent).ok(), rest: place(&bone.rest) });
    let sockets =
        skin.sockets.iter().filter_map(|socket| Some(pack::Socket { name: socket.name.clone(), bone: find(&socket.bone)?, place: place(&socket.place) }));
    let mut skeleton = pack::Skeleton { source: skin.source.clone(), bones: bones.collect(), sockets: sockets.collect(), rules: Rules::default() };
    let (mut push, mut push_bone, mut moved) = (Vec::new(), Vec::new(), Shapes { from: vec![0], ..Shapes::default() });
    skeleton.rules.pushes_from = vec![0];
    if let Some(bytes) = dna {
        let dna = Dna::read(bytes)?;
        let joints: Vec<_> = dna.joints.iter().map(|name| find(name)).collect();
        let basis = Basis::of(&dna, &joints, skin)?;
        let (rules, rows) = rules(&dna, &joints, &basis)?;
        (push, push_bone) = rows;
        skeleton.rules = rules;
        moved = shapes(&dna, &basis, sources)?;
    }
    Ok(Baked { skeleton, push, push_bone, shapes: moved })
}

/// The shapes of a DNA on the points of the skin. A point on a seam lies there twice, and both have to move.
fn shapes(dna: &Dna, basis: &Basis, sources: &[u32]) -> Result<Shapes> {
    let mut out = Shapes { from: vec![0], ..Shapes::default() };
    if dna.shapes.is_empty() {
        return Ok(out);
    }
    let vertices: usize = dna.meshes.iter().map(|mesh| mesh.points.len()).sum();
    ensure!(!sources.is_empty(), "the DNA has shapes, but the skin does not say which vertex each point came from");
    let mut points = vec![Vec::new(); vertices];
    for (point, source) in sources.iter().enumerate() {
        points.get_mut(*source as usize).context("a point of the skin came from a vertex that the DNA does not have")?.push(point as u32);
    }
    for (_, channel) in &dna.shapes {
        let mut first = 0;
        for mesh in &dna.meshes {
            for target in mesh.shapes.iter().filter(|target| target.channel == *channel) {
                ensure!(target.points.len() == target.moves.len(), "a shape of the DNA is incomplete");
                for (vertex, by) in target.points.iter().zip(&target.moves) {
                    ensure!((*vertex as usize) < mesh.points.len(), "a shape of the DNA moves a vertex that is not there");
                    for point in &points[first + *vertex as usize] {
                        out.points.push(*point);
                        out.moves.push(axes::point(basis.way(*by).to_array()).to_array());
                    }
                }
            }
            first += mesh.points.len();
        }
        out.from.push(out.points.len() as u32);
    }
    Ok(out)
}

fn place(place: &raw::Place) -> pack::Place {
    let (at, turn, scale) = axes::place(place);
    pack::Place { at: at.to_array(), turn: turn.to_array(), scale: scale.to_array() }
}

/// From the axes of a DNA to those of its skeleton in Unreal. Epic writes a DNA on several axes and Unreal turns some of
/// them around while it loads. The bones of the mesh show what it ended up with.
struct Basis {
    rows: [Vec3; 3],
    signs: Vec3,
    angle: f32,
}

impl Basis {
    fn of(dna: &Dna, joints: &[Option<u16>], skin: &raw::Skin) -> Result<Self> {
        let mut best: Option<(f32, Self)> = None;
        for to in [dna.axes, Axes::UNREAL, Axes::UNREAL_BEFORE] {
            let (from, to) = (dna.axes.rows()?.map(Vec3::from), to.rows()?.map(Vec3::from));
            let basis = Self { rows: from.map(|axis| Vec3::from(to.map(|other| axis.dot(other)))), signs: Vec3::from(dna.signs), angle: dna.angle };
            // The first joint of a DNA is a root of its own, on whatever axes its maker liked.
            let apart = joints.iter().enumerate().skip(1).filter_map(|(joint, bone)| {
                let rest = &skin.bones[usize::from((*bone)?)].rest;
                let turned = basis.turn(dna.turn[joint]).dot(Quat::from_array(rest.turn).normalize()).abs().min(1.0).acos();
                Some(basis.way(dna.at[joint]).distance(Vec3::from(rest.at)).max(turned))
            });
            let apart = apart.fold(0.0, f32::max);
            if best.as_ref().is_none_or(|(least, _)| apart < *least) {
                best = Some((apart, basis));
            }
        }
        let (apart, basis) = best.expect("three were tried");
        ensure!(apart < FITS, "the DNA does not fit the skeleton: a joint is {apart} cm or radians away");
        Ok(basis)
    }

    fn is_same(&self) -> bool {
        self.rows == [Vec3::X, Vec3::Y, Vec3::Z]
    }

    fn way(&self, v: [f32; 3]) -> Vec3 {
        v[0] * self.rows[0] + v[1] * self.rows[1] + v[2] * self.rows[2]
    }

    fn scale(&self, v: [f32; 3]) -> [f32; 3] {
        (v[0] * self.rows[0].abs() + v[1] * self.rows[1].abs() + v[2] * self.rows[2].abs()).to_array()
    }

    fn quaternion(&self, [x, y, z, w]: [f32; 4]) -> Quat {
        let hand = self.rows[0].cross(self.rows[1]).dot(self.rows[2]);
        Quat::from_vec4((self.way([x, y, z]) * hand).extend(w))
    }

    fn turn(&self, angles: [f32; 3]) -> Quat {
        self.quaternion(quaternion(Vec3::from(angles) * self.signs * self.angle).to_array())
    }

    /// The angles that make the same turn on our axes. Unreal adds angles up, so they have to be the ones it adds.
    fn angles(&self, angles: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = if self.is_same() {
            (Vec3::from(angles) * self.signs * self.angle).to_array()
        } else {
            let (z, y, x) = self.turn(angles).to_euler(EulerRot::ZYX);
            [x, y, z]
        };
        [-x, y, -z]
    }

    fn axis(&self, axis: u16) -> Result<u8> {
        let row = self.rows.get(usize::from(axis)).with_context(|| format!("the DNA turns around an axis {axis}"))?;
        Ok(row.abs().max_position() as u8)
    }
}

/// First around X, then Y, then Z.
fn quaternion(angles: Vec3) -> Quat {
    Quat::from_euler(EulerRot::ZYX, angles.z, angles.y, angles.x)
}

type Pushes = (Vec<Push>, Vec<u16>);

fn rules(dna: &Dna, joints: &[Option<u16>], basis: &Basis) -> Result<(Rules, Pushes)> {
    let raw = dna.controls.len();
    let drivers = drivers(dna, joints, basis)?;
    // The rules only turn quaternions into bones through a solver, so nothing else depends on the axes they are on.
    let is_driver = |control: u16| drivers.iter().any(|driver| (driver.control..driver.control + 4).contains(&control));

    let mut moved: Vec<(u16, usize)> = dna
        .groups
        .iter()
        .flat_map(|group| group.outputs.iter().map(|row| usize::from(row / 9)))
        .chain(dna.twists.iter().chain(&dna.swings).flat_map(|spread| spread.joints.iter().map(|joint| usize::from(*joint))))
        .filter_map(|joint| Some(((*joints.get(joint)?)?, joint)))
        .collect();
    moved.sort_unstable();
    moved.dedup();
    let row_of = |joint: usize| moved.iter().position(|(_, other)| *other == joint).map(|row| row as u16);
    let row_of: Vec<_> = (0..dna.joints.len()).map(row_of).collect();

    let mut pushes: BTreeMap<(u16, u16), Push> = BTreeMap::new();
    for group in &dna.groups {
        // Turns come one after the other, and the engine takes the controls from the first to the last.
        let turns = group.outputs.iter().any(|row| dna.quaternions[usize::from(row / 9)]);
        ensure!(!turns || group.inputs.is_sorted(), "a group of the DNA takes its controls in another order");
        ensure!(!group.inputs.iter().any(|input| is_driver(*input)), "a group of the DNA reads a quaternion directly");
        let width = group.inputs.len();
        for (column, &control) in group.inputs.iter().enumerate() {
            let mut start = 0;
            while start < group.outputs.len() {
                let joint = usize::from(group.outputs[start] / 9);
                let end = start + group.outputs[start..].iter().take_while(|row| usize::from(**row / 9) == joint).count();
                let mut nine = [0.0; 9];
                for row in start..end {
                    nine[usize::from(group.outputs[row] % 9)] = group.values[row * width + column];
                }
                start = end;
                let Some(row) = row_of[joint].filter(|_| nine != [0.0; 9]) else { continue };
                let [x, y, z, rx, ry, rz, sx, sy, sz] = nine;
                let angles = [rx, ry, rz];
                let turn = if dna.quaternions[joint] {
                    axes::turn(basis.turn(angles).to_array()).to_array()
                } else {
                    Vec3::from(basis.angles(angles)).extend(0.0).to_array()
                };
                let push = Push {
                    at: axes::point(basis.way([x, y, z]).to_array()).extend(0.0).to_array(),
                    turn,
                    scale: Vec3::from(basis.scale([sx, sy, sz])).extend(0.0).to_array(),
                };
                ensure!(pushes.insert((control, row), push).is_none(), "{} is in two groups of the DNA", dna.joints[joint]);
            }
        }
    }

    let spread = |from: &dna::Spread, back: bool| {
        ensure!(
            from.joints.len() == from.weights.len() && from.inputs.len() == 4 && from.inputs.is_sorted_by(|a, b| a + 1 == *b),
            "a twist of the DNA is incomplete"
        );
        let gives = from.joints.iter().zip(&from.weights).filter_map(|(joint, weight)| Some((row_of[usize::from(*joint)]?, *weight)));
        Ok(Spread { axis: basis.axis(from.axis)?, input: from.inputs[0], gives: gives.collect(), back })
    };
    let swings = dna.swings.iter().map(|swing| spread(swing, true)).collect::<Result<_>>()?;
    let twists = dna.twists.iter().map(|twist| spread(twist, dna.swings.iter().any(|swing| swing.inputs == twist.inputs))).collect::<Result<_>>()?;

    let solvers = dna.solvers.iter().map(|solver| solver_of(dna, solver, basis)).collect::<Result<Vec<_>>>()?;
    let products = products(dna)?;
    let maps = &dna.maps;
    let mask_rows: Vec<_> = (0..maps.inputs.len())
        .map(|i| MaskRow { control: maps.inputs[i], mask: maps.outputs[i], from: maps.from[i], to: maps.to[i], slope: maps.slope[i], cut: maps.cut[i] })
        .collect();
    let shapes: Vec<_> = dna.shapes.iter().map(|(input, output)| Shape { name: dna.shape_names[usize::from(*output)].clone(), control: *input }).collect();

    let written = solvers.iter().flat_map(|solver| &solver.targets).flat_map(|target| target.gives.iter().map(|give| give.0));
    let read = pushes.keys().map(|key| key.0).chain(mask_rows.iter().map(|row| row.control)).chain(shapes.iter().map(|shape| shape.control));
    let total = written.chain(read).map(|control| usize::from(control) + 1).max().unwrap_or(0).max(raw + dna.psd_count) as u32;
    let mut pushes_from = vec![0; total as usize + 1];
    for (control, _) in pushes.keys() {
        pushes_from[usize::from(*control) + 1] += 1;
    }
    for control in 0..total as usize {
        pushes_from[control + 1] += pushes_from[control];
    }

    let rules = Rules {
        controls: dna.controls.iter().map(|name| curve(name)).collect(),
        total,
        drivers,
        solvers,
        products,
        moved: moved
            .iter()
            .map(|(bone, joint)| Moved {
                bone: *bone,
                rest: pack::Place {
                    at: axes::point(basis.way(dna.at[*joint]).to_array()).to_array(),
                    turn: axes::turn(basis.turn(dna.turn[*joint]).to_array()).normalize().to_array(),
                    scale: [1.0; 3],
                },
                turns: if dna.quaternions[*joint] { Turns::Quaternions } else { Turns::Angles },
            })
            .collect(),
        pushes_from,
        swings,
        twists,
        shapes,
        masks: dna.map_names.iter().map(|name| curve(name)).collect(),
        mask_rows,
    };
    Ok((rules, (pushes.values().copied().collect(), pushes.keys().map(|key| key.1).collect())))
}

/// Unreal's animations write a dot of the DNA as an underscore.
fn curve(name: &str) -> String {
    name.replace('.', "_")
}

/// Raw controls such as `neck_01.qx` hold the turn of a bone.
fn drivers(dna: &Dna, joints: &[Option<u16>], basis: &Basis) -> Result<Vec<Driver>> {
    let mut out = Vec::new();
    for (control, name) in dna.controls.iter().enumerate() {
        let Some((bone, _)) = name.split_once('.').filter(|(_, part)| matches!(*part, "x" | "qx")) else { continue };
        let Some(joint) = dna.joints.iter().position(|joint| joint == bone) else { continue };
        let Some(index) = joints[joint] else { continue };
        let together = ["y", "z", "w"]
            .iter()
            .enumerate()
            .all(|(i, part)| dna.controls.get(control + 1 + i).is_some_and(|other| other.starts_with(bone) && other.ends_with(part)));
        ensure!(together, "the DNA does not have all four numbers of {bone} next to each other");
        out.push(Driver { bone: index, control: control as u16, rest: axes::turn(basis.turn(dna.turn[joint]).to_array()).normalize().to_array() });
    }
    Ok(out)
}

fn solver_of(dna: &Dna, from: &dna::Solver, basis: &Basis) -> Result<Solver> {
    ensure!(!from.additive && !from.automatic, "the DNA has a kind of solver that none of our people had before");
    let width = from.inputs.len();
    ensure!(width > 0 && width % 4 == 0 && from.values.len() == width * from.poses.len(), "a solver of the DNA has poses without numbers");
    let metric = match from.distance {
        1 => Metric::Turn,
        2 => Metric::Swing(basis.axis(from.axis)?),
        3 => Metric::Twist(basis.axis(from.axis)?),
        other => anyhow::bail!("the DNA measures distance in an unknown way {other}"),
    };
    let kernel = match from.function {
        0 => Kernel::Gaussian,
        1 => Kernel::Exponential,
        2 => Kernel::Linear,
        3 => Kernel::Cubic,
        4 => Kernel::Quintic,
        other => anyhow::bail!("the DNA has an unknown kernel {other}"),
    };
    let targets = from.poses.iter().zip(from.values.chunks_exact(width)).map(|(pose, values)| {
        let pose = dna.poses.get(usize::from(*pose)).context("a solver of the DNA points at a pose that is not there")?;
        let turns = values.as_chunks::<4>().0.iter().flat_map(|turn| axes::turn(basis.quaternion(*turn).to_array()).to_array()).collect();
        Ok(Target { turns, scale: pose.scale, needs: pose.inputs.clone(), gives: pose.outputs.iter().copied().zip(pose.weights.iter().copied()).collect() })
    });
    Ok(Solver {
        inputs: from.inputs.clone(),
        metric,
        kernel,
        radius: from.radius * dna.angle,
        threshold: from.threshold,
        always_whole: from.always_whole,
        targets: targets.collect::<Result<_>>()?,
    })
}

fn products(dna: &Dna) -> Result<Vec<Product>> {
    let mut out: BTreeMap<u16, Product> = BTreeMap::new();
    let psd = &dna.psd;
    for ((&output, &input), &value) in psd.rows.iter().zip(&psd.columns).zip(&psd.values) {
        let product = out.entry(output).or_insert_with(|| Product { output, weight: 1.0, inputs: Vec::new() });
        product.weight *= value;
        product.inputs.push(input);
    }
    ensure!(!out.values().any(|product| product.inputs.iter().any(|input| out.contains_key(input))), "a correction of the DNA depends on another one");
    Ok(out.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two meshes of two vertices, and a shape that moves the last vertex of each a centimetre to the right.
    fn dna() -> Dna {
        let mesh = |channel| dna::Mesh { points: vec![[0.0; 3]; 2], shapes: vec![dna::Target { channel, points: vec![1], moves: vec![[0.0, 1.0, 0.0]] }] };
        Dna {
            axes: Axes::UNREAL,
            signs: [-1.0, -1.0, 1.0],
            angle: 1.0,
            shapes: vec![(7, 0)],
            shape_names: vec!["smile".into()],
            meshes: vec![mesh(0), mesh(0)],
            ..Dna::default()
        }
    }

    #[test]
    fn a_shape_moves_every_point_of_a_seam() {
        let basis = Basis::of(&dna(), &[], &raw::Skin::default()).unwrap();
        let made = shapes(&dna(), &basis, &[0, 1, 1, 2, 3]).unwrap();
        assert_eq!((made.from, made.points), (vec![0, 3], vec![1, 2, 4]));
        assert!(made.moves.iter().all(|by| Vec3::from(*by).distance(Vec3::new(0.0, -0.01, 0.0)) < 1e-9));
        assert!(shapes(&dna(), &basis, &[]).is_err(), "without the sources nobody knows which points move");
        assert!(shapes(&dna(), &basis, &[4]).is_err());
    }

    #[test]
    fn angles_and_quaternions_make_the_same_turn_on_every_kind_of_axes() {
        let angles = [0.3, -0.2, 0.5];
        for (from, signs) in [(Axes::UNREAL, [-1.0, -1.0, 1.0]), (Axes::UNREAL_BEFORE, [1.0; 3]), (Axes([0, 2, 4]), [1.0; 3])] {
            let turned = from.rows().unwrap().map(Vec3::from).map(|axis| Vec3::from(Axes::UNREAL.rows().unwrap().map(|other| axis.dot(Vec3::from(other)))));
            for rows in [[Vec3::X, Vec3::Y, Vec3::Z], turned] {
                let basis = Basis { rows, signs: Vec3::from(signs), angle: 1.0 };
                let (direct, summed) = (axes::turn(basis.turn(angles).to_array()), quaternion(Vec3::from(basis.angles(angles))));
                assert!(direct.dot(summed).abs() > 0.999_999, "{from:?} {direct} {summed}");
            }
        }
    }
}
