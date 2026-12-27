//! Search only motions that keep the leading contact fixed. Moving along a site or around it
//! gives a new contact, rolling about the pair of pads and swinging the elbow do not.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};

use super::{
    Ask, CLOSE, Grip, HandPlan, Held, Hold, Human, Missed, Pose, Posed, Why,
    arm::{Arm, Reach},
    fingers::Hand,
};
use crate::{anatomy, grasp};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Pick {
    pub turn: f32,
    pub slide: f32,
}

fn wrapped(angle: f32) -> f32 {
    angle - TAU * (angle / TAU).round()
}

impl Pick {
    fn frame(self, lead: &Hold) -> Quat {
        lead.site.place.turn * Quat::from_rotation_x(self.turn)
    }

    fn near(self, last: Self) -> Self {
        Self { turn: last.turn + wrapped(self.turn - last.turn), ..self }
    }

    fn change(self, previous: Self) -> f32 {
        wrapped(self.turn - previous.turn).powi(2) + ((self.slide - previous.slide) / 0.05).powi(2)
    }

    pub fn limit(self, lead: &Hold) -> Self {
        let [a, b] = lead.free.turns;
        let [x, y] = lead.free.slides;
        Self { turn: if lead.site.round { self.turn } else { self.turn.clamp(a, b) }, slide: self.slide.clamp(x, y) }
    }
}

pub(super) fn samples(lead: &Hold) -> Vec<Pick> {
    let [a, b] = if lead.site.round { [-PI, PI] } else { lead.free.turns };
    let [x, y] = lead.free.slides;
    let turns = if a == b { 0 } else { 24 };
    let slides = if x == y { 0 } else { 2 };
    let mut row = Vec::new();
    for i in 0..=turns {
        if i == turns && lead.site.round {
            break;
        }
        for j in 0..=slides {
            row.push(Pick { turn: a + (b - a) * i as f32 / 24.0, slide: x + (y - x) * j as f32 / 2.0 });
        }
    }
    row
}

struct Search<'a> {
    h: &'a Human,
    arm: Arm,
    hand: Hand,
    plan: &'a HandPlan,
    ask: &'a Ask<'a>,
    pose: Pose,
    posed: Posed,
}

#[derive(Clone, Copy)]
struct Choice {
    pick: Pick,
    reach: Reach,
    space: f32,
    roll: f32,
    cost: f32,
}

impl Choice {
    fn better_than(&self, other: &Self) -> bool {
        if self.fits() != other.fits() { self.fits() } else { self.cost < other.cost }
    }

    fn fits(&self) -> bool {
        self.reach.far <= 1e-5 && self.reach.excess <= 0.0 && self.space >= 0.0
    }
}

#[derive(Clone, Copy)]
enum Roll {
    Sweep,
    Further,
    Refine(f32, f32),
    Full,
}

const SLIDE_RATE: f32 = 0.03;

impl Roll {
    fn turn_rate(self) -> f32 {
        if matches!(self, Self::Further) { 2.4 } else { 1.2 }
    }
}

impl<'a> Search<'a> {
    fn new(h: &'a Human, pose: &Pose, posed: &Posed, side: usize, plan: &'a HandPlan, ask: &'a Ask) -> Self {
        Self {
            h,
            arm: Arm::new(h, posed, side, ask),
            hand: Hand::within(h, side, plan.leads(), &ask.limits),
            plan,
            ask,
            pose: pose.clone(),
            posed: posed.clone(),
        }
    }

    fn put(&mut self, reach: &Reach) -> [Pick; 5] {
        let also = self.hand.put(self.h, &mut self.pose, self.arm.side, self.plan, reach.bend.joints[2], reach.turn, CLOSE);
        self.arm.put(self.h, &mut self.pose, &mut self.posed, reach);
        also
    }

    fn trial(&mut self, pick: Pick, at: Vec3, turn: Quat, roll: f32, coarse: bool) -> Choice {
        let target = at - turn * self.hand.at;
        let reach = self.arm.reach(target, turn, self.hand.axes, self.ask, coarse, matches!(self.plan.leads().grip, Grip::Palm(_)));
        let mut cost = reach.cost + 0.1 * roll.powi(2);
        let mut space = 0.0;
        if let Some(room) = self.ask.room {
            self.put(&reach);
            let overlap = self.hand.clear_spare(self.h, &mut self.pose, &mut self.posed, self.arm.side, self.plan, pick, Some(room));
            space = room(&self.posed).min(-overlap);
            // A clear sample beats a more comfortable turn that just grazes the obstacle.
            if space < 0.0 {
                cost += 100.0 - space * 3000.0;
            }
        }
        Choice { pick, reach, cost, space, roll }
    }

    fn orient(&mut self, pick: Pick) -> (Vec3, Vec3, Quat) {
        let lead = self.plan.leads();
        let (at, out) = lead.goal(pick.turn, pick.slide);
        let aim = self.arm.aim(at);
        if let Grip::Tip(finger) = lead.grip {
            self.hand.press(finger, -out.dot(aim));
        }
        let turn = self.hand.orient(lead, out, aim);
        (at, out, turn)
    }

    fn best(&mut self, pick: Pick, how: Roll) -> Choice {
        let lead = self.plan.leads();
        let (at, out, turn) = self.orient(pick);
        if matches!(lead.grip, Grip::Pinch(..))
            && lead.much >= 1.0
            && let Some(old) = self.ask.before.and_then(|held| held.hand)
        {
            let fixed = pick.frame(lead) * old;
            if (fixed * self.hand.out).dot(out) > 0.99999 {
                let mut best = self.trial(pick, at, fixed, 0.0, false);
                if best.fits() {
                    return best;
                }
                // Roll about the two contact points before allowing either of them to slide.
                let rates = [0.36, 0.72, 1.08, 1.44, 1.80, 2.16, 2.88, 3.60, 4.32];
                let steps = if matches!(how, Roll::Further) { &rates[..] } else { &rates[..3] };
                for rate in steps.iter().flat_map(|&rate| [rate, -rate]) {
                    let r = rate * self.ask.elapsed();
                    let trial = self.trial(pick, at, Quat::from_axis_angle(out, r) * fixed, r, false);
                    if trial.fits() {
                        return trial;
                    }
                    if trial.cost < best.cost {
                        best = trial;
                    }
                }
                return best;
            }
        }
        let coarse = matches!(how, Roll::Sweep);
        let mut roll = 0.0;
        let steps = [PI / 3.0, PI / 9.0, PI / 27.0, PI / 81.0, PI / 243.0, PI / 729.0];
        let steps = match how {
            Roll::Full | Roll::Further => &steps[..],
            Roll::Sweep => &steps[..2],
            Roll::Refine(centre, step) => {
                let mut best = self.trial(pick, at, Quat::from_axis_angle(out, centre) * turn, centre, false);
                for r in [centre - step, centre + step] {
                    let trial = self.trial(pick, at, Quat::from_axis_angle(out, r) * turn, r, coarse);
                    if trial.cost < best.cost {
                        best = trial;
                    }
                }
                return best;
            }
        };
        let mut best = self.trial(pick, at, turn, 0.0, coarse);
        if !matches!(lead.grip, Grip::Palm(_)) {
            for &step in steps {
                let centre = roll;
                for i in -2..=2 {
                    if i == 0 {
                        continue;
                    }
                    let r = wrapped(centre + step * i as f32);
                    if 0.1 * r * r >= best.cost {
                        continue;
                    }
                    let other = self.trial(pick, at, Quat::from_axis_angle(out, r) * turn, r, coarse);
                    if other.cost < best.cost {
                        roll = r;
                        best = other;
                    }
                }
            }
        }
        best
    }

    fn find(&mut self, fast: bool) -> Choice {
        let lead = self.plan.leads();
        let ask = self.ask;
        let before = previous(ask);
        let closed = ask.before.is_some_and(|last| last.much >= 1.0) && lead.much >= 1.0;
        let seconds = ask.elapsed();

        let motion = 0.005 / seconds.powi(2);
        let mut try_pick = |mut pick: Pick, how: Roll| {
            if let Some(last) = before
                && closed
            {
                let turn_limit = how.turn_rate() * seconds;
                let slide_limit = SLIDE_RATE * seconds;
                pick.turn = last.turn + wrapped(pick.turn - last.turn).clamp(-turn_limit, turn_limit);
                pick.slide = last.slide + (pick.slide - last.slide).clamp(-slide_limit, slide_limit);
            }
            let pick = pick.limit(lead);
            let mut choice = self.best(pick, how);
            if let Some(last) = before {
                choice.cost += pick.change(last) * motion;
                if lead.site.round {
                    choice.pick = pick.near(last);
                }
            }
            choice
        };
        let mut best = try_pick(before.unwrap_or_default(), Roll::Full);
        if closed && best.fits() {
            return best;
        }
        if let Some(last) = before
            && closed
            && ask.before.is_some_and(|h| h.hand.is_some())
            && matches!(lead.grip, Grip::Pinch(..))
        {
            return release(lead, last, best, ask.elapsed(), try_pick);
        }
        for pick in samples(lead) {
            if pick == best.pick || before.is_some_and(|last| pick.change(last) * motion >= best.cost) {
                continue;
            }
            let other = try_pick(pick, if fast { Roll::Sweep } else { Roll::Full });
            if other.cost < best.cost {
                best = other;
            }
        }
        // Polish the best roll, then refine turn and roll together on the same side of the rod.
        if fast {
            let polished = try_pick(best.pick, Roll::Full);
            best = polished;
        }
        let [a, b] = lead.free.turns;
        let [x, y] = lead.free.slides;
        let mut angle = if lead.site.round { TAU / 24.0 } else { (b - a) / 24.0 };
        let mut length = (y - x) / 2.0;
        for _ in 0..8 {
            angle *= 0.5;
            length *= 0.5;
            for (dt, ds) in [(angle, 0.0), (0.0, length)] {
                if dt == 0.0 && ds == 0.0 {
                    continue;
                }
                let pick = best.pick;
                for sign in [-1.0, 1.0] {
                    let how = if fast { Roll::Refine(best.roll, angle) } else { Roll::Full };
                    let other = try_pick(Pick { turn: pick.turn + sign * dt, slide: pick.slide + sign * ds }, how);
                    if other.cost < best.cost {
                        best = other;
                    }
                }
            }
        }
        best
    }
}

fn release(lead: &Hold, last: Pick, mut best: Choice, seconds: f32, mut try_pick: impl FnMut(Pick, Roll) -> Choice) -> Choice {
    let slide_limit = SLIDE_RATE * seconds;
    // Look nearby before letting go further. In the wider search, try the
    // direction that helped most and stop as soon as the wrist fits.
    for how in [Roll::Full, Roll::Further] {
        let further = matches!(how, Roll::Further);
        let limit = how.turn_rate() * seconds;
        let toward = limit.copysign(best.pick.turn - last.turn);
        for dt in [toward, -toward, 0.0] {
            for ds in [0.0, slide_limit, -slide_limit] {
                if ds != 0.0 && lead.free.slides[0] == lead.free.slides[1] {
                    continue;
                }
                if dt == 0.0 && ds == 0.0 && !further {
                    continue;
                }
                let trial = try_pick(Pick { turn: last.turn + dt, slide: last.slide + ds }, how);
                if trial.better_than(&best) {
                    best = trial;
                    if further && best.fits() {
                        return best;
                    }
                }
            }
        }
        if best.fits() {
            break;
        }
    }

    best
}

fn previous(ask: &Ask) -> Option<Pick> {
    ask.before.map(|it| Pick { turn: it.turn, slide: it.slide })
}

/// Bring this hand to its holds. On failure the pose keeps the nearest attempt.
pub fn hold(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, plan: &HandPlan, ask: &Ask) -> Result<Held, Missed> {
    let seconds = ask.elapsed();
    // Resolve a closed pinch at about 120 Hz, with bounded work after a long pause.
    let steps = (120.0 * seconds).round().clamp(1.0, 16.0) as usize;
    if steps > 1
        && matches!(plan.leads().grip, Grip::Pinch(..))
        && plan.leads().much >= 1.0
        && let Some(last) = ask.before
        && last.hand.is_some()
        && let Some(from) = last.anchor
    {
        let mut held = last.clone();
        let mut intermediate = plan.clone();
        // Interpolate the axis of the rod and the spin around it separately.
        // Combined quaternion interpolation would also bow the axis out of its plane.
        let to = plan.leads.site.place;
        let swing = Quat::from_rotation_arc(from.turn * Vec3::X, to.turn * Vec3::X);
        let spin = (swing * from.turn).conjugate() * to.turn;
        let dt = seconds / steps as f32;
        for i in 1..steps {
            let t = i as f32 / steps as f32;
            let turn = Quat::IDENTITY.slerp(swing, t) * from.turn * Quat::IDENTITY.slerp(spin, t);
            intermediate.leads.site.place = crate::Place { turn: turn.normalize(), at: from.at.lerp(to.at, t), scale: from.scale.lerp(to.scale, t) };
            let step = Ask { seconds: dt, before: Some(&held), ..*ask };
            // Only the final anchor and its surroundings are guaranteed. If an interpolated
            // pose is blocked, spend the remaining time on the actual request.
            let Ok(next) = solve(human, pose, posed, side, &intermediate, &step) else {
                let remaining = Ask { seconds: dt * (steps + 1 - i) as f32, ..step };
                return solve(human, pose, posed, side, plan, &remaining);
            };
            held = next;
        }
        return solve(human, pose, posed, side, plan, &Ask { seconds: dt, before: Some(&held), ..*ask });
    }
    solve(human, pose, posed, side, plan, ask)
}

fn solve(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, plan: &HandPlan, ask: &Ask) -> Result<Held, Missed> {
    let mut search = Search::new(human, pose, posed, side, plan, ask);
    let lead = plan.leads();
    let fast = matches!(lead.grip, Grip::Pinch(..)) && ask.room.is_none() && lead.site.round && ask.before.is_none();
    let mut best = search.find(fast);
    if fast && !best.fits() {
        best = search.find(false);
    }
    // Restore the pressing finger for the chosen contact after trying the last candidate.
    if matches!(lead.grip, Grip::Tip(_)) {
        search.orient(best.pick);
    }
    let others = search.put(&best.reach);
    let overlap = search.hand.clear_spare(human, &mut search.pose, &mut search.posed, side, plan, best.pick, ask.room);
    *pose = search.pose;
    *posed = search.posed;
    let Pick { turn, slide } = best.pick;
    let mut gap = lead.gap(human, posed, side, turn, slide);
    for (also, pick) in plan.also().iter().zip(others) {
        gap = gap.max(also.gap(human, posed, side, pick.turn, pick.slide));
    }
    let wrist = ask.limits.beyond_wrist(&anatomy::wrist(human, posed, side));
    let room = overlap.max(ask.room.map_or(0.0, |f| -f(posed)));
    let miss = |why, by| Err(Missed { side, why, by });
    if best.reach.far > 1e-5 {
        miss(Why::Far, best.reach.far)
    } else if wrist > 0.001 {
        miss(Why::Wrist, wrist)
    } else if gap > CLOSE {
        miss(Why::Fingers, gap)
    } else if room > 0.0 {
        miss(Why::Room, room)
    } else {
        let hand = (matches!(lead.grip, Grip::Pinch(..)) && lead.much >= 1.0).then(|| (best.pick.frame(lead).conjugate() * best.reach.turn).normalize());
        Ok(Held { anchor: Some(lead.site.place), elbow: Some(posed.bone(human.arm[side].middle).at), hand, much: lead.much, turn, slide, gap })
    }
}

/// Brings a wrist to a place of its own, for a hand whose fingers were closed before. `to` has the wrist and how the hand is turned from rest.
/// On failure the pose keeps the nearest attempt.
pub fn wrist_to(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, to: crate::Place, ask: &Ask) -> Result<Held, Missed> {
    let arm = Arm::new(human, posed, side, ask);
    let reach = arm.reach(to.at, to.turn, grasp::ways(human, side), ask, false, true);
    arm.put(human, pose, posed, &reach);
    let wrist = ask.limits.beyond_wrist(&anatomy::wrist(human, posed, side));
    let miss = |why, by| Err(Missed { side, why, by });
    if reach.far > 1e-5 {
        miss(Why::Far, reach.far)
    } else if wrist > 0.001 {
        miss(Why::Wrist, wrist)
    } else {
        Ok(Held { much: 1.0, elbow: Some(posed.bone(human.arm[side].middle).at), ..Held::default() })
    }
}

/// What it costs an arm to bring its wrist there: how uneasy that is, by how many metres it is too short, and by how many degrees the wrist
/// goes too far. For choosing between places without moving anybody.
#[must_use]
pub fn wrist_cost(human: &Human, posed: &Posed, side: usize, to: crate::Place, ask: &Ask) -> [f32; 3] {
    let reach = Arm::new(human, posed, side, ask).reach(to.at, to.turn, grasp::ways(human, side), ask, true, false);
    [reach.cost, reach.far, reach.excess]
}

struct Node {
    pick: Pick,
    cost: f32,
    from: usize,
}

/// Least total cost through one uninterrupted hold. The second pass samples around the entire first path.
fn path(frames: &mut [Search], before: Option<Pick>, coarse: Option<&[Pick]>) -> Vec<Pick> {
    let mut rows: Vec<Vec<Node>> = Vec::new();
    for (i, frame) in frames.iter_mut().enumerate() {
        let lead = frame.plan.leads();
        // Compare squared rate with pose cost, both integrated over equal time intervals.
        let motion = 1.0 / (150.0 * frame.ask.elapsed().powi(2));
        let picks = if let Some(path) = coarse {
            let [a, b] = lead.free.turns;
            let [x, y] = lead.free.slides;
            let angle = if lead.site.round { TAU / 24.0 } else { (b - a) / 24.0 };
            let mut row = Vec::new();
            for dt in -3..=3 {
                for ds in -2..=2 {
                    let pick = Pick { turn: path[i].turn + dt as f32 * angle / 3.0, slide: path[i].slide + ds as f32 * (y - x) / 4.0 }.limit(lead);
                    if !row.contains(&pick) {
                        row.push(pick);
                    }
                }
            }
            row
        } else {
            samples(lead)
        };
        let mut row = Vec::new();
        for pick in picks {
            let mut cost = frame.best(pick, Roll::Full).cost;
            let mut from = 0;
            if let Some(last) = rows.last() {
                let mut best = f32::INFINITY;
                for (j, node) in last.iter().enumerate() {
                    let value = node.cost + pick.change(node.pick) * motion;
                    if value < best {
                        from = j;
                        best = value;
                    }
                }
                cost += best;
            } else if let Some(last) = before {
                cost += pick.change(last) * motion;
            }
            row.push(Node { pick, cost, from });
        }
        rows.push(row);
    }
    let mut index = rows.last().and_then(|row| row.iter().enumerate().min_by(|a, b| a.1.cost.total_cmp(&b.1.cost))).map_or(0, |(i, _)| i);
    let mut result = Vec::new();
    for row in rows.iter().rev() {
        result.push(row[index].pick);
        index = row[index].from;
    }
    result.reverse();
    result
}

/// Choose a turn in radians and a slide in metres for each frame. Gaps separate independent holds.
pub fn choose(human: &Human, poses: &[Pose], side: usize, plans: &[Option<HandPlan>], ask: &Ask) -> Vec<Option<(f32, f32)>> {
    let mut result = vec![None; plans.len()];
    let mut i = 0;
    while i < plans.len().min(poses.len()) {
        let mut frames = Vec::new();
        let start = i;
        while let (Some(pose), Some(Some(plan))) = (poses.get(i), plans.get(i)) {
            frames.push(Search::new(human, pose, &human.place(pose), side, plan, ask));
            i += 1;
        }
        if frames.is_empty() {
            i += 1;
            continue;
        }
        let mut last = if start == 0 { previous(ask) } else { None };
        let coarse = path(&mut frames, last, None);
        let refined = path(&mut frames, last, Some(&coarse));
        for (j, mut pick) in refined.into_iter().enumerate() {
            if let Some(prev) = last
                && frames[j].plan.leads().site.round
            {
                pick = pick.near(prev);
            }
            result[start + j] = Some((pick.turn, pick.slide));
            last = Some(pick);
        }
    }
    result
}
