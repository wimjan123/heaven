//! The weight on soft ground moves both the body and the surface. Keep the contacts
//! returned here with the solved motion. Measuring the motion again as a fall would
//! count the speed acquired *in* the print as a second impact.

use crate::{
    BodyMass, Human, Place, Pose, Take, Touch,
    anatomy::{self, Limits},
    bed::{Bed, loading, sinks},
    clear, contact,
    hold::{Stand, stand_on},
    prop::{Mark, Parent, PropPose, PropTrack, Props, Span, Stage},
    repair,
    walk::smooth,
};
use anyhow::Result;
use glam::{Mat3, Quat, Vec2, Vec3};
use heaven_asset::{Contact, Ground, Print};

/// A load which the body could not follow all the way down.
#[derive(Clone, Copy, Debug)]
pub struct Supported {
    pub side: usize,
    pub second: f32,
    /// Metres short of the unconstrained depth.
    pub short: f32,
}

/// The strokes from the original surface to the underside of each sole.
#[derive(Default, Debug)]
pub struct Sunk {
    pub contacts: Vec<Contact>,
    pub limited: Vec<Supported>,
}

/// Lower a balanced take into its own prints, before placing hands. `under` returns the
/// untouched height in world metres. Use the returned contacts for [`crate::bed::Bed`].
///
/// A live [`crate::walk::Walker`] already reaches both legs to its height function.
/// Give `Walker::step` the height `under(p) + bed.high(p)` after `bed.at(now)` each frame.
/// Send the bed the weight and footprint at touchdown, without lowering the walker again.
pub fn feet(take: &mut Take, h: &Human, body: &BodyMass, limits: &Limits, ground: &Ground, under: &dyn Fn(Vec2) -> f32, source: u32) -> Sunk {
    feet_on(take, h, body, limits, ground, &|_, _, point| Some(under(point)), source)
}

/// As [`feet`], where a foot can also stand on another solid. `floor` takes
/// the side, second and position. Return `None` to keep that solid's support.
pub fn feet_on(
    take: &mut Take,
    h: &Human,
    body: &BodyMass,
    limits: &Limits,
    ground: &Ground,
    floor: &dyn Fn(usize, f32, Vec2) -> Option<f32>,
    source: u32,
) -> Sunk {
    let mut person = Footing { take, human: h, body, limits, source };
    feet_together(std::slice::from_mut(&mut person), ground, &|_, side, t, at| floor(side, t, at)).remove(0)
}

/// One motion and the body that loads the ground in [`feet_together`].
pub struct Footing<'a> {
    pub take: &'a mut Take,
    pub human: &'a Human,
    pub body: &'a BodyMass,
    pub limits: &'a Limits,
    pub source: u32,
}

struct Plan {
    loads: contact::Loads,
    goals: Vec<[Goal; 2]>,
    shared: Vec3,
    common: f32,
    result: Sunk,
}

struct Stance {
    who: usize,
    side: usize,
    start: usize,
    end: usize,
    from: f32,
}

impl Plan {
    fn new(who: usize, person: &mut Footing, stances: &mut Vec<Stance>) -> Self {
        let take = &mut *person.take;
        let n = take.poses.len();
        if n >= 2 && take.touches.is_empty() {
            repair::find_touches(take, person.human);
        }
        let loads = contact::loads(take, person.human, person.body, person.source);
        // Where both boots already stand, they settled together under the one load.
        // Do not charge the first print for the later swing of the other foot.
        let both = take.touches.iter().take_while(|t| t.has(Touch::BALL[0]) && t.has(Touch::BALL[1])).count().min(n.saturating_sub(1));
        let common = both as f32 / take.fps;
        let shared = loads.pads.iter().filter(|(_, _, c)| c.from < common).map(|(_, _, c)| c.impulse).sum::<Vec3>() * 0.5;
        if n >= 2 {
            for side in 0..2 {
                let stands = take.touches.iter().map(|t| t.has(Touch::HEEL[side]) || t.has(Touch::BALL[side]));
                for (start, end) in repair::runs(stands) {
                    stances.push(Stance { who, side, start, end, from: start as f32 / take.fps });
                }
            }
        }
        Self { loads, goals: vec![[Goal::default(); 2]; n], shared, common, result: Sunk::default() }
    }

    fn finish(self, person: &mut Footing) -> Sunk {
        let Self { loads, goals, result, .. } = self;
        if !result.contacts.is_empty() {
            let take = &mut *person.take;
            let h = person.human;
            let limits = person.limits;
            let shift = pelvis(take, h, limits, &goals);
            for (i, p) in take.poses.iter_mut().enumerate() {
                fit(h, p, limits, goals[i], shift[i], take.touches[i], false);
            }
            swings(take, h, limits, &goals);
            steady(take, h, person.body, loads.outside);
        }
        result
    }
}

/// Solve everyone on one bed. The first argument of `floor` is the index
/// in `people`. Results are in that same order, contacts in time order.
pub fn feet_together(people: &mut [Footing], ground: &Ground, floor: &dyn Fn(usize, usize, f32, Vec2) -> Option<f32>) -> Vec<Sunk> {
    let mut stances = Vec::new();
    let mut plans: Vec<_> = people.iter_mut().enumerate().map(|(i, p)| Plan::new(i, p, &mut stances)).collect();
    // At simultaneous touchdown let the heavier load establish the floor first.
    stances.sort_by(|a, b| {
        a.from
            .total_cmp(&b.from)
            .then_with(|| people[b.who].body.total().total_cmp(&people[a.who].body.total()))
            .then_with(|| people[a.who].source.cmp(&people[b.who].source))
    });
    let mut bed = Bed::new(*ground, 0.008);
    for Stance { who, side, start, end, from } in stances {
        let person = &mut people[who];
        let h = person.human;
        let limits = person.limits;
        let source = person.source;
        let take = &mut *person.take;
        let fps = take.fps;
        let n = take.poses.len();
        let Plan { goals, loads, shared, common, result } = &mut plans[who];
        let (shared, common) = (*shared, *common);
        let heel = Touch::HEEL[side];
        let ball = Touch::BALL[side];
        let until = end.min(n - 1) as f32 / fps;
        let frames = &take.poses[start..end];
        let flat = frames.iter().map(|p| h.place(p)).min_by(|a, b| {
            let level = |p| {
                let [a, b] = h.sole(p, side);
                a.z.max(b.z)
            };
            level(a).total_cmp(&level(b))
        });
        let Some(flat) = flat else { continue };
        let shoe = repair::shoes(&flat, h, 0.0)[side];
        let way = (shoe[3] - shoe[0]).truncate();
        let at = (shoe[3] + shoe[0]) * 0.5;
        // A single firm support, even just under an edge, holds the shoe up.
        let support = || {
            let level = floor(who, side, from, at.truncate())?;
            let mut heights = [0.; 8];
            for (p, z) in shoe.iter().zip(&mut heights) {
                *z = floor(who, side, from, p.truncate())?;
            }
            Some((level, heights))
        };
        // Where the ground does not give, the foot stays as it is while others sink.
        let mut stays = || {
            for goal in &mut goals[start..end] {
                goal[side] = Goal { raised: true, ..Goal::default() };
            }
        };
        let Some((level, heights)) = support() else {
            stays();
            continue;
        };
        // A flat capture can begin above the downhill side of a hill.
        // Allow for the rise across the shoe before treating it as airborne.
        let rise = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max) - heights.iter().copied().fold(f32::INFINITY, f32::min);
        let raised = shoe.iter().zip(heights).all(|(p, z)| p.z > z + rise + 0.005);
        if raised {
            if until - from > 0.10 {
                stays();
            }
            continue;
        }
        let grade = incline(&shoe, &heights);
        let held_up = take.touches[start..end].iter().all(|t| t.has(ball) && !t.has(heel));
        let mut impulse = Vec3::ZERO;
        let mut on = [0.0; 2];
        let mut speed = 0.0f32;
        let mut peak = 0.0f32;
        let print = Print { half: Vec2::new(repair::WIDE + 0.01, way.length() * 0.5), yaw: (-way.x).atan2(way.y), oval: false };
        for &(foot, pad, c) in &loads.pads {
            if foot != side || c.from + 1e-5 < from || c.from + 1e-5 >= until {
                continue;
            }
            impulse += c.impulse;
            on[pad] += c.presses();
            if let Some(v) = c.comes
                && v > 0.0
            {
                speed = speed.max(v);
                peak = peak.max(sinks(ground, &Contact { print, ..c }));
            }
        }
        if impulse.z >= 0.0 || until <= from || way.length() < 0.001 {
            if until - from > 0.10 {
                stays();
            }
            continue;
        }
        let mut c = Contact { from, seconds: until - from, at: at.with_z(level), print, normal: Vec3::Z, impulse, slip: Vec3::ZERO, comes: Some(0.0), source };
        // Integrate over the support phase, not over a single noisy force sample.
        let together = start == 0 && common >= 0.25;
        let load = if together { Contact { seconds: common, impulse: shared, ..c } } else { c };
        // The heel and ball can be on different sides of an old lip.
        // Each pad stops at its load depth or the floor it finds below it.
        bed.forget(from);
        bed.at(from);
        let pads = [shoe[1].truncate(), shoe[2].truncate()];
        let mut old = pads.map(|p| (-bed.high(p)).max(0.0));
        if held_up {
            old[0] = 0.;
        }
        let asked = sinks(ground, &load).max(peak);
        if asked == 0.0 && old == [0.0; 2] {
            stays();
            continue;
        }
        // The knee must clear the lip and the free leg must be able to
        // shorten enough to come out. Both bounds scale with the skeleton.
        let [hip, knee, ankle] = h.leg[side].joints(&h.still);
        let upper = hip.distance(knee);
        let lower = knee.distance(ankle);
        let bend = limits.knee_bends[1].to_radians();
        let short = (upper * upper + lower * lower + 2.0 * upper * lower * bend.cos()).max(0.0).sqrt();
        let clear = lower * limits.ankle_bends[1].to_radians().cos();
        let limit = clear.min(upper + lower - short).max(0.0);
        let deepest = asked.max(old[0]).max(old[1]);
        if deepest > limit {
            result.limited.push(Supported { side, second: from, short: deepest - limit });
        }
        if limit == 0.0 {
            stays();
            continue;
        }
        let depth = asked.min(limit);
        let ahead = way.normalize();
        let bias = if together { 0.0 } else { (on[1] - on[0]) / (on[0] + on[1]) };
        let slope = (bias * depth / print.half.y).clamp(-0.025, 0.025);
        let slope = slope.clamp(-(ground.loose - depth) / print.half.y, (ground.loose - depth) / print.half.y);
        let pivot = h.sole(&flat, side)[1];
        // A held heel is not a late toe-off. Its clearance sets the pitch of
        // the underside, so the bed only yields where the sole reaches it.
        let (slope, depth) = if held_up {
            let depth = depth.max(old[1]).min(limit);
            let along = (pivot - shoe[1]).truncate().dot(ahead).max(0.001);
            let pitch = ((shoe[1].z - heights[1]) - (pivot.z - heights[2])) / along;
            // In a shallow print the middle of the shoe can be above ground.
            // Keep the measured depth at the ball by centring on the part
            // of the sole that actually reaches below the surface.
            let pitch = pitch.clamp(-1.0, 1.0);
            if pitch > 0.0 {
                let back = (pivot - shoe[0]).truncate().dot(ahead);
                let shorten = (back - depth / pitch).max(0.0) * 0.5;
                c.print.half.y -= shorten;
                c.at += ahead.extend(grade.dot(ahead)) * shorten;
            }
            (pitch, (depth - pitch * ahead.dot(pivot.truncate() - c.at.truncate())).min(ground.loose))
        } else {
            seat(&bed, &c, pads, old, ahead, (slope, depth), ground.loose.min(limit))
        };
        let at = c.at;
        c.normal = (ahead * slope).extend(1.0).normalize();
        c.comes = Some(speed);
        c.slip = Vec3::NEG_Z * depth;

        let lift = (0.20 * fps).ceil() as usize;
        let flat_turn = Quat::from_rotation_z(crate::heading(way.extend(0.0)));
        // The marks of a captured walk may outlast the actual support.
        let leaves = (start..end)
            .find(|&i| {
                let pose = h.place(&take.poses[i]);
                let [a, b] = h.sole(&pose, side);
                (b - pivot).truncate().length() > 0.012 && (a.z - heights[1]).min(b.z - heights[2]) > 0.003
            })
            .unwrap_or(end);
        // An ankle correction can lift a foot briefly during an otherwise
        // continuous stance. Keep the support if the same marked sole comes
        // back down before the marks end.
        let end = if leaves < end
            && (leaves + 1..end).any(|i| {
                let [a, b] = h.sole(&h.place(&take.poses[i]), side);
                (a.z - heights[1]).min(b.z - heights[2]) <= 0.003
            }) {
            end
        } else {
            leaves
        };
        c.seconds = (end.min(n - 1) - start) as f32 / fps;
        if c.seconds <= 0.0 {
            continue;
        }
        let loading = crate::bed::loading(&c);
        if ground.returns.is_none() {
            c.seconds = loading;
        }
        bed.press(c);
        result.contacts.push(c);
        let until = end.saturating_sub(1) as f32 / fps;
        let first_roll = start.max(end.saturating_sub((fps * 0.17).round() as usize));
        // The last flat sample starts the roll at zero speed. By the next sample
        // the heel is already rising, even if a captured contact mark lingers.
        // On a cross slope the downhill foot can start above the
        // terrain for the whole stance. Only a rise from there is a roll.
        let heel_level = if grade == Vec2::ZERO { heights[1] } else { heights[1].max(shoe[1].z) };
        let roll = (first_roll..end)
            .rev()
            .find(|&i| {
                let a = h.sole(&h.place(&take.poses[i]), side)[0];
                take.touches[i].has(heel) && a.z - heel_level <= 0.002
            })
            .unwrap_or(first_roll);

        for (i, p) in take.poses.iter().enumerate().take((end + lift).min(n)).skip(start) {
            let t = i as f32 / fps;
            let down = if loading == 0.0 { 1.0 } else { smooth((t - from) / loading) };
            let up = smooth((t - until) / 0.20);
            let share = down * (1.0 - up);
            let posed = h.place(p);
            let [a, b] = h.sole(&posed, side);
            let turn = Quat::from_axis_angle(Vec3::Z.cross(ahead.extend(0.0)), slope.atan() * share);
            let middle = (a + b) * 0.5;
            let target = middle - Vec3::Z * (depth + slope * ahead.dot(middle.truncate() - at.truncate())) * share;
            let ankle = posed.bone(h.leg[side].end);
            let goal = target + turn * (ankle.at - middle);
            let mut by = goal - ankle.at;
            if i >= end {
                by += (pivot - b).with_z(0.0) * (1.0 - up);
                by.z += (0.038 * up + heights[2] - b.z) * (1.0 - up);
                if i < frames.len() + start {
                    take.touches[i].0 &= !(heel.0 | ball.0);
                }
            }
            let at = pivot.with_z(heights[2] - (depth + slope * ahead.dot(pivot.truncate() - at.truncate())) * share);
            let mut wish = None;
            if i < end {
                let dir = h.sole(&h.still, side);
                let rest_yaw = crate::heading(dir[1] - dir[0]);
                let pitch = if held_up { 0.0 } else { 0.35 * smooth(i.saturating_sub(roll) as f32 / (0.18 * fps)) };
                if pitch > 0.03 {
                    take.touches[i].0 &= !heel.0;
                }
                let base = if held_up {
                    h.turned(&posed, h.leg[side].end) * Quat::from_rotation_z(rest_yaw)
                } else if grade == Vec2::ZERO {
                    turn * flat_turn
                } else {
                    // Only the extra pitch from loading belongs to the print.
                    let gradient = grade - ahead * (slope * share);
                    let up = (-gradient).extend(1.0).normalize();
                    let forward = ahead.extend(ahead.dot(gradient)).normalize();
                    Quat::from_mat3(&Mat3::from_cols(up.cross(forward), -forward, up))
                };
                let flat = base * Quat::from_rotation_x(pitch);
                let toes = h.still.bone(h.ball[side]).at.z;
                let at = at + (base * Vec3::Z - flat * Vec3::Z) * toes;
                let rotation = flat * Quat::from_rotation_z(-rest_yaw);
                let offset = rotation * (h.still.bone(h.leg[side].end).at - dir[1]);
                by = at + offset - ankle.at;
                wish = Some(Stand { at, flat, ..Stand::default() });
                goals[i][side] = Goal { by, turn: rotation * h.turned(&posed, h.leg[side].end).conjugate(), wish, raised: false };
            } else {
                goals[i][side] = Goal { by, turn, wish, raised: false };
            }
        }
    }
    plans.into_iter().zip(people).map(|(plan, person)| plan.finish(person)).collect()
}

// A sole bridging an earlier print loads its two ends differently. Near
// a lip the new stroke lowers some of the grid samples under a pad, while
// others are already deeper. Recheck the interpolated floor after pressing.
fn seat(bed: &Bed, c: &Contact, pads: [Vec2; 2], old: [f32; 2], ahead: Vec2, fresh: (f32, f32), base: f32) -> (f32, f32) {
    let arms = pads.map(|p| ahead.dot(p - c.at.truncate()));
    let load = arms.map(|arm| fresh.1 + fresh.0 * arm);
    if old[0] <= load[0] && old[1] <= load[1] {
        return fresh;
    }
    let mut heel = old[0].max(load[0]).min(base);
    let mut ball = old[1].max(load[1]).min(base);
    let length = (arms[1] - arms[0]).max(0.001);
    let fit = |heel: f32, ball: f32| {
        // Keep the entire length of the boot above the firm base.
        let back = (base - heel) / (c.print.half.y + arms[0]).max(0.001);
        let front = (base - ball) / (c.print.half.y - arms[1]).max(0.001);
        let slope = ((ball - heel) / length).clamp(-back.min(0.25), front.min(0.25));
        (slope, (heel - slope * arms[0]).max(ball - slope * arms[1]))
    };
    for _ in 0..3 {
        let (slope, depth) = fit(heel, ball);
        let press = Contact { normal: (ahead * slope).extend(1.).normalize(), slip: Vec3::NEG_Z * depth, ..*c };
        let span = length / (1. + slope * slope).sqrt();
        let [rear, front] = bed.high_after(&press, [pads[1] - ahead * span, pads[1]]).map(|height| (-height).min(base));
        if rear <= depth + slope * (arms[1] - span) + 0.0005 && front <= depth + slope * arms[1] + 0.0005 {
            break;
        }
        heel = heel.max(rear);
        ball = ball.max(front);
    }
    fit(heel, ball)
}

// Along the sole use heel and ball. Across it average the two pairs of edges.
// The two directions need not be perpendicular when projected onto the ground.
fn incline(shoe: &[Vec3; 8], z: &[f32; 8]) -> Vec2 {
    let along = (shoe[2] - shoe[1]).truncate();
    let across = ((shoe[4] - shoe[5]) + (shoe[6] - shoe[7])).truncate() * 0.5;
    let rise = z[2] - z[1];
    let bank = ((z[4] - z[5]) + (z[6] - z[7])) * 0.5;
    let area = along.perp_dot(across);
    if area.abs() < 1e-6 {
        return Vec2::ZERO;
    }
    (along.perp() * bank - across.perp() * rise) / area
}

fn pelvis(take: &Take, h: &Human, limits: &Limits, goals: &[[Goal; 2]]) -> Vec<Vec3> {
    let n = goals.len();
    let fps = take.fps;
    // Anticipate a descending sole. Both legs get the same pelvis, low enough
    // for the more extended one, even during the transfer between supports.
    let mut lower = vec![0.0f32; n];
    for (i, p) in take.poses.iter().enumerate() {
        let posed = h.place(p);
        for side in 0..2 {
            let leg = h.leg[side];
            let [hip, _, ankle] = leg.joints(&posed);
            let d = hip - ankle - goals[i][side].by;
            let reach = leg.longest(&posed).max(hip.distance(ankle)) - 0.014 * goals[i][side].wish.map_or(0.0, |_| 1.0);
            let need = d.z - (reach * reach - d.truncate().length_squared()).max(0.0).sqrt();
            lower[i] = lower[i].max(need).max(-goals[i][side].by.z);
        }
    }
    let mut shift = repair::blur(&lower.iter().map(|d| Vec3::NEG_Z * *d).collect::<Vec<_>>(), 0.085 * fps);
    let radius = (0.20 * fps).ceil() as usize;
    for pass in 0..5 {
        for step in 0..n {
            let i = if pass % 2 == 0 { step } else { n - 1 - step };
            let p = &take.poses[i];
            let mut probe = p.clone();
            fit(h, &mut probe, limits, goals[i], shift[i], take.touches[i], true);
            let posed = h.place(&probe);
            let mut d = h.hips(&posed) - h.hips(&h.place(p)) - shift[i];
            for (side, g) in goals[i].iter().enumerate() {
                if g.wish.is_some() {
                    let leg = h.leg[side];
                    let [hip, knee, ankle] = leg.joints(&posed);
                    let spare = hip.distance(knee) + knee.distance(ankle) - hip.distance(ankle);
                    d.z -= (0.008 - spare).max(0.0);
                }
            }
            if d.length_squared() < 1e-10 {
                continue;
            }
            let start = i.saturating_sub(radius);
            for (j, at) in shift.iter_mut().enumerate().take(i + radius + 1).skip(start) {
                *at += d * (1.0 - smooth(i.abs_diff(j) as f32 / radius as f32));
            }
        }
    }
    shift
}

// Carry the departing leg into its swing without suddenly changing the bend at the knee.
// Cache each endpoint in local bone space, then keep the sole clear as the pelvis moves.
fn swings(take: &mut Take, h: &Human, limits: &Limits, goals: &[[Goal; 2]]) {
    let n = goals.len();
    let fps = take.fps;
    for side in 0..2 {
        let swings = repair::runs(goals.iter().map(|g| g[side].wish.is_none() && !g[side].raised));
        let leg = h.leg[side];
        for (start, end) in swings {
            let from = start.saturating_sub(1);
            let until = end.min(n - 1);
            for i in start..end {
                let left = if start > 0 { smooth((i - from) as f32 / (fps * 0.22)) } else { 1.0 };
                let right = if end < n { smooth((until - i) as f32 / (fps * 0.22)) } else { 1.0 };
                let swing = left.min(right);
                if swing == 1.0 {
                    continue;
                }
                let near = if left < right { from } else { until };
                let old = h.place(&take.poses[i]);
                let aim = h.sole(&old, side);
                let bound = if end < n && goals[end][side].raised { f32::NEG_INFINITY } else { aim[0].z.min(aim[1].z) };
                for bone in [leg.root, leg.middle, leg.end, h.ball[side]] {
                    *take.poses[i].bone(bone) = take.poses[near].bones()[bone as usize].blend(&take.poses[i].bones()[bone as usize], swing);
                }
                let mut posed = h.place(&take.poses[i]);
                clamp(h, &mut take.poses[i], &mut posed, side, limits);
                for _ in 0..4 {
                    let [a, b] = h.sole(&posed, side);
                    let raise = bound - a.z.min(b.z);
                    if raise < 0.0001 {
                        break;
                    }
                    let at = *posed.bone(leg.end);
                    leg.reach_within(&h.skeleton, &mut take.poses[i], &mut posed, at.at + Vec3::Z * raise, at.turn, leg.longest(&old), 0.01);
                    clamp(h, &mut take.poses[i], &mut posed, side, limits);
                }
            }
        }
    }
}

// A change in the acceleration of a leg moves the required centre of pressure.
// Lean from the waist in advance, without moving a planted foot. Invert x - h/g x'' over the take.
fn steady(take: &mut Take, h: &Human, body: &BodyMass, allowed: f32) {
    let Some(&spine) = h.spine.first() else { return };
    let n = take.poses.len();
    let mut lower = vec![0.0; n];
    let mut shift = vec![Vec3::ZERO; n];
    let mut leaned = vec![Vec3::ZERO; n];
    // Correct the transient over about 80 ms. A sustained lean would spoil the pose.
    let time = 0.08f32;
    let k = (time * take.fps).powi(2);
    for _ in 0..16 {
        let residual = body.inverse_dynamics_residual(h, take, crate::mass::GRAVITY);
        if residual.frames.iter().filter_map(|f| f.zmp).all(|p| p.outside <= allowed * 1.05 + 0.001) {
            break;
        }
        for i in 1..n - 1 {
            let frame = residual.frames[i];
            let delta = if let Some(z) = frame.zmp
                && z.outside > 0.50 * allowed
            {
                (Vec3::new(frame.torque.y, -frame.torque.x, 0.0) / frame.ground.z).clamp_length_max((z.outside - 0.50 * allowed).min(0.42))
            } else {
                Vec3::ZERO
            };
            let d = 1.0 + 2.0 * k - k * lower[i - 1];
            lower[i] = k / d;
            shift[i] = (time * time * crate::mass::GRAVITY.length() * delta + k * shift[i - 1]) / d;
        }
        for i in (1..n - 1).rev() {
            shift[i] = shift[i] + lower[i] * shift[i + 1];
            let pose = &mut take.poses[i];
            let posed = h.place(pose);
            let want = (leaned[i] + Vec3::Z.cross(shift[i]) * 3.6).clamp_length_max(0.20);
            let rot = Quat::from_scaled_axis(want) * Quat::from_scaled_axis(leaned[i]).conjugate();
            leaned[i] = want;
            h.stand(pose, &posed, spine, rot * posed.bone(spine).turn);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Goal {
    by: Vec3,
    turn: Quat,
    wish: Option<Stand>,
    /// It stands on something that does not give.
    raised: bool,
}

fn fit(h: &Human, p: &mut Pose, limits: &Limits, goals: [Goal; 2], shift: Vec3, touch: Touch, probe: bool) {
    let before = h.place(p);
    h.shift(p, shift);
    let mut posed = h.place(p);
    let mut desired = [None; 2];
    for (side, g) in goals.iter().enumerate() {
        desired[side] = g.wish;
        if g.raised && (touch.has(Touch::BALL[side]) || touch.has(Touch::HEEL[side])) {
            let at = h.sole(&before, side)[1];
            let rest = h.sole(&h.still, side);
            let flat = h.turned(&before, h.leg[side].end) * Quat::from_rotation_z(crate::heading(rest[1] - rest[0]));
            desired[side] = Some(Stand { at, flat, ..Stand::default() });
        }
    }
    for _ in 0..15 {
        let mut moved = false;
        for (side, wish) in desired.iter().enumerate() {
            if let Some(wish) = wish {
                let shift = stand_on(h, p, &mut posed, side, wish, limits);
                moved |= shift.is_ok_and(|d| d.length_squared() > 1e-10);
            }
        }
        if !moved {
            break;
        }
    }
    if probe {
        return;
    }
    for (side, g) in goals.iter().enumerate() {
        if desired[side].is_some() {
            continue;
        }
        let leg = h.leg[side];
        let a = before.bone(leg.end);
        let target = a.at + g.by;
        // A swinging knee can stay bent instead of snapping straight and back
        // as the ankle passes the limit of reach. Ease into the last few centimetres.
        let reach = leg.longest(&before) - 0.007;
        let ask = posed.bone(leg.root).at.distance(target);
        let zone = 0.045;
        let left = (zone - (ask - reach).abs()).max(0.0);
        let longest = if left > 0.0 { ask.min(reach) - left * left / (4.0 * zone) } else { reach };
        let ball = target + g.turn * (h.sole(&before, side)[1] - a.at);
        let mut goal = target;
        for _ in 0..4 {
            leg.reach_within(&h.skeleton, p, &mut posed, goal, g.turn * a.turn, longest, 0.01);
            clamp(h, p, &mut posed, side, limits);
            let d = ball - h.sole(&posed, side)[1];
            if d.length_squared() < 1e-10 {
                break;
            }
            goal += d;
        }
    }
}

fn clamp(h: &Human, p: &mut Pose, posed: &mut crate::Posed, side: usize, limits: &Limits) {
    let leg = h.leg[side];
    let ankle = anatomy::ankle(h, posed, side);
    if limits.beyond_ankle(&ankle) > 0.0 {
        let forward = (h.still.bone(h.ball[side]).at - h.still.bone(leg.end).at).with_z(0.0).normalize();
        let turn = h.turned(posed, leg.end);
        let forward = turn * forward;
        let up = turn * Vec3::Z;
        let inside = forward.cross(up) * if side == crate::LEFT { 1.0 } else { -1.0 };
        let clamp = |v: f32, r: [f32; 2]| {
            let m = ((r[1] - r[0]) * 0.5).min(0.03);
            v.clamp(r[0] + m, r[1] - m).to_radians()
        };
        let flex = clamp(ankle.bends, limits.ankle_bends);
        let tilt = clamp(ankle.tilts, limits.ankle_tilts);
        let allowed = (up * flex.cos() + forward * flex.sin()) * tilt.cos() + inside * tilt.sin();
        let shin = (posed.bone(leg.middle).at - posed.bone(leg.end).at).normalize();
        let adjust = Quat::from_scaled_axis(allowed.normalize().cross(shin).normalize_or_zero() * allowed.cross(shin).length().atan2(allowed.dot(shin)));
        h.stand(p, posed, leg.end, adjust * posed.bone(leg.end).turn);
        p.place(&h.skeleton, posed);
    }
}

struct Landing {
    index: usize,
    low: f32,
    end: f32,
    pose: PropPose,
    points: Vec<Vec3>,
}

fn landings(props: &Props) -> Vec<Landing> {
    let mut faces = Vec::new();
    for index in 0..props.len() {
        let track = props.track(index);
        let Some(last) = track.spans().last().filter(|s| s.parent == Parent::World) else { continue };
        let end = last.last() as f32 / track.fps();
        let pose = props.pose(index, end, &Local);
        let mut points = Vec::new();
        clear::for_each_prop_hull(props.sheet(index), &pose, |hull, place| {
            points.extend(clear::spots_on(hull).into_iter().map(|p| place.point(p)));
        });
        let low = points.iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
        if low.is_finite() {
            faces.push(Landing { index, low, end, pose, points });
        }
    }
    faces.sort_by(|a, b| a.low.total_cmp(&b.low));
    faces
}

// Follow just the final stretch on the support. A free flight before it stays free.
fn follow(props: &Props, top: &Landing, below: usize, lower: &PropTrack) -> Result<PropTrack> {
    let track = props.track(top.index);
    let mut spans = track.spans().to_vec();
    let rest = top.pose.place;
    let base_points = top.points.iter().filter(|p| p.z < top.low + 0.006).map(|p| rest.turn.conjugate() * (*p - rest.at) / rest.scale);
    if let Some(span) = spans.last_mut() {
        for (i, p) in span.places.iter_mut().enumerate().rev() {
            let t = (span.first + i) as f32 / track.fps();
            let before = props.pose(below, t, &Local);
            if !base_points.clone().any(|point| on_top(props, below, &before, p.point(point))) {
                break;
            }
            let after = lower.local(t);
            if after != before.place {
                *p = p.against(&before.place).within(&after);
            }
        }
    }
    rebuild(props, top.index, spans)
}

// The highest part of the old floor supports the face. A small object fits
// into a footprint, while a wide one bridges the same hollow.
fn hollow(ground: &Ground, contacts: &[Contact], press: &Contact, points: &[Vec3]) -> f32 {
    let at = press.at.truncate();
    let radius = press.print.half.length() + ground.loose;
    let prior: Vec<_> = contacts
        .iter()
        .copied()
        .filter(|c| {
            c.from < press.from && c.source != press.source && c.at.truncate().distance(at) <= radius + c.print.half.length() + c.slip.truncate().length()
        })
        .collect();
    if prior.is_empty() {
        return 0.0;
    }
    let mut bed = Bed::new(*ground, 0.008).with(&prior);
    bed.at(press.from);
    let floor = points.iter().map(|p| bed.high(p.truncate())).fold(bed.high(at), f32::max);
    (-floor).clamp(0.0, ground.loose)
}

/// Let fallen things settle into the same contacts that will be drawn. Work only on
/// the last world span. A guided landing keeps its horizontal position and heading.
pub fn things(props: &Props, contacts: &mut Vec<Contact>, ground: &Ground, under: &dyn Fn(Vec2) -> f32) -> Result<Props> {
    let mut tracks: Vec<_> = (0..props.len()).map(|i| (props.sheet(i).clone(), props.track(i).clone())).collect();
    // Work from the ground up. A world span can end on another object even
    // without an explicit parent. Test that support before the ground tolerance,
    // since an entire board can be thinner than that tolerance.
    let faces = landings(props);
    for (number, face) in faces.iter().enumerate() {
        let Landing { index, low, end, ref pose, ref points } = *face;
        let sheet = props.sheet(index);
        let track = props.track(index);
        let fps = track.fps();
        let Some(last) = track.spans().last() else { continue };
        let support = faces[..number]
            .iter()
            .rev()
            .find(|other| other.low < low && points.iter().any(|&p| p.z < low + 0.006 && on_top(props, other.index, &other.pose, p)));
        if let Some(below) = support {
            // A blow against the support never reaches the bed as a separate print.
            let below = below.index;
            contacts.retain(|c| c.source as usize != index || c.normal.z <= 0.5 || !on_top(props, below, &props.pose(below, c.from, &Local), c.at));
            tracks[index].1 = follow(props, face, below, &tracks[below].1)?;
            continue;
        }
        let own = |c: &Contact| c.source as usize == index && c.normal.z > 0.5 && c.from >= last.first as f32 / fps - 1.0 / fps;
        let height = |p: &Vec3| p.z - under(p.truncate());
        let bottom = points.iter().map(height).fold(f32::INFINITY, f32::min);
        let points: Vec<_> = points.iter().copied().filter(|p| height(p) < bottom + 0.006).collect();
        if bottom > 0.01 || points.is_empty() {
            continue;
        }
        // Principal axes of the supporting face, including a thing that came down on its side.
        let centre = points.iter().copied().sum::<Vec3>() / points.len() as f32;
        let covariance = points
            .iter()
            .map(|p| {
                let v = (*p - centre).truncate();
                Vec2::new(v.x * v.x - v.y * v.y, 2.0 * v.x * v.y)
            })
            .sum::<Vec2>();
        let axis = Vec2::from_angle(covariance.to_angle() * 0.5);
        let flat = |p: Vec3| Vec2::new(p.truncate().dot(axis), axis.perp_dot(p.truncate()));
        let (lo, hi) = points.iter().map(|p| flat(*p)).fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let half = ((hi - lo) * 0.5).max(Vec2::splat(0.003));
        let at = axis.rotate((hi + lo) * 0.5);
        let print = Print { half, yaw: axis.to_angle(), oval: false };
        // The underside of something already lying there stops a neighbouring
        // rim growing through it. Its weight is spread over the entire face.
        if !contacts.iter().any(own) {
            if last.first != 0 || !last.places.iter().all(|p| *p == last.places[0]) {
                continue;
            }
            let support = Contact {
                from: 0.0,
                seconds: end,
                impulse: Vec3::NEG_Z * (sheet.weight() * 9.81 * end),
                print,
                at: at.extend(under(at)),
                normal: Vec3::Z,
                slip: Vec3::ZERO,
                comes: Some(0.0),
                source: index as u32,
            };
            if sinks(ground, &support) == 0.0 && bottom.abs() < 0.001 {
                contacts.push(support);
            }
            continue;
        }
        // An edge alone may have a very deep bite. Once the face lies flat, its entire
        // area resists the remaining work. Its first moment tells us which end sinks further.
        let hits = |c: &Contact| own(c) && flat(c.at - at.extend(0.0)).abs().cmple(half + 0.025).all();
        let mut work = 0.0;
        let mut moment = 0.0;
        let mut most = 0.0;
        let mut first = None;
        for (i, c) in contacts.iter().enumerate().filter(|(_, c)| hits(c)) {
            let arm = flat(c.at - at.extend(0.0));
            let energy = c.presses() * c.comes.unwrap_or_default();
            if first.is_none() || energy > most {
                first = Some(i);
                most = energy;
            }
            work += energy;
            moment += energy * arm.x;
        }
        let Some(first) = first else { continue };
        let from = contacts[first].from;
        let mut press = Contact {
            at: at.extend(under(at)),
            print,
            normal: Vec3::Z,
            slip: Vec3::ZERO,
            comes: Some(0.0),
            seconds: 1.0,
            impulse: Vec3::NEG_Z * (sheet.weight() * 9.81),
            ..contacts[first]
        };
        let load = sinks(ground, &press);
        press.comes = Some(work / press.presses());
        let hollow = hollow(ground, contacts, &press, &points);
        let depth = load.max(sinks(ground, &press)).max(hollow);
        if depth < 1e-5 {
            continue;
        }
        let offset = if work > 0.0 { moment / work / half.x } else { 0.0 };
        // Crossing the empty part of a hollow exerts no torque on the face.
        let range = (depth - hollow).min(ground.loose - depth).min(half.x * 0.16);
        let slope = (offset * (depth - hollow)).clamp(-range, range) / half.x;
        let normal = (axis * slope).extend(1.0).normalize();
        let held = (end - from).max(0.0);
        let seconds = if ground.returns.is_some() { held } else { held.min(0.10) };
        let pivot = pose.place.at;
        let down = depth + bottom + slope * axis.dot(pivot.truncate() - at);
        for (i, c) in contacts.iter_mut().enumerate().filter(|(_, c)| hits(c)) {
            if i == first {
                c.at = press.at;
                c.print = print;
                c.normal = normal;
                c.slip = Vec3::NEG_Z * depth;
                c.seconds = seconds;
            } else {
                let arm = flat(c.at - at.extend(0.0));
                let bite = (depth + slope * arm.x).clamp(0.0, ground.loose);
                c.slip = Vec3::NEG_Z * sinks(ground, c).min(bite);
                c.normal = normal;
            }
        }
        let duration = loading(&contacts[first]);
        let mut spans = track.spans().to_vec();
        if let Some(span) = spans.last_mut() {
            for (i, p) in span.places.iter_mut().enumerate() {
                let t = (span.first + i) as f32 / fps;
                if t < from {
                    continue;
                }
                let share = if duration == 0.0 { 1.0 } else { smooth((t - from) / duration) };
                let tip = Quat::IDENTITY.slerp(Quat::from_rotation_arc(Vec3::Z, normal), share);
                // The shortest arc tilts about a horizontal axis. A local
                // axis may point straight up and have no heading at all.
                p.turn = (tip * p.turn).normalize();
                p.at.z -= share * down;
            }
        }
        tracks[index].1 = rebuild(props, index, spans)?;
    }
    Props::new(tracks)
}

fn on_top(props: &Props, index: usize, pose: &PropPose, point: Vec3) -> bool {
    let mut supported = false;
    clear::for_each_prop_hull(props.sheet(index), pose, |hull, place| {
        let gap = clear::between(&clear::Pill::new(point, point, 0.0), hull, &place);
        supported |= gap.meters.abs() < 0.003 && gap.out.z > 0.5;
    });
    supported
}

fn rebuild(props: &Props, index: usize, spans: Vec<Span>) -> Result<PropTrack> {
    let sheet = props.sheet(index);
    let track = props.track(index);
    let fps = track.fps();
    let mut joints = Vec::new();
    let mut pieces = Vec::new();
    if !sheet.joints().is_empty() || sheet.is_limp() {
        for i in 0..track.frames() {
            let pose = props.pose(index, i as f32 / fps, &Local);
            if !pose.joints.is_empty() {
                joints.push(pose.joints);
            }
            if !pose.pieces.is_empty() {
                pieces.push(pose.pieces.iter().map(|part| part.against(&pose.place)).collect());
            }
        }
    }
    PropTrack::new(fps, spans, joints, pieces)
}

// Joints and pieces only need their local transforms. The resting span is already in world space.
struct Local;
impl Stage for Local {
    fn hand(&self, _: usize, _: usize) -> Place {
        Place::HERE
    }
    fn mark(&self, _: usize, _: Mark) -> Place {
        Place::HERE
    }
}
