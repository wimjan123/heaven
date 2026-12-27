//! Let an author suggest how an object lies in a hand that has to work a part.
use super::super::Palm;
use super::{Faces, Motion};
use super::{
    Grip, Reach, Script,
    press::{Press, aside, contact, neighbors, on},
};
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Place, Pose, Posed,
    anatomy::{self, Limits},
    clear::{self, HandShape},
    grasp,
    handling::pad_gap,
    hold::{Finger, Missed, Why},
    prop::PropPose,
};
use heaven_anim::{LEFT, hold::Hold};
use heaven_asset::Prop;
/// Cant the hand around the fixed body, then seat the softest part of the palm
/// on the surface. Moving parts do not shift the grip as they open or shut.
fn set_palm(h: &Human, side: usize, sheet: &Prop, pp: &PropPose, hold: &mut Hold, hint: Palm) {
    let site = hold.site;
    let up = site.along() * if hold.flips { -1.0 } else { 1.0 };
    let out = site.out();
    let across = up.cross(-out) * if side == LEFT { 1.0 } else { -1.0 };
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = -min;
    for (solid, id) in sheet.solids() {
        let half = solid.hull.half();
        if id.is_some() {
            continue;
        }
        let shape = Place::new(solid.at, solid.turn).within(&pp.place);
        let d = shape.at - site.place.at;
        let at = Vec3::new(d.dot(across), d.dot(up), d.dot(out));
        let bound = |axis: Vec3| half.dot((shape.turn.conjugate() * axis).abs());
        let size = Vec3::new(bound(across), bound(up), bound(out));
        min = min.min(at - size);
        max = max.max(at + size);
    }
    let half = (max - min) * 0.5;
    if !half.is_finite() {
        return;
    }
    let mid = (min + max) * 0.5;
    let centre = site.place.at + across * mid.x + up * mid.y + out * mid.z;
    let [bank, roll, yaw] = hint.turn.to_array().map(f32::to_radians);
    let scale = grasp::size(h, side);
    let sign = if side == LEFT { -1. } else { 1. };
    let orient = Quat::from_axis_angle(up, -sign * yaw) * Quat::from_axis_angle(across * sign, bank);
    let tilt = orient * Quat::from_axis_angle(-out, roll * sign);
    let hand_axis = tilt * (-out);
    let hand = tilt * grasp::turned(h, side, across, -out);
    let radius = half.dot(Vec3::new(hand_axis.dot(across).abs(), hand_axis.dot(up).abs(), hand_axis.dot(out).abs()));
    let mut at = centre + orient * (hint.at.x * across + out * (radius - 0.003 * scale) + up * hint.at.y);
    let middle = grasp::middle(h, side) + h.still.bone(h.arm[side].end).at;
    let still = HandShape::of(h, &h.still, side);
    let gap = |at: Vec3| {
        let mut d = f32::INFINITY;
        for pill in still.palm() {
            let p = clear::Pill::new(at + hand * (pill.from - middle), at + hand * (pill.to - middle), pill.radius);
            for (solid, id) in sheet.solids() {
                if id.is_none() {
                    let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                    d = d.min(clear::between(&p, &solid.hull, &world).meters);
                }
            }
        }
        d
    };
    for _ in 0..3 {
        at += hand_axis * gap(at).clamp(-0.02 * scale, 0.01 * scale);
    }
    hold.site.place.at = at;
    hold.site.place.turn = tilt * hold.site.place.turn;
}

/// Let the last joint move independently once the finger has curled around
/// the edge. A coupled curl can leave the pad hovering above the far side.
fn settle(h: &Human, pose: &mut Pose, posed: &mut Posed, r: Reach, sheet: &Prop, pp: &PropPose, limits: &Limits) {
    let g = r.grasp;
    let side = g.side;
    let [along, _, palm] = grasp::ways(h, side);
    let still = HandShape::of(h, &h.still, side);
    let flex = along.cross(palm);
    for f in g.grip.fingers().iter() {
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { continue };
        let flex = if f == Finger::Thumb {
            let first = h.still.bone(b).at - h.still.bone(a).at;
            first.cross(grasp::pad(h, &h.still, side, f).out).normalize_or(flex)
        } else {
            flex
        };
        let cost = |posed: &Posed| {
            let Some(d) = anatomy::finger(h, posed, side, f) else { return f32::INFINITY };
            let angles = [d.bends, d.leans, d.middle, d.last];
            if angles.into_iter().zip(limits.of(f)).any(|(v, [lo, hi])| v < lo - 0.01 || v > hi + 0.01) {
                return f32::INFINITY;
            }
            let hand = HandShape::of(h, posed, side);
            let mut hit = 0.0f32;
            for (i, (pill, rest)) in hand.finger(f).iter().zip(still.finger(f)).enumerate() {
                if i > 0 {
                    for (it, it0) in hand.palm().iter().zip(still.palm()).take(4) {
                        hit = hit.max(clear::pills(rest, it0).min(0.) - clear::pills(pill, it));
                    }
                }
                for other in g.grip.fingers().iter().filter(|a| *a != f) {
                    for (it, it0) in hand.finger(other).iter().zip(still.finger(other)) {
                        hit = hit.max(clear::pills(rest, it0).min(0.) - clear::pills(pill, it));
                    }
                }
                for (solid, id) in sheet.solids() {
                    let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                    hit = hit.max(-clear::between(pill, &solid.hull, &world).meters - 0.0021);
                }
            }
            let gap = pad_gap(&grasp::pad(h, posed, side, f), sheet, pp, g.anchor);
            hit.powi(2) * 24. + gap.powi(2)
        };
        let mut best = cost(posed);
        for pass in [0, 0, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 6] {
            let step = 0.05 * 0.5_f32.powi(pass);
            for (bone, around) in [(c, flex), (b, flex), (a, flex), (a, palm), (a, along)] {
                let mut turn = pose.bone(bone).turn;
                let axis = h.still.bone(bone).turn.conjugate() * around;
                for delta in [step, -step] {
                    pose.bone(bone).turn = (turn * Quat::from_axis_angle(axis, delta)).normalize();
                    pose.place(&h.skeleton, posed);
                    let score = cost(posed);
                    if score < best {
                        best = score;
                        turn = pose.bone(bone).turn;
                    }
                }
                pose.bone(bone).turn = turn;
            }
        }
        pose.place(&h.skeleton, posed);
    }
}

pub(super) struct Fit {
    pub place: Place,
    pub pose: Option<Pose>,
    pub miss: Option<Missed>,
    gap: f32,
}

/// A palm hint is a starting point. Try it first, then small shifts and turns,
/// always judging the same grip against the whole sequence of moving parts.
pub(super) fn fit(s: &Script, m: &Motion, r: Reach, h: &Human, base: &Pose, pp: &PropPose, primary: Hold, hint: Palm, limits: &Limits) -> Fit {
    let g = r.grasp;
    let sheet = s.items[g.prop].sheet;
    let side = g.side;
    let size = grasp::size(h, side);
    let mut bounds = primary;
    let faces = Faces::of(sheet, pp, &mut bounds, side);
    let grade = |trial: Palm| {
        let mut hold = primary;
        set_palm(h, side, sheet, pp, &mut hold, trial);
        let local = hold.site.place.against(&pp.place);
        let failed = |miss| (f32::INFINITY, Fit { place: local, pose: None, miss: Some(miss), gap: f32::INFINITY });
        let Ok(plan) = super::HandPlan::new(hold, vec![]) else { return failed(Missed { side, why: Why::Fingers, by: hold.site.wide }) };
        let mut pose = base.clone();
        let mut posed = h.place(&pose);
        let ask = super::Ask { limits: *limits, elbow: super::pole(r, s, h, &posed), ..Default::default() };
        if let Err(miss) = super::hold::hold(h, &mut pose, &mut posed, side, &plan, &ask) {
            return failed(miss);
        }
        if let Some(ref face) = faces {
            face.wrap(h, &mut pose, &mut posed, side, sheet, pp, g.grip, limits);
            settle(h, &mut pose, &mut posed, r, sheet, pp, limits);
        }
        let mut worst = 0.0f32;
        let rest = HandShape::of(h, &h.still, side);
        for f in g.grip.fingers().iter() {
            worst = worst.max(pad_gap(&grasp::pad(h, &posed, side, f), sheet, pp, g.anchor).abs());
        }
        let grip_gap = worst;
        let miss = (worst > 0.002).then_some(Missed { side, why: Why::Fingers, by: worst });
        // Bring each part back to the current wrist. The root and fingers of the
        // grip stay put, even if the body as a whole is travelling through space.
        for &tip in s.reaches.iter().filter(|a| on(r, **a)) {
            let Grip::Tip(f) = tip.grasp.grip else { continue };
            let mut finger = Press::default();
            let mut working = pose.clone();
            working.place(&h.skeleton, &mut posed);
            for n in neighbors(s, r, tip).iter() {
                aside(h, &mut working, &mut posed, side, n, f, limits);
            }
            for i in 0..=4 {
                let t = tip.grasp.from + (tip.grasp.until - tip.grasp.from) * i as f32 / 4.;
                let mut at = m.sample(s, g.prop, t);
                at.place = pp.place;
                let site = contact(&at, sheet, tip);
                if let Err(miss) = finger.touch(h, &mut working, &mut posed, side, f, sheet, &at, site, limits) {
                    worst = worst.max(3. * miss.by);
                }
                let pad = grasp::pad(h, &posed, side, f);
                worst = worst.max(3. * pad.at.distance(site.place.at));
                let gap = pad_gap(&pad, sheet, &at, tip.grasp.anchor);
                worst = worst.max(2.5 * (pad.at + pad.out * gap - at.site(sheet, tip.grasp.anchor).place.at).length());
                let hand = HandShape::of(h, &posed, side);
                for other in g.grip.fingers().iter() {
                    for (a, b) in hand.finger(f).iter().zip(rest.finger(f)) {
                        for (c, d) in hand.finger(other).iter().zip(rest.finger(other)) {
                            worst = worst.max((clear::pills(b, d).min(0.) - clear::pills(a, c)) * 5.);
                        }
                    }
                }
                for (solid, id) in sheet.solids() {
                    let world = Place::new(solid.at, solid.turn).within(&at.part(sheet, *id));
                    for digit in g.grip.fingers().with(f).iter() {
                        for pill in hand.finger(digit) {
                            worst = worst.max(-clear::between(pill, &solid.hull, &world).meters - 0.00055 * size);
                        }
                    }
                }
            }
        }
        (worst, Fit { place: local, pose: faces.map(|_| pose), miss, gap: grip_gap })
    };
    let mut best = grade(hint);
    let mut chosen = hint;
    // If the wrap itself is short, roll the palm across the face. A shift
    // alone lifts the heel, a turn alone can lift the pad on the far edge.
    if best.0 > 0.0019 && best.1.gap > 0.0015 {
        for sign in [-1., 1.] {
            let mut trial = hint;
            trial.at.x += sign * 0.002;
            trial.turn.z += sign * 6.;
            let score = grade(trial);
            if score.0 + 1e-5 < best.0 {
                best = score;
                chosen = trial;
            }
        }
    }
    for step in [2., 1., 0.5] {
        if best.0 <= 0.0019 {
            break;
        }
        let seed = chosen;
        for axis in 0..5 {
            for sign in [1., -1.] {
                let mut trial = seed;
                if axis < 2 {
                    trial.at[axis] += step * sign * size * 0.002;
                } else {
                    trial.turn[axis - 2] += step * sign * 2.;
                }
                let score = grade(trial);
                if score.0 + 1e-5 < best.0 {
                    best = score;
                    chosen = trial;
                }
            }
        }
    }
    best.1
}
/// A flat palm pushes normally. Choose one turn on the face for the whole
/// push, including when a door turns under it. A small bend at the knuckles
/// lets the wrist come in below the edge of a board.
pub(super) struct Flat {
    pub at: Place,
    pub cost: f32,
    pub pose: Pose,
    skin: Vec<clear::Pill>,
}

pub(super) fn flat(s: &Script, m: &Motion, r: Reach, person: &super::Acted, others: &[Option<Flat>]) -> anyhow::Result<Option<Flat>> {
    let g = r.grasp;
    if g.grip != Grip::Palm(Default::default()) || r.palm.is_some() || r.flips {
        return Ok(None);
    }
    let h = &person.human;
    let first = (g.from * s.fps).floor() as usize;
    let last = s.since(g.until);
    let primary = super::hold_at(s, m, r, first);
    let sheet = s.items[g.prop].sheet;
    let initial = &m.props[first][g.prop];
    let [along, across, palm] = grasp::ways(h, g.side);
    let middle = grasp::palm(h, &h.still, g.side).0;
    let sign = if g.side == LEFT { 1. } else { -1. };
    let mut best = None;
    let mut budget = f32::INFINITY;
    let mut selected = 0.;
    let mut tilt = 0.;
    let mut test = |angle: f32, pitch: f32, budget: &mut f32, selected: &mut f32, tilt: &mut f32| -> anyhow::Result<()> {
        let mut pose = h.skeleton.rest();
        lift(h, &mut pose, g.side, pitch);

        for f in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little] {
            if let [.., knuckle, _, _] = h.fingers[g.side][f.index()][..] {
                let base = h.still.bone(knuckle);
                let unbend = Quat::from_axis_angle(along.cross(palm).normalize(), -pitch);
                h.stand(&mut pose, &h.still, knuckle, unbend * base.turn);
            }
        }
        let hand = HandShape::of(h, &h.place(&pose), g.side);
        let turn = Quat::from_rotation_z(angle) * Quat::from_rotation_x(-sign * pitch);
        let axis = primary.site.place.turn * turn;
        let rot = axis * heaven_asset::prop::facing(across, -palm).conjugate();
        let outward = primary.site.out();
        let mut shift = 0.;
        let place = |shift: f32| Place::new(primary.site.place.at + shift * outward - rot * middle, rot);
        for _ in 0..3 {
            let mut gap = f32::INFINITY;
            for (solid, id) in sheet.solids().iter().filter(|(_, part)| *part == sheet.part_of(g.anchor)) {
                let at = Place::new(solid.at, solid.turn).within(&initial.part(sheet, *id)).against(&place(shift));
                for pill in hand.palm() {
                    gap = gap.min(clear::between(pill, &solid.hull, &at).meters)
                }
            }
            if !gap.is_finite() {
                return Ok(());
            }
            shift -= gap;
        }
        let local = place(shift).against(&initial.place);
        let skin: Vec<_> = hand
            .palm()
            .iter()
            .chain(Finger::ALL.into_iter().flat_map(|f| hand.finger(f)))
            .map(|p| clear::Pill::new(local.point(p.from), local.point(p.to), p.radius))
            .collect();
        let mut cost = 100. * pitch * pitch;
        for (reach, other) in s.reaches.iter().zip(others) {
            if reach.grasp.prop != g.prop || reach.grasp.until < g.from || reach.grasp.from > g.until {
                continue;
            }
            if let Some(other) = other {
                let mut gap = f32::INFINITY;
                for a in &skin {
                    for b in &other.skin {
                        gap = gap.min(clear::pills(a, b))
                    }
                }
                cost += ((0.002 - gap).max(0.) / 0.0001).powi(2);
            }
        }
        let at = Place::new(Vec3::Z * shift, turn);
        let mut previous = None;
        for step in 0..=8 {
            if cost >= *budget {
                return Ok(());
            }
            let frame = first + (last - first) * step / 8;
            let mut hold = super::hold_at(s, m, r, frame);
            hold.site.place = at.within(&hold.site.place);
            let plan = super::HandPlan::new(hold, vec![])?;
            let mut trial = person.take.poses[frame].clone();
            let mut posed = h.place(&trial);
            let ask = super::Ask {
                limits: super::margin(person.limits, 0.12),
                elbow: super::pole(r, s, h, &posed),
                seconds: ((last - first) as f32 / (8. * s.fps)).max(1. / s.fps),
                before: previous.as_ref(),
                ..Default::default()
            };
            match super::hold::hold(h, &mut trial, &mut posed, g.side, &plan, &ask) {
                Ok(held) => previous = Some(held),
                Err(miss) => cost += 1000. + miss.by.abs() * 100.,
            }
            super::fingers::restore(h, &mut trial, g.side, Grip::Palm(super::Fingers::ALL), &pose);
            trial.place(&h.skeleton, &mut posed);
            let wrist = anatomy::wrist(h, &posed, g.side);
            let hand = HandShape::of(h, &posed, g.side);
            let body = clear::BodyShape::of(h, &posed, person.marks);
            let mut gap = super::forearm_space(&body, g.side);
            let pp = &m.props[frame][g.prop];
            for (solid, id) in sheet.solids() {
                let at = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                for (_, pill) in body.pills().iter().filter(|(kind, _)| *kind == clear::BodyPart::Forearm(g.side)) {
                    gap = gap.min(clear::between(pill, &solid.hull, &at).meters);
                }
            }
            let palm = clear::room(&hand, sheet, pp, Default::default());
            cost += (wrist.bends / 40.).powi(2)
                + (wrist.leans / 14.).powi(2)
                + (wrist.twists.unwrap_or(0.) / 55.).powi(2)
                + ((-palm).max(0.) / 0.0004).powi(2)
                + ((0.002 - gap).max(0.) / 0.0005).powi(2);
        }
        if cost < *budget {
            *budget = cost;
            *selected = angle;
            *tilt = pitch;
            best = Some(Flat { at, pose, skin, cost })
        }
        Ok(())
    };
    for pitch in [0., 0.09, 0.18, 0.27, 0.31] {
        if pitch > 0. && budget < 40. {
            break;
        }
        for i in 0..24 {
            let angle = i as f32 * std::f32::consts::TAU / 24.;
            test(angle, pitch, &mut budget, &mut selected, &mut tilt)?;
        }
    }
    for step in [0.13, 0.065, 0.032, 0.016] {
        for angle in [selected + step, selected - step] {
            test(angle, tilt, &mut budget, &mut selected, &mut tilt)?;
        }
    }
    Ok(best)
}
pub(super) fn open(h: &Human, pose: &mut Pose, side: usize) {
    lift(h, pose, side, 0.)
}
fn lift(h: &Human, pose: &mut Pose, side: usize, pitch: f32) {
    let mut flat = h.skeleton.rest();
    if let [.., knuckle, _, _] = h.fingers[side][0][..] {
        let base = h.still.bone(knuckle);
        let arm = grasp::pad(h, &h.still, side, Finger::Thumb).at - base.at;
        let [_, _, palm] = grasp::ways(h, side);
        let aim = (arm - palm * (arm.dot(palm) + 0.04 * pitch)).normalize();
        h.stand(&mut flat, &h.still, knuckle, Quat::from_rotation_arc(arm.normalize(), aim) * base.turn);
    }
    super::fingers::restore(h, pose, side, Grip::Palm(super::Fingers::ALL), &flat);
}
