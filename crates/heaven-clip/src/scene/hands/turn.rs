//! Plan a pinch in the frame of the two pads. There are two independent
//! turns: the object can spin around its axis, and the hand can roll about
//! the line through both pads. Neither requires either pad to slide.
use super::super::script::{self, Path, Target};
use super::{Acted, Motion, Reach, Script, ease, face, hold_at, pole, relax};
use anyhow::Result;
use glam::{Quat, Vec3};
use heaven_anim::{
    Pose, Posed, anatomy,
    clear::{self, HandShape},
    hold::{self, Ask, HandPlan, Held},
};

#[derive(Clone, Copy)]
pub(super) struct Roll {
    hand: Quat,
    cost: f32,
    pub spin: f32,
    roll: f32,
    pub from: f32,
    pub until: f32,
}

impl Roll {
    pub fn at(&self, time: f32) -> (Quat, f32) {
        let (roll, spin) = self.angles(time);
        (Quat::from_rotation_z(roll) * self.hand, spin)
    }
    fn angles(&self, time: f32) -> (f32, f32) {
        let u = (time - self.from) / (self.until - self.from);
        let t = script::turn_time(u);
        let t = t + 0.2 * (t * 2. - 1.) * t * (1. - t);
        // The hand leads the object, slowing to meet it without reversing.
        (self.roll * t * (2. - t), t * self.spin)
    }
}

struct Grip {
    held: Held,
    pose: Pose,
    cost: f32,
    tilt: f32,
    offset: Vec3,
}

pub(super) fn plan(
    s: &Script,
    m: &Motion,
    r: Reach,
    person: &Acted,
    held: &Held,
    posed: &Posed,
    space: &dyn Fn(&Posed) -> f32,
) -> Result<Option<(Held, Roll, Pose)>> {
    use std::f32::consts::TAU;
    let g = r.grasp;
    let Some(hand) = held.hand else { return Ok(None) };
    let item = &s.items[g.prop];
    let Some(path) =
        item.paths.iter().find(|it| matches!(it.to, Target::Mark(_, heaven_anim::prop::Mark::Mouth, _)) && it.from >= g.from && it.until <= g.until)
    else {
        return Ok(None);
    };
    let from = m.sheathed.iter().find(|it| it.prop == g.prop).map_or(path.from, |slot| slot.until);
    if path.until <= from {
        return Ok(None);
    }
    let i = (g.from * s.fps).floor() as usize;
    let primary = hold_at(s, m, r, i);
    let h = &person.human;
    let arm = h.arm[g.side];
    let site = primary.site.place;
    let initial = site.turn * Quat::from_rotation_x(held.turn);
    let local = initial.conjugate() * (posed.bone(arm.end).at - site.at) - Vec3::X * held.slide;
    let tilt = local.y.atan2(local.x);
    let origin = &person.take.poses[i];
    let elbow = pole(r, s, h, posed);
    let limits = super::margin(person.limits, 0.12);
    let pickup = |turn: f32, angle: f32| -> Result<Option<Grip>> {
        let mut lead = primary;
        lead.site.round = false;
        lead.free.turns = [turn; 2];
        let plan = HandPlan::new(lead, vec![])?;
        let pivot = Quat::from_rotation_z(angle - tilt);
        let fixed = Held { hand: Some(pivot * hand), turn, anchor: None, elbow: None, ..*held };
        let mut pose = origin.clone();
        let mut body = h.place(&pose);
        let Ok(next) = hold::hold(h, &mut pose, &mut body, g.side, &plan, &Ask { limits, elbow, before: Some(&fixed), ..Default::default() }) else {
            return Ok(None);
        };
        relax(h, &mut pose, &mut body, g, 0.);
        let gap = space(&body);
        if gap < 0. {
            return Ok(None);
        }
        let wrist = anatomy::wrist(h, &body, g.side);
        let [shoulder, elbow, _] = arm.joints(&body);
        let cost = ((0.001 - gap).max(0.) / 0.0002).powi(2)
            + ((wrist.bends.abs() - 40.).max(0.) / 2.).powi(2)
            + ((local.truncate().length() * angle.cos() - 0.023).max(0.) / 0.015).powi(2)
            + (wrist.bends / 40.).powi(2)
            + (wrist.leans / 14.).powi(2)
            + (wrist.twists.unwrap_or(0.) / 50.).powi(2)
            + ((elbow.z - shoulder.z + 0.155).max(0.) / 0.03).powi(2);
        Ok(Some(Grip { held: next, pose, cost, tilt: angle, offset: pivot * local }))
    };
    let mut picks = Vec::new();
    if primary.site.round && item.slot.is_some() {
        // Leave room between the heel of the hand and the rim, then refine
        // both angles independently of the turn proposed for the first frame.
        let radius = local.truncate().length();
        let limit = (0.022 / radius).clamp(0., 1.).acos();
        for j in 0..32 {
            let turn = TAU * j as f32 / 32.;
            for angle in [limit, -limit, limit * 0.65, -limit * 0.65, 0.] {
                if let Some(pick) = pickup(turn, angle)? {
                    picks.push(pick);
                }
            }
        }
        picks.sort_by(|x, y| x.cost.total_cmp(&y.cost));
        picks.truncate(3);
        for pick in &mut picks {
            for step in [0.1, 0.05, 0.025, 0.0125, 0.00625] {
                for (dt, da) in [(step, 0.), (-step, 0.), (0., step), (0., -step)] {
                    if let Some(next) = pickup(pick.held.turn + dt, pick.tilt + da)?
                        && next.cost < pick.cost
                    {
                        *pick = next;
                    }
                }
            }
        }
    }
    picks.sort_by(|x, y| x.cost.total_cmp(&y.cost));
    picks.dedup_by(|a, b| (a.held.turn - b.held.turn).abs() < 0.05 && (a.tilt - b.tilt).abs() < 0.05);
    if picks.is_empty() {
        picks.push(Grip { held: held.clone(), pose: origin.clone(), cost: 0., tilt, offset: local });
    }
    let mut best = None;
    let mut min = f32::INFINITY;
    for pick in picks {
        if pick.cost >= min {
            continue;
        }
        if let Some(roll) = choose_roll(s, m, r, person, &pick, path, from)?
            && pick.cost + roll.cost < min
        {
            min = pick.cost + roll.cost;
            best = Some((pick.held, roll, pick.pose));
        }
    }
    Ok(best)
}

fn choose_roll(s: &Script, m: &Motion, r: Reach, person: &Acted, pick: &Grip, path: &Path, from: f32) -> Result<Option<Roll>> {
    let held = &pick.held;

    let g = r.grasp;
    let Some(hand) = held.hand else { return Ok(None) };
    let item = &s.items[g.prop];
    let h = &person.human;
    let arm = h.arm[g.side];
    let last = s.frame(path.until);
    let a = s.frame(from);
    let score = |roll: Roll, i: usize, prev: &mut Option<Vec3>, dt: f32| -> Result<(f32, Quat)> {
        let mut lead = hold_at(s, m, r, i);
        let mut pose = person.take.poses[i].clone();
        let mut posed = h.place(&pose);
        let (hand, spin) = roll.at(s.time(i));
        let turn = held.turn + spin;
        let fixed = Held { anchor: None, hand: Some(hand), turn, elbow: *prev, ..*held };
        lead.site.round = false;
        lead.free.turns = [turn; 2];
        let plan = HandPlan::new(lead, vec![])?;
        let elbow = pole(r, s, h, &posed);
        let limits = super::margin(person.limits, 0.12);
        let result = hold::hold(h, &mut pose, &mut posed, g.side, &plan, &Ask { seconds: dt, limits, before: Some(&fixed), elbow, ..Default::default() });
        relax(h, &mut pose, &mut posed, g, ease((s.time(i) - from) / (path.until - from)));
        let wrist = anatomy::wrist(h, &posed, g.side);
        let distance =
            face(h, &posed, g.side, person.marks).min(clear::room(&HandShape::of(h, &posed, g.side), item.sheet, &m.props[i][g.prop], g.grip.fingers()));
        let [shoulder, elbow, _] = arm.joints(&posed);
        let mut cost = (wrist.bends / 48.0).powi(2) + (wrist.leans / 22.0).powi(2) + (wrist.twists.unwrap_or(0.0) / 75.0).powi(2);
        cost += ((wrist.bends - wrist.bends.clamp(-35., 40.)) / 4.).powi(2) + ((wrist.leans.abs() - 12.).max(0.) / 4.).powi(2);
        cost += ((elbow.z - shoulder.z + 0.18) / 0.10).powi(2);
        let head = h.turned(&posed, h.head());
        let mouth = posed.bone(h.head()).at + head * person.marks.mouth;
        let eye = mouth + head * Vec3::new(0.0, 0.017, 0.067);
        let sight = clear::Pill::new(eye, eye - head * Vec3::Y * 0.35, 0.025);
        let fingers = HandShape::of(h, &posed, g.side);
        for pill in fingers.palm().iter().chain(hold::Finger::ALL.into_iter().flat_map(|f| fingers.finger(f))) {
            cost += ((-clear::pills(pill, &sight)).max(0.0) / 0.010).powi(2);
        }
        let at = posed.bone(arm.end).at;
        let close = ease((s.time(i) - from) / (path.until - from));
        cost += close * ((wrist.leans.abs() - 12.).max(0.) / 1.5).powi(2);
        let height =
            fingers.palm().iter().chain(hold::Finger::ALL.into_iter().flat_map(|f| fingers.finger(f))).map(|p| p.from.z.max(p.to.z)).fold(at.z, f32::max);
        cost += close * ((height - mouth.z - 0.022).max(0.0) / 0.008).powi(2);
        cost += close * ((at.z - mouth.z + 0.095).max(0.0) / 0.006).powi(2);
        if let Some(old) = *prev {
            cost += 100.0 * elbow.distance_squared(old);
        }
        *prev = Some(elbow);
        cost += ((0.002 - distance).max(0.) / 0.0004).powi(2);
        if let Err(miss) = result {
            cost += 100.0 + miss.by * 10.0;
        }
        let local = h.turned(&posed, arm.middle).conjugate() * h.turned(&posed, arm.end);
        Ok((cost, local))
    };
    // Trace the wrist directly from the two fixed pads, before solving for the
    // elbow. This includes the straight withdrawal and the change of direction.
    let first = s.frame(path.from);
    let stride = (s.fps / 30.).round().max(1.) as usize;
    let sites: Vec<_> = (first..=last).map(|i| (s.time(i), hold_at(s, m, r, i).site.place)).collect();
    let mut at = Vec::with_capacity(sites.len());
    let mut speeds = Vec::with_capacity(sites.len());
    let mut motion = |roll: Roll| {
        at.clear();
        for &(time, site) in &sites {
            let (swing, spin) = roll.angles(time);
            let pivot = Quat::from_rotation_x(held.turn + spin) * Quat::from_rotation_z(swing);
            at.push(site.point(Vec3::X * held.slide + pivot * pick.offset));
        }
        quality(&at, stride, s.fps, &mut speeds)
    };
    let mut judge = |roll: Roll, min: f32, detailed: bool| -> Result<f32> {
        let mut cost = motion(roll) + roll.spin.powi(2) * 4. + roll.roll.powi(2) * 6.;
        if cost >= min {
            return Ok(cost);
        }
        cost += score(roll, last, &mut None, 1. / 60.)?.0;
        if cost >= min {
            return Ok(cost);
        }
        let mut elbow = held.elbow;
        let mut previous: Option<Quat> = None;
        let n = if detailed { (last - a).div_ceil(stride).max(1) } else { 12 };
        let dt = (path.until - from) / n as f32;
        let mut peak = 0.0f32;
        let mut last_time = from;
        for step in 0..=n {
            let i = a + ((last - a) * step + n / 2) / n;
            let (value, relative) = score(roll, i, &mut elbow, dt)?;
            cost += value * 1.6 / (n + 1) as f32;
            if let Some(q) = previous
                && s.time(i) > last_time
            {
                peak = peak.max(relative.angle_between(q).to_degrees() / (30. * (s.time(i) - last_time)));
            }
            previous = Some(relative);
            last_time = s.time(i);
            if cost >= min {
                break;
            }
        }
        cost += ((peak - 2.85).max(0.) / 0.21).powi(2);
        Ok(cost)
    };
    // Rank a coarse set first. Only the most promising paths need elbow
    // and wrist solutions at every 30 Hz sample and smaller local trials.
    let mut ranked = Vec::new();
    let mut min = f32::INFINITY;
    for spin in -14..=14 {
        if spin != 0 && path.out.is_some() {
            continue;
        }
        for swing in -15..=15 {
            let mut roll = Roll { cost: 0.0, hand, spin: spin as f32 * 0.2, roll: swing as f32 * 0.2, from, until: path.until };
            roll.cost = judge(roll, min + 35., false)?;
            if roll.cost < min + 35. {
                ranked.push(roll);
                min = min.min(roll.cost);
            }
        }
    }
    ranked.sort_by(|x, y| x.cost.total_cmp(&y.cost));
    let mut best = None;
    min = f32::INFINITY;
    for mut roll in ranked.into_iter().take(5) {
        roll.cost = judge(roll, min, true)?;
        if roll.cost < min {
            min = roll.cost;
            best = Some(roll);
        }
    }
    if let Some(ref mut choice) = best {
        // A change of roll moves the wrist by the length of the hand. A
        // change of spin only moves the contact around the object. Stop
        // refining it when the change at the pads is below a tenth of a mm.
        let radius = hold_at(s, m, r, a).site.wide * 0.5;
        for step in [0.14_f32, 0.07, 0.035, 0.0175, 0.00875, 0.004375, 0.0021875] {
            for (ds, dr) in [(0., step), (0., -step), (step, 0.), (-step, 0.)] {
                if ds != 0. && (path.out.is_some() || ds.abs() * radius < 0.0001) {
                    continue;
                }
                let mut trial = Roll { spin: choice.spin + ds, roll: choice.roll + dr, ..*choice };
                trial.cost = judge(trial, choice.cost, true)?;
                if trial.cost < choice.cost {
                    *choice = trial;
                }
            }
        }
    }
    Ok(best)
}

// A speed valley between two appreciable peaks costs more than a gradual
// slowdown. A rest separates two movements, as when a part comes free.
fn quality(at: &[Vec3], step: usize, fps: f32, speeds: &mut Vec<f32>) -> f32 {
    speeds.clear();
    let rate = fps / step as f32;
    let mut jerk = 0.0_f32;
    // Use the same time interval at every frame rate. Also look halfway
    // between keys to catch the rest as the hand changes direction.
    let mut prev = None;
    for i in step..at.len().saturating_sub(step) {
        let v = (at[i + step] - at[i - step]) * rate * 0.5;
        if let Some(p) = prev {
            speeds.push(v.lerp(p, 0.5).length());
        }
        speeds.push(v.length());
        prev = Some(v);
        if i + 2 * step < at.len() {
            let change = at[i + 2 * step] - 3. * at[i + step] + 3. * at[i] - at[i - step];
            jerk = jerk.max(change.length() * rate.powi(3));
        }
    }
    let mut cost = (jerk / 35.).powi(2);
    for v in speeds.windows(3) {
        if v[0] > v[1] && v[1] <= v[2] && v[1] < 0.040 {
            cost += ((v[1] - 0.022).max(0.) / 0.003).powi(2);
        }
    }
    for stretch in speeds.split(|speed| *speed < 0.04) {
        let max = stretch.iter().copied().fold(0.0, f32::max);
        if max < 0.08 {
            continue;
        }
        let mut top = 0.0f32;
        let mut low = max;
        let mut dip = 0.0f32;
        for &v in stretch {
            low = low.min(v);
            dip = dip.max(v.min(top) - low);
            if v >= top {
                top = v;
                low = v;
            }
        }
        cost += ((dip / max - 0.08).max(0.) / 0.014).powi(2);
    }
    cost
}

/// A long lever can straighten the arm near the end of the swing. Try
/// rolling the wrist around the two pads before the fingers close, so
/// neither pad has to slide around the handle later.
pub(super) fn ride(s: &Script, m: &Motion, r: Reach, person: &Acted, held: &Held, curl: f32) -> Result<Option<(Held, Pose)>> {
    let g = r.grasp;
    let item = &s.items[g.prop];
    let Some(hand) = held.hand else { return Ok(None) };
    if item.sheet.part_of(g.anchor).is_none() {
        return Ok(None);
    }
    let h = &person.human;
    let start = (g.from * s.fps).floor() as usize;
    let end = s.since(g.until);
    let stride = (s.fps / 12.).round().max(1.) as usize;
    let frames: Vec<_> = (start..end)
        .step_by(stride)
        .chain([end])
        .map(|frame| {
            let plan = HandPlan::new(hold_at(s, m, r, frame), vec![])?;
            let pose = &person.take.poses[frame];
            Ok((frame, plan, pose, h.place(pose)))
        })
        .collect::<Result<_>>()?;
    let limits = super::margin(person.limits, 0.12);
    let mut best = None;
    let mut least = f32::INFINITY;
    for angle in [0.0_f32, 0.1, -0.1, 0.2, -0.2, 0.3, -0.3] {
        let mut cost: f32 = angle.abs() * 0.1;
        let mut previous = Held { hand: Some(Quat::from_rotation_z(angle) * hand), anchor: None, ..held.clone() };
        let mut first = None;
        for (frame, plan, base, body) in &frames {
            let mut pose = (*base).clone();
            let mut posed = body.clone();
            let ask = Ask { limits, before: Some(&previous), seconds: stride as f32 / s.fps, elbow: pole(r, s, h, &posed), ..Default::default() };
            let Ok(now) = hold::hold(h, &mut pose, &mut posed, g.side, plan, &ask) else {
                cost = f32::INFINITY;
                break;
            };
            relax(h, &mut pose, &mut posed, g, curl);
            let gap = clear::room(&HandShape::of(h, &posed, g.side), item.sheet, &m.props[*frame][g.prop], g.grip.fingers());
            if gap < 0. {
                cost = f32::INFINITY;
                break;
            }
            cost = cost.max((now.turn - held.turn).abs() + now.hand.map_or(0., |q| q.angle_between(Quat::from_rotation_z(angle) * hand) * 0.1));
            if cost >= least {
                break;
            }
            if first.is_none() {
                first = Some((now.clone(), pose));
            }
            previous = now;
        }
        if cost < least {
            best = if angle == 0. { None } else { first };
            least = cost;
        }
        if least < 0.005 {
            break;
        }
    }
    Ok(best)
}

/// A pinch first made at the lips has to work away from the head as well.
/// Search both the side of the rod and the roll about the line between pads
/// before closing the fingers. Keep the two pads fixed for the whole trip.
pub(super) fn take(s: &Script, m: &Motion, r: Reach, person: &Acted, held: &Held, space: &dyn Fn(&Posed) -> f32) -> Result<Option<(Held, Pose)>> {
    use std::f32::consts::TAU;
    let Some(hand) = held.hand else { return Ok(None) };
    let g = r.grasp;
    let item = &s.items[g.prop];
    let h = &person.human;
    let arm = h.arm[g.side];
    let first = (g.from * s.fps).floor() as usize;
    let last = s.since(g.until);
    // Check both ends of each move and its interior. In particular,
    // a grip that returns to the mouth has two comfortable ends even
    // if the wrist would have to go well beyond its limits in between.
    let mut keys = vec![first, last];
    for path in &item.paths {
        for j in 0..=8 {
            let time = path.from + (path.until - path.from) * j as f32 / 8.;
            if (g.from..=g.until).contains(&time) {
                keys.push(s.frame(time));
            }
        }
    }
    keys.sort_unstable();
    keys.dedup();
    let limits = super::margin(person.limits, 0.12);
    let judge = |turn: f32, roll: f32, min: f32| -> Result<f32> {
        let q = Quat::from_rotation_z(roll) * hand;
        let mut cost = 0.0;
        for &i in &keys {
            let mut lead = hold_at(s, m, r, i);
            // Fix the angle for this trial. A new search around the
            // circumference at each key would hide a slipping pad.
            lead.site.round = false;
            lead.free.turns = [turn; 2];
            let plan = HandPlan::new(lead, vec![])?;
            let fixed = Held { turn, hand: Some(q), anchor: None, elbow: None, ..*held };
            let mut pose = person.take.poses[i].clone();
            let mut body = h.place(&pose);
            let ask = Ask { limits, elbow: pole(r, s, h, &body), before: Some(&fixed), ..Default::default() };
            let result = hold::hold(h, &mut pose, &mut body, g.side, &plan, &ask);
            relax(h, &mut pose, &mut body, g, 1.);
            let fingers = HandShape::of(h, &body, g.side);
            let room = clear::room(&fingers, item.sheet, &m.props[i][g.prop], hold::Fingers::default());
            let mut gap = face(h, &body, g.side, person.marks);
            if i == first {
                gap = gap.min(space(&body));
            }
            let wrist = anatomy::wrist(h, &body, g.side);
            let [shoulder, elbow, at] = arm.joints(&body);
            let mouth = body.bone(h.head()).at + h.turned(&body, h.head()) * person.marks.mouth;
            let top = hold::Finger::ALL.into_iter().flat_map(|f| fingers.finger(f)).map(|pill| pill.from.z.max(pill.to.z)).fold(at.z, f32::max);
            let bend = anatomy::elbow(h, &body, g.side);
            // Leave room for interpolation and a little head motion.
            // Keep the elbow below the shoulder and fingers below the eyes.
            cost += (bend - limits.elbow_bends[1] + 4.).max(0.).powi(2)
                + ((top - mouth.z - 0.032).max(0.) / 0.009).powi(2)
                + ((wrist.twists.unwrap_or(0.).abs() - 75.).max(0.) / 5.).powi(2)
                + ((0.005 - gap).max(0.) / 0.0004).powi(2)
                + ((-room).max(0.) / 0.0001).powi(2)
                + ((at.z - mouth.z + 0.092).max(0.) / 0.012).powi(2)
                + ((elbow.z - shoulder.z + 0.16).max(0.) / 0.04).powi(2)
                + (wrist.bends / 40.).powi(2)
                + (wrist.leans / 14.).powi(2)
                + (wrist.twists.unwrap_or(0.) / 55.).powi(2)
                + ((wrist.bends.abs() - 45.).max(0.) / 4.).powi(2)
                + ((wrist.leans.abs() - 16.).max(0.) / 4.).powi(2);
            cost += match result {
                Err(miss) => 1000. + miss.by.abs() * 100.,
                Ok(it) => (it.hand.unwrap_or(q).angle_between(q) * 300.).powi(2),
            };
            if cost >= min {
                break;
            }
        }
        Ok(cost)
    };
    // First cover the two complete circles, then halve the step down
    // to about a quarter degree around the best pair of angles.
    let mut best = (f32::INFINITY, held.turn, 0.);
    for i in 0..24 {
        for j in 0..20 {
            let (turn, roll) = (TAU * i as f32 / 24., TAU * j as f32 / 20.);
            let cost = judge(turn, roll, best.0)?;
            if cost < best.0 {
                best = (cost, turn, roll);
            }
        }
    }
    for d in [0.16, 0.08, 0.04, 0.02, 0.01, 0.005] {
        for (dt, dr) in [(d, 0.), (-d, 0.), (0., d), (0., -d)] {
            let (turn, roll) = (best.1 + dt, best.2 + dr);
            let cost = judge(turn, roll, best.0)?;
            if cost < best.0 {
                best = (cost, turn, roll);
            }
        }
    }
    let (_, turn, roll) = best;
    let mut pose = person.take.poses[first].clone();
    let mut body = h.place(&pose);
    let fixed = Held { turn, hand: Some(Quat::from_rotation_z(roll) * hand), anchor: None, elbow: None, ..*held };
    let plan = HandPlan::new(hold_at(s, m, r, first), vec![])?;
    let ask = Ask { limits, elbow: pole(r, s, h, &body), before: Some(&fixed), ..Default::default() };
    let Ok(next) = hold::hold(h, &mut pose, &mut body, g.side, &plan, &ask) else { return Ok(None) };
    relax(h, &mut pose, &mut body, g, 1.);
    Ok((space(&body) >= 0.).then_some((next, pose)))
}
