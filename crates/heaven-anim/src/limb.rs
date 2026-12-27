//! An arm or a leg: two bones that bring a third one to where it has to be.

use glam::{Quat, Vec3};

use crate::{Place, Pose, Posed, Skeleton};

/// Straighter than this a knee snaps.
const STRAIGHT: f32 = 0.9985;
/// Metres that a knee has to stand out before it alone says which way it points. A straight leg has no such way of its own.
const CLEAR: f32 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limb {
    pub root: u16,
    pub middle: u16,
    pub end: u16,
    /// Where the knee or elbow points when the limb is straight, on the axes of the first bone.
    pub pole: Vec3,
    /// A knee only bends one way. An elbow can point anywhere, because a recorded arm may be turned about itself.
    pub hinge: bool,
}

impl Limb {
    /// Of both bones together.
    pub fn length(&self, posed: &Posed) -> f32 {
        let [a, b, c] = self.joints(posed);
        a.distance(b) + b.distance(c)
    }

    /// As far as it reaches without snapping straight.
    pub fn longest(&self, posed: &Posed) -> f32 {
        self.length(posed) * STRAIGHT
    }

    pub fn joints(&self, posed: &Posed) -> [Vec3; 3] {
        [self.root, self.middle, self.end].map(|bone| posed.bone(bone).at)
    }

    /// Degrees that the middle joint is bent. 0 is straight.
    pub fn bend(&self, posed: &Posed) -> f32 {
        let [a, b, c] = self.joints(posed);
        (b - a).angle_between(c - b).to_degrees()
    }

    /// Brings the end to `goal` and gives it the turn `turn`, both on the axes of the body. The elbow or knee stays on the side
    /// where it is. `posed` is `pose` before and after. Returns by how much the limb is too short.
    pub fn reach(&self, skeleton: &Skeleton, pose: &mut Pose, posed: &mut Posed, goal: Vec3, turn: Quat) -> f32 {
        self.reach_within(skeleton, pose, posed, goal, turn, self.longest(posed), CLEAR)
    }

    /// The same for a limb that may go straighter, because it was so already. A knee that stands out further than `clear` metres keeps
    /// its own way.
    #[allow(clippy::too_many_arguments)]
    pub fn reach_within(&self, skeleton: &Skeleton, pose: &mut Pose, posed: &mut Posed, goal: Vec3, turn: Quat, longest: f32, clear: f32) -> f32 {
        let [a, b, c] = self.joints(posed);
        let (upper, lower) = (a.distance(b), b.distance(c));
        let way = (goal - a).normalize_or(c - a);
        let asked = goal.distance(a);
        let far = asked.clamp((upper - lower).abs() + 1e-3, longest.min(upper + lower));
        // The whole limb swings along first, so the side of the elbow comes with it.
        let swing = Quat::from_rotation_arc((c - a).normalize_or(way), way);
        let old = swing * (b - a);
        let across = |way_: Vec3| way_ - way * way_.dot(way);
        let out = across(old);
        let own = across(swing * posed.bone(self.root).turn * self.pole).normalize_or_zero();
        let clear = (if self.hinge { out.dot(own) } else { out.length() } / clear).clamp(0.0, 1.0);
        let side = own.lerp(out.normalize_or(own), clear).normalize_or(own);
        let along = (upper * upper - lower * lower + far * far) / (2.0 * far);
        let knee = way * along + side * (upper * upper - along * along).max(0.0).sqrt();
        let first = Quat::from_rotation_arc(old.normalize_or(way), knee.normalize_or(way)) * swing;
        let shin = first * (c - b);
        let second = Quat::from_rotation_arc(shin.normalize_or(way), (way * far - knee).normalize_or(way)) * first;
        let turns = [first * posed.bone(self.root).turn, second * posed.bone(self.middle).turn, turn];
        let mut parent = skeleton.parent(self.root).map_or(Place::HERE, |bone| *posed.bone(bone));
        for (bone, turn) in [self.root, self.middle, self.end].into_iter().zip(turns) {
            pose.bone(bone).turn = (parent.turn.conjugate() * turn).normalize();
            parent = pose.bones()[usize::from(bone)].within(&parent);
        }
        pose.place(skeleton, posed);
        (asked - far).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limb_reaches_its_goal_and_keeps_the_side_of_its_knee() {
        let down = Place::new(Vec3::new(0.0, 0.05, -0.4), Quat::from_rotation_x(0.1));
        let leg = Skeleton::new(
            vec!["thigh".into(), "calf".into(), "foot".into()],
            vec![None, Some(0), Some(1)],
            vec![Place::new(Vec3::Z, Quat::from_rotation_x(0.2)), down, down],
        )
        .unwrap();
        let limb = Limb { root: 0, middle: 1, end: 2, pole: Vec3::Y, hinge: true };
        let mut pose = leg.rest();
        let mut posed = pose.placed(&leg);
        let turn = Quat::from_rotation_z(0.4);
        let goal = Vec3::new(0.2, -0.1, 0.45);
        assert_eq!(limb.reach(&leg, &mut pose, &mut posed, goal, turn), 0.0);
        assert!(posed.bone(2).at.distance(goal) < 1e-4, "{} is not {goal}", posed.bone(2).at);
        assert!(posed.bone(2).turn.angle_between(turn) < 1e-3);
        assert!((pose.bones()[1].at - down.at).length() < 1e-6, "bones keep their length");
        assert!(limb.reach(&leg, &mut pose, &mut posed, Vec3::new(0.0, 0.0, -2.0), turn) > 1.0, "it says when it falls short");
    }

    #[test]
    fn a_knee_that_was_stretched_too_far_bends_forward_again() {
        let row =
            [Place::new(Vec3::Z, Quat::IDENTITY), Place::new(Vec3::new(0.0, 0.0, -0.4), Quat::IDENTITY), Place::new(Vec3::new(0.0, 0.0, -0.4), Quat::IDENTITY)];
        let leg = Skeleton::new(vec!["thigh".into(), "calf".into(), "foot".into()], vec![None, Some(0), Some(1)], row.to_vec()).unwrap();
        let limb = Limb { root: 0, middle: 1, end: 2, pole: Vec3::NEG_Y, hinge: true };
        let mut pose = leg.rest();
        pose.bone(0).turn = Quat::from_rotation_x(0.05);
        pose.bone(1).turn = Quat::from_rotation_x(-0.1);
        let mut posed = pose.placed(&leg);
        for bend in [Quat::from_rotation_x(0.1), Quat::from_rotation_x(-0.1)] {
            pose.bone(1).turn = bend;
            pose.place(&leg, &mut posed);
            limb.reach(&leg, &mut pose, &mut posed, Vec3::new(0.0, 0.0, 0.3), Quat::IDENTITY);
            assert!(posed.bone(1).at.y < -0.1, "{}", posed.bone(1).at);
        }
    }
}
