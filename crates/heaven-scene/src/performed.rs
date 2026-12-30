//! What somebody performs right now in front of a camera, on one of the cast. A face replaces that of the staging, and its head turns on top of
//! how she was staged. A body replaces as much of hers as the camera sees.

use std::{collections::BTreeMap, sync::Arc};

use glam::Quat;
use heaven_anim::{Human, Pose, Shell, Watched};
use heaven_clip::Seen;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Performed {
    /// Her name in the cast.
    pub who: String,
    /// From 0 to 1, by the whole name of the control. Without any she keeps her own face.
    pub curves: Option<BTreeMap<String, f32>>,
    /// How the head is turned against one that looks straight ahead, for somebody who faces [`heaven_anim::AHEAD`].
    pub head: Option<Quat>,
    pub body: Option<Watched>,
    /// The second of the scene at which she began. From there she goes where the body goes, whatever the staging does with her meanwhile.
    /// Without it she begins anew from where she is staged now.
    pub from: Option<f64>,
    /// A whole recording of a body, instead of one moment of it. It has the head as well, with the hands where they lay on it, so `head` is
    /// not asked then.
    pub acted: Option<Acted>,
}

/// Where a recording of a body is.
#[derive(Clone, Debug)]
pub struct Acted {
    pub seen: Arc<Seen>,
    /// Of the recording.
    pub second: f64,
    /// She goes along with the steps, and does not stay on her spot.
    pub walks: bool,
}

impl PartialEq for Acted {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.seen, &other.seen) && (self.second, self.walks) == (other.second, other.walks)
    }
}

impl Performed {
    /// Every control of a face that a camera sees is hers now. The others rest, and so does what the voice asks of her mouth.
    pub(crate) fn lay(&self, controls: &[String], face: &mut [f32]) {
        let Some(curves) = &self.curves else { return };
        for (name, value) in controls.iter().zip(face).filter(|it| it.0.starts_with("CTRL_expressions_")) {
            *value = curves.get(name).map_or(0.0, |it| it.clamp(0.0, 1.0));
        }
    }

    pub(crate) fn pose(&self, human: &Human, pose: &mut Pose, shell: &Shell) {
        match (&self.body, self.head) {
            (Some(body), head) if body.is_there() => body.lay_on(human, pose, head, shell),
            (_, Some(head)) => turn(human, pose, head),
            _ => {}
        }
    }
}

/// Each bone of the neck carries on what the ones below it began.
pub(crate) fn turn(human: &Human, pose: &mut Pose, head: Quat) {
    let mut posed = human.place(pose);
    let was: Vec<Quat> = human.neck.iter().map(|bone| posed.bone(*bone).turn).collect();
    // Her chest says which way she stands, sits or lies, because the camera knows nothing of that.
    let stands = human.turned(&posed, human.chest());
    for (index, (bone, was)) in human.neck.iter().zip(was).enumerate() {
        let share = Quat::IDENTITY.slerp(head, (index + 1) as f32 / human.neck.len() as f32);
        human.stand(pose, &posed, *bone, stands * share * stands.conjugate() * was);
        pose.place(&human.skeleton, &mut posed);
    }
}

#[cfg(test)]
mod tests {
    use heaven_anim::{AHEAD, heading, mannequin};

    use super::*;

    #[test]
    fn the_head_goes_all_the_way_whichever_way_she_stands() {
        let human = mannequin::human();
        for yaw in [0.0, 1.3, -2.6] {
            let mut pose = human.skeleton.rest();
            let root = pose.bone(human.root);
            root.turn = Quat::from_rotation_z(yaw) * root.turn;
            let before = human.turned(&human.place(&pose), human.head()) * AHEAD;
            // Half a radian to her left, and a little up.
            let head = Quat::from_rotation_z(0.5) * Quat::from_rotation_x(-0.2);
            turn(&human, &mut pose, head);
            let after = human.turned(&human.place(&pose), human.head()) * AHEAD;
            assert!(((heading(after) - heading(before) - 0.5).cos() - 1.0).abs() < 1e-3, "at {yaw}");
            assert!((after.z - before.z - 0.2).abs() < 0.03, "at {yaw}: {} to {}", before.z, after.z);
        }
    }

    #[test]
    fn somebody_who_lies_down_turns_her_head_around_her_own_neck() {
        let human = mannequin::human();
        for lies in [Quat::from_rotation_x(-1.5), Quat::from_rotation_y(1.5)] {
            let mut pose = human.skeleton.rest();
            let root = pose.bone(human.root);
            root.turn = lies * root.turn;
            let chest = human.turned(&human.place(&pose), human.chest());
            let before = human.turned(&human.place(&pose), human.head());
            turn(&human, &mut pose, Quat::from_rotation_z(0.5));
            let after = human.turned(&human.place(&pose), human.head());
            // To her left, seen from her chest.
            let turned = chest.conjugate() * after * before.conjugate() * chest;
            assert!(turned.angle_between(Quat::from_rotation_z(0.5)) < 0.01, "{turned:?}");
        }
    }

    #[test]
    fn only_controls_of_the_face_are_replaced() {
        let controls = ["CTRL_expressions_jawOpen", "CTRL_expressions_eyeBlinkL", "other"].map(String::from);
        let mut face = [0.2, 0.9, 0.4];
        let curves = BTreeMap::from([("CTRL_expressions_jawOpen".to_owned(), 1.4)]);
        Performed { curves: Some(curves), ..Performed::default() }.lay(&controls, &mut face);
        assert_eq!(face, [1.0, 0.0, 0.4]);
    }
}
