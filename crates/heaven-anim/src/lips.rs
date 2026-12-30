//! Something thin that hangs between two lips, such as a straw or a rod.
//!
//! Lips that are shut hold it the way it was put there. As soon as they part, the upper one lets go: it lies on the lower lip, sticks to that
//! a little, and its free end falls until the lip carries it. All the while it is a small rod with a weight of its own, so it lags behind a
//! head that turns and bobs with every word.

use glam::{Quat, Vec3};

use crate::swing::{STEP, steps};

/// Seconds that it gets to come to rest after a cut.
const SETTLES: f32 = 1.5;
/// How gravity turns a rod of 8 cm that is held a centimetre from its end: its middle from the lips over its inertia for each kilogram, in 1/m.
const FALLS: f32 = 19.5;
/// How hard shut lips hold the way it points, and a lower lip alone, in 1/s². The last lets it hang about 28 degrees lower.
const HOLDS: [f32; 2] = [2160.0, 330.0];
/// How fast what is left of a swing dies out, in 1/s.
const CALMS: [f32; 2] = [28.0, 9.0];
/// Metres that lips go apart before the upper one begins to let go, and when it does no more.
const PARTS: [f32; 2] = [0.0015, 0.008];
/// No head is faster than this, in m/s². A jump in the motion would throw it around.
const JOLT: f32 = 30.0;
/// A picture that is shorter than this, in seconds, is the same one again.
const SHORTEST: f32 = 1e-5;
/// The furthest that it turns away from how it was put there, in radians. Below that is a chin.
const MOST: f32 = 0.95;

/// How far the upper lip has let go, from 0 to 1, when the lips are `wider` apart than at rest.
pub fn parted(wider: f32) -> f32 {
    let t = ((wider - PARTS[0]) / (PARTS[1] - PARTS[0])).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the lips do in one picture. Everything is in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lips {
    /// Where they have it.
    pub at: Vec3,
    /// Which way it points when they are shut, one long.
    pub way: Vec3,
    /// From [`parted`].
    pub open: f32,
}

/// One thing between the lips of somebody.
#[derive(Clone, Debug, Default)]
pub struct Hangs {
    /// Which way it points now, and how fast that turns.
    way: Vec3,
    spin: Vec3,
    /// The lips of the last picture, and how fast they went. Nobody knows that yet in the picture of a cut.
    last: Option<(Lips, Option<Vec3>)>,
}

impl Hangs {
    /// The next picture, `seconds` after the last one, or none after a cut: then it hangs still. Gives how it turned away from the way in which
    /// shut lips would have it.
    pub fn goes(&mut self, lips: Lips, seconds: Option<f32>) -> Quat {
        let seconds = seconds.filter(|it| !it.is_nan());
        let last = self.last.take().filter(|_| seconds.is_some());
        let (from, speed) = last.unwrap_or((lips, None));
        let (count, step) = match (last, seconds) {
            (Some(_), Some(seconds)) => steps(seconds, STEP),
            _ => {
                (self.way, self.spin) = (lips.way, Vec3::ZERO);
                ((SETTLES / STEP) as usize, STEP)
            }
        };
        let whole = step * count as f32;
        // Between two pictures of the same moment nothing goes on.
        let still = last.is_none() || whole < SHORTEST;
        let goes = if still { speed } else { Some((lips.at - from.at) / whole) };
        let pushed = match (speed, goes) {
            (Some(was), Some(goes)) if !still => ((goes - was) / whole).clamp_length_max(JOLT),
            _ => Vec3::ZERO,
        };
        let turns = if still { Vec3::ZERO } else { from.way.cross(lips.way) / whole };
        let down = Vec3::NEG_Z * 9.81;
        for k in 1..=(if whole < SHORTEST { 0 } else { count }) {
            let t = k as f32 / count as f32;
            let held = from.way.lerp(lips.way, t).normalize_or(lips.way);
            let open = from.open + (lips.open - from.open) * t;
            let of = |both: [f32; 2]| both[0] + (both[1] - both[0]) * open;
            // Shut lips were given it as it is, so they carry its weight already.
            let carried = held.cross(down) * (FALLS * (1.0 - open));
            let push = self.way.cross(held) * of(HOLDS) + self.way.cross(down - pushed) * FALLS - carried;
            self.spin += push * step;
            self.spin += (turns - self.spin) * (1.0 - (-of(CALMS) * step).exp());
            // Around itself it does not turn.
            self.spin -= self.way * self.spin.dot(self.way);
            self.way = (Quat::from_scaled_axis(self.spin * step) * self.way).normalize();
            let off = held.angle_between(self.way);
            if off > MOST {
                // Right behind it there is no shorter way around, and any will do.
                let axis = held.cross(self.way).try_normalize().unwrap_or_else(|| held.any_orthonormal_vector());
                self.way = Quat::from_axis_angle(axis, MOST) * held;
                self.spin -= axis * self.spin.dot(axis).max(0.0);
            }
        }
        self.last = Some((lips, goes));
        Quat::from_rotation_arc(lips.way, self.way)
    }

    /// It is not there any more. What comes next begins anew.
    pub fn lets_go(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AHEAD: Vec3 = Vec3::NEG_Y;

    fn lips(at: Vec3, open: f32) -> Lips {
        Lips { at, way: AHEAD, open }
    }

    /// Degrees that it points below the horizon.
    fn low(hangs: &Hangs) -> f32 {
        (-hangs.way.z).asin().to_degrees()
    }

    #[test]
    fn shut_lips_keep_it_as_it_was_put_there() {
        let mut hangs = Hangs::default();
        for k in 0..60 {
            let turn = hangs.goes(lips(Vec3::ZERO, 0.0), (k > 0).then_some(1.0 / 30.0));
            assert!(turn.angle_between(Quat::IDENTITY) < 0.005, "picture {k}: {turn:?}");
        }
    }

    #[test]
    fn it_falls_onto_the_lower_lip_when_she_speaks_and_comes_back_up() {
        let mut hangs = Hangs::default();
        hangs.goes(lips(Vec3::ZERO, 0.0), None);
        let mut deepest = 0.0f32;
        for _ in 0..45 {
            hangs.goes(lips(Vec3::ZERO, 1.0), Some(1.0 / 30.0));
            deepest = deepest.max(low(&hangs));
        }
        assert!((20.0..36.0).contains(&low(&hangs)), "{}", low(&hangs));
        assert!(deepest > low(&hangs) + 2.0, "it swings through before it rests: {deepest}");
        for _ in 0..30 {
            hangs.goes(lips(Vec3::ZERO, 0.0), Some(1.0 / 30.0));
        }
        assert!(low(&hangs).abs() < 0.5, "{}", low(&hangs));
    }

    #[test]
    fn a_quicker_nod_leaves_it_further_behind() {
        let most = |quick: f32| {
            let mut hangs = Hangs::default();
            hangs.goes(lips(Vec3::ZERO, 0.4), None);
            let still = low(&hangs);
            (1..60).fold(0.0f32, |most, k| {
                let at = Vec3::Z * 0.02 * (k as f32 / 30.0 * quick).sin();
                hangs.goes(lips(at, 0.4), Some(1.0 / 30.0));
                most.max((low(&hangs) - still).abs())
            })
        };
        let (slow, quick) = (most(3.0), most(9.0));
        assert!(quick > 2.0 * slow && quick > 1.0, "{slow} and {quick}");
    }

    #[test]
    fn it_does_the_same_at_any_number_of_pictures() {
        let at = |fps: usize| {
            let mut hangs = Hangs::default();
            hangs.goes(lips(Vec3::ZERO, 0.0), None);
            for k in 1..=fps {
                let t = k as f32 / fps as f32;
                hangs.goes(lips(Vec3::X * 0.03 * (t * 6.0).sin(), parted(0.009 * t)), Some(1.0 / fps as f32));
            }
            hangs.way
        };
        assert!(at(30).angle_between(at(120)).to_degrees() < 2.0, "{} and {}", at(30), at(120));
    }

    #[test]
    fn a_head_that_turned_right_round_and_odd_seconds_leave_it_whole() {
        let mut hangs = Hangs::default();
        hangs.goes(Lips { at: Vec3::ZERO, way: Vec3::Y, open: 0.0 }, None);
        let whole = |hangs: &Hangs, turn: Quat| hangs.way.is_normalized() && turn.is_normalized();
        for (way, seconds) in [(Vec3::NEG_Y, 1.0 / 30.0), (Vec3::Y, 1e-22), (Vec3::NEG_Y, 0.0), (Vec3::X, f32::INFINITY), (Vec3::X, -1.0), (Vec3::Y, f32::NAN)]
        {
            let turn = hangs.goes(Lips { at: way * 0.001, way, open: 0.5 }, Some(seconds));
            assert!(whole(&hangs, turn), "{seconds} s towards {way}: {hangs:?}");
        }
    }

    #[test]
    fn somebody_who_walks_across_a_cut_does_not_jolt_it() {
        let mut hangs = Hangs::default();
        hangs.goes(lips(Vec3::ZERO, 1.0), None);
        let still = low(&hangs);
        for k in 1..30 {
            hangs.goes(lips(Vec3::X * 1.4 * k as f32 / 30.0, 1.0), Some(1.0 / 30.0));
            assert!((low(&hangs) - still).abs() < 0.5 && hangs.way.x.abs() < 0.01, "picture {k}: {:?}", hangs.way);
        }
    }

    #[test]
    fn a_cut_leaves_it_hanging_still() {
        let mut hangs = Hangs::default();
        hangs.goes(lips(Vec3::ZERO, 0.0), None);
        hangs.goes(lips(Vec3::X * 5.0, 1.0), None);
        let first = hangs.way;
        hangs.goes(lips(Vec3::X * 5.0, 1.0), Some(1.0 / 30.0));
        assert!(first.angle_between(hangs.way) < 0.005);
    }
}
