//! One fall on its own, for a scene: where a thing is in every frame, what it presses on the ground, and when it lies still. It can end
//! where physics says, or exactly where the scene needs it. Then it leaves the hand a little differently, and what is still missing is
//! spread over its way, so that nobody sees it.

use std::sync::Mutex;

use anyhow::{Result, ensure};
use glam::{Mat3, Quat, Vec3};
use heaven_asset::{Contact, Prop};
use rayon::prelude::*;

use crate::{
    Lay,
    cells::Cut,
    press,
    run::{LOOK, Load, Run},
    solid::Solids,
};

/// Somebody lets go of a thing.
#[derive(Clone, Copy, Debug)]
pub struct Drop<'a> {
    pub prop: &'a Prop,
    /// Where its joints stand all the way, by `JointId::index`. Nothing for something without joints.
    pub joints: &'a [f32],
    pub from: Lay,
    /// Metres a second of the middle of its weight.
    pub speed: Vec3,
    /// Radians a second around that, on the axes of the world.
    pub spin: Vec3,
    /// Where each piece of something limp is in the world, in the order of [`Prop::pieces`]. A piece has the axes of the whole prop, so
    /// all of them are at `from` when nothing bends. That is also how they are without this.
    /// The shape of a piece sits around its `middle`.
    pub pieces: Option<&'a [Lay]>,
    /// When somebody lets go, on the clock of the scene.
    pub second: f32,
    /// What the contacts say that they are from.
    pub source: u32,
}

/// Where a fall ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rest {
    /// Where physics says.
    Free,
    /// Exactly here, with no more help than this. For something limp it is where its first piece ends, and the others lie around that as
    /// they fell.
    At { lay: Lay, budget: Assist },
}

/// How much a fall was helped to end where it had to: the furthest it was moved off its own way, in metres and in degrees, and how much
/// its speed and spin at the start were changed, in metres and in radians a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Assist {
    pub metres: f32,
    pub degrees: f32,
    pub speed: f32,
    pub spin: f32,
}

impl Assist {
    /// None of it is less than nothing, or no number. It may be without an end.
    fn is_sane(&self) -> bool {
        [self.metres, self.degrees, self.speed, self.spin].into_iter().all(|it| it >= 0.0)
    }

    fn is_within(&self, budget: &Self) -> bool {
        self.metres <= budget.metres && self.degrees <= budget.degrees && self.speed <= budget.speed * 1.0001 && self.spin <= budget.spin * 1.0001
    }
}

impl std::fmt::Display for Assist {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "{:.4} m, {:.2} degrees, {:.3} m/s and {:.3} rad/s", self.metres, self.degrees, self.speed, self.spin)
    }
}

/// A fall cannot end there with so little help.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooFar {
    /// The least that was found.
    pub needs: Assist,
    pub budget: Assist,
}

impl std::fmt::Display for TooFar {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "it needs {} to end there, and it may have {}", self.needs, self.budget)
    }
}

impl std::error::Error for TooFar {}

#[derive(Clone, Debug, PartialEq)]
pub struct Fall {
    pub fps: f32,
    /// Where it is in each frame, from the moment somebody let go. In the last one it lies still, and that one is the same at any `fps`.
    /// Of something limp this is its first piece.
    pub lays: Vec<Lay>,
    /// Where each piece of something limp is in the world, frame by frame. Nothing for something stiff.
    pub pieces: Vec<Vec<Lay>>,
    /// In the order in which they begin, until it lies still. They do not depend on `fps`.
    pub contacts: Vec<Contact>,
    /// The second on the clock of the scene from which it lies still.
    pub rests: f32,
    pub assist: Assist,
}

/// Rounds of looking for a better start, and starts in each of them.
const ROUNDS: usize = 5;
/// Another start changes nothing more when it is this near over the ground and around the way up, in metres and radians.
const NEAR: [f32; 2] = [0.002, 0.004];
/// This share of the budget is near enough to stop looking, and so is a round that leaves more than the second share of what was missing.
const ENOUGH: f32 = 0.1;
const HARDLY: f32 = 0.85;
/// So much another speed and spin a round tries, to see what that does.
const TRIES: [f32; 2] = [0.03, 0.04];
/// This near the ground a thing keeps the room under it that it had, in metres.
const LOW: f32 = 0.05;
/// It may be this deep in the ground at a blow, in metres.
const DENTS: f32 = 0.0003;

/// A start that is not quite the one that was asked for, and how it went.
struct Try {
    speed: Vec3,
    spin: Vec3,
    run: Run,
}

/// A way that ends where it should.
struct Led {
    run: Run,
    assist: Assist,
}

struct Case<'a> {
    load: Load,
    from: Vec<Lay>,
    speed: Vec3,
    spin: Vec3,
    solids: &'a Solids,
    cut: Cut,
}

fn eased(share: f32) -> f32 {
    let it = share.clamp(0.0, 1.0);
    it * it * (3.0 - 2.0 * it)
}

/// The shortest turn from one to another.
fn between(from: Quat, to: Quat) -> Quat {
    let it = (to * from.inverse()).normalize();
    if it.w < 0.0 { -it } else { it }
}

/// The part of a turn that goes around the way up, in radians.
fn yaw(it: Quat) -> f32 {
    2.0 * it.z.atan2(it.w)
}

impl Case<'_> {
    fn run(&self, speed: Vec3, spin: Vec3) -> Result<Run> {
        Run::new(&self.load, &self.from, self.speed + speed, self.spin + spin, self.solids, &self.cut)
    }

    /// What is missing at the end: how far the middle of its weight still has to go, and the turn.
    fn misses(&self, run: &Run, goal: &Lay) -> (Vec3, Quat) {
        let end = run.end();
        let (heart, turn) = (self.load.heart(end), between(end[0].turn, goal.turn));
        (goal.at + turn * (heart - end[0].at) - heart, turn)
    }

    /// Looks for a start near the one that was asked for, that ends near the goal.
    fn search(&self, first: Run, goal: &Lay, budget: &Assist) -> Try {
        let scale = [budget.metres.max(1e-4), budget.degrees.to_radians().max(1e-4)];
        let cost = |run: &Run| {
            let (far, turn) = self.misses(run, goal);
            (far.length() / scale[0]).max(turn.to_scaled_axis().length() / scale[1])
        };
        // What a round can change: its way over the ground, and how it turns around the way up.
        let own = |run: &Run| {
            let (far, turn) = self.misses(run, goal);
            Vec3::new(far.x, far.y, yaw(turn))
        };
        let start = |it: Vec3| (Vec3::new(it.x, it.y, 0.0).clamp_length_max(budget.speed), Vec3::Z * it.z.clamp(-budget.spin, budget.spin));
        let all = |starts: &[Vec3]| -> Vec<Option<(Vec3, Try)>> {
            let one = |it: &Vec3| {
                let (speed, spin) = start(*it);
                self.run(speed, spin).ok().map(|run| (Vec3::new(speed.x, speed.y, spin.z), Try { speed, spin, run }))
            };
            starts.par_iter().map(one).collect()
        };
        let looks = |run: &Run| (run.lands() + run.lays.len()) as f32 / 2.0 * LOOK;
        let mut best = (Vec3::ZERO, Try { speed: Vec3::ZERO, spin: Vec3::ZERO, run: first });
        let mut least = cost(&best.1.run);
        if budget.speed <= 0.0 && budget.spin <= 0.0 {
            return best.1;
        }
        for round in 0..ROUNDS {
            let (from, miss, was) = (best.0, own(&best.1.run), least);
            if least < ENOUGH || miss.truncate().length() < NEAR[0] && miss.z.abs() < NEAR[1] {
                break;
            }
            // Something that slides on after a while in the air goes about this much further with more speed.
            let guess = miss / looks(&best.1.run).max(0.05);
            let small = |axis: usize| TRIES[usize::from(axis == 2)] * 0.6_f32.powi(round as i32) * if guess[axis] < 0.0 { -1.0 } else { 1.0 };
            let mut starts: Vec<Vec3> = (0..3).map(|axis| from + Vec3::AXES[axis] * small(axis)).collect();
            starts.extend([1.0, 0.7, 1.4].map(|it| from + guess * it));
            let mut tried = all(&starts);
            let step = |axis: usize| tried[axis].as_ref().map(|(at, it)| (own(&it.run) - miss, at[axis] - from[axis])).filter(|it| it.1.abs() > 1e-5);
            if let [Some(x), Some(y), Some(z)] = [0, 1, 2].map(step) {
                let slopes = Mat3::from_cols(x.0 / x.1, y.0 / y.1, z.0 / z.1);
                // Not further than what the slopes can be trusted for, when they say hardly anything.
                let soft = slopes.transpose() * slopes + Mat3::from_diagonal(Vec3::splat(1e-3));
                let next = soft.inverse() * (slopes.transpose() * -miss);
                if next.is_finite() {
                    tried.extend(all(&[1.0, 0.6, 0.3].map(|it| from + next * it)));
                }
            }
            for (at, it) in tried.into_iter().flatten() {
                let cost = cost(&it.run);
                if cost < least {
                    (least, best) = (cost, (at, it));
                }
            }
            if least > was * HARDLY {
                break;
            }
        }
        best.1
    }

    /// Spreads what is missing over the way that it goes, so nothing moves while it lies still, and it keeps the room under it.
    fn lead(&self, tried: Try, goal: &Lay) -> Led {
        let Try { speed, spin, mut run } = tried;
        let (far, turn) = self.misses(&run, goal);
        let gap = |lays: &[Lay]| press::gap(&self.load, lays, self.solids, LOW);
        let hearts: Vec<Vec3> = run.lays.iter().map(|it| self.load.heart(it)).collect();
        // How far it went until each look, with its turning.
        let mut went = vec![0.0];
        for look in 1..run.lays.len() {
            let turned = self.load.bodies[0].swings(run.lays[look - 1][0].turned(&run.lays[look][0]));
            went.push(went[look - 1] + hearts[look - 1].distance(hearts[look]) + turned);
        }
        let all = went[went.len() - 1].max(1e-6);
        let last = run.lays.len() - 1;
        let moved = |look: usize, lays: &[Lay], share: f32| -> Vec<Lay> {
            let (heart, turn) = (hearts[look], Quat::IDENTITY.slerp(turn, share));
            let by = heart + far * share;
            lays.iter().map(|it| Lay::new(by + turn * (it.at - heart), (turn * it.turn).normalize())).collect()
        };
        let room = [gap(run.end()), gap(&moved(last, run.end(), 1.0))].map(|it| it.unwrap_or(0.0));
        let one = |look: usize| {
            let share = if look == last { 1.0 } else { eased(went[look] / all) };
            let mut lays = moved(look, &run.lays[look], share);
            let mut up = 0.0;
            if look < last
                && let (Some(was), Some(is)) = (gap(&run.lays[look]), gap(&lays))
            {
                let deep = share * room[1].min(0.0) - DENTS;
                let wants = (was + share * (room[1] - room[0])).max(deep);
                up = (wants - is) * (1.0 - eased(was / LOW));
                up += (deep - is - up).max(0.0);
            }
            lays.iter_mut().for_each(|it| it.at.z += up);
            (lays, (far * share + Vec3::Z * up).length())
        };
        let (lays, off): (Vec<Vec<Lay>>, Vec<f32>) = (0..=last).into_par_iter().map(one).unzip();
        let most = off.into_iter().fold(0.0, f32::max);
        // What it gives to the ground stays the same, because the middle of its weight is moved and never turned.
        press::moved(&mut run.touches, &run.lays, &lays, self.solids);
        run.lays = lays;
        run.lays[last][0] = *goal;
        let degrees = turn.to_scaled_axis().length().to_degrees();
        Led { run, assist: Assist { metres: most, degrees, speed: speed.length(), spin: spin.length() } }
    }

    /// The same way from its first touch on, moved over the ground and turned around the way up as a whole, so that it ends at the goal. Its
    /// flight is what brings it from the start to that touch, so all of it is in the speed and the spin at the start.
    fn backwards(&self, mut tried: Try, goal: &Lay) -> Option<Try> {
        let lands = tried.run.lands();
        if lands < 12 || lands >= tried.run.lays.len() {
            return None;
        }
        let (far, turn) = self.misses(&tried.run, goal);
        let (end, angle) = (self.load.heart(tried.run.end()), yaw(turn));
        let (far, turn) = (far.with_z(0.0), Quat::from_rotation_z(angle));
        let hits = self.load.heart(&tried.run.lays[lands]);
        let more = (end + far + turn * (hits - end) - hits).with_z(0.0);
        for (look, lays) in tried.run.lays.iter_mut().enumerate() {
            let heart = self.load.heart(lays);
            let (turn, to) = if look < lands {
                let share = look as f32 / lands as f32;
                (Quat::from_rotation_z(angle * share), heart + more * share)
            } else {
                (turn, end + far + turn * (heart - end))
            };
            lays.iter_mut().for_each(|it| *it = Lay::new(to + turn * (it.at - heart), (turn * it.turn).normalize()));
        }
        press::turned(&mut tried.run.touches, turn);
        let seconds = lands as f32 * LOOK;
        tried.speed += more / seconds;
        tried.spin += Vec3::Z * angle / seconds;
        Some(tried)
    }

    /// A way that ends at the goal with no more help than the budget, or how much it takes.
    fn led(&self, goal: &Lay, budget: &Assist) -> Result<Led> {
        let near = self.lead(self.search(self.run(Vec3::ZERO, Vec3::ZERO)?, goal, budget), goal);
        if near.assist.is_within(budget) {
            return Ok(near);
        }
        // No start near the one that was asked for ends there. So the end is certain, and the way to it is worked out from there.
        let first = Try { speed: Vec3::ZERO, spin: Vec3::ZERO, run: self.run(Vec3::ZERO, Vec3::ZERO)? };
        let back = self.backwards(first, goal).map(|it| self.lead(it, goal));
        match back {
            Some(back) if back.assist.is_within(budget) => Ok(back),
            _ => Err(TooFar { needs: near.assist, budget: *budget }.into()),
        }
    }
}

/// The rows of every look as frames. The last frame is the last row, whatever `fps` is.
fn frames(rows: &[Vec<Lay>], fps: f32) -> Vec<Vec<Lay>> {
    let last = rows.len() - 1;
    let many = (last as f32 * LOOK * fps - 1e-3).ceil().max(0.0) as usize;
    let row = |frame: usize| {
        let at = frame as f32 / (fps * LOOK);
        let first = (at + 1e-3).floor() as usize;
        if frame == many || first >= last {
            return rows[last].clone();
        }
        let share = (at - first as f32).max(0.0);
        rows[first].iter().zip(&rows[first + 1]).map(|(a, b)| if share < 1e-3 { *a } else { a.mix(b, share) }).collect()
    };
    (0..=many).map(row).collect()
}

/// Lets a thing fall on what is solid there, until it lies still. The same drop always gives the same fall, to the last bit.
///
/// With [`Rest::At`] it first looks for a speed and a spin near those of the drop, within the budget, with which physics nearly ends
/// there. What is still missing is spread over its flight and its slide. When no such start is found, its way from the first touch on is
/// moved as a whole, and only its flight changes. Its contacts always
/// give the ground what they gave before it was moved, at the places and out of the ground where it goes now. When that takes more than the
/// budget as well, the error is a [`TooFar`].
pub fn fall(drop: &Drop, solids: &Solids, rest: &Rest, fps: f32) -> Result<Fall> {
    ensure!(fps.is_finite() && fps > 0.0 && drop.second.is_finite(), "a fall needs frames and a second");
    ensure!(drop.speed.is_finite() && drop.spin.is_finite(), "its speed and its spin");
    let load = Load::of(drop.prop, drop.joints)?;
    let from = match drop.pieces {
        Some(pieces) => {
            ensure!(drop.prop.is_limp() && pieces.len() == load.bodies.len(), "{} pieces fall, and it has {}", pieces.len(), drop.prop.pieces().len());
            pieces.to_vec()
        }
        None => vec![drop.from; load.bodies.len()],
    };
    ensure!(from.iter().all(|it| it.at.is_finite() && it.turn.is_normalized()), "it falls from nowhere");
    let case = Case { load, from, speed: drop.speed, spin: drop.spin, solids, cut: Cut::new(Mutex::default()) };
    let Led { run, assist } = match rest {
        Rest::Free => Led { run: case.run(Vec3::ZERO, Vec3::ZERO)?, assist: Assist::default() },
        Rest::At { lay, budget } => {
            ensure!(lay.at.is_finite() && lay.turn.is_normalized(), "it cannot end there");
            ensure!(budget.is_sane(), "a budget is nothing or more, and not {budget}");
            case.led(lay, budget)?
        }
    };
    let contacts = press::contacts(&case.load, &run.lays, &run.touches, solids, drop.second, drop.source);
    let rows = frames(&run.lays, fps);
    let rests = drop.second + (run.lays.len() - 1) as f32 * LOOK;
    let lays = rows.iter().map(|it| it[0]).collect();
    Ok(Fall { fps, lays, pieces: if drop.prop.is_limp() { rows } else { Vec::new() }, contacts, rests, assist })
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;

    #[test]
    fn worked_out_from_its_end_only_the_flight_is_another_one() {
        let prop = Prop::read(r#"{"weight": 1.0, "solids": [{"hull": {"box": [0.1, 0.2, 0.05]}}]}"#).unwrap();
        let solids = Solids::field(Vec2::splat(-4.0), Vec2::splat(4.0), 0.5, &|_| 0.0);
        let from = vec![Lay::new(Vec3::Z * 0.6, Quat::from_rotation_x(0.3))];
        let case = Case { load: Load::of(&prop, &[]).unwrap(), from, speed: Vec3::X, spin: Vec3::Y, solids: &solids, cut: Cut::default() };
        let first = || Try { speed: Vec3::ZERO, spin: Vec3::ZERO, run: case.run(Vec3::ZERO, Vec3::ZERO).unwrap() };
        let free = first();
        let end = free.run.end()[0];
        let goal = Lay::new(end.at + Vec3::new(0.2, -0.1, 0.0), (Quat::from_rotation_z(0.5) * end.turn).normalize());
        let back = case.backwards(first(), &goal).unwrap();
        let lands = free.run.lands();
        assert!(back.run.end()[0].at.distance(goal.at) < 1e-4 && back.run.end()[0].turned(&goal).length() < 1e-3);
        assert_eq!(back.run.lays[0], case.from);
        // From its first touch on it goes the same way, seen from its end.
        for look in [lands, lands + 5, lands + 10] {
            let own = |run: &Run| run.lays[look][0].within(&run.end()[0].inverse());
            assert!(own(&back.run).at.distance(own(&free.run).at) < 1e-4, "{look}");
        }
        // Its start says how far the flight goes now, and the ground is pushed the way that it goes.
        let went = |run: &Run| case.load.heart(&run.lays[lands]) - case.load.heart(&run.lays[0]);
        assert!((went(&back.run) - went(&free.run) - back.speed * lands as f32 * LOOK).length() < 1e-4);
        assert!((back.spin.z - 0.5 / (lands as f32 * LOOK)).abs() < 1e-2);
        let given = |run: &Run| run.touches.iter().flatten().map(|it| it.impulse).sum::<Vec3>();
        assert!(given(&back.run).distance(Quat::from_rotation_z(0.5) * given(&free.run)) < 1e-3);
        let led = case.lead(back, &goal);
        assert!(led.assist.metres < 0.001 && led.assist.degrees < 0.1, "{}", led.assist);
    }
}
