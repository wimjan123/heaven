//! A head and eyes that find somebody.

use std::f32::consts::PI;

use glam::{Quat, Vec2, Vec3};

use crate::{
    Pose, Posed,
    human::{AHEAD, Human, LEFT, heading},
};

use super::Spring;

/// The part of a look that the eyes do, so that a head never points at somebody like a lamp.
const EYES: f32 = 0.14;
/// Degrees that a neck turns to the side and up, against the chest.
const NECK: Vec2 = Vec2::new(74.0, 32.0);
/// Somebody further behind her than this she lets go.
const GIVE_UP: f32 = 112.0;
/// How much each bone adds, from the head down, and how fast a head gets there.
const SHARES: [f32; 6] = [0.29, 0.18, 0.18, 0.15, 0.12, 0.08];
const QUICK: f32 = 9.0;

/// Where the eyes of somebody are and how far they go.
#[derive(Clone, Copy, Debug)]
pub struct Eyes {
    /// The middle between them at rest.
    pub middle: Vec3,
    /// Half of what lies between them.
    pub apart: f32,
    /// Where each pupil points without any number, in degrees to her left and up.
    pub pupils: [Vec2; 2],
    /// How far a face turns an eye: outward, inward, up and down. And how far a pupil points outward when it looks straight at you.
    pub reach: [f32; 4],
    pub outward: f32,
}

impl Default for Eyes {
    fn default() -> Self {
        Self { middle: Vec3::new(0.0, -0.08, 1.6), apart: 0.031, pupils: [Vec2::ZERO; 2], reach: [42.0, 37.0, 30.0, 40.0], outward: 3.0 }
    }
}

/// The numbers of a face that aim its eyes, in the order of [`Eyes::aim`].
pub const AIMS: [&str; 8] = [
    "CTRL_expressions_eyeLookLeftL",
    "CTRL_expressions_eyeLookRightL",
    "CTRL_expressions_eyeLookUpL",
    "CTRL_expressions_eyeLookDownL",
    "CTRL_expressions_eyeLookLeftR",
    "CTRL_expressions_eyeLookRightR",
    "CTRL_expressions_eyeLookUpR",
    "CTRL_expressions_eyeLookDownR",
];

impl Eyes {
    /// Aims both eyes at a point on the axes of the body, as far as they go.
    pub fn aim(&self, human: &Human, posed: &Posed, at: Vec3) -> [f32; 8] {
        let (head, still) = (posed.bone(human.head()), human.still.bone(human.head()));
        let turned = head.turn * still.turn.conjugate();
        // The point as the face has it, on the axes of the rest pose.
        let seen = turned.conjugate() * (at - head.at) + still.at;
        let mut out = [0.0; 8];
        let mut much = 1.0f32;
        for side in 0..2 {
            let outward = if side == LEFT { 1.0 } else { -1.0 };
            let look = (seen - self.middle - Vec3::X * outward * self.apart).normalize_or(AHEAD);
            let turn = look.x.atan2(-look.y) + (outward * self.outward).to_radians();
            let height = look.z.clamp(-1.0, 1.0).asin();
            let [a, b] = self.pupils[side].to_array().map(f32::to_radians);
            let (x, y, z) = (a.sin() * b.cos(), a.cos() * b.cos(), b.sin());
            let up = (height.sin() / y.hypot(z)).clamp(-1.0, 1.0).asin() - z.atan2(y);
            let left = around(turn - x.atan2(up.cos() * y - up.sin() * z)).to_degrees();
            let up = up.to_degrees();
            // What is out of reach they let go, instead of showing only white.
            much = much.min(1.0 - smooth((left.abs() - 27.0) / 14.0)).min(1.0 - smooth((up.abs() - 24.0) / 12.0));
            let [far, near, high, low] = self.reach;
            let (to_left, to_right) = if side == LEFT { (far, near) } else { (near, far) };
            out[4 * side..4 * side + 4].copy_from_slice(&[left / to_left, -left / to_right, up / high, -up / low].map(|it| it.clamp(0.0, 1.0)));
        }
        out.map(|value| value * much)
    }
}

pub fn around(angle: f32) -> f32 {
    (angle + PI).rem_euclid(2.0 * PI) - PI
}

/// How far a head has turned from what the body asks: to the left and up, in degrees.
#[derive(Clone, Debug, Default)]
pub struct Look {
    turn: Spring<Vec2>,
}

impl Look {
    /// Turns the head towards `at`, on the axes of the body, as far as `much` says. `still` is how much of the turn stays out of
    /// it: 1 for a staging whose head already looks there.
    pub fn turn(&mut self, human: &Human, eyes: &Eyes, at: Option<(Vec3, f32)>, dt: f32, pose: &mut Pose, posed: &mut Posed) {
        let head = *posed.bone(human.head());
        let face = human.turned(posed, human.head()) * AHEAD;
        let (yaw, pitch) = (heading(face).to_degrees(), face.z.clamp(-1.0, 1.0).asin().to_degrees());
        let mut goal = Vec2::ZERO;
        if let Some((at, much)) = at.filter(|(_, much)| *much > 0.0) {
            let from = head.at + human.turned(posed, human.head()) * (eyes.middle - human.still.bone(human.head()).at);
            let way = at - from;
            let (left, up) = (heading(way).to_degrees(), way.z.atan2(way.truncate().length()).to_degrees());
            let front = heading(human.turned(posed, human.chest()) * AHEAD).to_degrees();
            let degrees = |angle: f32| around(angle.to_radians()).to_degrees();
            let (mine, far) = (degrees(yaw - front), degrees(left - front).abs());
            // Not over her shoulder into her back.
            let here = much * (1.0 - smooth((far - GIVE_UP + 14.0) / 14.0));
            let turn = (mine + degrees(left - yaw) * (1.0 - EYES)).clamp(-NECK.x, NECK.x) - mine;
            goal = Vec2::new(turn, ((up - pitch) * (1.0 - EYES)).clamp(-NECK.y, NECK.y)) * here;
        }
        let gone = self.turn.go(goal, QUICK, dt);
        if gone.length() < 0.02 {
            return;
        }
        let ears = Quat::from_rotation_z((yaw + gone.x).to_radians()) * Vec3::X;
        let bones: Vec<u16> = human.spine.iter().chain(&human.neck).copied().collect();
        let first = bones.len().saturating_sub(SHARES.len());
        for (bone, share) in bones[first..].iter().zip(SHARES.iter().rev()) {
            let turn = Quat::from_axis_angle(ears, (-gone.y * share).to_radians()) * Quat::from_rotation_z((gone.x * share).to_radians());
            human.stand(pose, posed, *bone, turn * posed.bone(*bone).turn);
            pose.place(&human.skeleton, posed);
        }
    }
}

pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
