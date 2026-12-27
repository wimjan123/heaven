//! A free finger presses a moving part while other fingers hold the body.
use super::fingers::turns;
use super::{Acted, Fingers, Grip, Motion, Reach, Script};
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Place, Pose, Posed,
    anatomy::Limits,
    clear::{self, HandShape},
    grasp,
    hold::{Finger, Missed, Why},
    prop::PropPose,
};
use heaven_asset::Prop;

/// One free finger pushes a part while a palm grip fixes the wrist. For every
/// bend at the middle joint find the last bend that reaches the point. Turning
/// that triangle about its ends changes which side touches and what it clears.
#[derive(Default)]
pub(super) struct Press {
    previous: Option<(Vec3, Vec3, [Quat; 3])>,
}

impl Press {
    pub fn touch(
        &mut self,
        h: &Human,
        pose: &mut Pose,
        posed: &mut Posed,
        side: usize,
        finger: Finger,
        sheet: &Prop,
        pp: &PropPose,
        site: heaven_anim::hold::Site,
        limits: &Limits,
    ) -> Result<(), Missed> {
        let check = |posed: &Posed| {
            let by = grasp::pad(h, posed, side, finger).at.distance(site.place.at);
            if by > 0.002 { Err(Missed { side, why: Why::Fingers, by }) } else { Ok(()) }
        };
        let thumb = finger == Finger::Thumb;
        let [.., a, b, c] = h.fingers[side][finger.index()][..] else { return check(posed) };
        let hand = h.turned(posed, h.arm[side].end);
        let at = hand.conjugate() * (site.place.at - posed.bone(a).at);
        let out = hand.conjugate() * site.out();
        let put = |pose: &mut Pose, posed: &mut Posed, turns: [Quat; 3]| {
            let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |bone| posed.bone(bone).turn);
            for (bone, rotation) in [a, b, c].into_iter().zip(turns) {
                let turn = hand * rotation * h.still.bone(bone).turn;
                pose.bone(bone).turn = (parent.conjugate() * turn).normalize();
                parent = turn;
            }
            pose.place(&h.skeleton, posed);
        };
        if let Some((point, normal, turns)) = self.previous
            && point.distance(at) < 1e-5
            && normal.distance(out) < 1e-4
        {
            put(pose, posed, turns);
            return check(posed);
        }
        let pad = grasp::pad(h, &h.still, side, finger);
        let x = h.still.bone(b).at - h.still.bone(a).at;
        let y = h.still.bone(c).at - h.still.bone(b).at;
        let z = pad.at - h.still.bone(c).at;
        let axis = x.cross(pad.out).normalize_or(Vec3::Z);
        let hinge = |angle| Quat::from_axis_angle(axis, angle);
        let still = HandShape::of(h, &h.still, side);
        let [_, across, palm] = grasp::ways(h, side);
        let along = x.normalize();
        let [cone, aside, middle, last] = turns(h, side, finger, limits);
        let mut best = [Quat::IDENTITY; 3];
        let mut cost = f32::INFINITY;
        // A banked knuckle makes the pad skid sideways on an arc.
        // On the thumb use the cone, on a finger favour its flexion plane.
        let grade = if thumb { 2. } else { 8. };
        for i in 0..=36 {
            let mid = middle[0] + (middle[1] - middle[0]) * i as f32 / 36.0;
            let bent = x + hinge(mid) * y;
            let [mut lo, mut hi] = last;
            for _ in 0..13 {
                let end = (lo + hi) * 0.5;
                if (bent + hinge(mid + end) * z).length() > at.length() {
                    lo = end;
                } else {
                    hi = end;
                }
            }
            let end = mid + (lo + hi) * 0.5;
            let to = bent + hinge(end) * z;
            let gap = (to.length() - at.length()).abs();
            if gap * gap > cost {
                continue;
            }
            let way = at.normalize_or(Vec3::Z);
            let aim = Quat::from_rotation_arc(to.normalize_or(way), way);
            for j in -36..36 {
                let root = Quat::from_axis_angle(way, std::f32::consts::PI * j as f32 / 36.0) * aim;
                let dir = root * along;
                let angle = if thumb { x.angle_between(root * x) } else { dir.dot(palm).atan2(dir.dot(along)) };
                let lean = dir.dot(palm.cross(along)).asin();
                if angle > cone[1] || angle < cone[0] || (!thumb && (lean > aside[1] || lean < aside[0])) {
                    continue;
                }
                let bank = if thumb { 0. } else { (root * across).dot(palm) };
                if bank.abs() > 0.45 {
                    continue;
                }
                let turns = [root, root * hinge(mid), root * hinge(end)];
                let mut value = gap * gap + grade * 1e-6 * (1.0 + (turns[2] * pad.out).dot(out)) + 1e-8 * angle * angle + 1e-4 * bank * bank;
                if let Some((_, _, old)) = self.previous {
                    value += 2e-6 * old[0].angle_between(root).powi(2) + 2e-6 * old[2].angle_between(turns[2]).powi(2);
                }
                if value >= cost {
                    continue;
                }
                put(pose, posed, turns);
                value += grasp::pad(h, posed, side, finger).at.distance_squared(site.place.at);
                let hand = HandShape::of(h, posed, side);
                let mut deep = 0.0f32;
                for (n, (pill, rest)) in hand.finger(finger).iter().zip(still.finger(finger)).enumerate() {
                    for digit in Finger::ALL.into_iter().filter(|d| *d != finger) {
                        for (it, it0) in hand.finger(digit).iter().zip(still.finger(digit)) {
                            deep = deep.max(clear::pills(rest, it0).min(0.0) - clear::pills(pill, it));
                        }
                    }
                    if n != 0 {
                        for (it, it0) in hand.palm().iter().zip(still.palm()).take(4) {
                            deep = deep.max(clear::pills(rest, it0).min(0.0) - clear::pills(pill, it));
                        }
                    }
                    for (solid, id) in sheet.solids() {
                        let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                        deep = deep.max(-clear::between(pill, &solid.hull, &world).meters - 0.00035);
                    }
                }
                value += deep * deep * 5.0;
                if value < cost {
                    cost = value;
                    best = turns;
                }
            }
        }
        if cost.is_finite() {
            put(pose, posed, best);
            self.previous = Some((at, out, best));
        }
        check(posed)
    }
}

pub(super) fn on(r: Reach, tip: Reach) -> bool {
    let (g, a) = (r.grasp, tip.grasp);
    r.parent() == tip.parent()
        && matches!(g.grip, Grip::Palm(_))
        && matches!(a.grip, Grip::Tip(_))
        && g.prop == a.prop
        && g.from <= a.from
        && g.until >= a.until
}

pub(super) fn neighbors(s: &Script, r: Reach, tip: Reach) -> Fingers {
    let mut free = Fingers::default();
    if let Grip::Tip(f) = tip.grasp.grip
        && f != Finger::Thumb
    {
        for n in Finger::ALL {
            if n != Finger::Thumb
                && n.index().abs_diff(f.index()) == 1
                && !s
                    .reaches
                    .iter()
                    .any(|a| a.parent() == r.parent() && a.grasp.from <= tip.grasp.until && a.grasp.until >= tip.grasp.from && a.grasp.grip.fingers().has(n))
            {
                free = free.with(n);
            }
        }
    }
    free
}

pub(super) fn aside(h: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, f: Finger, by: Finger, limits: &Limits) {
    let [.., a, b, c] = h.fingers[side][f.index()][..] else { return };
    let [along, across, palm] = grasp::ways(h, side);
    let turn = h.turned(posed, h.arm[side].end);
    let bounds = turns(h, side, f, limits);
    let spread = if by.index() > f.index() { 0.40_f32.min(bounds[1][1]) } else { (-0.4_f32).max(bounds[1][0]) };
    let base = turn * Quat::from_axis_angle(along.cross(across), spread);
    let flex = along.cross(palm);
    let mut sum = 0.;
    for (bone, bend, [lo, hi]) in [(a, 0.375f32, bounds[0]), (b, 0.475, bounds[2]), (c, 0.30, bounds[3])] {
        sum += bend.clamp(lo, hi);
        let wanted = base * Quat::from_axis_angle(flex, sum) * h.still.bone(bone).turn;
        h.stand(pose, posed, bone, wanted);
        pose.place(&h.skeleton, posed);
    }
}

// A release can fall between body frames. Invert the interpolation so
// that the finger reaches the hinge at the release time itself.
pub(super) fn boundaries(s: &Script, m: &Motion, tip: Reach, person: &mut Acted) {
    let h = &person.human;
    let g = tip.grasp;
    let Grip::Tip(f) = g.grip else { return };
    let side = g.side;
    let first = (g.from * s.fps).floor() as usize;
    let last = ((g.until * s.fps).ceil() as usize).min(s.frames - 1);
    if first == last {
        return;
    }
    let poses = &mut person.take.poses;
    for (meet, next, edge) in [(first, first + 1, g.from), (last, last - 1, g.until)] {
        let fraction = (s.time(meet) - edge).abs() * s.fps;
        if fraction < 1e-4 {
            continue;
        }
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { return };
        let mut pose = poses[meet].clone();
        let goal = h.place(&pose);

        let axis = (h.still.bone(b).at - h.still.bone(a).at).cross(grasp::pad(h, &h.still, side, f).out).normalize_or_zero();
        let mut target = m.sample(s, g.prop, edge);
        target.place = m.props[meet][g.prop].place;
        let goal_at = contact(&target, s.items[g.prop].sheet, tip).place.at;

        let factor = (1. - fraction).recip().min(2.);
        for &bone in &[a, b, c] {
            let from = poses[next].bones()[bone as usize].turn;
            let at = poses[meet].bone(bone).turn;
            poses[meet].bone(bone).turn = from.slerp(at, factor).normalize();
        }
        let sheet = s.items[g.prop].sheet;
        let sweep = [0.25, 0.5, 1.].map(|u| {
            let t = edge + (s.time(meet) - edge) * u;
            let mut pp = m.sample(s, g.prop, t);
            pp.place = m.props[meet][g.prop].place;
            (1. - fraction * (1. - u), pp)
        });
        let mut end = goal.clone();
        let mut sample = goal.clone();
        let mut cost = |boundary: &mut Pose| {
            boundary.place(&h.skeleton, &mut end);
            let Some(d) = heaven_anim::anatomy::finger(h, &end, side, f) else {
                return f32::INFINITY;
            };
            let excess = person.limits.beyond_finger(f, &d).0;
            let mut bend = 0.;
            for &bone in &[a, b, c] {
                let free = boundary.bone(bone).turn;
                pose.bone(bone).turn = poses[next].bones()[bone as usize].turn.slerp(free, 1. - fraction);
                bend += free.angle_between(poses[next].bones()[bone as usize].turn).powi(2);
            }
            pose.place(&h.skeleton, &mut sample);
            let pad = grasp::pad(h, &sample, side, f);
            let residual = pad.at - goal_at;
            let mut deep = 0.0_f32;
            for (ratio, pp) in &sweep {
                for &bone in &[a, b, c] {
                    pose.bone(bone).turn = poses[next].bones()[bone as usize].turn.slerp(boundary.bone(bone).turn, *ratio);
                }
                pose.place(&h.skeleton, &mut sample);
                let hand = HandShape::of(h, &sample, side);
                for (solid, id) in sheet.solids() {
                    let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                    for part in hand.finger(f) {
                        deep = deep.max(-clear::between(part, &solid.hull, &world).meters - 0.0007);
                    }
                }
            }
            residual.length_squared() + excess.powi(2) * 1e-5 + bend * 1e-8 + deep.powi(2) * 2.
        };
        let mut trial = poses[meet].clone();
        let mut min = cost(&mut trial);
        let finger = (h.still.bone(b).at - h.still.bone(a).at).normalize();
        for pass in 0..10 {
            let step = 0.1 * 0.5f32.powi(pass);
            for _ in 0..3 {
                for (bone, around) in [(a, axis), (a, finger.cross(axis)), (a, finger), (b, axis), (c, axis)] {
                    let local = h.still.bone(bone).turn.conjugate() * around;
                    let mut current = trial.bone(bone).turn;
                    for sign in [1., -1.] {
                        trial.bone(bone).turn = (current * Quat::from_scaled_axis(local * step * sign)).normalize();
                        let score = cost(&mut trial);
                        if score < min {
                            min = score;
                            current = trial.bone(bone).turn;
                        }
                    }
                    trial.bone(bone).turn = current;
                }
            }
        }
        poses[meet] = trial;
    }
}

pub(super) fn join(s: &Script, m: &Motion, r: Reach, tip: Reach, person: &mut Acted) {
    let h = &person.human;
    let g = tip.grasp;
    let Grip::Tip(f) = g.grip else { return };
    let side = g.side;
    let start = (g.from * s.fps).floor() as usize;
    let end = ((g.until * s.fps).ceil() as usize).min(s.frames - 1);
    let poses = &mut person.take.poses;
    // The relaxed finger of a wide grip may point into the body of the thing.
    // In that case wait just above the press, on the safe side of its surface.
    let same = |other: &&Reach| on(r, **other) && other.grasp.grip.fingers().has(f);
    let mut before = r.grasp.from;
    let mut after = r.grasp.until;
    for other in s.reaches.iter().filter(same) {
        if other.grasp.until <= g.from {
            before = before.max((other.grasp.until + g.from) * 0.5);
        }
        if other.grasp.from >= g.until {
            after = after.min((other.grasp.from + g.until) * 0.5);
        }
    }
    let sheet = s.items[g.prop].sheet;
    for (meet, limit, bound) in
        [(start, s.frame((g.from - tip.comes).max(before)), s.frame(before)), (end, s.frame((g.until + tip.goes).min(after)), s.frame(after))]
    {
        if meet == bound {
            continue;
        }
        let contact = poses[meet].clone();
        let mut idle = poses[bound].clone();
        let mut posed = h.place(&idle);
        let hand = HandShape::of(h, &posed, side);
        let obstacle = &m.props[bound][g.prop];
        let obstructed = sheet.solids().iter().any(|(solid, id)| {
            let world = Place::new(solid.at, solid.turn).within(&obstacle.part(sheet, *id));
            hand.finger(f).iter().any(|p| clear::between(p, &solid.hull, &world).meters < 0.)
        });
        if obstructed {
            let pp = &m.props[meet][g.prop];
            let mut site = pp.site(sheet, g.anchor);
            site.place = site.place.against(&pp.place).within(&obstacle.place);
            site.place.at += site.out() * (0.012 * grasp::size(h, side));
            let _ = Press::default().touch(h, &mut idle, &mut posed, side, f, sheet, obstacle, site, &person.limits);
        }
        let digits = neighbors(s, r, tip).with(f);
        for (i, pose) in poses.iter_mut().enumerate().take(meet.max(bound) + 1).skip(meet.min(bound)) {
            if i == meet {
                continue;
            }
            let u = 1. - (i.abs_diff(meet) as f32 / meet.abs_diff(limit).max(1) as f32).min(1.);
            // A thumb opens sooner to decompress its larger pad. Lead the
            // approaching fingertip over the edge with a shallow arc.
            let amount = if f == Finger::Thumb { u * u * u } else { u * u * (2. - u) };
            for digit in digits.iter() {
                for &b in &h.fingers[side][digit.index()] {
                    let bone = pose.bone(b);
                    let free = if digit == f && obstructed { idle.bones()[b as usize].turn } else { bone.turn };
                    bone.turn = free.slerp(contact.bones()[b as usize].turn, amount);
                }
            }
            if u > 0.
                && let [.., knuckle, _, _] = h.fingers[side][f.index()][..]
            {
                pose.place(&h.skeleton, &mut posed);
                let normal = m.props[i][g.prop].site(sheet, g.anchor).out();
                let base = *posed.bone(knuckle);
                let arm = grasp::pad(h, &posed, side, f).at - base.at;
                let axis = arm.cross(normal).normalize_or_zero();
                let bow = 0.14 * 4. * u * (1. - u).powf(0.75);
                let mut angle = bow;
                for _ in 0..10 {
                    h.stand(pose, &posed, knuckle, Quat::from_scaled_axis(axis * angle) * base.turn);
                    pose.place(&h.skeleton, &mut posed);
                    let Some(d) = heaven_anim::anatomy::finger(h, &posed, side, f) else {
                        break;
                    };
                    let excess = person.limits.beyond_finger(f, &d).0;
                    if excess <= 0.0 {
                        break;
                    }
                    angle = (angle - excess.to_radians()).max(0.0);
                }
                // A straight blend between feasible bends need not stay in
                // the allowable spread of a knuckle. Keep it in its own plane.
                if f != Finger::Thumb
                    && let Some(d) = heaven_anim::anatomy::finger(h, &posed, side, f)
                    && person.limits.beyond_finger(f, &d).0 > 0.
                {
                    let [bend, lean, ..] = person.limits.of(f);
                    let x = d.bends.clamp(bend[0], bend[1]).to_radians();
                    let y = d.leans.clamp(lean[0], lean[1]).to_radians();
                    let [along, _, palm] = grasp::ways(h, side);
                    let [.., _, second, _] = h.fingers[side][f.index()][..] else { continue };
                    let axis = h.still.bone(second).at - h.still.bone(knuckle).at;
                    let ahead = (axis - palm * axis.dot(palm)).normalize_or(along);
                    let target = h.turned(&posed, h.arm[side].end) * ((ahead * x.cos() + palm * x.sin()) * y.cos() + palm.cross(ahead) * y.sin());
                    let from = h.turned(&posed, knuckle) * axis.normalize();
                    h.stand(pose, &posed, knuckle, Quat::from_rotation_arc(from, target) * posed.bone(knuckle).turn);
                }
            }
        }
    }
}

pub(super) fn contact(pp: &PropPose, sheet: &Prop, tip: Reach) -> heaven_anim::hold::Site {
    let mut site = pp.site(sheet, tip.grasp.anchor);
    site.place.at += site.out() * 0.0003;
    site
}
