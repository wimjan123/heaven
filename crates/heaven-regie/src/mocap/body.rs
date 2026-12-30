//! A body as a camera finds it: made calm while it comes in, and read back out of a recording.

use std::{fs, path::Path, sync::Arc};

use anyhow::{Context, Result};
use glam::{Mat3, Quat, Vec3};
use heaven_scene::{Fingers, Watched};
use serde::Deserialize;

use super::web::Seen;

/// Points tremble, most of all in depth. Whoever stands still is held this calm, in Hz, and whoever moves faster less so, in Hz for each metre a
/// second, because a hand that comes late is worse than one that trembles.
const CALM: f32 = 1.2;
const FREE: f32 = 6.0;
/// The same for how fast a point is.
const SPEED: f32 = 1.5;
/// The same as the first two for fingers, which are near to each other and quick.
const CALM_FINGERS: f32 = 3.0;
const FREE_FINGERS: f32 = 10.0;
/// How fast it is believed that a hand is there or gone, in Hz.
const HANDS: f32 = 3.0;
/// After so many seconds without a body it begins anew.
const NEW: f64 = 0.4;
/// The foot on the ground says how somebody walks, because the size of a body in a picture trembles. In Hz, how much the picture still pulls,
/// and how much more so for each length of a leg that they are apart.
const PULLS: f32 = 0.25;
const PULLS_FAR: f32 = 5.0;
/// So much lower, in lengths of a leg, the other foot has to be to carry her.
const LOWER: f32 = 0.04;
/// How wide a camera looks, as its focal length against the longer side of its picture. That of a laptop is about this, and one that differs
/// only makes steps to it and away from it too long or too short.
const LENS: f32 = 0.8;

impl Seen {
    pub fn watched(&self) -> Option<Watched> {
        let mut out = Watched::seen(&self.world, |it| self.image.get(it).map_or(0.0, |it| it[2]))?;
        out.hands = std::array::from_fn(|side| Fingers::seen(&self.hands.get(side)?.as_ref()?.world));
        let leg = out.leg();
        out.at = (out.has_legs() && leg.is_finite() && leg > 0.1).then(|| self.stands()).flatten().map(|it| it / leg);
        Some(out)
    }

    /// Where the middle of the hips is, in metres from the camera, with the axes of [`Watched`]: there every point falls on its place in the
    /// picture.
    fn stands(&self) -> Option<Vec3> {
        let lens = LENS * self.wide.max(1.0);
        let (mut of, mut is) = (Mat3::ZERO, Vec3::ZERO);
        for (image, world) in self.image.iter().zip(&self.world).skip(11).filter(|it| it.0[2] >= 0.5) {
            for (side, on) in [(Vec3::X, (image[0] - 0.5) * self.wide / lens), (Vec3::Y, (image[1] - 0.5) / lens)] {
                let row = side - Vec3::Z * on;
                of += Mat3::from_cols(row * row.x, row * row.y, row * row.z);
                is -= row * row.dot(Vec3::from(*world));
            }
        }
        let at = (of.determinant() > 1e-4).then(|| of.inverse() * is)?;
        (at.is_finite() && (0.3..20.0).contains(&at.z)).then(|| Vec3::new(at.x, at.z, -at.y))
    }
}

/// How somebody stood when the camera was put straight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stance {
    /// The turn of somebody who stands upright and looks straight ahead.
    pub level: Quat,
    /// Where, in lengths of the legs from the camera.
    pub at: Option<Vec3>,
}

fn share(hertz: f32, seconds: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hertz * seconds).exp()
}

/// Where she is, the foot that carries her and where that one stands, all in lengths of a leg.
type Walks = (Vec3, usize, Vec3);

/// The foot that carries her stays where it is, so she goes on as her legs say, and slowly to where the picture has her.
fn walk(body: &Watched, seen: Vec3, last: Option<Walks>, seconds: f32) -> Walks {
    let foot = |side: usize| body.foot(side) / body.leg().max(0.1);
    let (at, carries) = last.map_or((seen, usize::from(foot(1).z < foot(0).z)), |(_, side, stands)| (stands - foot(side), side));
    let off = seen - at;
    let at = at + off * share(PULLS + PULLS_FAR * off.length(), seconds);
    let other = 1 - carries;
    let carries = if foot(other).z < foot(carries).z - LOWER { other } else { carries };
    (at, carries, at + foot(carries))
}

#[derive(Clone, Debug)]
struct Last {
    at: f64,
    /// Straight, as all of this.
    body: Watched,
    speeds: Vec<Vec3>,
    fingers: [Vec<Vec3>; 2],
    walks: Option<Walks>,
}

/// Holds a body calm, straight and in its place while it comes in.
#[derive(Clone, Debug, Default)]
pub struct Steady {
    pub stance: Stance,
    last: Option<Last>,
}

impl Steady {
    pub fn of(stance: Stance) -> Self {
        Self { stance, last: None }
    }

    /// The body as it is now stands straight, where she was staged. Gives it, when there is anybody.
    pub fn straighten(&mut self) -> Option<Watched> {
        let last = self.last.take()?;
        let turn = last.body.stance()?;
        self.stance = Stance { level: self.stance.level * turn, at: last.walks.map(|it| turn.conjugate() * it.0) };
        let mut body = last.body.turned(turn.conjugate());
        body.at = body.at.map(|_| Vec3::ZERO);
        Some(body)
    }

    pub fn step(&mut self, at: f64, new: Watched) -> Watched {
        let new = new.turned(self.stance.level.conjugate());
        let last = self.last.take().filter(|it| (1e-4..NEW).contains(&(at - it.at)));
        let seconds = last.as_ref().map_or(0.0, |it| (at - it.at) as f32);
        let was = last.as_ref().map(|it| it.body.stands);
        let mut now = match last {
            None => Last { at, body: new, speeds: vec![Vec3::ZERO; new.points.len()], fingers: Default::default(), walks: None },
            Some(Last { body: was, mut speeds, mut fingers, walks, .. }) => {
                let calm = |now: &mut [Vec3], was: &[Vec3], speeds: &mut [Vec3], calm: f32, free: f32| {
                    for ((point, was), speed) in now.iter_mut().zip(was).zip(speeds) {
                        *speed = speed.lerp((*point - *was) / seconds, share(SPEED, seconds));
                        *point = was.lerp(*point, share(calm + free * speed.length(), seconds));
                    }
                };
                let mut out = new;
                calm(&mut out.points, &was.points, &mut speeds, CALM, FREE);
                // One look that misses a leg does not make her sit down.
                out.sure = std::array::from_fn(|it| was.sure[it] + (new.sure[it] - was.sure[it]) * share(CALM * 2.0, seconds));
                for side in [0, 1] {
                    let (new, was) = (new.hands[side], was.hands[side]);
                    let sees = |from: f32, to: f32| from + (to - from) * share(HANDS, seconds);
                    out.hands[side] = match (new, was) {
                        (Some(mut new), Some(was)) => {
                            fingers[side].resize(new.points.len(), Vec3::ZERO);
                            calm(&mut new.points, &was.points, &mut fingers[side], CALM_FINGERS, FREE_FINGERS);
                            Some(Fingers { sure: sees(was.sure, 1.0), ..new })
                        }
                        (Some(new), None) => Some(Fingers { sure: sees(0.0, 1.0), ..new }),
                        // A hand that turns away or goes behind her keeps its shape.
                        (None, was) => was.map(|it| Fingers { sure: sees(it.sure, 0.0), ..it }),
                    };
                }
                Last { at, body: out, speeds, fingers, walks }
            }
        };
        // Whoever goes on without her legs in the picture stays where she came.
        if let Some(seen) = now.body.at {
            now.walks = Some(walk(&now.body, seen, now.walks, seconds));
        }
        now.body.at = now.walks.map(|it| it.0 - *self.stance.at.get_or_insert(it.0));
        // One that is as low as the other one stands, or is about to.
        let low = [0, 1].map(|side| -now.body.foot(side).z / now.body.leg().max(0.1));
        let flat = [0, 1].map(|side| if now.body.has_legs() && low[side] > low[1 - side] - LOWER * 1.5 { 1.0 } else { 0.0 });
        now.body.stands = was.map_or(flat, |was| std::array::from_fn(|side| was[side] + (flat[side] - was[side]) * share(HANDS * 1.5, seconds)));
        let out = now.body;
        self.last = Some(now);
        out
    }
}

/// The body of a recording that was solved afterwards.
pub fn solved(path: &Path) -> Result<Arc<heaven_clip::Seen>> {
    let text = fs::read(path).with_context(|| path.display().to_string())?;
    Ok(Arc::new(heaven_clip::Seen::read(&text)?))
}

/// The body of a recording as it was seen live.
#[derive(Clone, Debug, Default)]
pub struct Moves(Vec<(f64, Watched)>);

impl Moves {
    pub fn read(path: &Path, stance: Stance) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            frames: Vec<Seen>,
        }
        let mut file: File = serde_json::from_slice(&fs::read(path).with_context(|| path.display().to_string())?)?;
        // What a page could not send at once comes later.
        file.frames.retain(|it| it.at.is_finite());
        file.frames.sort_by(|a, b| a.at.total_cmp(&b.at));
        file.frames.dedup_by(|a, b| a.at == b.at);
        let mut steady = Steady::of(stance);
        Ok(Self(file.frames.iter().filter_map(|it| Some((it.at, steady.step(it.at, it.watched()?)))).collect()))
    }

    /// At a second of the recording. None where the camera saw nobody for a while.
    pub fn at(&self, second: f64) -> Option<Watched> {
        let next = self.0.partition_point(|it| it.0 <= second);
        let (from, to) = (next.checked_sub(1).and_then(|it| self.0.get(it)), self.0.get(next));
        match (from, to) {
            (Some(from), Some(to)) if to.0 - from.0 < NEW => Some(from.1.blend(&to.1, ((second - from.0) / (to.0 - from.0)) as f32)),
            _ => from.filter(|it| second - it.0 < NEW).or(to.filter(|it| it.0 - second < NEW)).map(|it| it.1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(x: f32) -> Watched {
        Watched { points: [Vec3::X * x; 33], sure: [1.0; 33], hands: [None; 2], at: None, off: None, stands: [0.0; 2] }
    }

    #[test]
    fn who_stands_still_is_calm_and_who_moves_is_in_time() {
        let mut steady = Steady::default();
        let still: Vec<f32> = (0..90).map(|it| steady.step(f64::from(it) / 30.0, body(if it % 2 == 0 { 0.01 } else { -0.01 })).points[0].x).collect();
        assert!(still[60..].iter().all(|it| it.abs() < 0.006), "{:?}", &still[60..70]);
        // A hand at 2 m/s is behind by less than 5 cm.
        let mut steady = Steady::default();
        let last = (0..60).map(|it| steady.step(f64::from(it) / 30.0, body(2.0 * it as f32 / 30.0)).points[0].x).last().unwrap();
        assert!((2.0 * 59.0 / 30.0 - last).abs() < 0.05, "{last}");
        // Somebody who comes back is there at once.
        assert_eq!(steady.step(9.0, body(-1.0)).points, body(-1.0).points);
    }

    /// Somebody of 0.9 m of leg, as a camera at the height of her hips sees her, with her hips and both ankles here.
    fn seen(hips: Vec3, ankles: [Vec3; 2]) -> Seen {
        let mut world = vec![[0.0; 3]; 33];
        let mut put = |point: usize, at: Vec3| world[point] = [at.x, -at.z, at.y];
        for (side, x) in [(0, 0.1), (1, -0.1)] {
            put(11 + side, Vec3::new(x * 1.8, 0.0, 0.5));
            put(13 + side, Vec3::new(x * 2.2, 0.0, 0.25));
            put(15 + side, Vec3::new(x * 2.4, 0.0, 0.0));
            put(23 + side, Vec3::new(x, 0.0, 0.0));
            // Thigh and shin are 0.45 m each, so a knee goes ahead as far as it has to.
            let shin = (ankles[side] - hips - Vec3::new(x, 0.0, 0.0)) / 2.0;
            let ahead = shin.cross(Vec3::X).normalize() * -(0.45_f32.powi(2) - shin.length_squared()).max(0.0).sqrt();
            put(25 + side, Vec3::new(x, 0.0, 0.0) + shin + ahead);
            put(27 + side, ankles[side] - hips);
            put(29 + side, ankles[side] - hips);
            put(31 + side, ankles[side] - hips - Vec3::Y * 0.1);
        }
        let wide = 16.0 / 9.0;
        let image = world.iter().map(|it| {
            let [right, down, away] = [it[0] + hips.x, it[1] - hips.z, it[2] + hips.y];
            [0.5 + right / away * LENS, 0.5 + down / away * LENS * wide, 1.0]
        });
        Seen { image: image.collect(), world, wide, ..Seen::default() }
    }

    #[test]
    fn a_picture_says_where_she_stands() {
        for at in [Vec3::new(0.0, 2.5, 0.0), Vec3::new(0.8, 4.0, -0.2)] {
            let there = seen(at, [at + Vec3::new(0.1, 0.0, -0.9), at + Vec3::new(-0.1, 0.0, -0.9)]);
            assert!(there.stands().unwrap().distance(at) < 0.01, "{:?} and not {at}", there.stands());
            let mut hidden = there.clone();
            hidden.image[27][2] = 0.1;
            assert!(there.watched().unwrap().at.is_some() && hidden.watched().unwrap().at.is_none());
        }
        assert_eq!(Seen { world: vec![[0.0; 3]; 33], image: vec![[0.5, 0.5, 1.0]; 33], ..Seen::default() }.watched().unwrap().at, None);
    }

    #[test]
    fn a_foot_on_the_ground_stays_there_while_she_walks() {
        let (mut steady, mut slid, mut last) = (Steady::default(), 0.0_f32, None::<(usize, Vec3)>);
        let mut went = Vec3::ZERO;
        // Four steps of half a metre to the camera, one each second, in a picture that trembles.
        for frame in 0..120 {
            let (step, share) = (frame / 30, (frame % 30) as f32 / 30.0);
            let hips = Vec3::new(0.0, 4.0 - (step as f32 + share) * 0.5, 0.0);
            let on = |step: i32| 4.0 - (step as f32 + 0.5) * 0.5;
            let carries = (step % 2) as usize;
            let mut ankles = [Vec3::ZERO; 2];
            ankles[carries] = Vec3::new(0.1 - 0.2 * carries as f32, on(step), -0.85);
            ankles[1 - carries] = Vec3::new(
                -0.1 + 0.2 * carries as f32,
                on(step - 1) + (on(step + 1) - on(step - 1)) * share,
                -0.85 + (share * std::f32::consts::PI).sin() * 0.15,
            );
            let mut seen = seen(hips, ankles);
            let trembles = 1.0 + 0.02 * (frame as f32 * 2.3).sin();
            seen.image.iter_mut().for_each(|it| (it[0], it[1]) = (0.5 + (it[0] - 0.5) * trembles, 0.5 + (it[1] - 0.5) * trembles));
            let body = steady.step(f64::from(frame) / 30.0, seen.watched().unwrap());
            went = body.at.unwrap() * body.leg();
            let foot = went + body.foot(carries);
            // In the middle of a step, while only that foot is on the ground.
            if (0.3..0.8).contains(&share) {
                if let Some((_, was)) = last.filter(|it| it.0 == carries) {
                    slid = slid.max((foot - was).truncate().length());
                }
                last = Some((carries, foot));
            } else {
                last = None;
            }
        }
        assert!((went.y + 2.0).abs() < 0.25 && went.x.abs() < 0.1, "she came {went}");
        assert!(slid < 0.015, "a foot on the ground went {slid} m in one picture");
    }

    #[test]
    fn who_is_put_straight_stands_where_she_was_staged() {
        let mut steady = Steady::default();
        let there = |x: f32| {
            let at = Vec3::new(x, 3.0, 0.0);
            seen(at, [at + Vec3::new(0.1, 0.0, -0.9), at + Vec3::new(-0.1, 0.0, -0.9)]).watched().unwrap()
        };
        assert_eq!(steady.step(0.0, there(0.0)).at, Some(Vec3::ZERO));
        let aside = (1..60).map(|it| steady.step(f64::from(it) / 30.0, there(0.9))).last().unwrap().at.unwrap();
        assert!((aside.x - 1.0).abs() < 0.05, "as far as her leg is long: {aside}");
        assert_eq!(steady.straighten().unwrap().at, Some(Vec3::ZERO));
        assert!(steady.step(2.0, there(0.9)).at.unwrap().length() < 0.05 && steady.stance.at.is_some());
        // The same recording again begins there as well.
        assert!(Steady::of(steady.stance).step(0.0, there(0.9)).at.unwrap().length() < 0.05);
        assert!(Steady::default().straighten().is_none());
    }

    #[test]
    fn a_hand_that_is_out_of_sight_keeps_its_shape() {
        let mut steady = Steady::default();
        let hand = Fingers::seen(&[[0.02, 0.0, 0.0]; 21]).unwrap();
        let with = |it| Watched { hands: [it, None], ..body(0.0) };
        let first = steady.step(0.0, with(Some(hand)));
        assert_eq!(first.hands[1], None);
        let there = (1..30).map(|it| steady.step(f64::from(it) / 30.0, with(Some(hand)))).last().unwrap().hands[0].unwrap();
        let gone = (30..60).map(|it| steady.step(f64::from(it) / 30.0, with(None))).last().unwrap().hands[0].unwrap();
        assert!(there.sure > 0.9 && gone.sure < 0.1 && gone.points == there.points);
    }

    #[test]
    fn a_recorded_body_lies_between_its_pictures() {
        let moves = Moves(vec![(0.0, body(0.0)), (0.1, body(1.0)), (2.0, body(5.0))]);
        assert!((moves.at(0.05).unwrap().points[0].x - 0.5).abs() < 1e-5);
        assert_eq!((moves.at(0.3), moves.at(1.0), moves.at(1.9)), (Some(body(1.0)), None, Some(body(5.0))));
        assert_eq!(Moves::default().at(0.0), None);
    }
}
