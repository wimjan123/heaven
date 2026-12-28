//! From one source of motion to another without a jump, such as from a scene to somebody who walks on by herself.

use glam::{Affine3A, Quat, Vec3};

use crate::{
    Place, Pose, Posed,
    human::{Human, LEFT, RIGHT},
};

use super::look::smooth;

/// Further than this apart, in metres, it is a cut and nobody was meant to see it.
const CUT: f32 = 0.6;
/// How high a foot comes up that has to stand somewhere else, and how far it has to go for that, in metres.
const HIGH: f32 = 0.055;
const STEP: f32 = 0.05;

/// What still has to melt away. Keep one for each person, tell it every pose that was shown, and begin it when the source changes.
#[derive(Clone, Debug, Default)]
pub struct Melt {
    shown: Option<Pose>,
    from: Option<From>,
    age: f32,
    seconds: f32,
}

#[derive(Clone, Debug)]
struct From {
    offsets: Vec<Place>,
    feet: [Place; 2],
}

impl Melt {
    /// From the next pose on somebody else decides. What differs is gone after `seconds`.
    pub fn begin(&mut self, seconds: f32) {
        self.from = None;
        self.age = 0.0;
        self.seconds = seconds;
    }

    /// What she stands on goes somewhere and takes her along.
    pub fn carry(&mut self, root: u16, by: &Affine3A) {
        let (_, turn, _) = by.to_scale_rotation_translation();
        let go = |place: &mut Place| (place.at, place.turn) = (by.transform_point3(place.at), (turn * place.turn).normalize());
        self.shown.iter_mut().for_each(|pose| go(pose.bone(root)));
        self.from.iter_mut().for_each(|from| from.feet.iter_mut().for_each(go));
    }

    /// Whether anything is left of the pose before.
    pub fn melts(&self) -> bool {
        self.seconds > 0.0
    }

    /// Lays what is left of the pose before over a new one. Both have their root in the world.
    pub fn pass(&mut self, human: &Human, dt: f32, pose: &mut Pose) {
        self.pass_with(human, dt, pose, smooth);
    }

    /// The upper body can follow its own timing while the feet still take one step after the other.
    pub(crate) fn pass_with(&mut self, human: &Human, dt: f32, pose: &mut Pose, ease: fn(f32) -> f32) {
        if self.seconds > 0.0 {
            if self.from.is_none() {
                let before =
                    self.shown.take().filter(|before| before.bones()[usize::from(human.root)].at.distance(pose.bones()[usize::from(human.root)].at) < CUT);
                let Some(before) = before else {
                    self.seconds = 0.0;
                    self.shown = Some(pose.clone());
                    return;
                };
                let posed = human.place(&before);
                self.from = Some(From {
                    offsets: before
                        .bones()
                        .iter()
                        .zip(pose.bones())
                        .map(|(old, new)| Place::new(old.at - new.at, short(old.turn * new.turn.conjugate())))
                        .collect(),
                    feet: [LEFT, RIGHT].map(|side| *posed.bone(human.leg[side].end)),
                });
            } else {
                self.age += dt;
            }
            let share = self.age / self.seconds;
            if share >= 1.0 {
                self.seconds = 0.0;
                self.from = None;
            } else if let Some(from) = &self.from {
                lay(human, from, share, ease(share), pose);
            }
        }
        self.shown = Some(pose.clone());
    }
}

fn short(turn: Quat) -> Quat {
    if turn.w < 0.0 { -turn } else { turn }
}

fn lay(human: &Human, from: &From, share: f32, body: f32, pose: &mut Pose) {
    let mut posed = Posed::default();
    pose.place(&human.skeleton, &mut posed);
    let feet = [LEFT, RIGHT].map(|side| *posed.bone(human.leg[side].end));
    let left = 1.0 - body;
    for (bone, off) in from.offsets.iter().enumerate() {
        let own = pose.bone(bone as u16);
        own.turn = (Quat::IDENTITY.slerp(off.turn, left) * own.turn).normalize();
        own.at += off.at * left;
    }
    pose.place(&human.skeleton, &mut posed);
    for side in [LEFT, RIGHT] {
        // One foot after the other, and each of them as a step and not as a slide. A foot that hardly has to move just goes.
        let own = smooth((share - 0.48 * side as f32) / 0.5);
        let (a, b) = (from.feet[side], feet[side]);
        let far = (b.at - a.at).with_z(0.0).length();
        let up = HIGH * smooth(far / STEP) * (std::f32::consts::PI * own).sin().max(0.0).sqrt();
        let goal = a.at.lerp(b.at, own) + Vec3::Z * up;
        human.leg[side].reach(&human.skeleton, pose, &mut posed, goal, a.turn.slerp(b.turn, own));
    }
}
