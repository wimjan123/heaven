//! Recorded walk cycle with hip, torso, arm and foot motion. Distances are relative to leg length.

use glam::{EulerRot, Quat, Vec3};

use crate::{
    Pose, Posed,
    human::{Human, LEFT, RIGHT},
    retarget::{RELAXED, close, steady},
    take::{Take, Touch},
};

/// The people who were recorded held their arms away from a suit with markers. In degrees.
const ARMS_IN: f32 = 9.0;
/// Chest angle measured in an upright walk.
const UPRIGHT: f32 = -3.0;

/// Rows go over one round, which begins when the left foot lands. The rows of a foot begin when that foot lands itself.
#[derive(Clone, Debug, Default)]
pub struct Stroll {
    /// Of a whole round, in lengths of a leg.
    pub stride: f32,
    pub seconds: f32,
    /// To the right, ahead and up.
    pub hips: Vec<Vec3>,
    /// Degrees to the left, down to the right and forward.
    pub pelvis: Vec<Vec3>,
    pub chest: Vec<Vec3>,
    /// Degrees that it leans forward.
    pub head: Vec<f32>,
    /// Where each upper arm and forearm points from the chest: right, ahead and up.
    pub upper: [Vec<Vec3>; 2],
    pub lower: [Vec<Vec3>; 2],
    /// Aside, ahead as a share of the stride, up, and the degrees that the heel is higher than the toes.
    pub foot: [Vec<[f32; 4]>; 2],
    /// The part of a round after which a foot leaves the ground.
    pub leaves: [f32; 2],
    pub width: [f32; 2],
    pub toe_out: [f32; 2],
}

/// A row that goes round, between two of its values.
fn round<T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>>(rows: &[T], phase: f32) -> T {
    let at = phase.rem_euclid(1.0) * rows.len() as f32;
    let first = at as usize % rows.len();
    let share = at.fract();
    rows[first] * (1.0 - share) + rows[(first + 1) % rows.len()] * share
}

/// Right, ahead and up as we count them, for somebody who looks along minus Y.
fn ours(way: Vec3) -> Vec3 {
    Vec3::new(-way.x, -way.y, way.z)
}

/// A turn from degrees to the left, down to the right and forward.
fn leaned(angles: Vec3) -> Quat {
    let [left, right, ahead] = angles.to_array().map(f32::to_radians);
    // To the left goes against the clock from above, and forward goes about her left side.
    Quat::from_euler(EulerRot::ZYX, left, -right, ahead)
}

impl Stroll {
    /// One walk out of several, by their shares.
    pub fn mixed(parts: &[(Self, f32)]) -> Option<Self> {
        let total: f32 = parts.iter().map(|(_, share)| share).sum();
        let (first, _) = parts.first()?;
        let long = first.hips.len();
        let sum = |of: &dyn Fn(&Self) -> f32| parts.iter().map(|(walk, share)| of(walk) * share).sum::<f32>() / total;
        let rows = |of: &dyn Fn(&Self) -> &Vec<Vec3>| {
            (0..long).map(|row| parts.iter().map(|(walk, share)| of(walk)[row] * *share).sum::<Vec3>() / total).collect::<Vec<_>>()
        };
        if total <= 0.0 || parts.iter().any(|(walk, _)| walk.hips.len() != long) {
            return None;
        }
        Some(Self {
            stride: sum(&|it| it.stride),
            seconds: sum(&|it| it.seconds),
            hips: rows(&|it| &it.hips),
            pelvis: rows(&|it| &it.pelvis),
            chest: rows(&|it| &it.chest),
            head: (0..long).map(|row| sum(&|it| it.head[row])).collect(),
            upper: [0, 1].map(|side| rows(&|it| &it.upper[side])),
            lower: [0, 1].map(|side| rows(&|it| &it.lower[side])),
            foot: [0, 1].map(|side| (0..long).map(|row| std::array::from_fn(|at| sum(&|it| it.foot[side][row][at]))).collect()),
            leaves: [0, 1].map(|side| sum(&|it| it.leaves[side])),
            width: [0, 1].map(|side| sum(&|it| it.width[side])),
            toe_out: [0, 1].map(|side| sum(&|it| it.toe_out[side])),
        })
    }

    /// `rounds` rounds of it on somebody, over the ground and with the feet marked that stand.
    pub fn take(&self, human: &Human, rounds: usize, fps: f32) -> Take {
        let leg = human.leg_length();
        let frames = (rounds as f32 * self.seconds * fps).round().max(1.0) as usize;
        let still = |bone: u16| *human.still.bone(bone);
        let ankle = still(human.leg[LEFT].end).at.z;
        let mut base = human.skeleton.rest();
        close(human, LEFT, RELAXED, &mut base);
        close(human, RIGHT, RELAXED, &mut base);
        let level = self.head.iter().sum::<f32>() / self.head.len() as f32;
        let mut out = Take::new(human.skeleton.clone(), fps, Vec::with_capacity(frames + 1));
        for frame in 0..=frames {
            let whole = frame as f32 / frames as f32 * rounds as f32;
            let phase = whole.fract();
            let mut pose = base.clone();
            let mut posed = human.place(&pose);
            let set = |pose: &mut Pose, posed: &mut Posed, bone: u16, turn: Quat| {
                human.stand(pose, posed, bone, turn * still(bone).turn);
                pose.place(&human.skeleton, posed);
            };
            let chest = round(&self.chest, phase);
            let (pelvis, chest) = (leaned(round(&self.pelvis, phase)), leaned(Vec3::new(chest.x, chest.y, 0.7 * (chest.z - UPRIGHT))));
            set(&mut pose, &mut posed, human.pelvis, pelvis);
            for (index, bone) in human.spine.iter().enumerate() {
                set(&mut pose, &mut posed, *bone, pelvis.slerp(chest, (index + 1) as f32 / human.spine.len() as f32));
            }
            // She looks where she goes, and nods a little with every step.
            let head = leaned(Vec3::Z * 0.6 * (round(&self.head, phase) - level));
            for (index, bone) in human.neck.iter().enumerate() {
                set(&mut pose, &mut posed, *bone, chest.slerp(head, (index + 1) as f32 / human.neck.len() as f32));
            }
            let hips = round(&self.hips, phase);
            let travelled = self.stride * whole;
            let goal = ours(Vec3::new(hips.x, hips.y + travelled, 0.0)) * leg + Vec3::Z * (ankle + leg * (1.0 + hips.z));
            human.shift(&mut pose, goal - human.hips(&posed));
            pose.place(&human.skeleton, &mut posed);
            let mut touch = Touch::NONE;
            for side in [LEFT, RIGHT] {
                self.arm(human, side, phase, chest, &mut pose, &mut posed);
                let (ankle, foot, toes, stands) = self.foot(human, side, whole);
                human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, ankle, foot * still(human.leg[side].end).turn);
                set(&mut pose, &mut posed, human.ball[side], toes);
                touch = Touch(touch.0 | stands.0);
            }
            out.poses.push(pose);
            out.touches.push(touch);
        }
        steady(&mut out.poses);
        out
    }

    fn arm(&self, human: &Human, side: usize, phase: f32, chest: Quat, pose: &mut Pose, posed: &mut Posed) {
        let limb = human.arm[side];
        let [a, b, c] = limb.joints(&human.still);
        // Closer to her sides about the way she goes, for both sides towards the middle.
        let inwards = Quat::from_rotation_y(if side == LEFT { ARMS_IN } else { -ARMS_IN }.to_radians());
        let way = |rows: &[Vec3]| chest * inwards * ours(round(rows, phase)).normalize();
        let still = [b - a, c - b].map(Vec3::normalize);
        let upper = Quat::from_rotation_arc((chest * still[0]).normalize(), way(&self.upper[side])) * chest;
        let lower = Quat::from_rotation_arc((upper * still[1]).normalize(), way(&self.lower[side])) * upper;
        for (bone, turn) in [(limb.root, upper), (limb.middle, lower), (limb.end, lower)] {
            human.stand(pose, posed, bone, turn * human.still.bone(bone).turn);
            pose.place(&human.skeleton, posed);
        }
    }

    /// Where the ankle is, how the foot and its toes stand, and what of it is on the ground.
    fn foot(&self, human: &Human, side: usize, whole: f32) -> (Vec3, Quat, Quat, Touch) {
        let leg = human.leg_length();
        let (ankle, ball) = (*human.still.bone(human.leg[side].end), *human.still.bone(human.ball[side]));
        // Its own clock, which begins when it lands, and how many rounds it has landed before.
        let own = whole - if side == LEFT { 0.0 } else { 0.5 };
        let (landed, phase) = (own.floor(), own.rem_euclid(1.0));
        let rows = &self.foot[side];
        let at = phase * rows.len() as f32;
        let (first, share) = (at as usize % rows.len(), at.fract());
        // The next round begins one stride further.
        let next = if first + 1 == rows.len() {
            let mut row = rows[0];
            row[1] += 1.0;
            row
        } else {
            rows[first + 1]
        };
        let [aside, ahead, up, tilt]: [f32; 4] = std::array::from_fn(|index| rows[first][index] + (next[index] - rows[first][index]) * share);
        let out = if side == LEFT { -1.0 } else { 1.0 };
        let yaw = Quat::from_rotation_z(-out * self.toe_out[side].to_radians());
        let pitch = Quat::from_rotation_x(tilt.to_radians());
        let begin = self.stride * (landed + if side == LEFT { 0.0 } else { 0.5 });
        let planted = ours(Vec3::new(out * self.width[side], begin, 0.0)) * leg + yaw * flat(ball.at - ankle.at);
        let toes = planted + ours(Vec3::new(aside, ahead * self.stride, up.max(0.0))) * leg + Vec3::Z * ball.at.z;
        let turn = yaw * pitch;
        let stands = phase < self.leaves[side];
        // While the heel comes up the toes stay flat.
        let bent = if stands && tilt > 0.0 { yaw } else { turn };
        let mut touch = Touch::NONE;
        if stands && tilt.abs() < 3.0 {
            touch = touch.with(Touch::HEEL[side]);
        }
        if stands && tilt > -3.0 {
            touch = touch.with(Touch::BALL[side]);
        }
        (toes - turn * (ball.at - ankle.at), turn, bent * ball.turn, touch)
    }

    /// How fast somebody goes who walks like this, in metres a second.
    pub fn speed(&self, human: &Human) -> f32 {
        self.stride * human.leg_length() / self.seconds
    }
}

fn flat(way: Vec3) -> Vec3 {
    Vec3::new(way.x, way.y, 0.0)
}
