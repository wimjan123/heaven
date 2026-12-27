use glam::{Quat, Vec3};

use super::{
    Human, Limits, Missed, Pivot, Pose, Posed, Stand, Why,
    arm::{Bend, project},
};
use crate::{AHEAD, LEFT, anatomy, heading};

impl Pivot {
    /// Centre of this part of the sole, in metres in the world. The edges agree with the footprint in crate::mass.
    pub fn point(self, human: &Human, posed: &Posed, side: usize) -> Vec3 {
        let [heel, ball] = human.sole(posed, side);
        let [a, b] = human.sole(&human.still, side);
        match self {
            Self::Toe => ball + human.turned(posed, human.ball[side]) * (b - a) * 0.56,
            Self::Ball => ball,
            Self::Heel => heel - human.turned(posed, human.leg[side].end) * (b - a) * 0.375,
        }
    }
}

/// Keep the sole on its pivot. A tight boot carries the knee with it, moving the hips only as far as the thigh requires.
/// Returns the displacement of the pelvis in world metres. Replant the other foot if it moved.
pub fn stand_on(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, stand: &Stand, limits: &Limits) -> Result<Vec3, Missed> {
    let leg = human.leg[side];
    let [a, b, c] = leg.joints(&human.still);
    let [upper, lower] = [a.distance(b), b.distance(c)];
    let ahead = (human.still.bone(human.ball[side]).at - c).with_z(0.0).normalize_or(AHEAD);
    let ball = human.ball[side];
    let toes = (human.still.bone(leg.end).turn.conjugate() * human.still.bone(ball).turn).normalize();
    if !stand.planted {
        // Preserve the animated leg, including its twist. Correct the small rest angle
        // between a vertical boot and the actual shin on this skeleton.
        let upright = Quat::from_rotation_arc(Vec3::Z, (b - c).normalize());
        let turn = human.turned(posed, leg.middle) * upright;
        human.stand(pose, posed, leg.end, turn * human.still.bone(leg.end).turn);
        pose.bone(ball).turn = toes;
        pose.place(&human.skeleton, posed);
        return Ok(Vec3::ZERO);
    }
    let pitch = if stand.pivot == Pivot::Heel { -stand.lifts } else { stand.lifts };
    let flat = stand.flat * Quat::from_rotation_x(pitch);
    let turn = flat * Quat::from_rotation_z(-heading(ahead));
    let offset = turn * (c - stand.pivot.point(human, &human.still, side));
    let ankle = stand.at + offset;
    let hip = posed.bone(leg.root).at;
    let forward = flat * AHEAD;
    let bend = Bend::new([upper, lower], hip, ankle, forward);
    // The leg may already be straight while the foot is still turning around a reachable pivot.
    let far = hip.distance(stand.at) - (upper + lower + offset.length());
    if far > 0.00001 {
        return Err(Missed { side, why: Why::Leg, by: far });
    }
    let up = flat * Vec3::Z;
    let inside = forward.cross(up) * if side == LEFT { 1.0 } else { -1.0 };
    let shin = (bend.joints[1] - bend.joints[2]).normalize();
    let allowed = |angle: f32, [low, high]: [f32; 2]| {
        let margin = ((high - low) * 0.5).clamp(0.0, 0.01);
        angle.clamp((low + margin).to_radians(), (high - margin).to_radians())
    };
    let flex = allowed(shin.dot(forward).atan2(shin.dot(up)), limits.ankle_bends);
    let tilt = allowed(shin.dot(inside).clamp(-1.0, 1.0).asin(), limits.ankle_tilts);
    let knee = ankle + lower * ((up * flex.cos() + forward * flex.sin()) * tilt.cos() + inside * tilt.sin());
    // When the toes lift, the constrained knee can fall behind the hip. Move the hip back
    // with the cuff rather than reversing the knee. Keep the bend in the plane of the boot.
    let shin = (knee - ankle).normalize();
    let ahead = project(forward, shin);
    let angle = (knee - hip).dot(ahead).atan2((hip - knee).dot(shin)).clamp(0.0, 2.6);
    let root = knee + upper * (shin * angle.cos() - ahead * angle.sin());
    human.shift(pose, root - hip);
    let pole = project(ahead, (ankle - root).normalize());
    let bend = Bend { joints: [root, knee, ankle], pole };
    bend.put(human, pose, leg, posed.bone(human.pelvis).turn, turn);
    pose.bone(ball).turn = toes;
    pose.place(&human.skeleton, posed);
    let by = limits.beyond_ankle(&anatomy::ankle(human, posed, side));
    if by > 0.001 { Err(Missed { side, why: Why::Ankle, by }) } else { Ok(root - hip) }
}
