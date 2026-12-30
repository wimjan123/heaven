//! The fingers of somebody in front of a camera. Lengths and places are those of the hand that they are put on: what counts is how far each
//! joint bends, how far the fingers spread and where the thumb points, all against the hand itself.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};

use super::{frame, set, within};
use crate::{Human, LEFT, Pose, Posed};

/// What MediaPipe Hands and those like it find: the wrist, and then four points of each finger from its root to its tip, the thumb first.
pub const HAND_POINTS: usize = 21;
/// Radians that the root, the middle and the last joint of a finger bend, at least and at most.
const BENDS: [[f32; 2]; 3] = [[-0.5, 1.7], [-0.1, 2.0], [-0.1, 1.5]];
/// How far a finger goes aside, as a share of its length.
const SPREADS: f32 = 0.35;
/// Radians that a joint of the thumb turns at most from its rest.
const THUMB: f32 = 1.1;

/// A hand, on the same axes as the body that it belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fingers {
    pub points: [Vec3; HAND_POINTS],
    /// From 0 to 1, how much the camera sees of it now. It keeps its shape when it is out of sight for a while, but not the way it is turned.
    pub sure: f32,
}

/// The axes of a hand: X to the knuckles and Y from the little finger to the index finger.
fn axes(wrist: Vec3, index: Vec3, pinky: Vec3) -> Option<Quat> {
    frame((index + pinky) / 2.0 - wrist, index - pinky)
}

/// The three bones of a finger that bend.
fn bones(human: &Human, side: usize, finger: usize) -> Option<[u16; 3]> {
    human.fingers[side][finger].last_chunk().copied()
}

/// The axes of her own hand at rest.
fn own(human: &Human, side: usize) -> Option<Quat> {
    let root = |finger| Some(human.still.bone(bones(human, side, finger)?[0]).at);
    axes(human.still.bone(human.arm[side].end).at, root(1)?, root(4)?)
}

/// How far a part of a finger is bent to the palm, in radians.
fn bend(way: Vec3) -> f32 {
    way.z.atan2(way.x)
}

/// The turn of a part of a finger that is bent so far, in a finger that goes so far aside.
fn turned(bend: f32, aside: f32) -> Option<Quat> {
    let along = Vec3::new((1.0 - aside * aside).max(0.0).sqrt(), aside, 0.0);
    let (sin, cos) = bend.sin_cos();
    frame(along * cos + Vec3::Z * sin, along.cross(Vec3::Z))
}

impl Fingers {
    /// Out of what the camera has: metres to its right, down and away from it.
    pub fn seen(world: &[[f32; 3]]) -> Option<Self> {
        let points: &[[f32; 3]; HAND_POINTS] = world.try_into().ok()?;
        let points = points.map(|[right, down, away]| Vec3::new(right, away, -down));
        points.iter().all(|it| it.is_finite()).then_some(Self { points, sure: 1.0 })
    }

    pub(super) fn turned(&self, by: Quat) -> Self {
        Self { points: self.points.map(|it| by * it), sure: self.sure }
    }

    /// Part of the way to another one.
    pub fn blend(&self, to: &Self, share: f32) -> Self {
        Self { points: std::array::from_fn(|it| self.points[it].lerp(to.points[it], share)), sure: self.sure + (to.sure - self.sure) * share }
    }

    fn axes(&self) -> Option<Quat> {
        axes(self.points[0], self.points[5], self.points[17])
    }

    /// How far the hand is turned from hers at rest.
    pub(super) fn hand(&self, human: &Human, side: usize) -> Option<Quat> {
        Some(self.axes()? * own(human, side)?.conjugate())
    }

    /// Bends her fingers. Her hand is turned already.
    pub(super) fn lay(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize) {
        let Some((seen, rest)) = self.axes().zip(own(human, side)) else { return };
        let hand = human.turned(posed, human.arm[side].end);
        // Z goes out of the palm for both hands.
        let palm = Vec3::new(1.0, 1.0, if side == LEFT { 1.0 } else { -1.0 });
        // A turn on those axes, back on hers. For her other hand it is that of a mirror.
        let back = |turn: Quat| rest * (if side == LEFT { turn } else { Quat::from_xyzw(-turn.x, -turn.y, turn.z, turn.w) }) * rest.conjugate();
        for finger in 0..5 {
            let Some([a, b, c]) = bones(human, side, finger) else { continue };
            let own = |from: u16, to: u16| rest.conjugate() * (human.still.bone(to).at - human.still.bone(from).at).normalize_or(rest * Vec3::X) * palm;
            // Nothing says where the last bone ends, so it goes on as the one before.
            let still = [own(a, b), own(b, c), own(b, c)];
            let root = 4 * finger + 1;
            let now: [Vec3; 3] =
                std::array::from_fn(|it| seen.conjugate() * (self.points[root + it + 1] - self.points[root + it]).normalize_or(seen * Vec3::X) * palm);
            if finger == 0 {
                let mut turn = Quat::IDENTITY;
                for ((bone, still), now) in [a, b, c].into_iter().zip(still).zip(now) {
                    turn = within(turn, Quat::from_rotation_arc((turn * still).normalize(), now) * turn, THUMB);
                    set(human, pose, posed, bone, hand * back(turn));
                }
                continue;
            }
            // A finger only bends one way, so each joint counts on from the one before, also when a fist has it go all the way around.
            let (mut seen, mut before) = (0.0, 0.0);
            let bends: [f32; 3] = std::array::from_fn(|it| {
                let by = (bend(now[it]) - seen + PI * 0.7).rem_euclid(TAU) - PI * 0.7;
                seen = bend(now[it]);
                before += by.clamp(BENDS[it][0], BENDS[it][1]);
                before
            });
            let aside = now[0].y.clamp(-SPREADS, SPREADS);
            for ((bone, still), bent) in [a, b, c].into_iter().zip(still).zip(bends) {
                let Some((now, was)) = turned(bent, aside).zip(turned(bend(still), still.y)) else { continue };
                set(human, pose, posed, bone, hand * back(now * was.conjugate()));
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{RIGHT, mannequin};

    /// What a perfect camera would see of a hand.
    pub(crate) fn watch(human: &Human, posed: &Posed, side: usize) -> Fingers {
        let mut points = [posed.bone(human.arm[side].end).at; HAND_POINTS];
        for finger in 0..5 {
            let bones = bones(human, side, finger).unwrap();
            for (index, bone) in bones.into_iter().enumerate() {
                points[4 * finger + 1 + index] = posed.bone(bone).at;
            }
            let still = bones.map(|it| human.still.bone(it).at);
            points[4 * finger + 4] = points[4 * finger + 3] + human.turned(posed, bones[2]) * (still[2] - still[1]);
        }
        Fingers { points, sure: 1.0 }
    }

    /// Her hand with each finger bent by so much in every joint, and turned as a whole.
    fn bent(human: &Human, side: usize, bends: [f32; 5], whole: Quat) -> Pose {
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        set(human, &mut pose, &mut posed, human.arm[side].end, whole);
        let across = own(human, side).unwrap() * Vec3::Y;
        // The axis around which fingers go to the palm, for a left hand one way and for a right hand the other.
        let axis = across * if side == LEFT { -1.0 } else { 1.0 };
        for (finger, by) in bends.into_iter().enumerate().skip(1) {
            let mut turn = whole;
            for bone in bones(human, side, finger).unwrap() {
                turn *= Quat::from_axis_angle(axis, by);
                set(human, &mut pose, &mut posed, bone, turn);
            }
        }
        pose
    }

    #[test]
    fn her_fingers_bend_as_those_that_the_camera_sees() {
        for human in [mannequin::human(), mannequin::human_turned(mannequin::odd)] {
            for side in [LEFT, RIGHT] {
                // Open, a fist, one that points, and a hand that turned away from the camera.
                let does = [
                    ([0.0; 5], Quat::IDENTITY),
                    ([0.0, 1.4, 1.4, 1.4, 1.4], Quat::IDENTITY),
                    ([0.0, 0.0, 1.3, 1.3, 1.2], Quat::from_rotation_z(0.8)),
                    ([0.0, 0.3, 0.5, 0.7, 0.9], Quat::from_rotation_x(2.0) * Quat::from_rotation_y(0.7)),
                ];
                for (index, (bends, whole)) in does.into_iter().enumerate() {
                    let wanted = human.place(&bent(&human, side, bends, whole));
                    let seen = watch(&human, &wanted, side);
                    let mut pose = human.skeleton.rest();
                    let mut posed = human.place(&pose);
                    let hand = seen.hand(&human, side).unwrap();
                    assert!(hand.angle_between(whole) < 0.02, "hand {index} of side {side}");
                    set(&human, &mut pose, &mut posed, human.arm[side].end, hand);
                    seen.lay(&human, &mut pose, &mut posed, side);
                    for finger in 0..5 {
                        for bone in bones(&human, side, finger).unwrap() {
                            let off = posed.bone(bone).turn.angle_between(wanted.bone(bone).turn).to_degrees();
                            assert!(off < 9.0, "hand {index} of side {side}, finger {finger}: {off} degrees");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_finger_never_breaks() {
        let human = mannequin::human();
        for side in [LEFT, RIGHT] {
            // Every finger bent back all the way, which only a camera that errs sees.
            let wanted = human.place(&bent(&human, side, [-1.2; 5], Quat::IDENTITY));
            let seen = watch(&human, &wanted, side);
            let mut pose = human.skeleton.rest();
            let mut posed = human.place(&pose);
            seen.lay(&human, &mut pose, &mut posed, side);
            for finger in 1..5 {
                let [a, b, c] = bones(&human, side, finger).unwrap();
                let turn = |bone| human.turned(&posed, bone);
                assert!(turn(a).angle_between(Quat::IDENTITY) < 0.9 && turn(a).angle_between(turn(b)) < 0.4 && turn(b).angle_between(turn(c)) < 0.4);
            }
        }
        // Points that lie on top of each other say nothing.
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        Fingers { points: [Vec3::ONE; HAND_POINTS], sure: 1.0 }.lay(&human, &mut pose, &mut posed, LEFT);
        assert_eq!(pose, human.skeleton.rest());
        assert!(Fingers::seen(&[[f32::NAN; 3]; HAND_POINTS]).is_none() && Fingers::seen(&[[0.0; 3]; 3]).is_none());
    }
}
