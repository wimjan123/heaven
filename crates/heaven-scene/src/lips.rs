//! What somebody of the staging has between her lips. The plan hangs it on her head, and here her lips take it along: it goes with the lower one
//! when she speaks, and [`heaven_anim::lips`] says how it hangs from that.

use glam::{Quat, Vec3};
use heaven_anim::{
    Place,
    lips::{Hangs, Lips, parted},
};

use crate::body::Mouth;

/// How much of the way of the lower lip it goes along with. The rest is that of the upper one.
const LOWER: f32 = 0.8;
/// Seconds in which her lips take it over from a hand, and give it back.
pub(crate) const TAKES: f64 = 0.2;

/// Everything that one person has between her lips during a scene, one after the other.
pub(crate) struct Between {
    pub who: usize,
    /// In the order of [`crate::plan::Plan::things`].
    pub things: Vec<usize>,
    pub hangs: Hangs,
}

/// Where it is. `planned` hangs on her head, and `share` is how far it is hers and no hand has it, from 0 to 1.
pub(crate) fn hang(hangs: &mut Hangs, mouth: &Mouth, planned: Place, share: f32, passed: Option<f32>) -> Place {
    let [upper, lower] = [0, 1].map(|it| mouth.now[it] - mouth.rest[it]);
    let turned = |it: Vec3| mouth.head.turn * (mouth.head.scale * it);
    let along = turned(upper.lerp(lower, LOWER)) * share;
    let apart = |it: &[Vec3; 2]| (mouth.head.scale * (it[0] - it[1])).length();
    let ahead = turned(mouth.rest[0].midpoint(mouth.rest[1])) - turned(Vec3::ZERO);
    // It is long the way that looks most out of her mouth.
    let way = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .flat_map(|it| [it, -it])
        .map(|it| planned.turn * it)
        .max_by(|a, b| a.dot(ahead).total_cmp(&b.dot(ahead)))
        .unwrap_or(ahead.normalize_or(Vec3::Y));
    let between = mouth.head.point(mouth.rest[0].midpoint(mouth.rest[1]));
    let pivot = planned.at + way * (between - planned.at).dot(way).max(0.0);
    let turn = hangs.goes(Lips { at: pivot + along, way, open: parted(apart(&mouth.now) - apart(&mouth.rest)) * share }, passed);
    let turn = Quat::IDENTITY.slerp(turn, share);
    Place { at: pivot + along + turn * (planned.at - pivot), turn: turn * planned.turn, ..planned }
}

/// How far it is hers, `since` seconds after her lips got it and `until` seconds before they lose it.
pub(crate) fn share(since: f64, until: f64) -> f32 {
    let t = (since.min(until) / TAKES).clamp(0.0, 1.0) as f32;
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouth(lower: f32) -> Mouth {
        let rest = [Vec3::new(0.0, -0.1, -0.015), Vec3::new(0.0, -0.1, -0.025)];
        Mouth { head: Place::new(Vec3::Z * 1.6, Quat::IDENTITY), rest, now: [rest[0], rest[1] - Vec3::Z * lower] }
    }

    /// Its end between the lips and the other one.
    fn ends(it: &Place) -> [Vec3; 2] {
        [it.at, it.point(Vec3::NEG_Y * 0.084)]
    }

    #[test]
    fn it_goes_down_with_the_lower_lip_and_its_end_goes_further() {
        let planned = Place::new(Vec3::new(0.0, -0.095, 1.58), Quat::IDENTITY);
        let mut hangs = Hangs::default();
        let shut = hang(&mut hangs, &mouth(0.0), planned, 1.0, None);
        assert!(shut.at.distance(planned.at) < 1e-4 && shut.turn.angle_between(planned.turn) < 0.005, "{shut:?}");
        let mut open = shut;
        for _ in 0..40 {
            open = hang(&mut hangs, &mouth(0.01), planned, 1.0, Some(1.0 / 30.0));
        }
        let ([inside, end], [before, ahead]) = (ends(&open), ends(&shut));
        assert!((0.004..0.012).contains(&(before.z - inside.z)), "{inside}");
        assert!((0.03..0.06).contains(&(ahead.z - end.z)), "{end}");
    }

    #[test]
    fn a_hand_gets_it_exactly_where_the_plan_has_it() {
        let planned = Place::new(Vec3::new(0.0, -0.095, 1.58), Quat::from_rotation_x(0.1));
        let mut hangs = Hangs::default();
        hang(&mut hangs, &mouth(0.01), planned, 1.0, None);
        let given = hang(&mut hangs, &mouth(0.01), planned, share(3.0, 0.0), Some(1.0 / 30.0));
        assert!(given.at.distance(planned.at) < 1e-6 && given.turn.angle_between(planned.turn) < 1e-3);
        assert!(share(0.1, 5.0) > 0.4 && share(5.0, 5.0) == 1.0);
    }
}
