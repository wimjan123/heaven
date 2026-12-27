//! Where the other fingers lie during a grip, and between presses.
use super::{
    Acted, Motion, Reach, Script, ease,
    fingers::{self, Digit},
    press,
    route::Around,
};
use glam::{Quat, Vec3};
use heaven_anim::{
    Place, Pose, anatomy,
    clear::{self, HandShape, Pill},
    grasp,
    hold::{Finger, Grip},
};
use heaven_asset::prop::Hull;

pub(super) fn fit(s: &Script, m: &Motion, r: Reach, person: &mut Acted) {
    let g = r.grasp;
    let Grip::Palm(fixed) = g.grip else { return };
    let tips: Vec<_> = s.reaches.iter().copied().filter(|&t| press::on(r, t)).collect();
    if tips.is_empty() {
        return;
    }
    let ready = parked(s, m, r, person, &tips);
    let first = (g.from * s.fps).floor() as usize;
    for (i, pose) in person.take.poses.iter_mut().enumerate().take(s.since(g.until) + 1).skip(first) {
        for f in Finger::ALL {
            if !fixed.has(f) && !tips.iter().any(|t| active(s, t, i) && t.grasp.grip.fingers().has(f)) {
                fingers::restore(&person.human, pose, g.side, Grip::Tip(f), &ready);
            }
        }
    }
}

fn active(s: &Script, tip: &Reach, i: usize) -> bool {
    (tip.grasp.from * s.fps).floor() as usize <= i && i <= (tip.grasp.until * s.fps).ceil() as usize
}

// With presses, keep a ready pose clear of the entire sweep. Otherwise settle
// against the body of the object, without reaching towards a future job.
fn parked(s: &Script, m: &Motion, r: Reach, person: &Acted, tips: &[Reach]) -> Pose {
    let g = r.grasp;
    let fixed = g.grip.fingers();
    let h = &person.human;
    let side = g.side;
    let poses = &person.take.poses;
    let first = (g.from * s.fps).floor() as usize;
    let last = if tips.is_empty() { first } else { s.since(g.until) };
    let rest = HandShape::of(h, &h.still, side);
    let sheet = s.items[g.prop].sheet;
    let arm = h.arm[side].end;
    let mut idle = h.skeleton.rest();
    let mut blocked = Vec::new();
    let mut swept = Vec::new();
    let mut goals: [Vec<Vec3>; 5] = Default::default();
    // Express the whole sweep in the frame of the unloaded hand. Moving
    // the arm cannot disturb a resting finger. Record each new press and
    // any appreciable change in the orientation of a part.
    let mut sample = None;
    for i in first..=last {
        let pp = &m.props[i][g.prop];
        if sample.is_some_and(|j: usize| {
            let old = &m.props[j][g.prop];
            old.joints.iter().zip(&pp.joints).all(|(a, b)| (a - b).abs() < 0.04) && tips.iter().all(|t| !active(s, t, i) || active(s, t, j))
        }) && i != last
        {
            continue;
        }
        let posed = h.place(&poses[i]);
        let turn = h.turned(&posed, arm);
        let wrist = Place::new(posed.bone(arm).at - turn * h.still.bone(arm).at, turn);
        for (solid, id) in sheet.solids() {
            if i != first && id.is_none() {
                continue;
            }
            let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
            swept.push((&solid.hull, world.against(&wrist), id.is_none()));
        }
        let ticks = s.items[g.prop].ticks;
        if i > first && ticks > 1 {
            for j in 1..ticks {
                let mut part = pp.clone();
                part.joints = s.items[g.prop].joints[i * ticks - j].clone();
                for (solid, id) in sheet.solids() {
                    if id.is_none() {
                        continue;
                    }
                    let world = Place::new(solid.at, solid.turn).within(&part.part(sheet, *id));
                    swept.push((&solid.hull, world.against(&wrist), false));
                }
            }
        }
        let shape = HandShape::of(h, &posed, side);
        for f in Finger::ALL {
            if fixed.has(f) && i == first || tips.iter().any(|t| active(s, t, i) && t.grasp.grip.fingers().has(f)) {
                let at = |point| turn.conjugate() * (point - wrist.at);
                for (p, q) in shape.finger(f).iter().zip(rest.finger(f)) {
                    blocked.push((f, Pill::new(at(p.from), at(p.to), p.radius), *q));
                }
            }
        }
        for tip in tips {
            if i == (tip.grasp.from * s.fps).floor() as usize
                && let Grip::Tip(f) = tip.grasp.grip
            {
                let site = pp.site(sheet, tip.grasp.anchor);
                goals[f.index()].push(turn.conjugate() * (site.place.at - wrist.at));
            }
        }
        sample = Some(i);
    }
    // Settle each unused finger beside the grip. The fingers already
    // settled, and the paths of all pressing fingers, must remain clear.
    for f in [Finger::Middle, Finger::Index, Finger::Ring, Finger::Little, Finger::Thumb] {
        if fixed.has(f) {
            continue;
        }
        let Some(d) = Digit::new(h, side, f, &person.limits, &rest) else { continue };
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { continue };
        let mut neighbors = Vec::new();
        for (p, q) in rest.palm().iter().take(4).map(|p| (*p, *p)).chain(blocked.iter().filter(|(other, ..)| *other != f).map(|(_, p, q)| (*p, *q))) {
            let mut slack: [f32; 3] = std::array::from_fn(|i| (-clear::pills(&rest.finger(f)[i], &q)).max(0.));
            if neighbors.len() < rest.palm().len().min(4) {
                slack[0] = f32::INFINITY;
            }
            neighbors.push((p, slack));
        }
        let best = park(&d, f, &neighbors, &swept, &goals[f.index()]);
        let bent = d.bend(best);
        let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |bone| h.still.bone(bone).turn);
        for (bone, rotation) in [a, b, c].into_iter().zip(bent.turns) {
            let world = rotation * h.still.bone(bone).turn;
            idle.bone(bone).turn = (parent.conjugate() * world).normalize();
            parent = world;
        }
        blocked.extend(bent.bones.into_iter().zip(rest.finger(f)).map(|(p, q)| (f, p, *q)));
    }
    idle
}

// Read the closed grip before route planning opens the fingers in the
// last picture before contact, which may straddle the start of the grip.
pub(super) fn idle(s: &Script, m: &Motion, r: Reach, person: &Acted) -> Option<Pose> {
    let g = r.grasp;
    if !g.grip.holds() || g.grip.fingers() == super::Fingers::ALL {
        return None;
    }
    if matches!(g.grip, Grip::Palm(_)) {
        return Some(parked(s, m, r, person, &[]));
    }
    let h = &person.human;
    let mut pose = h.skeleton.rest();
    let mut posed = h.place(&pose);
    let shape = grasp::Shape { curl: [0.65, 0.63, 0.76, 0.88, 1.], ..Default::default() };
    grasp::close(h, &mut pose, &mut posed, g.side, &shape, 1.);
    Some(pose)
}

// Work on the finished reaches so both hands and every other person are in
// place. A rejected bend leaves the original clearance pose intact.
pub(super) fn relax(s: &Script, m: &Motion, r: Reach, people: &mut [Acted], idle: &Pose) {
    let g = r.grasp;
    let side = g.side;
    let pinch = matches!(g.grip, Grip::Pinch(..));
    let h = &people[g.who].human;
    let still = HandShape::of(h, &h.still, side);
    let start = (g.from - r.comes.min(0.3)).max(0.);
    // A falling prop is simulated only after the hands are solved. Open
    // the spare fingers before release and leave the withdrawal alone.
    let dropping = s.items[g.prop].drops.is_some_and(|(at, _)| at == g.until);
    let end = if dropping { g.until } else { (g.until + r.goes.min(0.3)).min(s.seconds) };
    let frames = s.frame(start)..=s.frame(end);
    let around: Vec<_> = frames.clone().map(|i| Around::for_fingers(s, m, r, people, i)).collect();
    let person = &mut people[g.who];
    let h = &person.human;
    let poses = &mut person.take.poses;
    for f in Finger::ALL {
        if g.grip.fingers().has(f) {
            continue;
        }
        let jobs: Vec<_> = s.reaches.iter().filter(|a| a.parent() == r.parent() && a.grasp.grip.fingers().has(f)).collect();
        // fit already parked these fingers clear of the entire sweep.
        if !pinch && jobs.is_empty() && s.reaches.iter().any(|a| press::on(r, *a)) {
            continue;
        }
        let amount = |i| {
            let t = s.time(i);
            let mut weight: f32 = 1.;
            if g.from > 0. {
                weight = weight.min(ease((t - start) / 0.3));
            }
            if g.until < s.seconds {
                weight = weight.min(ease((end - t) / 0.3));
            }
            // Leave room for the contact arc on both sides. A pause of
            // 0.6 s gives a half curl, a longer one the full rest pose.
            for a in &jobs {
                let distance = (a.grasp.from - t).max(t - a.grasp.until);
                weight = weight.min(ease((distance - 0.14) / 0.32));
            }
            weight
        };
        let bend = |pose: &mut Pose, weight: f32, i: usize| {
            for &b in &h.fingers[side][f.index()] {
                let joint = pose.bone(b);
                joint.turn = joint.turn.slerp(idle.bones()[b as usize].turn, weight);
            }
            // Lift the thumb over the corner on the way from the side to the top.
            if f == Finger::Thumb
                && !pinch
                && weight < 1.
                && let [.., base, _, _] = h.fingers[side][f.index()][..]
            {
                let placed = h.place(pose);
                let pad = grasp::pad(h, &placed, side, f).at;
                let arm = pad - placed.bone(base).at;
                let out = pad - m.props[i][g.prop].site(s.items[g.prop].sheet, g.anchor).place.at;
                let axis = arm.cross(out).normalize_or_zero();
                let bow = Quat::from_scaled_axis(axis * (0.18 * 4. * weight * (1. - weight)));
                h.stand(pose, &placed, base, bow * placed.bone(base).turn);
            }
        };
        let mut weights: Vec<f32> = frames.clone().map(amount).collect();
        // Ease out ahead of an obstacle and back afterwards. Recheck the
        // resulting motion, because an intermediate bend can hit an edge too.
        for _ in 0..4 {
            let mut clear = true;
            for (j, (i, world)) in frames.clone().zip(&around).enumerate() {
                let fits = |weight| {
                    let mut pose = poses[i].clone();
                    bend(&mut pose, weight, i);
                    let posed = h.place(&pose);
                    let hand = HandShape::of(h, &posed, side);
                    anatomy::finger(h, &posed, side, f).is_some_and(|d| person.limits.beyond_finger(f, &d).0 < 0.01)
                        && clear::crossed(&hand, &still).is_none_or(|(depth, ..)| depth < 0.00001)
                        && world.clear(hand.finger(f))
                };
                if weights[j] == 0. || fits(weights[j]) {
                    continue;
                }
                clear = false;
                let cap = [0.8, 0.6, 0.4, 0.2].into_iter().find(|&w| w < weights[j] && fits(w)).unwrap_or(0.);
                let span = (s.fps * 0.3).ceil() as usize;
                for (k, w) in weights.iter_mut().enumerate().take(j + span + 1).skip(j.saturating_sub(span)) {
                    *w = w.min(cap + (1. - cap) * ease(j.abs_diff(k) as f32 / span as f32));
                }
            }
            if clear {
                for (i, weight) in frames.clone().zip(&weights) {
                    if *weight > 0. {
                        bend(&mut poses[i], *weight, i);
                    }
                }
                break;
            }
        }
    }
}

// Prefer a loose curl beside the case and close to the next press. The
// cone of the thumb gives it two more angles to choose than a simple hinge.
fn park(d: &Digit, f: Finger, neighbors: &[(Pill, [f32; 3])], swept: &[(&Hull, Place, bool)], goals: &[Vec3]) -> [f32; 5] {
    let thumb = f == Finger::Thumb;
    let score = |q: [f32; 5], limit: f32| {
        let bent = d.bend(q);
        let mut cost = if thumb {
            ((q[0] - 0.45) / 0.28).powi(2) + ((q[1] - 0.48) / 0.19).powi(2) + ((q[2] - 0.43) / 0.19).powi(2) + 0.4 * q[4].powi(2)
        } else {
            ((q[0] - 0.94) / 0.5).powi(2) + ((q[1] - 1.) / 0.55).powi(2) + ((q[2] - q[1] * 0.64) / 0.27).powi(2) + (q[3] / 0.36).powi(2)
        };
        for goal in goals {
            cost += bent.at.distance_squared(*goal) / 0.018_f32.powi(2);
        }
        if cost >= limit {
            return cost;
        }
        let mut hit = 0.0f32;
        let mut nearest = f32::INFINITY;
        for (i, bone) in bent.bones.iter().enumerate() {
            for (p, slack) in neighbors {
                hit = hit.max(-clear::pills(bone, p) - slack[i]);
            }
            if cost + (hit / 0.00005).powi(2) >= limit {
                return f32::INFINITY;
            }
            for (hull, place, stationary) in swept {
                let gap = clear::between(bone, hull, place).meters;
                hit = hit.max(0.0006 - gap);
                if i == 2 && *stationary {
                    nearest = nearest.min(gap);
                }
                if cost + (hit / 0.00005).powi(2) >= limit {
                    return f32::INFINITY;
                }
            }
        }
        if nearest.is_finite() {
            cost += (nearest / if thumb && !goals.is_empty() { 0.018 } else { 0.005 }).powi(2);
        }
        cost + (hit / 0.00005).powi(2)
    };
    let mut min = f32::INFINITY;
    let mut best = [0.; 5];
    let mut test = |mut q: [f32; 5], best: &mut [f32; 5]| {
        for (x, [lo, hi]) in q.iter_mut().zip(d.bounds) {
            *x = x.clamp(lo, hi);
        }
        let cost = score(q, min);
        if cost < min {
            min = cost;
            *best = q;
        }
    };
    if thumb {
        for side in -6..=6 {
            for twist in -5..=5 {
                for base in [0.35, 0.55, 0.8] {
                    test([base, 0.48, 0.43, side as f32 * 0.52, twist as f32 * 0.56], &mut best);
                }
            }
        }
    } else {
        for i in 1..=7 {
            for j in 1..=7 {
                for aside in [-0.32, -0.16, 0., 0.16, 0.32] {
                    let mid = j as f32 * 0.24;
                    test([i as f32 * 0.22, mid, mid * 0.64, aside, 0.], &mut best);
                }
            }
        }
    }
    // Refine from the best clear bend, keeping every joint inside its range.
    for k in 0..8 {
        let step = 0.16 * 0.5_f32.powi(k);
        for _ in 0..2 {
            for j in 0..5 {
                for sign in [1., -1.] {
                    let mut q = best;
                    q[j] += sign * step;
                    test(q, &mut best);
                }
            }
        }
    }
    best
}
