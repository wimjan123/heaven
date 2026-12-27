//! Close the fingers on the solved body. Keep one contact across a stretch,
//! including when the other hand takes over the weight.

mod palm;
mod press;
mod rest;
mod route;
mod turn;
pub(super) use route::{Around, clear_way};
use turn::Roll;

use super::{
    Acted,
    fingers::{self, Faces, Wrap},
    motion::Motion,
    script::{Reach, Script, ease},
};
use anyhow::Result;
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Posed, anatomy,
    clear::{self, HandShape},
    grasp,
    hold::{self, Ask, Fingers, Grip, HandPlan, Held, Hold, Missed, Site, Why},
    prop::PropPose,
    whole::{Goal, Part},
};

fn hold_at(s: &Script, m: &Motion, r: Reach, i: usize) -> Hold {
    let g = r.grasp;
    let site = m.props[i][g.prop].site(s.items[g.prop].sheet, g.anchor);
    Hold { free: r.free, flips: r.flips, ..Hold::new(g.grip, site) }
}

fn choice(s: &Script, m: &Motion, r: Reach, person: &Acted) -> Result<Held> {
    let g = r.grasp;
    let mut plans = Vec::new();
    let mut poses = Vec::new();
    let (a, b) = (s.frame(g.from), s.frame(g.until));
    // Sample the whole stretch, including both ends. The final pass fixes the
    // chosen turn, so a change of comfort cannot slide the pads over a surface.
    for j in 0..=8 {
        let i = a + (b - a) * j / 8;
        let hold = hold_at(s, m, r, i);
        if !hold.site.round && hold.free == Default::default() {
            return Ok(Held::default());
        }
        plans.push(Some(HandPlan::new(hold, vec![])?));
        poses.push(person.take.poses[i].clone());
    }
    let ask = Ask {
        seconds: ((b - a) as f32 / 8.0).max(1.0) / s.fps,
        limits: person.limits,
        elbow: pole(r, s, &person.human, &person.human.place(&poses[0])),
        ..Default::default()
    };
    let path = hold::choose(&person.human, &poses, g.side, &plans, &ask);
    let (turn, slide) = path[0].unwrap_or_default();
    Ok(Held { turn, slide, ..Default::default() })
}

fn pole(r: Reach, s: &Script, h: &Human, p: &Posed) -> Option<Vec3> {
    let g = r.grasp;
    let sign = if g.side == 0 { 1.0 } else { -1.0 };
    r.elbow.or_else(|| {
        let side = if g.grip == Grip::Palm(Default::default()) {
            Vec3::new(sign * 0.25, 0., -1.)
        } else if matches!(g.grip, Grip::Palm(_)) {
            Vec3::new(sign * 1.3, 0.55, -0.8)
        } else if s.items[g.prop].slot.is_some() {
            Vec3::new(sign * 0.60, 0.10, -1.2)
        } else {
            return None;
        };
        Some(h.turned(p, h.chest()) * side)
    })
}

// Allow for the wrist passing between two samples just inside the limits.
fn margin(mut limits: anatomy::Limits, degrees: f32) -> anatomy::Limits {
    for range in [&mut limits.wrist_twists, &mut limits.wrist_leans, &mut limits.wrist_bends] {
        let d = degrees.min((range[1] - range[0]) * 0.5);
        range[0] += d;
        range[1] -= d;
    }
    limits
}

/// A wrist sometimes cannot present an upright object to a person of
/// another height. Find the smallest adjustment of the grip's vertical
/// around its outward normal that lasts for the whole offer.
pub(super) fn offer(s: &Script, m: &Motion, person: &Acted, r: Reach, path: super::script::Path, until: f32) -> Option<f32> {
    let g = r.grasp;
    let h = &person.human;
    let sheet = s.items[g.prop].sheet;
    let first = (g.from * s.fps).floor() as usize;
    let end = s.frame(until);
    let mut wrapped = Wrap::default();
    let mut base = hold_at(s, m, r, first);
    wrapped.fit(h, g.side, sheet, &m.props[first][g.prop], g.anchor, &mut base, &person.limits);
    // Reserve two degrees on the coarse samples only when we have to
    // tilt. At the original angle, use the same margin as the final fit.
    let reserve = 2.0;
    let mut aim = |angle: f32, room: f32| {
        let mut previous = Held::default();
        let stride = (s.fps / 10.).round().max(1.) as usize;
        let limits = margin(person.limits, room);
        for i in (first..end).step_by(stride).chain([end]) {
            let mut hold = hold_at(s, m, r, i);
            let origin = hold.site.place;
            wrapped.fit(h, g.side, sheet, &m.props[i][g.prop], g.anchor, &mut hold, &person.limits);
            let u = ease((s.time(i) - path.from) / (path.until - path.from));
            let tilt = Quat::from_axis_angle(origin.turn * Vec3::Z, angle * u);
            hold.site.place.at = origin.at + tilt * (hold.site.place.at - origin.at);
            hold.site.place.turn = tilt * hold.site.place.turn;
            let mut pose = person.take.poses[i].clone();
            let mut posed = h.place(&pose);
            let ask = Ask { limits, before: Some(&previous), seconds: stride as f32 / s.fps, elbow: pole(r, s, h, &posed), ..Default::default() };
            let Ok(plan) = HandPlan::new(hold, vec![]) else { return false };
            match hold::hold(h, &mut pose, &mut posed, g.side, &plan, &ask) {
                Ok(held) => previous = held,
                Err(miss) if s.time(i) > path.from && matches!(miss.why, Why::Wrist | Why::Far) => return false,
                _ => {}
            }
        }
        true
    };

    if aim(0., 0.12) {
        return None;
    }
    for step in 1..=6 {
        let mut best = None;
        for sign in [1., -1.] {
            let mut hi = step as f32 * 5.;
            if !aim(sign * hi.to_radians(), reserve) {
                continue;
            }
            let mut lo = hi - 5.;
            for _ in 0..4 {
                let mid = (lo + hi) * 0.5;
                if aim(sign * mid.to_radians(), reserve) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            if best.is_none_or(|old: f32| hi.to_radians() < old.abs()) {
                best = Some(sign * hi.to_radians());
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

fn room(s: &Script, m: &Motion, i: usize, r: Reach, h: &Human, posed: &Posed, near: &[HandShape]) -> f32 {
    let g = r.grasp;
    let hand = HandShape::of(h, posed, g.side);
    let mut gap = f32::INFINITY;
    if s.items[g.prop].slot.is_some() {
        let site = hold_at(s, m, r, i).site;
        gap = (posed.bone(h.arm[g.side].end).at - site.place.at).dot(site.along()) - 0.015;
    }
    let item = &s.items[g.prop];
    if item.sheet.is_limp() && item.drops.is_some_and(|(at, _)| at == g.until) {
        // Keep the palm above the pinch. A dangling object will fall
        // through a palm or folded fingers that are underneath it.
        let height = 0.08;
        gap = gap.min(posed.bone(h.arm[g.side].end).at.z - hold_at(s, m, r, i).site.place.at.z - height);
    }
    let body = clear::BodyShape::of(h, posed, Default::default());
    gap = gap.min(forearm_space(&body, g.side));
    for (p, item) in s.items.iter().enumerate() {
        if p == g.prop {
            continue;
        }
        gap = gap.min(clear::room(&hand, item.sheet, &m.props[i][p], Fingers::default()));
    }
    for other in near {
        gap = gap.min(clear::hands(&hand, other));
    }
    gap
}

fn arm(h: &Human, side: usize) -> impl Iterator<Item = u16> + '_ {
    let a = h.arm[side];
    [h.clavicle[side], a.root, a.middle, a.end].into_iter().chain(h.fingers[side].iter().flatten().copied())
}

fn travel(s: &Script, m: &Motion, r: Reach, person: &mut Acted, coming: bool, more: f32) -> Option<(usize, usize)> {
    let g = r.grasp;
    let h = &person.human;
    let edge = if coming { g.from } else { g.until };
    let start = if coming { (edge - r.comes).max(0.0) } else { (edge + r.goes).min(s.seconds) };
    if (edge - start).abs() < 1e-5 {
        return None;
    }
    let first = s.frame(start);
    let last = if coming { (edge * s.fps).floor() as usize } else { s.since(edge) }.min(s.frames - 1);
    if first == last {
        return None;
    }
    let free = person.take.poses[first].clone();
    let closed = person.take.poses[last].clone();
    let limb = h.arm[g.side];
    let begin = h.place(&free);
    let end = h.place(&closed);
    let origin = begin.bone(limb.end).at;
    let target = end.bone(limb.end).at;
    let site = hold_at(s, m, r, last).site;
    let axial = s.items[g.prop].slot.is_some() && coming;
    // Approach a rod between the lips from its free end and retreat
    // the same way. The pinch anchor can point the other way.
    let item = &s.items[g.prop];
    let lips = item.lips_at(edge);
    let dropping = !coming && item.drops.is_some_and(|(from, _)| from == edge);
    let standing = item.starts.is_some() && !dropping && matches!(g.grip, Grip::Palm(_));
    let mut off = if let Some((_, end, ..)) = lips {
        -m.props[last][g.prop].site(item.sheet, end).along()
    } else if standing {
        -grasp::palm(h, &end, g.side).1
    } else if axial {
        site.along()
    } else {
        (target - site.place.at).normalize_or(site.out())
    };
    let open = Hold { much: 0.0, opens: 0.011, ..hold_at(s, m, r, last) };
    let mut wide = closed.clone();
    if matches!(g.grip, Grip::Tip(_))
        && let Ok(plan) = HandPlan::new(open, vec![])
    {
        let mut posed = end.clone();
        let _attempt = hold::hold(h, &mut wide, &mut posed, g.side, &plan, &Ask { seconds: 1.0 / s.fps, ..Default::default() });
    }
    if matches!(g.grip, Grip::Palm(_)) {
        let mut posed = end.clone();
        wide = closed.clone();
        let shape = grasp::Shape { grip: 0.03, ..Default::default() };
        grasp::close(h, &mut wide, &mut posed, g.side, &shape, 1.0);
        if standing && !g.grip.holds() {
            wide = closed.clone();
        } else if standing
            && (g.grip.fingers().has(hold::Finger::Thumb)
                && (grasp::pad(h, &end, g.side, hold::Finger::Thumb).at - site.place.at).dot(grasp::palm(h, &end, g.side).1) < -0.002)
        {
            palm::open(h, &mut wide, g.side);
        } else if standing && !g.grip.fingers().has(hold::Finger::Thumb) {
            fingers::restore(h, &mut wide, g.side, Grip::Tip(hold::Finger::Thumb), &closed);
        } else if standing {
            let thumb = hold::Finger::Thumb;
            if let [.., knuckle, _, _] = h.fingers[g.side][0][..] {
                let base = posed.bone(knuckle);
                let arm = grasp::pad(h, &posed, g.side, thumb).at - base.at;
                let [along, across, palm] = grasp::ways(h, g.side).map(|v| h.turned(&posed, limb.end) * v);
                let aim = (palm - along * 0.86 + across * 0.60).normalize();
                h.stand(
                    &mut wide,
                    &posed,
                    knuckle,
                    Quat::from_scaled_axis(Quat::from_rotation_arc(arm.normalize(), aim).to_scaled_axis().clamp_length_max(0.84)) * base.turn,
                );
            }
        } else if dropping {
            let thumb = hold::Finger::Thumb;
            fingers::restore(h, &mut wide, g.side, Grip::Tip(thumb), &closed);
            if let [.., knuckle, _, _] = h.fingers[g.side][0][..] {
                let base = end.bone(knuckle);
                let arm = grasp::pad(h, &end, g.side, thumb).at - base.at;
                let axis = arm.cross(site.out()).normalize_or_zero();
                h.stand(&mut wide, &end, knuckle, Quat::from_scaled_axis(axis * 0.101) * base.turn);
            }
        }
    }
    if standing && g.grip.fingers().has(hold::Finger::Thumb) {
        cup(h, g.side, &closed, &mut wide, site, more);
    }
    if let Grip::Pinch(a, b) = g.grip {
        wide = closed.clone();
        if dropping {
            grasp::close(h, &mut wide, &mut end.clone(), g.side, &grasp::Shape::default(), 1.);
            fingers::restore(h, &mut wide, g.side, g.grip, &closed);
        }
        let delta = grasp::pad(h, &end, g.side, a).at - grasp::pad(h, &end, g.side, b).at;
        if !coming && lips.is_none() {
            let cross = delta.normalize_or_zero();
            off = (off - cross * off.dot(cross)).normalize_or(site.along());
        }
        for (finger, sign) in [(a, 1.0), (b, -1.0)] {
            if let [.., knuckle, _, _] = h.fingers[g.side][finger.index()][..] {
                let base = end.bone(knuckle);
                let arm = grasp::pad(h, &end, g.side, finger).at - base.at;
                let axis = arm.cross(delta).normalize_or_zero();
                let space = if item.starts.is_some() && !dropping && lips.is_none() { (0.010 + 0.35 * site.wide).min(0.018) } else { 0.010 };
                let angle = sign * (space / arm.length()).min(0.35);
                h.stand(&mut wide, &end, knuckle, Quat::from_scaled_axis(axis * angle) * base.turn);
            }
        }
    }
    // Parameterize the arc by distance. Its final straight section has the
    // tangent of the curve and shares its speed, with no stop at the corner.
    let length = origin.distance(target);
    let front = target
        + off
            * length.min(if standing {
                0.078
            } else if lips.is_some() {
                0.054
            } else {
                0.02
            });
    let control = front + off * (0.16 * length);
    let outward = h.turned(&begin, h.chest()) * Vec3::X * if g.side == 0 { 1.0 } else { -1.0 };
    let start = origin.lerp(front, if standing { 0.20 } else { 0.42 })
        + Vec3::Z * (if standing { 0.34 } else { 0.22 } * length)
        + outward * (if standing { 0.43 } else { 0.18 } * length);
    let curve = |x: f32| {
        let a = origin.lerp(start, x);
        let b = start.lerp(control, x);
        let c = control.lerp(front, x);
        a.lerp(b, x).lerp(b.lerp(c, x), x)
    };
    let mut distance = [0.0; 97];
    for j in 1..distance.len() {
        distance[j] = distance[j - 1] + length / 96.0 + curve((j - 1) as f32 / 96.0).distance(curve(j as f32 / 96.0));
    }
    let path = |t: f32| {
        let tail = 1.0 + 1.0 / (3.0 * 0.16);
        let d = t * (distance[96] + target.distance(front) * tail);
        if d >= distance[96] {
            return front - off * (d - distance[96]) / tail;
        }
        let j = distance.partition_point(|x| *x <= d).saturating_sub(1);
        curve((j as f32 + (d - distance[j]) / (distance[j + 1] - distance[j]).max(1e-8)) / 96.0)
    };
    let sweep = |t: f32| {
        let u = t.clamp(0., 1.);
        (1. - u) * (1. - u)
    };
    if dropping && matches!(g.grip, Grip::Palm(_)) && s.time(last) > edge + 1e-5 {
        // Only the fraction before release contributes to slip. Limit
        // that to the first 1/64 of the arc, about 1.5 mm at the longest
        // finger. The thumb has a much shorter arc.
        let early = 1. / 64.;
        let fraction = 1. - (s.time(last) - edge) * s.fps;
        let pose = &mut person.take.poses[last];
        for f in g.grip.fingers().iter() {
            let amount = if f == hold::Finger::Thumb { early * 3. } else { early };
            let grip = sweep((s.time(last) - edge) / 0.078).max(1. - amount / fraction.max(0.05));
            for &b in &h.fingers[g.side][f.index()] {
                *pose.bone(b) = wide.bones()[b as usize].blend(&closed.bones()[b as usize], grip);
            }
        }
    }
    for j in 1..first.abs_diff(last) {
        let i = if coming { first + j } else { first - j };
        let u = j as f32 / first.abs_diff(last) as f32;
        let t = if coming { ease(u + 0.08 * u * (1.0 - u)) } else { ease(u) };
        let grasp = if lips.is_some() {
            ease((u - 0.78) / 0.22)
        } else if standing {
            ease((u - 0.66) / 0.34)
        } else if dropping && matches!(g.grip, Grip::Palm(_)) {
            sweep((s.time(i) - g.until) / 0.078)
        } else if dropping {
            ease(1.0 - (1.0 - u) * r.goes / 0.078)
        } else {
            ease((u - 0.65) / 0.35)
        };
        let pose = &mut person.take.poses[i];
        for b in arm(h, g.side) {
            let start = free.bones()[b as usize];
            let finish = closed.bones()[b as usize];
            *pose.bone(b) = start.blend(&finish, t);
        }
        let moving = if standing || dropping { Fingers::ALL } else { g.grip.fingers() };
        for f in moving.iter() {
            for &b in &h.fingers[g.side][f.index()] {
                let grip = if standing && f == hold::Finger::Thumb {
                    ease((u - 0.74) / 0.26)
                } else if dropping && f == hold::Finger::Thumb && matches!(g.grip, Grip::Palm(_)) {
                    sweep((s.time(i) - g.until) / 0.048)
                } else {
                    grasp
                };
                let middle = wide.bones()[b as usize].blend(&closed.bones()[b as usize], grip);
                let start = free.bones()[b as usize];
                *pose.bone(b) = if standing || item.starts.is_some() && !dropping && lips.is_none() && matches!(g.grip, Grip::Pinch(..)) {
                    let loose =
                        start.blend(&closed.bones()[b as usize], if matches!(g.grip, Grip::Pinch(..)) { 0.79 * ease(u / 0.27) } else { 0.44 * ease(u / 0.32) });
                    loose.blend(&middle, ease((u - 0.18) / 0.48))
                } else {
                    start.blend(&middle, ease(u / 0.65))
                };
            }
        }
        let mut posed = h.place(pose);
        if standing
            && g.grip.fingers().has(hold::Finger::Thumb)
            && let [.., knuckle, _, _] = h.fingers[g.side][0][..]
        {
            let arm = grasp::pad(h, &posed, g.side, hold::Finger::Thumb).at - posed.bone(knuckle).at;
            let up = h.turned(&posed, limb.end) * grasp::ways(h, g.side)[1];
            let angle = 0.105 * ease((u - 0.64) / 0.20) * ease((1. - u) / 0.13);
            let rot = Quat::from_scaled_axis(arm.cross(up).normalize_or_zero() * angle);
            h.stand(pose, &posed, knuckle, rot * posed.bone(knuckle).turn);
            pose.place(&h.skeleton, &mut posed);
        }
        let approach = if standing {
            ease((u - 0.28) / 0.27)
        } else if lips.is_some() {
            ease((u - 0.31) / 0.38)
        } else if axial || !coming {
            ease((u - 0.54) / 0.35)
        } else {
            0.0
        };
        let at = path(t);
        if standing && u >= 0.65 && g.grip.holds() && !g.grip.fingers().has(hold::Finger::Thumb) {
            let hand = h.turned(&end, limb.end);
            let [_, across, palm] = grasp::ways(h, g.side);
            let mut here = site;
            here.place = heaven_anim::Place::new(at + hand * grasp::middle(h, g.side), hand * heaven_asset::prop::facing(across, -palm));
            here.round = false;
            here.wide = 0.;
            let support = Hold::new(Grip::Palm(Fingers::default()), here);
            if let Ok(plan) = HandPlan::new(support, vec![]) {
                let mut candidate = pose.clone();
                let mut placed = posed.clone();
                let ask = Ask { limits: person.limits, elbow: pole(r, s, h, &placed), ..Default::default() };
                if hold::hold(h, &mut candidate, &mut placed, g.side, &plan, &ask).is_ok() {
                    fingers::restore(h, &mut candidate, g.side, Grip::Palm(Fingers::ALL), pose);
                    *pose = candidate;
                    continue;
                }
            }
        }
        let relative = pose.bone(limb.end).turn;
        let turn = posed.bone(limb.end).turn.slerp(end.bone(limb.end).turn, approach);
        limb.reach(&h.skeleton, pose, &mut posed, at, turn);
        let aimed = pose.bone(limb.end).turn;
        let mut amount = approach;
        for _ in 0..10 {
            pose.bone(limb.end).turn = relative.slerp(aimed, amount);
            pose.place(&h.skeleton, &mut posed);
            let wrist = anatomy::wrist(h, &posed, g.side);
            let limits = margin(person.limits, 0.4);
            if limits.beyond_wrist(&wrist) == 0.0 {
                break;
            }
            amount *= 0.75;
        }
    }
    // Reaching rotates both arm segments. Blend the relative wrist rotations
    // over the approach, leaving the last straight entry and grip untouched.
    let width = (0.28 * s.fps).ceil() as usize;
    let times = first.min(last)..=first.max(last);
    let path: Vec<_> = times.clone().map(|i| person.take.poses[i].bones()[limb.end as usize].turn).collect();
    for (j, i) in times.enumerate() {
        let boundary = i.abs_diff(last) as f32 / s.fps;
        let amount = (if standing { ease((boundary - 0.28) / 0.12) } else { ease((boundary - 0.09) / 0.14) }) * ease(i.abs_diff(first) as f32 / (s.fps * 0.16));
        if amount <= 0.0 {
            continue;
        }
        let mut sum = Vec3::ZERO;
        let mut mass = 0.0;
        for k in j.saturating_sub(width)..=(j + width).min(path.len() - 1) {
            let t = j.abs_diff(k) as f32 / width as f32;
            let w = (1.0 - t * t).powi(2);
            let d = path[j].conjugate() * path[k];
            sum += w * (d * d.w.signum()).to_scaled_axis();
            mass += w;
        }
        let pose = &mut person.take.poses[i];
        pose.bone(limb.end).turn = (path[j] * Quat::from_scaled_axis(amount * sum / mass)).normalize();
    }
    Some((first, last))
}

/// Turns a thing around the line of a place on it.
fn spin(pp: &mut PropPose, site: Site, by: f32) {
    let twist = Quat::from_axis_angle(site.along().normalize(), by);
    pp.place.at = site.place.at + twist * (pp.place.at - site.place.at);
    pp.place.turn = (twist * pp.place.turn).normalize();
}

pub(super) fn fit(s: &Script, m: &mut Motion, people: &mut [Acted], feedback: &mut [Vec<Vec<Goal>>], faults: &mut Vec<String>) -> Result<bool> {
    let mut retry = false;
    let mut planned = s.reaches.iter().map(|&r| choice(s, m, r, &people[r.grasp.who])).collect::<Result<Vec<_>>>()?;
    let mut rolls: Vec<Option<Roll>> = vec![None; s.reaches.len()];
    let mut tips: Vec<_> = s.reaches.iter().map(|_| press::Press::default()).collect();
    let mut flat = Vec::new();
    for &r in &s.reaches {
        flat.push(palm::flat(s, m, r, &people[r.grasp.who], &flat)?);
    }
    // Give the forearms room under a wide board. For a deep reach
    // lower the hips as well, keeping both feet planted.
    for (r, plan) in s.reaches.iter().zip(&flat) {
        let Some(plan) = plan else { continue };
        if plan.cost < 50. {
            continue;
        }
        let g = r.grasp;
        let site = hold_at(s, m, *r, s.frame(g.from)).site;
        let person = &people[g.who];
        let h = &person.human;
        let posed = h.place(&person.take.poses[s.frame(g.from)]);
        let shoulder = posed.bone(h.arm[g.side].root).at;
        let target = site.place.at.z + 0.27;
        if site.out().z < -0.9 && shoulder.z > target {
            retry = true;
            for i in s.frame(g.from - r.comes)..=s.frame(g.until + r.goes) {
                let goals = &mut feedback[g.who][i];
                goals.retain(|a| a.part != Part::Shoulder(g.side));
                if plan.cost > 3000. {
                    let hips = posed.bone(h.pelvis).at;
                    if !goals.iter().any(|goal| goal.part == Part::Hips) {
                        goals.push(Goal { carries: true, against: Some(Vec3::Z), ..Goal::new(Part::Hips, hips - Vec3::Z * 0.195) });
                    }
                } else {
                    goals.push(Goal { carries: true, against: Some(Vec3::Z), ..Goal::new(Part::Shoulder(g.side), shoulder.with_z(target)) });
                }
            }
        }
    }
    let mut palms: Vec<_> = (0..s.reaches.len()).map(|_| None).collect();
    let mut wrapped: Vec<_> = s.reaches.iter().map(|_| Wrap::default()).collect();
    let mut curls = vec![0.0; s.reaches.len()];
    let mut spare = vec![None; s.reaches.len()];
    let mut worst = vec![None; s.reaches.len()];
    let mut riding = vec![[false; 2]; s.reaches.len()];
    for frame in 0..s.frames {
        let t = s.time(frame);
        for (reach, roll) in s.reaches.iter().zip(&rolls) {
            if frame > s.since(reach.grasp.until)
                && let Some(roll) = roll
            {
                let g = reach.grasp;
                let it = &s.items[g.prop];
                let pp = &mut m.props[frame][g.prop];
                spin(pp, pp.site(it.sheet, g.anchor), roll.spin);
            }
        }
        let mut done = Vec::new();
        let mut near = Vec::new();
        let mut active: Vec<_> =
            s.reaches.iter().enumerate().filter(|(_, r)| (r.grasp.from * s.fps).floor() as usize <= frame && frame <= s.since(r.grasp.until)).collect();
        active.sort_by_key(|(_, r)| (!matches!(r.grasp.grip, Grip::Palm(_)), m.parent(frame, r.grasp.prop) != r.parent()));
        for &(index, &r) in &active {
            if done.contains(&r.parent()) {
                riding[index][0] |= frame == (r.grasp.from * s.fps).floor() as usize;
                riding[index][1] |= frame == s.since(r.grasp.until);
                continue;
            }
            done.push(r.parent());
            let g = r.grasp;
            let it = &s.items[g.prop];
            if let Some(roll) = rolls[index] {
                let (hand, by) = roll.at(t);
                planned[index].hand = Some(hand);
                let pp = &mut m.props[frame][g.prop];
                spin(pp, pp.site(it.sheet, g.anchor), by);
            }
            let pp = &m.props[frame][g.prop];
            let person = &mut people[g.who];
            let h = &person.human;
            let pose = &mut person.take.poses[frame];
            let mut posed = h.place(pose);
            let mut primary = hold_at(s, m, r, frame);
            if let Some(hint) = r.palm {
                let fit = palms[index].get_or_insert_with(|| palm::fit(s, m, r, h, pose, pp, primary, hint, &person.limits));
                primary.site.place = fit.place.within(&pp.place);
                if let Some(miss) = fit.miss
                    && worst[index].is_none()
                {
                    worst[index] = Some((g.from, miss));
                }
            } else if let Some(plan) = &flat[index] {
                primary.site.place = plan.at.within(&primary.site.place);
            } else {
                wrapped[index].fit(h, g.side, it.sheet, pp, g.anchor, &mut primary, &person.limits);
            }
            let presses = |a: &Reach| press::on(r, *a);
            let also = active
                .iter()
                .filter(|(_, a)| !presses(a))
                .filter(|(k, a)| *k != index && a.parent() == r.parent())
                .map(|&(k, a)| (k, hold_at(s, m, *a, frame)))
                .collect::<Vec<_>>();
            let plan = HandPlan::new(primary, vec![])?;
            let previous = &planned[index];
            let space = |p: &Posed| room(s, m, frame, r, h, p, &near);
            let relaxed = |p: &Posed| {
                let arm = h.arm[g.side];
                let wrist = anatomy::wrist(h, p, g.side);
                space(p).min(p.bone(arm.root).at.z - p.bone(arm.middle).at.z - 0.09).min((37.0 - wrist.bends.abs()) * 0.004)
            };
            let elbow = pole(r, s, h, &posed);
            let limits = margin(person.limits, 0.12);
            // A proposed turn is a point in the search, not an earlier frame.
            // Use one reference interval for its cost at every display rate.
            let ask = Ask {
                seconds: if previous.much > 0.0 { 1.0 / s.fps } else { Ask::default().seconds },
                before: Some(previous),
                elbow,
                limits,
                room: if previous.much == 0.0 && worst[index].is_none() && !matches!(g.grip, Grip::Palm(_)) { Some(&space) } else { None },
            };
            let result = if it.slot.is_some() && previous.much == 0.0 && r.elbow.is_none() && worst[index].is_none() {
                // Search just the turns around the two opposing pads. The
                // other fingers are curled separately below, so avoid fitting
                // each of them anew at every candidate turn of a round site.
                let mut turn = primary;
                if turn.site.round && matches!(turn.grip, Grip::Pinch(..)) {
                    turn.site.round = false;
                    turn.free.turns = [-std::f32::consts::PI, std::f32::consts::PI];
                }
                let turn_plan = HandPlan::new(turn, vec![])?;
                hold::hold(h, pose, &mut posed, g.side, &turn_plan, &Ask { room: Some(&relaxed), ..ask })
                    .or_else(|_| hold::hold(h, pose, &mut posed, g.side, &turn_plan, &ask))
                    .or_else(|miss| {
                        let mut best = Err(miss);
                        for elbow in
                            [None, Some(Vec3::NEG_Z), Some(h.turned(&posed, h.chest()) * Vec3::new(0.9 * if g.side == 0 { 1. } else { -1. }, 0.1, -0.5))]
                        {
                            best = hold::hold(h, pose, &mut posed, g.side, &turn_plan, &Ask { elbow, before: None, ..ask });
                            if best.is_ok() {
                                break;
                            }
                        }
                        best
                    })
            } else {
                let result = hold::hold(h, pose, &mut posed, g.side, &plan, &ask);
                if matches!(g.grip, Grip::Palm(_)) && result.as_ref().is_err_and(|e| e.why == Why::Wrist && e.by <= 0.14) {
                    hold::hold(h, pose, &mut posed, g.side, &plan, &Ask { limits: person.limits, ..ask })
                } else {
                    result
                }
            };
            let result = if let Some(fit) = &palms[index] {
                if let Some(saved) = &fit.pose {
                    fingers::restore(h, pose, g.side, g.grip, saved);
                    pose.place(&h.skeleton, &mut posed);
                }
                result
            } else if let Some(plan) = &flat[index] {
                fingers::restore(h, pose, g.side, Grip::Palm(Fingers::ALL), &plan.pose);
                pose.place(&h.skeleton, &mut posed);
                result
            } else {
                let idle = Fingers::ALL.iter().filter(|&f| !also.iter().any(|(_, a)| a.grip.fingers().has(f))).fold(Fingers::default(), Fingers::with);
                let fit = wrapped[index].put(h, pose, &mut posed, g.side, Grip::Palm(idle));
                // A failed wrap still leaves the hand on the same side of
                // the object. Preserve the solved wrist on the next frame.
                if let Err(miss) = fit
                    && worst[index].is_none()
                {
                    worst[index] = Some((t, miss));
                }
                result
            };
            {
                // A lever has a shoulder and sometimes a panel behind it. Keep
                // the spare fingers curled clear as it turns under the hand.
                if it.sheet.part_of(g.anchor).is_some() && previous.much == 0.0 && matches!(g.grip, Grip::Pinch(..)) {
                    for close in [0.0, 0.15, 0.3, 0.5, 0.7, 1.0] {
                        relax(h, pose, &mut posed, g, close);
                        curls[index] = close;
                        if clear::room(&HandShape::of(h, &posed, g.side), it.sheet, pp, g.grip.fingers()) >= 0.001 {
                            break;
                        }
                    }
                }
                // Keep the free fingers out of a shelf or another hand. The
                // original pinch was tested for room with these fingers open.
                if let Some(ref open) = spare[index] {
                    let unused = Fingers::ALL.iter().filter(|&f| !g.grip.fingers().has(f)).fold(Fingers::default(), Fingers::with);
                    fingers::restore(h, pose, g.side, Grip::Palm(unused), open);
                    pose.place(&h.skeleton, &mut posed);
                } else if matches!(g.grip, Grip::Pinch(..)) && it.slot.is_none() && !it.sheet.is_limp() && previous.much == 0. && result.is_ok() {
                    let open = pose.clone();
                    relax(h, pose, &mut posed, g, curls[index]);
                    if space(&posed) < -0.0005 {
                        *pose = open.clone();
                        pose.place(&h.skeleton, &mut posed);
                        spare[index] = Some(open);
                    }
                } else {
                    relax(h, pose, &mut posed, g, rolls[index].map_or(curls[index], |roll| ease((t - roll.from) / (roll.until - roll.from))));
                }
            }
            if r.palm.is_some() {
                // Rest the unused fingers in a loose curl between pushes.
                let old = pose.clone();
                let shape = grasp::Shape { curl: [0.7, 0.35, 0.55, 0.7, 0.8], ..Default::default() };
                grasp::close(h, pose, &mut posed, g.side, &shape, 1.0);
                fingers::restore(h, pose, g.side, g.grip, &old);
                pose.place(&h.skeleton, &mut posed);
            }
            // The first grip owns the wrist. Fit each other contact on that
            // wrist, copying only its fingers. A failed reach still leaves
            // the lead closed and reports the name of the missed object.
            for &(k, extra) in &also {
                let mut trial = pose.clone();
                let mut body = posed.clone();
                let together = HandPlan::new(primary, vec![extra])?;
                let fixed = Ask { before: Some(result.as_ref().unwrap_or(previous)), room: None, ..ask };
                if let Err(miss) = hold::hold(h, &mut trial, &mut body, g.side, &together, &fixed)
                    && worst[k].is_none_or(|(_, old)| miss.by > old.by)
                {
                    worst[k] = Some((t, miss));
                }
                fingers::restore(h, pose, g.side, extra.grip, &trial);
                pose.place(&h.skeleton, &mut posed);
            }
            for (k, tip) in s.reaches.iter().enumerate().filter(|(_, a)| presses(a)) {
                let Grip::Tip(finger) = tip.grasp.grip else { continue };
                let start = (tip.grasp.from * s.fps).floor() as usize;
                let end = (tip.grasp.until * s.fps).ceil() as usize;
                if frame < start || frame > end {
                    continue;
                }
                let parked = press::neighbors(s, r, *tip);
                for f in parked.iter() {
                    press::aside(h, pose, &mut posed, g.side, f, finger, &limits);
                }
                let time = t.clamp(tip.grasp.from, tip.grasp.until);
                let mut part = m.sample(s, g.prop, time);
                part.place = pp.place;
                let pp = &part;
                let site = press::contact(pp, it.sheet, *tip);
                if let Err(miss) = tips[k].touch(h, pose, &mut posed, g.side, finger, it.sheet, pp, site, &limits)
                    && worst[k].is_none_or(|(_, old)| miss.by > old.by)
                {
                    worst[k] = Some((time, miss));
                }
            }
            match result {
                Ok(mut held) => {
                    if previous.much == 0.0 && also.is_empty() {
                        if primary.site.round
                            && it.lips_at(g.from).is_some()
                            && let Some((selected, start)) = turn::take(s, m, r, person, &held, &space)?
                        {
                            held = selected;
                            spare[index] = None;
                            curls[index] = 1.;
                            person.take.poses[frame] = start;
                            posed = h.place(&person.take.poses[frame]);
                        } else if let Some((selected, path, start)) = turn::plan(s, m, r, person, &held, &posed, &space)? {
                            held = selected;
                            rolls[index] = Some(path);
                            person.take.poses[frame] = start;
                            posed = h.place(&person.take.poses[frame]);
                        } else if let Some((selected, start)) = turn::ride(s, m, r, person, &held, curls[index])? {
                            held = selected;
                            person.take.poses[frame] = start;
                            posed = h.place(&person.take.poses[frame]);
                        }
                    }
                    planned[index] = held;
                }
                Err(miss) => {
                    if matches!(miss.why, Why::Far | Why::Wrist) {
                        retry = true;
                        let turn = h.turned(&posed, h.arm[g.side].end);
                        let [along, _, palm] = grasp::ways(h, g.side);
                        let direction = (primary.site.place.at - posed.bone(h.arm[g.side].root).at).normalize_or_zero();
                        let at = grasp::palm(h, &posed, g.side).0 + direction * if miss.why == Why::Far { miss.by + 0.025 } else { 0.02 };
                        let goals = &mut feedback[g.who][frame];
                        goals.retain(|a| a.part != Part::Hand(g.side));
                        goals.push(Goal {
                            hand: Some([turn * along, turn * palm]),
                            shape: grasp::Shape { grip: 0.5, ..Default::default() },
                            ..Goal::new(Part::Hand(g.side), at)
                        });
                    }
                    if worst[index].is_none_or(|(_, old): (f32, Missed)| miss.by > old.by) {
                        worst[index] = Some((t, miss));
                    }
                }
            }
            near.push(HandShape::of(h, &posed, g.side));
        }
    }
    for &r in &s.reaches {
        for &tip in s.reaches.iter().filter(|a| press::on(r, **a)) {
            press::boundaries(s, m, tip, &mut people[r.grasp.who]);
        }
        rest::fit(s, m, r, &mut people[r.grasp.who]);
        for &tip in s.reaches.iter().filter(|a| press::on(r, **a)) {
            press::join(s, m, r, tip, &mut people[r.grasp.who]);
        }
    }
    let idle: Vec<_> = s.reaches.iter().filter_map(|&r| rest::idle(s, m, r, &people[r.grasp.who]).map(|pose| (r, pose))).collect();
    let mut routes = vec![];
    for ((r, miss), rides) in s.reaches.iter().zip(worst).zip(riding) {
        let g = r.grasp;
        let person = &mut people[g.who];
        if let Some(slot) = s.items[g.prop].slot
            && matches!(g.grip, Grip::Pinch(..))
            && g.from <= slot.sheath.until
        {
            let i = s.frame(g.from);
            let carrier = slot.sheath.carrier;
            let sheet = s.items[carrier].sheet;
            let mut pp = m.props[i][carrier].clone();
            let axis = pp.part(sheet, slot.part).turn * sheet.at_slot(slot.sheath.slot).out;
            let h = &person.human;
            let hand = HandShape::of(h, &h.place(&person.take.poses[i]), g.side);
            let solid = pp.place.at;
            let mut room = |raise| {
                pp.place.at = solid - axis * raise;
                clear::room(&hand, sheet, &pp, Fingers::default())
            };
            // Measure how much farther the contents must project before the
            // actual fingers clear the lip. Never modify the authored depth.
            if room(0.0) < 0.0 && room(0.12) > 0.0 {
                let (mut lo, mut hi) = (0.0, 0.12);
                for _ in 0..14 {
                    let mid = (lo + hi) * 0.5;
                    if room(mid) < 0.0 { lo = mid } else { hi = mid }
                }
                let side = if g.side == 0 { "left" } else { "right" };
                faults.push(format!(
                    "{} {side} hand at {:.3} s: {} must stand out {:.2} mm farther from {} for the fingers to clear the rim",
                    person.name,
                    g.from,
                    s.items[g.prop].name,
                    hi * 1000.,
                    s.items[carrier].name
                ));
            }
        }
        if let Some((at, miss)) = miss {
            if s.items[g.prop].starts.is_some() && g.grip.holds() && matches!(g.grip, Grip::Palm(_)) && matches!(miss.why, Why::Wrist | Why::Far) {
                // Carry the change of shoulder height through every pickup
                // of this object. Allow time to bend before closing the hand.
                for r in s.reaches.iter().filter(|r| r.grasp.who == g.who && r.grasp.side == g.side && r.grasp.prop == g.prop) {
                    let g = r.grasp;
                    let h = &person.human;
                    let posed = h.place(&person.take.poses[s.frame(g.from)]);
                    let shoulder = posed.bone(h.arm[g.side].root).at;
                    let site = hold_at(s, m, *r, s.frame(g.from)).site;
                    let high = site.place.at.z + 0.08 > shoulder.z;
                    let target = if high { shoulder.z + 0.07 } else { site.place.at.z + 0.378 };
                    if high || target < shoulder.z {
                        for i in s.frame(g.from - r.comes)..=s.frame(g.until + r.goes) {
                            let w = if s.time(i) < g.from {
                                ease((s.time(i) - (g.from - r.comes)) / (r.comes * 0.86).max(0.01))
                            } else if s.time(i) > g.until {
                                ease((g.until + r.goes - s.time(i)) / (r.goes * 0.86).max(0.01))
                            } else {
                                1.
                            };
                            let goals = &mut feedback[g.who][i];
                            goals.retain(|a| a.part != Part::Shoulder(g.side) && a.part != Part::Hand(g.side));
                            goals.push(Goal { carries: true, much: w, against: Some(Vec3::Z), ..Goal::new(Part::Shoulder(g.side), shoulder.with_z(target)) });
                        }
                    }
                }
            }
            let advice = if matches!(miss.why, Why::Wrist) && matches!(g.grip, Grip::Palm(_)) && s.items[g.prop].starts.is_some() {
                if g.grip.holds() {
                    ". Turn the object or point the anchor's out toward the side of the grasping hand"
                } else {
                    ". Move the contact closer to the edge facing the person"
                }
            } else {
                ""
            };
            faults.push(format!("{} on {} at {at:.3} s: {miss}{advice}", person.name, s.items[g.prop].name));
        }
        if s.reaches.iter().any(|&a| press::on(a, *r)) {
            continue;
        }
        for (coming, riding) in [true, false].into_iter().zip(rides) {
            if riding {
                // Only these fingers travel. The arm is already in use.
                let at = if coming { (g.from * s.fps).floor() as usize } else { s.since(g.until) };
                let free = if coming { s.frame((g.from - r.comes).max(0.)) } else { s.frame(g.until + r.goes) };
                let poses = &mut person.take.poses;
                for i in at.min(free) + 1..at.max(free) {
                    let u = ease(i.abs_diff(free) as f32 / at.abs_diff(free) as f32);
                    for f in g.grip.fingers().iter() {
                        for &b in &person.human.fingers[g.side][f.index()] {
                            let end = poses[at].bones()[b as usize];
                            let bone = poses[i].bone(b);
                            *bone = bone.blend(&end, u);
                        }
                    }
                }
                continue;
            }
            if let Some((first, last)) = travel(s, m, *r, person, coming, 0.) {
                routes.push((*r, first, last));
            }
        }
    }
    for (r, first, last) in routes {
        route::plan(s, m, r, people, first, last);
    }
    for (r, pose) in idle {
        rest::relax(s, m, r, people, &pose);
    }
    Ok(retry)
}

fn relax(h: &Human, pose: &mut heaven_anim::Pose, posed: &mut Posed, g: heaven_anim::handling::Grasped, close: f32) {
    if matches!(g.grip, Grip::Pinch(hold::Finger::Thumb, hold::Finger::Index)) {
        let old = pose.clone();
        let shape = grasp::Shape { curl: [0.0, 0.0, 0.49 + close * 0.44, 0.57 + close * 0.43, 0.66 + close * 0.33], ..Default::default() };
        grasp::close(h, pose, posed, g.side, &shape, 1.0);
        fingers::restore(h, pose, g.side, g.grip, &old);
        pose.place(&h.skeleton, posed);
    }
}

fn forearm_space(body: &clear::BodyShape, side: usize) -> f32 {
    let mut gap = f32::INFINITY;
    for (_, lower) in body.pills().iter().filter(|(part, _)| *part == clear::BodyPart::Forearm(side)) {
        for (_, trunk) in body.pills().iter().filter(|(part, _)| *part == clear::BodyPart::Trunk) {
            gap = gap.min(clear::pills(lower, trunk));
        }
    }
    gap
}

fn face(h: &Human, p: &Posed, side: usize, marks: heaven_anim::prop::Marks) -> f32 {
    use clear::{BodyPart, BodyShape, Pill, pills};
    let hand = HandShape::of(h, p, side);
    let [_, e, w] = h.arm[side].joints(p);
    let mut distance = f32::INFINITY;
    let body = BodyShape::of(h, p, marks);
    distance = distance.min(forearm_space(&body, side));
    for (_, head) in body.pills().iter().filter(|(part, _)| *part == BodyPart::Head) {
        distance = distance.min(pills(head, &Pill::new(e, w, 0.029)));
        for pill in hand.palm().iter().chain(hold::Finger::ALL.into_iter().flat_map(|f| hand.finger(f))) {
            distance = distance.min(pills(pill, head));
        }
    }
    distance
}
/// Form a cup on the way in. Open the closed hand just far enough for
/// the object to enter between the two opposing pads.
fn cup(h: &Human, side: usize, closed: &heaven_anim::Pose, wide: &mut heaven_anim::Pose, site: hold::Site, more: f32) {
    use hold::Finger;
    let width = site.wide;
    let end = h.place(closed);
    let forward = h.turned(&end, h.arm[side].end) * grasp::ways(h, side)[0];
    let scale = grasp::size(h, side);
    let goal = width + more + (0.024 * scale + width * 0.2).min(0.039 * scale);
    let pose_at = |amount: f32| {
        let mut pose = closed.clone();
        for f in Finger::ALL {
            for &b in &h.fingers[side][f.index()] {
                *pose.bone(b) = closed.bones()[b as usize].blend(&wide.bones()[b as usize], amount);
            }
        }
        pose
    };

    let mut open = closed.clone();
    for thumb in [true, false] {
        let (mut lo, mut hi) = (0., 0.90);
        for _ in 0..8 {
            let t = (lo + hi) * 0.5;
            let posed = h.place(&pose_at(t));
            let pad = |f| grasp::pad(h, &posed, side, f).at;
            let (f, sign) = if thumb { (Finger::Thumb, -1.) } else { (Finger::Index, 1.) };
            let gap = (pad(f) - site.place.at).dot(forward) * sign;
            if gap < goal * 0.5 { lo = t } else { hi = t }
        }
        let pose = pose_at(hi);
        for f in Finger::ALL.into_iter().filter(|&f| (f == Finger::Thumb) == thumb) {
            fingers::restore(h, &mut open, side, Grip::Tip(f), &pose);
        }
    }
    *wide = open;
}
