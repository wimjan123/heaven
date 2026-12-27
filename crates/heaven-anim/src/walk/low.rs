//! Somebody crouches: his own recordings of how he waits and goes, with his hips as low as they have them. His feet are planned like
//! those of anybody who walks.

use glam::{Vec2, Vec3};

use crate::{
    Pose,
    human::{AHEAD, Human, LEFT, RIGHT},
    take::Take,
};

use super::{Round, Walker, round::sole, smooth};

/// How fast he goes down and comes up, a second.
const LOWERS: f32 = 9.0;
/// How much of the way up he comes while he turns.
const RISES: f32 = 0.38;

#[derive(Clone, Debug)]
pub struct Low {
    pub idle: Take,
    /// Ahead, to his left, back and to his right.
    pub walk: [Round; 4],
    /// The ball of each foot against his hips while he waits, how far it points outward and how far its heel is up.
    stance: [(Vec2, f32, f32); 2],
}

impl Low {
    /// `up` is how much higher than recorded his hips are while he waits.
    pub fn new(human: &Human, mut idle: Take, walk: [Round; 4], up: f32) -> Self {
        let posed = human.place(&idle.poses[0]);
        let stance = [LEFT, RIGHT].map(|side| {
            let (_, ball, pitch) = sole(human, &posed, side);
            (ball.truncate(), crate::heading((human.turned(&posed, human.leg[side].end) * AHEAD).with_z(0.0)), pitch.max(0.0))
        });
        idle.poses.iter_mut().for_each(|pose| human.shift(pose, Vec3::Z * up));
        Self { idle, walk, stance }
    }
}

impl Walker {
    pub(super) fn goes_low(&mut self, dt: f32) {
        if !self.crouches && self.low.at == 0.0 || self.moves.low.is_none() {
            return;
        }
        // Whoever turns around comes up a little for it, or his knees would go over the ground.
        let turns = RISES * smooth((self.hips.speed.abs() - 0.8) / 2.0);
        self.low.go(if self.crouches { 1.0 - turns } else { 0.0 }, LOWERS, dt);
        if !self.crouches && self.low.at < 0.002 {
            self.low = Default::default();
        }
        // Where his feet found room before was for somebody who stands.
        self.kept = Default::default();
    }

    /// Where the ball of a foot is against him when he waits, and how far it points outward.
    pub(super) fn stance(&self, side: usize) -> (Vec2, f32) {
        let (ball, turn) = self.moves.stance(side);
        let much = self.low.at.clamp(0.0, 1.0);
        match &self.moves.low {
            Some(low) if much > 0.0 => (ball.lerp(low.stance[side].0, much), turn + (low.stance[side].1 - turn) * much),
            _ => (ball, turn),
        }
    }

    /// The pose of somebody who waits, as far down as he is.
    pub(super) fn waits_low(&self, pose: &mut Pose) {
        let much = self.low.at.clamp(0.0, 1.0);
        if let Some(low) = self.moves.low.as_deref().filter(|_| much > 0.0) {
            let mut other = pose.clone();
            low.idle.fill(self.seconds % low.idle.seconds().max(0.1), &mut other);
            pose.blend(&other, much);
        }
    }

    /// He waits with the heel of the foot behind him off the ground.
    pub(super) fn heel_low(&mut self, side: usize, dt: f32) {
        let much = self.low.at.clamp(0.0, 1.0);
        if let Some(low) = self.moves.low.as_deref().filter(|_| much > 0.0) {
            let goal = low.stance[side].2 * much;
            self.feet[side].pitch += goal * (1.0 - (-dt * 9.0).exp());
        }
    }
}
