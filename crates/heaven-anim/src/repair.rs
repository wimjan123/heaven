//! Makes raw motion usable: what stands stays where it stands, nothing goes through the ground, and noise goes without rounding
//! off a sharp stop. Every step takes numbers and no hands.

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};

use crate::{
    Place, Pose, Posed,
    human::{AHEAD, Human, LEFT, RIGHT, heading},
    limb::Limb,
    retarget::{self, steady},
    take::{Take, Touch},
    walk::smooth,
};

/// A sole stands when it is slower than this, in metres a second, and closer to the ground than this, in metres.
const SLOW: f32 = 0.35;
const NEAR: f32 = 0.05;
/// Shorter contacts and shorter gaps are noise. In seconds.
const HOLD: f32 = 0.12;
/// The seconds in which something makes room for the ground before it touches it.
const SOFT: f32 = 0.12;
/// How high the middle of a joint lies when it rests on the ground.
const KNEE: f32 = 0.07;
const HIPS: f32 = 0.09;
const WRIST: f32 = 0.03;
const FINGER: f32 = 0.01;

/// The two points a foot stands on, both rigid with it: the ground under the ankle and the joint of the toes.
fn soles(human: &Human, posed: &Posed, side: usize) -> [Vec3; 2] {
    [human.sole(posed, side)[0], posed.bone(human.ball[side]).at]
}

fn heights(human: &Human, side: usize) -> [f32; 2] {
    [0.0, human.still.bone(human.ball[side]).at.z]
}

/// How fast each value of a row changes, over about a thirtieth of a second.
fn speeds(points: &[Vec3], fps: f32) -> Vec<Vec3> {
    let reach = (fps / 60.0).round().max(1.0) as usize;
    let last = points.len() - 1;
    (0..points.len())
        .map(|at| {
            let (from, to) = (at.saturating_sub(reach), (at + reach).min(last));
            if from == to { Vec3::ZERO } else { (points[to] - points[from]) * fps / (to - from) as f32 }
        })
        .collect()
}

/// Both points of both feet over the whole take: left heel, left ball, right heel, right ball.
fn tracks(take: &Take, human: &Human) -> [Vec<Vec3>; 4] {
    let mut out: [Vec<Vec3>; 4] = Default::default();
    let mut posed = Posed::default();
    for pose in &take.poses {
        pose.place(&human.skeleton, &mut posed);
        for side in [LEFT, RIGHT] {
            for (index, point) in soles(human, &posed, side).into_iter().enumerate() {
                out[2 * side + index].push(point - Vec3::Z * heights(human, side)[index]);
            }
        }
    }
    out
}

/// Somebody who walks on the spot, as on a belt, goes over the ground from here on. Returns whether that was so.
pub fn travel(take: &mut Take, human: &Human) -> bool {
    let tracks = tracks(take, human);
    let speeds: Vec<Vec<Vec3>> = tracks.iter().map(|track| speeds(track, take.fps)).collect();
    let low: Vec<f32> = tracks.iter().map(|track| track.iter().map(|at| at.z).fold(f32::MAX, f32::min)).collect();
    // What lies on the ground belongs to the belt. While somebody flies nothing does, and then the belt goes on as before.
    let seen: Vec<Option<Vec3>> = (0..take.poses.len())
        .map(|frame| {
            let weight = |track: usize| (-((tracks[track][frame].z - low[track]).max(0.0) / 0.008).powi(2)).exp();
            let total: f32 = (0..4).map(weight).sum();
            (total > 0.5).then(|| (0..4).map(|track| speeds[track][frame] * weight(track)).sum::<Vec3>() / total * Vec3::new(1.0, 1.0, 0.0))
        })
        .collect();
    let fast: Vec<Vec3> = seen.iter().flatten().copied().filter(|speed| speed.length() > 0.4).collect();
    let hips: Vec<Vec3> = take.poses.iter().map(|pose| human.hips(&human.place(pose))).collect();
    let stays = hips.iter().all(|at| ((*at - hips[0]) * Vec3::new(1.0, 1.0, 0.0)).length() < 0.35);
    // Feet that slip in a dance slip every way. A belt goes one way.
    let one_way = fast.iter().sum::<Vec3>().length() > 0.85 * fast.iter().map(|speed| speed.length()).sum::<f32>();
    if !stays || !one_way || fast.len() < take.poses.len() / 10 || take.seconds() < 0.3 {
        return false;
    }
    let known: Vec<usize> = (0..seen.len()).filter(|frame| seen[*frame].is_some()).collect();
    let belt: Vec<Vec3> = (0..seen.len())
        .map(|frame| {
            let next = known.partition_point(|at| *at < frame);
            let (a, b) = (known[next.saturating_sub(1).min(known.len() - 1)], known[next.min(known.len() - 1)]);
            let (from, to) = (seen[a].unwrap_or_default(), seen[b].unwrap_or_default());
            if a == b { to } else { from.lerp(to, ((frame as f32 - a as f32) / (b as f32 - a as f32)).clamp(0.0, 1.0)) }
        })
        .collect();
    let mut gone = Vec3::ZERO;
    for (pose, speed) in take.poses.iter_mut().zip(&blur(&belt, 0.05 * take.fps)) {
        human.shift(pose, gone);
        gone -= *speed / take.fps;
    }
    true
}

/// The second at which a recording really begins. Many files have a rest pose as their first frame, with arms wide.
pub fn beginning(take: &Take) -> f32 {
    if take.poses.len() < 4 {
        return 0.0;
    }
    let step = |at: usize| take.poses[at].bones().iter().zip(take.poses[at + 1].bones()).map(|(a, b)| a.turn.angle_between(b.turn)).sum::<f32>();
    if step(0) > 2.0 && step(0) > 4.0 * step(1).max(step(2)) { 1.0 / take.fps } else { 0.0 }
}

/// Puts the ground at zero, where most of the soles that stand agree on it.
pub fn ground(take: &mut Take, human: &Human) -> f32 {
    let tracks = tracks(take, human);
    let mut still: Vec<f32> =
        tracks.iter().flat_map(|track| speeds(track, take.fps).into_iter().zip(track)).filter(|(speed, _)| speed.length() < SLOW).map(|(_, at)| at.z).collect();
    if still.len() < 10 {
        still = tracks.iter().flatten().map(|at| at.z).collect();
    }
    still.sort_by(f32::total_cmp);
    let level = still[still.len() / 5];
    for pose in &mut take.poses {
        human.shift(pose, Vec3::NEG_Z * level);
    }
    level
}

/// Stretches in which something is true, as frames from one up to another.
pub fn runs(on: impl IntoIterator<Item = bool>) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, on) in on.into_iter().enumerate() {
        match out.last_mut() {
            Some(last) if on && last.1 == at => last.1 = at + 1,
            _ if on => out.push((at, at + 1)),
            _ => {}
        }
    }
    out
}

/// Finds out when each heel and ball stands.
pub fn find_touches(take: &mut Take, human: &Human) {
    let hold = (HOLD * take.fps).round().max(1.0) as usize;
    let count = take.poses.len();
    let mut out = vec![Touch::NONE; count];
    for (index, track) in tracks(take, human).iter().enumerate() {
        let mut on: Vec<bool> = speeds(track, take.fps).iter().zip(track).map(|(speed, at)| speed.length() < SLOW && at.z < NEAR).collect();
        for (from, until) in runs(on.iter().map(|on| !on)) {
            if until - from < hold && from > 0 && until < count {
                on[from..until].fill(true);
            }
        }
        let what = if index % 2 == 0 { Touch::HEEL } else { Touch::BALL }[index / 2];
        for (from, until) in runs(on.iter().copied()).into_iter().filter(|(from, until)| until - from >= hold || *from == 0 || *until == count) {
            for touch in &mut out[from..until] {
                *touch = touch.with(what);
            }
        }
    }
    take.touches = out;
}

/// The middle value of each axis, so that one frame that slips does not count.
fn middle(points: &[Vec3]) -> Vec3 {
    let axis = |of: fn(&Vec3) -> f32| {
        let mut values: Vec<f32> = points.iter().map(of).collect();
        values.sort_by(f32::total_cmp);
        values[values.len() / 2]
    };
    Vec3::new(axis(|it| it.x), axis(|it| it.y), axis(|it| it.z))
}

/// Smooth weights: 1 where something is true, and on the way there within `reach` frames outside.
fn eased(on: &[bool], reach: f32) -> Vec<f32> {
    let mut far = vec![f32::MAX; on.len()];
    let mut last = f32::MAX;
    for (at, on) in on.iter().enumerate() {
        last = if *on { 0.0 } else { last + 1.0 };
        far[at] = last;
    }
    last = f32::MAX;
    for (at, on) in on.iter().enumerate().rev() {
        last = if *on { 0.0 } else { last + 1.0 };
        far[at] = far[at].min(last);
    }
    far.iter().map(|far| smooth(1.0 - far / reach.max(1.0))).collect()
}

/// Where a point of the foot has to be moved in every frame. It is zero-slip while it stands, and in the air it goes from one
/// place to the next without anybody seeing it.
fn offsets(track: &[Vec3], stands: &[(usize, usize, Vec3)]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; track.len()];
    let Some(first) = stands.first() else { return out };
    for (from, until, at) in stands {
        for frame in *from..*until {
            out[frame] = *at - track[frame];
        }
    }
    let end = out.len();
    let lead = out[first.0];
    out[..first.0].fill(lead);
    for pair in stands.windows(2) {
        let (from, until) = (pair[0].1, pair[1].0);
        let (a, b) = (out[from - 1], out[until]);
        for frame in from..until {
            out[frame] = a.lerp(b, smooth((frame + 1 - from) as f32 / (until + 1 - from) as f32));
        }
    }
    let last = stands[stands.len() - 1].1;
    let kept = out[last - 1];
    out[last..end].fill(kept);
    out
}

/// Where each foot has to be in every frame.
struct Foothold {
    ankle: Vec<Vec3>,
    foot: Vec<Quat>,
    toes: Vec<Quat>,
    /// How much of its weight the ground has, from 0 in the air to 1.
    stands: Vec<f32>,
}

/// The heel and the ball of a foot on the ground.
pub type Print = [Vec3; 2];

/// Further than this, in metres, a print belongs to another step.
const STEP: f32 = 0.35;

/// `prints` are where the foot stands in what comes before and after this take.
fn foothold(take: &Take, human: &Human, side: usize, prints: Option<[Print; 2]>) -> Foothold {
    let count = take.poses.len();
    let posed: Vec<Posed> = take.poses.iter().map(|pose| human.place(pose)).collect();
    let tracks: [Vec<Vec3>; 2] = [0, 1].map(|index| posed.iter().map(|posed| soles(human, posed, side)[index]).collect());
    let high = heights(human, side);
    let on = [Touch::HEEL[side], Touch::BALL[side]].map(|what| take.touches.iter().map(|touch| touch.has(what)).collect::<Vec<_>>());
    let [heel_still, ball_still] = soles(human, &human.still, side);
    let flat_way = heel_still - ball_still;
    let mut stands: [Vec<(usize, usize, Vec3)>; 2] = Default::default();
    let mut order: Vec<(usize, usize, usize)> =
        on.iter().enumerate().flat_map(|(index, on)| runs(on.iter().copied()).into_iter().map(move |(from, until)| (from, until, index))).collect();
    order.sort_unstable_by_key(|(from, until, index)| (*from, 1 - *index, *until));
    let long = flat_way.truncate().length();
    for (from, until, index) in order {
        // What lands while the other end of the foot stands is exactly one foot away from it. So a foot can turn on its heel and
        // then on its toes, and neither slips.
        let other = stands[1 - index].iter().rev().find(|other: &&(usize, usize, Vec3)| other.0 < until && other.1 > from);
        // Whoever stands from the first picture on, or up to the last one, stands where the staging has that foot.
        let given = prints.and_then(|prints| {
            let own = middle(&tracks[index][from..until]);
            let near = |print: &Print| (print[index] - own).truncate().length() < STEP && (print[index].z - high[index]).abs() < NEAR;
            [(from == 0, prints[0]), (until == count, prints[1])].into_iter().find(|(on, print)| *on && near(print)).map(|(_, print)| print[index])
        });
        let at = match other.filter(|_| given.is_none()) {
            Some((begin, end, there)) => {
                let both = from.max(*begin)..until.min(*end);
                let way = middle(&both.map(|frame| tracks[index][frame] - tracks[1 - index][frame]).collect::<Vec<_>>());
                *there + (way * Vec3::new(1.0, 1.0, 0.0)).normalize_or(Vec3::Y) * long
            }
            None => given.unwrap_or_else(|| middle(&tracks[index][from..until])),
        };
        stands[index].push((from, until, Vec3::new(at.x, at.y, high[index])));
    }
    let moved = [0, 1].map(|index| offsets(&tracks[index], &stands[index]));
    let reach = 0.08 * take.fps;
    let flat = eased(&on[0].iter().zip(&on[1]).map(|(a, b)| *a && *b).collect::<Vec<_>>(), reach);
    let toe = eased(&on[1], reach);
    let mut out = Foothold { ankle: Vec::with_capacity(count), foot: Vec::with_capacity(count), toes: Vec::with_capacity(count), stands: Vec::new() };
    let mut below = Vec::with_capacity(count);
    let (ankle_still, foot_still, ball_turn) =
        (human.still.bone(human.leg[side].end).at, human.still.bone(human.leg[side].end).turn, human.still.bone(human.ball[side]).turn);
    for frame in 0..count {
        // Neither end of a foot goes through the ground, so a foot that would turns instead.
        let [heel, ball] = [0, 1].map(|index| tracks[index][frame] + moved[index][frame]);
        let (heel, ball) = (heel.with_z(heel.z.max(0.0)), ball.with_z(ball.z.max(high[1])));
        let turned = human.turned(&posed[frame], human.leg[side].end);
        let way = (heel - ball).normalize_or(turned * flat_way.normalize());
        let rolled = Quat::from_rotation_arc((turned * flat_way).normalize(), way) * turned;
        let level =
            |way: Vec3| Quat::from_rotation_arc((flat_way * Vec3::new(1.0, 1.0, 0.0)).normalize(), (way * Vec3::new(1.0, 1.0, 0.0)).normalize_or(Vec3::Y));
        let turn = rolled.slerp(level(way), flat[frame]);
        // The ball leads, unless only the heel stands.
        let from_ball = ball + turn * (ankle_still - ball_still);
        let from_heel = heel + turn * (ankle_still - heel_still);
        let lead = match (on[0][frame], on[1][frame]) {
            (true, false) => 0.0,
            (_, true) => 1.0,
            _ => 0.5,
        };
        let ankle = from_heel.lerp(from_ball, lead);
        let [heel, ball] = [heel_still, ball_still].map(|point| (ankle + turn * (point - ankle_still)).z);
        below.push((-heel).max(high[1] - ball).max(0.0));
        out.ankle.push(ankle);
        out.foot.push(turn * foot_still);
        let own = human.turned(&posed[frame], human.ball[side]) * turned.conjugate();
        out.toes.push((own * turn).slerp(level(way), toe[frame]) * ball_turn);
    }
    // In the air the lead changes hands at once, and the difference between the two would show as a small jump.
    let raw = out.ankle.clone();
    let soft = blur(&raw, 0.03 * take.fps);
    let stands = eased(&on[0].iter().zip(&on[1]).map(|(a, b)| *a || *b).collect::<Vec<_>>(), 0.1 * take.fps);
    for frame in 0..count {
        out.ankle[frame] = soft[frame].lerp(raw[frame], stands[frame]);
    }
    // A foot in the air stays out of the ground as well. One that stands is at its height already.
    if below.iter().any(|need| *need > 1e-3) {
        for ((ankle, up), stands) in out.ankle.iter_mut().zip(cover(&below, 0.05 * take.fps)).zip(&stands) {
            ankle.z += up * (1.0 - stands);
        }
    }
    out.stands = stands;
    out
}

/// At least as much as `need` everywhere, and without a corner.
fn cover(need: &[f32], reach: f32) -> Vec<f32> {
    let wide = reach.ceil().max(1.0) as usize;
    let most: Vec<f32> = (0..need.len()).map(|at| need[at.saturating_sub(wide)..(at + wide + 1).min(need.len())].iter().copied().fold(0.0, f32::max)).collect();
    // A mean over the same reach never falls below what lies in its middle.
    let mean = |values: &[f32]| -> Vec<f32> {
        let half = wide / 2;
        (0..values.len())
            .map(|at| {
                let near = &values[at.saturating_sub(half)..(at + half + 1).min(values.len())];
                near.iter().sum::<f32>() / near.len() as f32
            })
            .collect()
    };
    mean(&mean(&most))
}

/// A bell over a row of points. `size` is its width in frames.
pub fn blur(points: &[Vec3], size: f32) -> Vec<Vec3> {
    if size < 0.3 {
        return points.to_vec();
    }
    let reach = (3.0 * size).ceil() as isize;
    let bell: Vec<f32> = (-reach..=reach).map(|at| (-0.5 * (at as f32 / size).powi(2)).exp()).collect();
    let total: f32 = bell.iter().sum();
    let last = points.len() as isize - 1;
    (0..=last).map(|at| (-reach..=reach).zip(&bell).map(|(by, share)| points[(at + by).clamp(0, last) as usize] * *share).sum::<Vec3>() / total).collect()
}

/// How far a shin leans over a flat foot and how far a foot points away from it, in radians.
const FOLDS: f32 = 0.7;
const POINTS: f32 = 1.2;

/// Puts a foot where it belongs. When the shin leans further over it than an ankle goes, its heel comes up over the toes.
/// Returns whether the heel had to.
fn set_foot(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, hold: &Foothold, frame: usize) -> bool {
    let limb = human.leg[side];
    let (foot, ball) = (human.still.bone(limb.end), human.still.bone(human.ball[side]));
    let turned = hold.foot[frame] * foot.turn.conjugate();
    let toes = hold.ankle[frame] + turned * (ball.at - foot.at);
    let left = turned * Vec3::X;
    let mut raised = 0.0f32;
    for _ in 0..6 {
        let tilt = Quat::from_axis_angle(left, raised * hold.stands[frame]);
        limb.reach(&human.skeleton, pose, posed, toes + tilt * (hold.ankle[frame] - toes), tilt * hold.foot[frame]);
        let own = human.turned(posed, limb.middle).conjugate() * human.turned(posed, limb.end);
        let bend = crate::walk::around(2.0 * own.x.atan2(own.w));
        let short = (-FOLDS - bend).max(0.0) - (bend - POINTS).max(0.0);
        // Rising toes would go through the ground, so a foot that points too far stays as it is when it stands on them.
        if short.abs() < 0.01 || (raised + short < 0.0) {
            break;
        }
        raised = (raised + short).min(1.2);
    }
    human.stand(pose, posed, human.ball[side], hold.toes[frame]);
    pose.place(&human.skeleton, posed);
    raised * hold.stands[frame] > 0.02
}

/// Keeps every sole that stands exactly where it stands, and every knee and hand above the ground.
pub fn plant(take: &mut Take, human: &Human) {
    plant_on(take, human, None);
}

/// The same between two moments of a staging, whose `prints` it takes over: before and after, left and right.
pub fn plant_on(take: &mut Take, human: &Human, prints: Option<[[Print; 2]; 2]>) {
    if take.touches.is_empty() {
        find_touches(take, human);
    }
    stand_on_hands(take, human);
    let holds = [LEFT, RIGHT].map(|side| foothold(take, human, side, prints.map(|ends| ends.map(|feet| feet[side]))));
    // The hips come down as far as a leg needs that stands, and up as far as a knee that would go through the ground.
    let mut sinks = vec![0.0f32; take.poses.len()];
    let mut posed = Posed::default();
    for (frame, pose) in take.poses.iter().enumerate() {
        pose.place(&human.skeleton, &mut posed);
        for side in [LEFT, RIGHT] {
            if take.touches[frame].has(Touch::HEEL[side].with(Touch::BALL[side])) {
                let (hip, long) = (posed.bone(human.leg[side].root).at, human.leg[side].length(&posed) * 0.998);
                let way = hip - holds[side].ankle[frame];
                let most = (long * long - way.truncate().length_squared()).max(0.0).sqrt();
                sinks[frame] = sinks[frame].max(way.z - most);
            }
        }
    }
    for (pose, down) in take.poses.iter_mut().zip(cover(&sinks, SOFT * take.fps)) {
        human.shift(pose, Vec3::NEG_Z * down);
    }
    for _ in 0..3 {
        let need: Vec<f32> = take
            .poses
            .iter_mut()
            .enumerate()
            .map(|(frame, pose)| {
                pose.place(&human.skeleton, &mut posed);
                for (side, hold) in holds.iter().enumerate() {
                    set_foot(human, pose, &mut posed, side, hold, frame);
                }
                let knee = |side: usize| KNEE - posed.bone(human.leg[side].middle).at.z;
                (HIPS - posed.bone(human.pelvis).at.z).max(knee(LEFT)).max(knee(RIGHT)).max(0.0)
            })
            .collect();
        if need.iter().all(|need| *need < 1e-3) {
            break;
        }
        for (pose, up) in take.poses.iter_mut().zip(cover(&need, SOFT * take.fps)) {
            human.shift(pose, Vec3::Z * up);
        }
    }
    for side in [LEFT, RIGHT] {
        lift_hand(take, human, side);
    }
    for (frame, pose) in take.poses.iter_mut().enumerate() {
        pose.place(&human.skeleton, &mut posed);
        for (side, hold) in holds.iter().enumerate() {
            if set_foot(human, pose, &mut posed, side, hold, frame) {
                take.touches[frame] = Touch(take.touches[frame].0 & !Touch::HEEL[side].0);
            }
        }
    }
    steady(&mut take.poses);
}

/// The wrist above a palm that lies flat, and how low a hand has to be before it can carry somebody, in metres.
const PALM: f32 = 0.045;
/// How far such a hand is closed. Less than nothing, because a resting hand is a little curled.
const OPEN: f32 = -0.25;
const CARRIES: f32 = 0.4;

/// How far somebody hangs over her hands, from 0 to 1: her chest is below her hips.
fn upside_down(human: &Human, posed: &Posed) -> f32 {
    smooth((posed.bone(human.pelvis).at.z - posed.bone(human.chest()).at.z) / 0.12)
}

/// Somebody upside down stands on her hands. Few recordings know that: their hands stop short of the ground and hang. So both
/// palms come down flat where they are lowest, stay there, and the body comes down with them.
fn stand_on_hands(take: &mut Take, human: &Human) {
    let count = take.poses.len();
    let mut posed: Vec<Posed> = take.poses.iter().map(|pose| human.place(pose)).collect();
    let mut holds: Vec<(usize, Vec3, Vec<f32>)> = Vec::new();
    for side in [LEFT, RIGHT] {
        let wrist: Vec<Vec3> = posed.iter().map(|posed| posed.bone(human.arm[side].end).at).collect();
        let speed = speeds(&wrist, take.fps);
        let on: Vec<bool> = (0..count).map(|at| wrist[at].z < CARRIES && upside_down(human, &posed[at]) > 0.4 && speed[at].truncate().length() < 1.1).collect();
        for (from, until) in runs(on).into_iter().filter(|(from, until)| (until - from) as f32 > HOLD * take.fps) {
            let inside: Vec<bool> = (0..count).map(|at| (from..until).contains(&at)).collect();
            holds.push((side, middle(&wrist[from..until]).with_z(PALM), eased(&inside, 0.16 * take.fps)));
        }
    }
    if holds.is_empty() {
        return;
    }
    // The hand that is nearest to the ground says how far the body comes down.
    let gap = |frame: usize| {
        holds
            .iter()
            .filter(|hold| hold.2[frame] > 0.0)
            .map(|(side, _, much)| (posed[frame].bone(human.arm[*side].end).at.z - PALM).max(0.0) * much[frame])
            .reduce(f32::min)
            .unwrap_or(0.0)
    };
    let down = cover(&(0..count).map(gap).collect::<Vec<_>>(), 0.08 * take.fps);
    let mut open = human.skeleton.rest();
    [LEFT, RIGHT].into_iter().for_each(|side| retarget::close(human, side, OPEN, &mut open));
    for (frame, pose) in take.poses.iter_mut().enumerate() {
        let posed = &mut posed[frame];
        human.shift(pose, Vec3::NEG_Z * down[frame]);
        pose.place(&human.skeleton, posed);
        for (side, at, much) in holds.iter().filter(|hold| hold.2[frame] > 0.0) {
            let much = much[frame];
            let limb = human.arm[*side];
            let hand = *posed.bone(limb.end);
            let still = |bone: u16| human.still.bone(bone).at;
            let [index, middle, pinky] = [1, 2, 4].map(|finger| still(human.fingers[*side][finger][1]));
            let along = (middle - still(limb.end)).normalize();
            let out = along.cross(index - pinky).normalize();
            let palm = if (out.x < 0.0) == (*side == LEFT) { out } else { -out };
            let turned = human.turned(posed, limb.end);
            // The wrist bends back the shortest way, as it does under somebody's weight.
            let flat = Quat::from_rotation_arc((turned * palm).normalize(), Vec3::NEG_Z) * turned;
            let goal = hand.at.lerp(*at, much);
            limb.reach(&human.skeleton, pose, posed, goal, turned.slerp(flat, much) * human.still.bone(limb.end).turn);
            // A hand that carries somebody is open.
            for bone in human.fingers[*side].iter().flatten() {
                let own = pose.bone(*bone);
                own.turn = own.turn.slerp(open.bones()[usize::from(*bone)].turn, much);
            }
        }
        pose.place(&human.skeleton, posed);
    }
}

/// Brings a hand up that is in the ground, with its wrist and every fingertip.
fn lift_hand(take: &mut Take, human: &Human, side: usize) {
    let limb: Limb = human.arm[side];
    let mut posed = Posed::default();
    let need: Vec<f32> = take
        .poses
        .iter()
        .map(|pose| {
            pose.place(&human.skeleton, &mut posed);
            let tips = human.fingers[side].iter().flatten().map(|bone| FINGER - posed.bone(*bone).at.z);
            tips.chain([WRIST - posed.bone(limb.end).at.z]).fold(0.0, f32::max)
        })
        .collect();
    if need.iter().all(|need| *need < 1e-3) {
        return;
    }
    for (pose, up) in take.poses.iter_mut().zip(cover(&need, SOFT * take.fps)) {
        pose.place(&human.skeleton, &mut posed);
        let hand = *posed.bone(limb.end);
        limb.reach(&human.skeleton, pose, &mut posed, hand.at + Vec3::Z * up, hand.turn);
    }
}

/// How far behind the ankle a shoe ends, and how far before the ball, in metres.
const BACK: f32 = 0.05;
const TIP: f32 = 0.07;

/// Half of how wide a sole is where it carries somebody, in metres.
pub const WIDE: f32 = 0.032;

/// The underside of both shoes: the end of the heel, the heel, the ball and the tip, and beside the heel and the ball to the left
/// and to the right.
pub fn shoes(posed: &Posed, human: &Human, lift: f32) -> [[Vec3; 8]; 2] {
    [LEFT, RIGHT].map(|side| {
        let (foot, ball) = (human.leg[side].end, human.ball[side]);
        let way = (human.still.bone(ball).at - human.still.bone(foot).at).with_z(0.0).normalize_or(AHEAD);
        let left = Vec3::Z.cross(way) * WIDE;
        let point = |bone: u16, by: Vec3| posed.bone(bone).at + human.turned(posed, bone) * (by - Vec3::Z * (human.still.bone(bone).at.z + lift));
        [
            point(foot, -way * BACK),
            point(foot, Vec3::ZERO),
            point(ball, Vec3::ZERO),
            point(ball, way * TIP),
            point(foot, left),
            point(foot, -left),
            point(ball, left),
            point(ball, -left),
        ]
    })
}

/// Puts somebody on her shoes. Her feet stay flat in her skeleton, so all of her comes up by `lift`. A foot that is tilted turns
/// about the edge of its shoe and not about the skin inside it. What else rests on the ground, such as a hand, a knee or her
/// hips, comes down again by as much. `ground` is the height of the floor there.
pub fn on_shoes(pose: &mut Pose, posed: &mut Posed, human: &Human, lift: f32, ground: f32) {
    let rests = |high: f32, reach: f32| smooth(1.0 - high / reach);
    pose.place(&human.skeleton, posed);
    let feet = [LEFT, RIGHT].map(|side| {
        let (foot, ball) = (human.leg[side].end, human.ball[side]);
        // The points a sole can stand on, each with how far the shoe moves it.
        let point = |bone: u16, ahead: f32| {
            let (still, turn) = (human.still.bone(bone).at, human.turned(posed, bone));
            let way = (human.still.bone(ball).at - human.still.bone(foot).at).with_z(0.0).normalize_or(AHEAD);
            let skin = posed.bone(bone).at + turn * (way * ahead - Vec3::Z * still.z);
            (skin.z, turn * Vec3::Z * lift)
        };
        let points = [point(foot, -BACK), point(foot, 0.0), point(ball, 0.0), point(ball, TIP)];
        // The lowest one carries her. When two are as low both count, so nothing jumps while a foot rolls.
        let low = points.iter().map(|it| it.0).fold(f32::MAX, f32::min);
        let weight = |high: f32| (-(high - low) / 0.004).exp();
        let total: f32 = points.iter().map(|it| weight(it.0)).sum();
        let up = points.iter().map(|(high, up)| *up * weight(*high)).sum::<Vec3>() / total;
        let old = *posed.bone(foot);
        // In the air only the height counts, so that no shoe touches what the skin does not.
        Place { at: old.at + up, ..old }
    });
    let high = |at: Vec3| at.z - ground;
    let knees = [LEFT, RIGHT].map(|side| rests(high(posed.bone(human.leg[side].middle).at) - KNEE, 0.15));
    let sits = rests(high(posed.bone(human.pelvis).at) - HIPS, 0.2);
    let hands = [LEFT, RIGHT].map(|side| rests(high(posed.bone(human.arm[side].end).at) - PALM, 0.12) * upside_down(human, posed));
    let up = lift * (1.0 - sits.max(knees[0]).max(knees[1]).max(hands[0]).max(hands[1]));
    human.shift(pose, Vec3::Z * up);
    pose.place(&human.skeleton, posed);
    for side in [LEFT, RIGHT] {
        human.leg[side].reach(&human.skeleton, pose, posed, feet[side].at, feet[side].turn);
    }
    for side in [LEFT, RIGHT] {
        let limb = human.arm[side];
        let hand = *posed.bone(limb.end);
        let low = human.fingers[side].iter().flatten().map(|bone| posed.bone(*bone).at.z).fold(hand.at.z - WRIST, f32::min);
        let much = rests(low - up - ground - FINGER, 0.2);
        if much > 0.0 && up > 0.0 {
            limb.reach(&human.skeleton, pose, posed, hand.at - Vec3::Z * up * much, hand.turn);
        }
    }
}

/// The same for a whole take, with a floor for each frame or at zero.
pub fn in_shoes(take: &mut Take, human: &Human, lift: f32, ground: impl Fn(&Pose) -> f32) {
    let mut posed = Posed::default();
    for pose in &mut take.poses {
        let ground = ground(pose);
        on_shoes(pose, &mut posed, human, lift, ground);
    }
    steady(&mut take.poses);
}

/// Brings both arms closer to the sides by some degrees. Whoever was recorded in a suit with markers holds them away from it.
pub fn arms_in(take: &mut Take, human: &Human, degrees: f32) {
    let mut posed = Posed::default();
    for pose in &mut take.poses {
        for side in [LEFT, RIGHT] {
            pose.place(&human.skeleton, &mut posed);
            let way = (human.turned(&posed, human.chest()) * AHEAD).normalize();
            let limb = human.arm[side];
            let [a, _, c] = limb.joints(&posed);
            // An arm that is up or in front does something else than hang.
            let hangs = smooth(((a - c).normalize_or_zero().z - 0.5) / 0.4);
            let inwards = if side == LEFT { -degrees } else { degrees }.to_radians() * hangs;
            human.stand(pose, &posed, limb.root, Quat::from_axis_angle(way, inwards) * posed.bone(limb.root).turn);
        }
    }
}

/// Half of how wide and how deep a trunk is at the hips, at the waist and at the chest, in metres.
pub type Trunk = [[f32; 2]; 3];

/// Keeps arms that hang out of the trunk of whoever plays this. A recording knows nothing of her size.
pub fn clear_trunk(poses: &mut [Pose], human: &Human, trunk: &Trunk) {
    /// Half of how thick an arm or a hand is.
    const THICK: f32 = 0.035;
    let mut posed = Posed::default();
    for pose in poses {
        pose.place(&human.skeleton, &mut posed);
        for side in [LEFT, RIGHT] {
            let limb = human.arm[side];
            for _ in 0..3 {
                let (low, up) = (posed.bone(human.pelvis).at, posed.bone(human.chest()).at - posed.bone(human.pelvis).at);
                let hips = human.turned(&posed, human.pelvis);
                let (left, ahead) = (hips * Vec3::X, hips * AHEAD);
                let [shoulder, elbow, wrist] = limb.joints(&posed);
                let knuckles = human.fingers[side][2].get(1).map_or(wrist, |bone| posed.bone(*bone).at);
                // How far out a point of the arm has to go, and how far that is from the shoulder.
                let push = |point: Vec3| {
                    let high = (point - low).dot(up) / up.length_squared();
                    let off = point - low - up * high;
                    let at = high.clamp(0.0, 1.0);
                    let row = |axis: usize| {
                        if at < 0.45 {
                            trunk[0][axis] + (trunk[1][axis] - trunk[0][axis]) * at / 0.45
                        } else {
                            trunk[1][axis] + (trunk[2][axis] - trunk[1][axis]) * (at - 0.45) / 0.55
                        }
                    };
                    let (wide, deep) = (row(0) + THICK, row(1) + THICK);
                    let (x, y) = (off.dot(left), off.dot(ahead));
                    let inside = 1.0 - ((x / wide).powi(2) + (y / deep).powi(2)).sqrt();
                    let near = smooth((high + 0.45) / 0.15);
                    (inside.max(0.0) * wide * near, (left * x / (wide * wide) + ahead * y / (deep * deep)).normalize_or(left))
                };
                let (deep, way, point) = [elbow, wrist, knuckles]
                    .map(|point| {
                        let (deep, way) = push(point);
                        (deep, way, point)
                    })
                    .into_iter()
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .expect("three points");
                if deep < 1e-3 {
                    break;
                }
                // Out to her own side rather than through her.
                let outward = if side == LEFT { left } else { -left };
                let way = (way + outward * 0.7).normalize_or(outward);
                let arm = point - shoulder;
                let turn = Quat::from_rotation_arc(arm.normalize_or(Vec3::NEG_Z), (arm + way * deep * 1.15).normalize_or(Vec3::NEG_Z));
                human.stand(pose, &posed, limb.root, turn * posed.bone(limb.root).turn);
                pose.place(&human.skeleton, &mut posed);
            }
        }
    }
}

/// Raises the face by some degrees through the whole take, or lowers it. The bones of the neck share it.
pub fn raise_head(take: &mut Take, human: &Human, degrees: f32) {
    let share = degrees.to_radians() / human.neck.len() as f32;
    let mut posed = Posed::default();
    for pose in &mut take.poses {
        for bone in &human.neck {
            pose.place(&human.skeleton, &mut posed);
            let way = human.turned(&posed, human.head()) * AHEAD;
            let ears = Vec3::new(way.y, -way.x, 0.0).normalize_or(Vec3::X);
            human.stand(pose, &posed, *bone, Quat::from_axis_angle(ears, share) * posed.bone(*bone).turn);
        }
    }
}

/// How far the face points up, in degrees, in the middle of all frames in which somebody is upright.
pub fn head_pitch(take: &Take, human: &Human) -> f32 {
    let mut all: Vec<f32> = take
        .poses
        .iter()
        .filter_map(|pose| {
            let posed = human.place(pose);
            let upright = (human.turned(&posed, human.chest()) * Vec3::Z).z > 0.8;
            upright.then(|| (human.turned(&posed, human.head()) * AHEAD).z.clamp(-1.0, 1.0).asin().to_degrees())
        })
        .collect();
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}

/// Takes the tremble of a recording away. Each value is fitted with what came before it, with what comes after it and with both,
/// and the fit that suits it best counts. So a hand that stops dead still stops dead.
pub fn calm(take: &mut Take, seconds: f32) {
    let reach = (seconds * take.fps).round() as usize;
    if reach < 2 || take.poses.len() < 3 {
        return;
    }
    let count = take.poses.len();
    let bones = take.skeleton.len();
    for bone in 0..bones {
        let turns: Vec<[f32; 4]> = take.poses.iter().map(|pose| pose.bones()[bone].turn.to_array()).collect();
        let places: Vec<[f32; 3]> = take.poses.iter().map(|pose| pose.bones()[bone].at.to_array()).collect();
        for at in 0..count {
            let own = take.poses[at].bone(bone as u16);
            own.turn = Quat::from_array(fitted(&turns, at, reach)).normalize();
            own.at = Vec3::from_array(fitted(&places, at, reach));
        }
    }
}

/// The value of a row at a frame, from a straight line through one side of it or the other, or a curve through both.
fn fitted<const N: usize>(rows: &[[f32; N]], at: usize, reach: usize) -> [f32; N] {
    let last = rows.len() - 1;
    let (before, after) = (at.min(reach), (last - at).min(reach));
    let mut out = [0.0; N];
    let mut total = 0.0;
    let sides = [(before, 0, false), (0, after, false), (before.min(after), before.min(after), true)];
    for (left, right, curved) in sides {
        if left + right < 2 {
            continue;
        }
        let (value, rest) = fit(rows, at, left, right, curved);
        // About a millimetre or a tenth of a degree is what a recording trembles anyway. Both sides together know more than one.
        let weight = (rest + 1e-6).powi(-2) * if curved { 4.0 } else { 1.0 };
        total += weight;
        for (sum, value) in out.iter_mut().zip(value) {
            *sum += value * weight;
        }
    }
    if total == 0.0 { rows[at] } else { out.map(|sum| sum / total) }
}

/// Least squares around a frame: the value there, and how far the row is from the fit in the mean, squared.
fn fit<const N: usize>(rows: &[[f32; N]], at: usize, left: usize, right: usize, curved: bool) -> ([f32; N], f32) {
    let count = (left + right + 1) as f32;
    let xs = || (0..=left + right).map(|step| step as f32 - left as f32);
    let (mean, square) = (xs().sum::<f32>() / count, xs().map(|x| x * x).sum::<f32>() / count);
    let fourth = xs().map(|x| x * x * x * x).sum::<f32>() / count;
    let rows = &rows[at - left..=at + right];
    let (mut value, mut rest) = ([0.0; N], 0.0);
    for axis in 0..N {
        let y = || rows.iter().map(|row| row[axis]);
        let level = y().sum::<f32>() / count;
        let slope = xs().zip(y()).map(|(x, y)| (x - mean) * (y - level)).sum::<f32>() / xs().map(|x| (x - mean).powi(2)).sum::<f32>();
        let spread = (fourth - square * square) * count;
        // Both sides are as long as each other then, so the curve and the slope do not touch each other.
        let bow = if curved && spread > 0.0 { xs().zip(y()).map(|(x, y)| (x * x - square) * (y - level)).sum::<f32>() / spread } else { 0.0 };
        let at = |x: f32| level + slope * (x - mean) + if curved { bow * (x * x - square) } else { 0.0 };
        value[axis] = at(0.0);
        rest += xs().zip(y()).map(|(x, y)| (y - at(x)).powi(2)).sum::<f32>() / count;
    }
    (value, rest)
}

/// Gives the root its place on the ground below the hips, so that somebody else can decide where all this happens. With `goes` it
/// travels along with her, and otherwise it stays where she began. The take then begins at zero and faces [`AHEAD`].
pub fn root(take: &mut Take, human: &Human, goes: bool) {
    let feet: Vec<Place> = take.poses.iter().map(|pose| human.footing(&human.place(pose))).collect();
    let way: Vec<Vec3> = feet.iter().map(|place| place.turn * AHEAD).collect();
    // Over a stride, so that the sway of her hips stays hers.
    let size = if goes { 0.35 * take.fps } else { 0.0 };
    let (at, way) = (blur(&feet.iter().map(|place| place.at).collect::<Vec<_>>(), size), blur(&way, size));
    let begin = Place::new(at[0], Quat::from_rotation_z(heading(way[0])));
    for (frame, pose) in take.poses.iter_mut().enumerate() {
        let here = if goes { Place::new(at[frame], Quat::from_rotation_z(heading(way[frame]))) } else { begin };
        let root = pose.bones()[usize::from(human.root)];
        let hips = pose.bones()[usize::from(human.pelvis)].within(&root);
        *pose.bone(human.root) = here.against(&begin);
        *pose.bone(human.pelvis) = hips.against(&here);
    }
    steady(&mut take.poses);
}

/// Whether somebody goes somewhere instead of playing on one spot.
pub fn goes(take: &Take, human: &Human) -> bool {
    let hips = |pose: &Pose| human.hips(&human.place(pose)).truncate();
    let begin = hips(&take.poses[0]);
    take.poses.iter().any(|pose| hips(pose).distance(begin) > 1.0)
}

/// Another take behind this one. It goes on from where this one ends and as this one faces, and what differs melts away in
/// `blend` seconds. A bone counts as recorded when it is in either of them. Plant the feet again afterwards.
pub fn join(first: &mut Take, then: &Take, human: &Human, blend: f32) -> Result<()> {
    let then = then.cut(0.0, then.seconds(), 1.0, first.fps);
    for (take, which) in [(&*first, "what comes before it"), (&then, "it")] {
        ensure!(take.poses.len() > 1, "{which} is a single picture at {} a second, and nothing can melt into that", first.fps);
    }
    let over = ((blend * first.fps).round() as usize).clamp(1, first.poses.len().min(then.poses.len()) - 1);
    let begin = first.poses.len() - 1 - over;
    // Both lie on each other in the middle of the blend.
    let half = over / 2;
    let feet = |take: &Take, frame: usize| human.footing(&human.place(&take.poses[frame]));
    let move_ = Place::HERE.against(&feet(&then, half)).within(&feet(first, begin + half));
    let mut other = then.poses;
    for pose in &mut other {
        let root = pose.bone(human.root);
        *root = root.within(&move_);
    }
    let touches = std::mem::take(&mut first.touches);
    for (frame, pose) in other.iter().take(over + 1).enumerate() {
        let share = smooth(frame as f32 / over as f32);
        let own = &mut first.poses[begin + frame];
        let (root, hips) = (human.root, human.pelvis);
        // The hips blend where they are in the world, whatever the two roots do.
        let world = |pose: &Pose| pose.bones()[usize::from(hips)].within(&pose.bones()[usize::from(root)]);
        let (a, b) = (world(own), world(pose));
        for bone in 0..own.bones().len() {
            let to = pose.bones()[bone];
            let mine = own.bone(bone as u16);
            *mine = Place { at: mine.at.lerp(to.at, share), turn: mine.turn.slerp(to.turn, share).normalize(), scale: mine.scale };
        }
        let whole = Place::new(a.at.lerp(b.at, share), a.turn.slerp(b.turn, share).normalize());
        let place = own.bones()[usize::from(root)];
        *own.bone(hips) = whole.against(&place);
    }
    first.poses.extend(other.into_iter().skip(over + 1));
    if !touches.is_empty() && !then.touches.is_empty() {
        first.touches = touches[..begin + half].iter().chain(&then.touches[half..]).copied().collect();
    }
    first.moved.iter_mut().zip(&then.moved).for_each(|(own, new)| *own |= new);
    let long = first.poses.len();
    let names: std::collections::BTreeSet<String> = first.curves.keys().chain(then.curves.keys()).cloned().collect();
    for name in names {
        let new = then.curves.get(&name);
        let own = first.curves.entry(name).or_insert_with(|| vec![0.0; begin + over + 1]);
        own.resize(long, 0.0);
        for (frame, value) in own.iter_mut().enumerate().skip(begin) {
            let share = smooth((frame - begin) as f32 / over as f32);
            let to = new.map_or(0.0, |values| values[frame - begin]);
            *value += (to - *value) * share;
        }
    }
    steady(&mut first.poses);
    Ok(())
}

/// Makes the end run into the beginning, so that it can repeat. What differs is spread over the last `blend` seconds.
pub fn close(take: &mut Take, human: &Human, blend: f32) -> Result<()> {
    ensure!(take.poses.len() > 1, "it is a single picture, so its end cannot run into its beginning");
    let last = take.poses.len() - 1;
    let over = ((blend * take.fps).round() as usize).clamp(1, last);
    let (begin, end) = (take.poses[0].clone(), take.poses[last].clone());
    for frame in last - over..=last {
        let share = smooth((frame + over - last) as f32 / over as f32);
        for bone in (0..begin.bones().len()).filter(|bone| *bone != usize::from(human.root)) {
            let (from, to) = (end.bones()[bone], begin.bones()[bone]);
            let own = take.poses[frame].bone(bone as u16);
            own.turn = (own.turn * Quat::IDENTITY.slerp(from.turn.conjugate() * to.turn, share)).normalize();
            own.at += (to.at - from.at) * share;
        }
    }
    for values in take.curves.values_mut() {
        let by = values[0] - values[last];
        for frame in last - over..=last {
            values[frame] += by * smooth((frame + over - last) as f32 / over as f32);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_goes_and_a_sharp_stop_stays_sharp() {
        // A hand flies at 3 metres a second, stops dead, and the recording trembles by 3 millimetres.
        let clean: Vec<f32> = (0..90).map(|at| (at.min(45)) as f32 * 0.1).collect();
        let noise = |at: usize| ((at * at * 31 + at * 17) % 101) as f32 / 101.0 * 0.006 - 0.003;
        let rows: Vec<[f32; 1]> = clean.iter().enumerate().map(|(at, value)| [value + noise(at)]).collect();
        let calmed: Vec<f32> = (0..90).map(|at| fitted(&rows, at, 5)[0]).collect();
        let off = |values: &[f32], range: std::ops::Range<usize>| range.map(|at| (values[at] - clean[at]).abs()).fold(0.0f32, f32::max);
        assert!(off(&calmed, 43..48) < 0.006, "the corner is off by {}", off(&calmed, 43..48));
        let shake = |values: &[f32]| (60..88).map(|at| (values[at + 1] - 2.0 * values[at] + values[at - 1]).abs()).sum::<f32>();
        let (after, before) = (shake(&calmed), shake(&rows.iter().map(|row| row[0]).collect::<Vec<_>>()));
        assert!(after < 0.25 * before, "{after} of {before} is left");
    }

    #[test]
    fn making_room_is_never_too_little() {
        let need: Vec<f32> = (0..60).map(|at| if (20..24).contains(&at) { 0.05 } else { 0.0 }).collect();
        let given = cover(&need, 6.0);
        assert!(need.iter().zip(&given).all(|(need, given)| given >= need));
        assert!(given.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 0.012), "{given:?}");
    }

    #[test]
    fn a_foot_in_the_air_goes_from_one_place_to_the_next() {
        let track = vec![Vec3::ZERO; 30];
        let moved = offsets(&track, &[(5, 10, Vec3::X), (20, 25, Vec3::Y)]);
        assert_eq!((moved[0], moved[7], moved[22], moved[29]), (Vec3::X, Vec3::X, Vec3::Y, Vec3::Y));
        assert!(moved.windows(2).all(|pair| pair[0].distance(pair[1]) < 0.25));
    }
}
