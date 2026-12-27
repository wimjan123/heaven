//! Moves the bones nobody animates: twists and muscles of a body, and everything in a face. The rules come out of the DNA of a
//! MetaHuman and are worked out in the same order as Epic's RigLogic.
//!
//! The arithmetic follows OpenRigLogic, which is MIT licensed. See `LICENSE-OpenRigLogic`.

mod solver;

use std::sync::Arc;

use anyhow::{Result, ensure};
use glam::{DQuat, EulerRot, Quat, Vec3, Vec4};
use heaven_asset::pack::{self, Turns};

use crate::{Place, Pose, Skeleton};
use solver::Solver;

pub struct Rig {
    file: Arc<pack::Rig>,
    skeleton: Skeleton,
    solvers: Vec<Solver>,
}

/// Which raw control each value of a list goes to.
#[derive(Clone, Debug)]
pub struct Controls(Vec<Option<u16>>);

/// The buffers of one person, so a frame asks for no memory. It also holds what the last frame gave besides bones.
#[derive(Clone, Debug)]
pub struct Work {
    controls: Vec<f32>,
    sums: Vec<Sum>,
    weights: Vec<f32>,
    masks: Vec<f32>,
}

#[derive(Clone, Copy, Debug)]
struct Sum {
    at: Vec4,
    turn: Vec4,
    scale: Vec4,
}

impl Work {
    /// How much of each wrinkle mask is on, in the order of [`Rig::masks`].
    pub fn masks(&self) -> &[f32] {
        &self.masks
    }
}

fn place(place: &pack::Place) -> Place {
    Place { at: Vec3::from(place.at), turn: Quat::from_array(place.turn), scale: Vec3::from(place.scale) }
}

impl Rig {
    pub fn new(file: Arc<pack::Rig>) -> Result<Self> {
        let (bones, rules) = (&file.skeleton.bones, &file.skeleton.rules);
        let skeleton = Skeleton::new(
            bones.iter().map(|b| b.name.clone()).collect(),
            bones.iter().map(|b| b.parent).collect(),
            bones.iter().map(|b| place(&b.rest)).collect(),
        )?;
        let (total, moved) = (rules.total, rules.moved.len());
        let control = |control: &u16| u32::from(*control) < total;
        ensure!(
            rules.drivers.iter().all(|d| usize::from(d.bone) < bones.len() && u32::from(d.control) + 4 <= total)
                && rules.moved.iter().all(|m| usize::from(m.bone) < bones.len())
                && rules.products.iter().all(|p| control(&p.output) && p.inputs.iter().all(control))
                && rules
                    .solvers
                    .iter()
                    .all(|s| s.inputs.iter().all(control) && s.targets.iter().all(|t| t.needs.iter().all(control) && t.gives.iter().all(|g| control(&g.0))))
                && rules
                    .swings
                    .iter()
                    .chain(&rules.twists)
                    .all(|s| u32::from(s.input) + 4 <= total && s.axis < 3 && s.gives.iter().all(|g| usize::from(g.0) < moved))
                && rules.shapes.iter().all(|s| control(&s.control))
                && rules.mask_rows.iter().all(|r| control(&r.control) && usize::from(r.mask) < rules.masks.len()),
            "the rules of {} point at something that is not there",
            file.skeleton.source
        );
        let solvers = rules.solvers.iter().map(Solver::new).collect::<Result<_>>()?;
        Ok(Self { file, skeleton, solvers })
    }

    pub fn skeleton(&self) -> &Skeleton {
        &self.skeleton
    }

    pub fn socket(&self, name: &str) -> Option<crate::Socket> {
        let socket = self.file.skeleton.sockets.iter().find(|socket| socket.name == name)?;
        Some(crate::Socket { bone: socket.bone, place: place(&socket.place) })
    }

    /// Looks controls up by name once. What this rig does not know is left out.
    pub fn bind<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Controls {
        let controls = &self.file.skeleton.rules.controls;
        Controls(names.into_iter().map(|name| controls.iter().position(|control| control == name).map(|control| control as u16)).collect())
    }

    pub fn masks(&self) -> &[String] {
        &self.file.skeleton.rules.masks
    }

    pub fn shapes(&self) -> impl ExactSizeIterator<Item = &str> {
        self.file.skeleton.rules.shapes.iter().map(|shape| shape.name.as_str())
    }

    /// How much of each shape the last frame asked for.
    pub fn shape_weights<'a>(&'a self, work: &'a Work) -> impl ExactSizeIterator<Item = f32> + 'a {
        self.file.skeleton.rules.shapes.iter().map(|shape| work.controls[usize::from(shape.control)])
    }

    pub fn work(&self) -> Work {
        let rules = &self.file.skeleton.rules;
        let most = rules.solvers.iter().map(|solver| solver.targets.len()).max().unwrap_or(0);
        Work {
            controls: vec![0.0; rules.total as usize],
            sums: vec![Sum { at: Vec4::ZERO, turn: Vec4::ZERO, scale: Vec4::ZERO }; rules.moved.len()],
            weights: vec![0.0; most * 2],
            masks: vec![0.0; rules.masks.len()],
        }
    }

    /// Reads the drivers out of `pose` and places every bone that the rules move. `values` are the controls of `controls`, from
    /// 0 to 1. A body has none and only follows its drivers.
    pub fn solve(&self, controls: &Controls, values: &[f32], pose: &mut Pose, work: &mut Work) {
        let rules = &self.file.skeleton.rules;
        let Work { controls: all, sums, weights, masks } = work;
        all.fill(0.0);
        for (control, value) in controls.0.iter().zip(values) {
            if let Some(control) = control {
                all[usize::from(*control)] = value.clamp(0.0, 1.0);
            }
        }
        for driver in &rules.drivers {
            // Close to rest a solver sees the last digits of this, so they have to be right.
            let turn = DQuat::from_array(driver.rest.map(f64::from)).normalize().conjugate() * pose.bone(driver.bone).turn.as_dquat().normalize();
            all[usize::from(driver.control)..][..4].copy_from_slice(&turn.as_quat().to_array());
        }
        for solver in &self.solvers {
            solver.solve(all, weights);
        }
        for product in &rules.products {
            let on = product.inputs.iter().fold(product.weight, |on, input| on * all[usize::from(*input)].clamp(0.0, 1.0));
            all[usize::from(product.output)] = on.min(1.0);
        }

        self.push(all, sums);
        for (sum, moved) in sums.iter_mut().zip(&rules.moved) {
            if moved.turns == Turns::Angles {
                let still = sum.turn == Vec4::ZERO;
                sum.turn = if still { Vec4::W } else { Vec4::from(Quat::from_euler(EulerRot::ZYX, sum.turn.z, sum.turn.y, sum.turn.x)) };
            }
        }
        for swing in &rules.swings {
            let turn = quaternion(all, swing.input);
            let untwist = about(turn, swing.axis).conjugate();
            let unswing = (turn * untwist).conjugate();
            for &(bone, share) in &swing.gives {
                sums[usize::from(bone)].turn = Vec4::from(untwist * unswing.slerp(Quat::IDENTITY, share));
            }
        }
        for twist in &rules.twists {
            let turn = about(quaternion(all, twist.input), twist.axis);
            let turn = if twist.back { turn.conjugate() } else { turn };
            for &(bone, share) in &twist.gives {
                sums[usize::from(bone)].turn = Vec4::from(turn.slerp(Quat::IDENTITY, share));
            }
        }
        for (sum, moved) in sums.iter().zip(&rules.moved) {
            let rest = place(&moved.rest);
            *pose.bone(moved.bone) =
                Place { at: rest.at + sum.at.truncate(), turn: (rest.turn * Quat::from_vec4(sum.turn)).normalize(), scale: rest.scale + sum.scale.truncate() };
        }
        self.wrinkle(all, masks);
    }

    /// Adds up what every control does to every bone.
    fn push(&self, controls: &[f32], sums: &mut [Sum]) {
        let rules = &self.file.skeleton.rules;
        for (sum, moved) in sums.iter_mut().zip(&rules.moved) {
            let turn = if moved.turns == Turns::Angles { Vec4::ZERO } else { Vec4::W };
            *sum = Sum { at: Vec4::ZERO, turn, scale: Vec4::ZERO };
        }
        let (pushes, bones) = self.file.pushes();
        for (&on, ends) in controls.iter().zip(rules.pushes_from.windows(2)) {
            if on == 0.0 {
                continue;
            }
            let range = ends[0] as usize..ends[1] as usize;
            for (push, &bone) in pushes[range.clone()].iter().zip(&bones[range]) {
                let sum = &mut sums[usize::from(bone)];
                sum.at += Vec4::from(push.at) * on;
                sum.scale += Vec4::from(push.scale) * on;
                sum.turn = match rules.moved[usize::from(bone)].turns {
                    Turns::Angles => sum.turn + Vec4::from(push.turn) * on,
                    Turns::Quaternions => {
                        let turn = Vec4::from(push.turn);
                        let part = (turn * on + Vec4::W * (1.0 - on).copysign(turn.w)).normalize();
                        Vec4::from(Quat::from_vec4(part) * Quat::from_vec4(sum.turn))
                    }
                };
            }
        }
    }

    fn wrinkle(&self, controls: &[f32], masks: &mut [f32]) {
        masks.fill(0.0);
        let mut done = None;
        for row in &self.file.skeleton.rules.mask_rows {
            let (value, run) = (controls[usize::from(row.control)], Some((row.control, row.mask)));
            if done != run && (row.from..=row.to).contains(&value) {
                masks[usize::from(row.mask)] += row.slope * value + row.cut;
                done = run;
            }
        }
        for mask in masks {
            *mask = mask.clamp(0.0, 1.0);
        }
    }
}

fn quaternion(controls: &[f32], first: u16) -> Quat {
    Quat::from_slice(&controls[usize::from(first)..][..4])
}

/// The part of a turn that goes around one axis.
fn about(turn: Quat, axis: u8) -> Quat {
    let mut out = [0.0, 0.0, 0.0, turn.w];
    out[usize::from(axis)] = turn.to_array()[usize::from(axis)];
    Vec4::from(out).try_normalize().map_or(Quat::IDENTITY, Quat::from_vec4)
}
