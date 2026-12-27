//! Correct a reach as a whole. A correction rises and falls with zero speed
//! at either end, so the fingers finish in the exact pose of the grip.
use super::{Acted, Motion, Reach, Script, ease};
use glam::{Quat, Vec3};
use heaven_anim::{
    Place, Pose, Posed,
    clear::{self, BodyPart, BodyShape, HandShape, Pill},
    hold::Finger,
};
use heaven_asset::prop::Hull;

fn skin(hand: &HandShape) -> impl Iterator<Item = &Pill> {
    hand.palm().iter().chain(Finger::ALL.into_iter().flat_map(|f| hand.finger(f)))
}

pub(in crate::scene) struct Around<'a> {
    frame: usize,
    margin: f32,
    contact: Vec<(&'a Hull, Place)>,
    u: f32,
    people: Vec<Pill>,
    /// Skin that this hand is about to touch, or just left.
    touches: Vec<Pill>,
    things: Vec<(&'a Hull, Place)>,
}

impl<'a> Around<'a> {
    fn of(s: &'a Script, m: &Motion, r: Reach, actors: &[Acted], frame: usize, u: f32) -> Self {
        let g = r.grasp;
        let mut people = Vec::new();
        for (i, p) in actors.iter().enumerate() {
            let h = &p.human;
            let posed = h.place(&p.take.poses[frame]);
            let body = BodyShape::of(h, &posed, p.marks);
            let other = |side| i != g.who || side != g.side;
            for &(part, pill) in body.pills() {
                if !matches!(part,BodyPart::UpperArm(side)|BodyPart::Forearm(side) if !other(side)) {
                    people.push(pill);
                }
            }
            for side in [0, 1].into_iter().filter(|&side| other(side)) {
                people.extend(skin(&HandShape::of(h, &posed, side)).copied());
            }
        }
        let mut things = Vec::new();
        let mut contact = Vec::new();
        for (i, item) in s.items.iter().enumerate() {
            // The fall is integrated once the hands agree. The pose in Motion after
            // release is the release point, no longer a solid standing in the way.
            if item.drops.is_some_and(|(t, _)| t < s.time(frame)) {
                continue;
            }
            let wrapping = i == g.prop && item.starts.is_some() && matches!(g.grip, super::Grip::Palm(_)) && item.drops.is_none();
            let pp = &m.props[frame][i];
            for (solid, id) in item.sheet.solids() {
                let world = Place::new(solid.at, solid.turn).within(&pp.part(item.sheet, *id));
                if wrapping {
                    contact.push((&solid.hull, world));
                } else {
                    things.push((&solid.hull, world));
                }
            }
        }
        Self {
            frame,
            u,
            people,
            touches: Vec::new(),
            things,
            contact,
            margin: if s.items[g.prop].starts.is_some() && matches!(g.grip, super::Grip::Palm(_)) { 0.012 * ease(u * 4.) * ease((1. - u) * 4.) } else { 0. },
        }
    }
    /// Around a hand on its way to somebody or back.
    pub(in crate::scene) fn skin(frame: usize, u: f32, people: Vec<Pill>, things: Vec<(&'a Hull, Place)>, touches: Vec<Pill>) -> Self {
        Self { frame, margin: 0., contact: Vec::new(), u, people, touches, things }
    }
    pub(super) fn for_fingers(s: &'a Script, m: &Motion, r: Reach, actors: &[Acted], frame: usize) -> Self {
        let mut world = Self::of(s, m, r, actors, frame, 0.);
        // A spring can carry a part across a finger between two body frames.
        let p = r.grasp.prop;
        let item = &s.items[p];
        if frame > 0 && m.props[frame][p].joints != m.props[frame - 1][p].joints {
            let ticks = item.ticks.max(4);
            for tick in 1..ticks {
                let mut pp = m.sample(s, p, (frame as f32 - tick as f32 / ticks as f32) / s.fps);
                pp.place = m.props[frame][p].place;
                for (solid, id) in item.sheet.solids().iter().filter(|(_, id)| id.is_some()) {
                    world.things.push((&solid.hull, Place::new(solid.at, solid.turn).within(&pp.part(item.sheet, *id))));
                }
            }
        }
        world
    }

    pub(super) fn clear(&self, finger: &[Pill]) -> bool {
        finger.iter().all(|p| {
            self.people.iter().all(|other| clear::pills(p, other) >= 0.0003)
                && self.things.iter().chain(&self.contact).all(|(hull, place)| clear::between(p, hull, place).meters >= 0.0003)
        })
    }

    fn room(&self, actor: &Acted, side: usize, posed: &Posed) -> f32 {
        let h = &actor.human;
        let body = BodyShape::of(h, posed, actor.marks);
        let hand = HandShape::of(h, posed, side);
        let lower = body.pills().iter().filter_map(|(part, pill)| (*part == BodyPart::Forearm(side)).then_some(pill));
        let elbow = heaven_anim::anatomy::elbow(h, posed, side);
        let [lo, hi] = actor.limits.elbow_bends;
        let mut room = 0.01_f32.min(0.005 + 0.006 * (elbow - lo).min(hi - elbow));
        for p in skin(&hand).chain(lower) {
            let c = (p.from + p.to) * 0.5;
            let radius = p.radius + 0.5 * p.from.distance(p.to) + room.max(0.) + 0.007;
            for it in &self.people {
                let a = it.from.min(it.to) - Vec3::splat(it.radius);
                let b = it.from.max(it.to) + Vec3::splat(it.radius);
                if c.distance_squared(c.clamp(a, b)) <= radius * radius {
                    room = room.min(clear::pills(p, it) - 0.007 * ease(self.u * 4.) * ease((1. - self.u) * 4.));
                }
            }
            for it in &self.touches {
                room = room.min(clear::pills(p, it) + 0.0022);
            }
            for (hull, place) in &self.contact {
                if c.distance_squared(place.at) <= (radius + hull.half().length()).powi(2) {
                    room = room.min(clear::between(p, hull, place).meters + 0.003);
                }
            }
            for (hull, place) in &self.things {
                if c.distance_squared(place.at) <= (radius + hull.half().length()).powi(2) {
                    room = room.min(clear::between(p, hull, place).meters - self.margin);
                }
            }
        }
        room
    }
}

#[derive(Clone, Copy, Default)]
struct Arc {
    at: f32,
    by: Vec3,
    swivel: f32,
}
impl Arc {
    fn put(&self, actor: &Acted, side: usize, frame: &Around) -> (Pose, Posed) {
        let h = &actor.human;
        let mut pose = actor.take.poses[frame.frame].clone();
        let mut posed = h.place(&pose);
        let arm = h.arm[side];
        let [root, _, wrist] = arm.joints(&posed);
        let gain = ease(frame.u / self.at) * ease((1. - frame.u) / (1. - self.at));
        let local = pose.bone(arm.end).turn;
        if self.by != Vec3::ZERO {
            let turn = posed.bone(arm.end).turn;
            arm.reach(&h.skeleton, &mut pose, &mut posed, wrist + self.by * gain, turn);
        }
        if self.swivel != 0.0 {
            let axis = (posed.bone(arm.end).at - root).normalize_or_zero();
            let turn = Quat::from_scaled_axis(axis * (gain * self.swivel)) * posed.bone(arm.root).turn;
            h.stand(&mut pose, &posed, arm.root, turn);
        }
        // Carry the local turn of the wrist along with the forearm.
        pose.bone(arm.end).turn = local;
        pose.place(&h.skeleton, &mut posed);
        (pose, posed)
    }
}

#[derive(Default, Clone, Copy)]
struct Score {
    depth: f32,
    at: f32,
    sum: f32,
}
impl Score {
    fn note(&mut self, room: f32, u: f32) {
        let deep = (0.0015 - room).max(0.);
        self.sum += deep * deep;
        if deep > self.depth {
            self.depth = deep;
            self.at = u;
        }
    }
    fn cost(self, n: usize) -> f32 {
        self.depth + 2. * (self.sum / n as f32).sqrt()
    }
}

/// Bends the way of one hand around everything that it goes into, a little at a time.
pub(in crate::scene) fn clear_way(actor: &mut Acted, side: usize, frames: &[Around], tries: usize) {
    let n = frames.len();
    if n == 0 {
        return;
    }
    let h = actor.human.clone();
    for _ in 0..tries {
        let mut current = Score::default();
        for f in frames {
            current.note(f.room(actor, side, &h.place(&actor.take.poses[f.frame])), f.u);
        }
        if current.depth <= 0.0023 {
            break;
        }
        let at = current.at.clamp(0.10, 0.90);
        let sample = &frames[((n as f32 * at) as usize).min(n - 1)];
        let posed = h.place(&actor.take.poses[sample.frame]);
        let chest = h.turned(&posed, h.chest());
        let out = chest * Vec3::X * if side == 0 { 1. } else { -1. };
        let back = chest * Vec3::Y;
        let up = Vec3::Z;
        let mut best = None;
        let mut cost = current.cost(n);
        let mut try_arc = |arc: Arc| {
            let fee = 0.01 * arc.by.length() + 0.002 * arc.swivel.abs();
            let mut score = Score::default();
            for f in frames {
                let (_, posed) = arc.put(actor, side, f);
                score.note(f.room(actor, side, &posed), f.u);
                if score.cost(n) + fee >= cost {
                    return;
                }
            }
            cost = score.cost(n) + fee;
            best = Some(arc);
        };
        let step = (current.depth * 1.35).clamp(0.006, 0.12);
        for gain in [1., 2., 0.5] {
            for dir in [up, out, back, -back, -out, -up, up + back, up + out, up - back, out + back, out - back] {
                try_arc(Arc { at, by: dir.normalize() * (gain * step), swivel: 0. });
            }
            for sign in [1., -1.] {
                try_arc(Arc { at, by: Vec3::ZERO, swivel: sign * gain * (step / 0.18) });
            }
        }
        let Some(arc) = best else {
            break;
        };
        for f in frames {
            actor.take.poses[f.frame] = arc.put(actor, side, f).0;
        }
    }
}

/// Both hands already have trajectories. Only reroute an arc with a real
/// obstruction. The other hand and moving objects are sampled at the same time.
pub(super) fn avoid(s: &Script, m: &Motion, r: Reach, people: &mut [Acted], first: usize, last: usize) {
    let g = r.grasp;
    let (start, end) = (first.min(last), first.max(last));
    if end <= start + 1 {
        return;
    }
    let frames: Vec<_> = (start + 1..end).map(|i| Around::of(s, m, r, people, i, (i - start) as f32 / (end - start) as f32)).collect();
    let actor = &mut people[g.who];
    clear_way(actor, g.side, &frames, 4);
    let dropping = first > last && s.items[g.prop].drops.is_some_and(|(from, _)| from == g.until);
    if matches!(g.grip, super::Grip::Palm(_)) && !dropping {
        if s.items[g.prop].starts.is_some()
            && (s.rate(g.prop) > s.fps || (first < last && s.time(last) + 1e-4 < g.from) || (first > last && s.time(last) - 1e-4 > g.until))
        {
            unload(s, m, r, actor, last);
        }
        for frame in &frames {
            unload(s, m, r, actor, frame.frame);
        }
        if s.items[g.prop].starts.is_some() && g.grip.holds() {
            between(s, m, r, actor, start, end, last);
        }
    }
}

// Release the pressure in the palm before drawing a hand past an edge.
// The thumb and fingers must part to opposite sides of the object.
fn unload(s: &Script, m: &Motion, r: Reach, actor: &mut Acted, frame: usize) {
    let g = r.grasp;
    let side = g.side;
    let h = &actor.human;
    let sheet = s.items[g.prop].sheet;
    let pp = &m.props[frame][g.prop];
    let pose = &mut actor.take.poses[frame];
    let mut posed = h.place(pose);
    let at_edge = s.time(frame) > g.from - 0.999 / s.fps && s.time(frame) < g.until + 0.999 / s.fps;
    let pressure = if (s.time(frame) - g.until).abs() < 0.0001 {
        // With subframes the first instant after release still has almost all of the pressure.
        -0.00094
    } else if (s.time(frame) - g.from).abs() < 0.0001 {
        -0.00112
    } else {
        -0.00049
    };
    let relief = if at_edge && s.items[g.prop].starts.is_some() {
        pressure
    } else if s.items[g.prop].starts.is_some() {
        0.00155
    } else {
        0.0018
    };
    let closest = |pills: &[Pill]| {
        let mut nearest = None;
        for (solid, id) in sheet.solids() {
            let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
            for pill in pills {
                let gap = clear::between(pill, &solid.hull, &world);
                if gap.meters < relief && nearest.is_none_or(|old: clear::Gap| old.meters > gap.meters) {
                    nearest = Some(gap);
                }
            }
        }
        nearest
    };
    let arm = h.arm[side];
    let shape = HandShape::of(h, &posed, side);
    if let Some(gap) = closest(shape.palm()) {
        let wrist = *posed.bone(arm.end);
        arm.reach(&h.skeleton, pose, &mut posed, wrist.at + gap.out * (relief - gap.meters), wrist.turn);
    }
    if s.items[g.prop].starts.is_some() && g.grip.holds() {
        let solids = sheet.solids().iter().map(|(solid, id)| (&solid.hull, Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id)))).collect::<Vec<_>>();
        let space = if at_edge {
            pressure
        } else if s.rate(g.prop) > s.fps && (s.time(frame) - g.from).abs().min((s.time(frame) - g.until).abs()) < 1.01 / s.fps {
            0.006
        } else {
            0.0025
        };
        // If release is nearer the previous picture, the outer fingers
        // can already clear. The central pads still carry the grip.
        spread(h, pose, &actor.limits, side, &solids, |f| {
            if matches!(f, Finger::Thumb | Finger::Little) && s.time(frame) > g.until + 0.5 / s.fps { space.max(0.) } else { space }
        });
        return;
    }
    for f in g.grip.fingers().iter() {
        let [.., knuckle, middle, _] = h.fingers[side][f.index()][..] else { continue };
        for _ in 0..4 {
            let shape = HandShape::of(h, &posed, side);
            let Some(gap) = closest(shape.finger(f)) else { break };
            let root = *posed.bone(knuckle);
            let lever = (gap.on - root.at).cross(gap.out);
            let delta = lever * ((relief - gap.meters) / lever.length_squared().max(0.0001));
            h.stand(pose, &posed, knuckle, Quat::from_scaled_axis(delta.clamp_length_max(0.10)) * root.turn);
            pose.place(&h.skeleton, &mut posed);
            if heaven_anim::anatomy::finger(h, &posed, side, f).is_some_and(|d| actor.limits.beyond_finger(f, &d).0 > 0.1) {
                h.stand(pose, &posed, knuckle, root.turn);
                pose.place(&h.skeleton, &mut posed);
                let Some(d) = heaven_anim::anatomy::finger(h, &posed, side, f) else { break };
                let joint = *posed.bone(middle);
                let first = h.still.bone(middle).at - h.still.bone(knuckle).at;
                let axis = h.turned(&posed, knuckle) * first.cross(heaven_anim::grasp::pad(h, &h.still, side, f).out).normalize_or_zero();
                let change = axis.dot((gap.on - joint.at).cross(gap.out));
                if change.abs() < 0.001 {
                    break;
                }
                let [lo, hi] = actor.limits.of(f)[2];
                let aim = d.middle + ((relief - gap.meters) / change).clamp(-0.15, 0.15).to_degrees();
                let bend = (aim.clamp(lo, hi) - d.middle).to_radians();
                h.stand(pose, &posed, middle, Quat::from_scaled_axis(axis * bend) * joint.turn);
                pose.place(&h.skeleton, &mut posed);
            }
        }
    }
}
// When the palm unloads, the hooked fingertips are still on the far
// side. Give the knuckles room as well as the hand. Seek the smallest
// change that clears both the object and the other fingers.
fn spread(
    h: &heaven_anim::Human,
    pose: &mut Pose,
    limits: &heaven_anim::anatomy::Limits,
    side: usize,
    obstacles: &[(&Hull, Place)],
    clearance: impl Fn(Finger) -> f32,
) {
    use heaven_anim::{anatomy, grasp};
    let rest = HandShape::of(h, &h.still, side);
    let mut placed = h.place(pose);
    let hand = h.turned(&placed, h.arm[side].end);
    for f in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little, Finger::Thumb] {
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { continue };
        let space = clearance(f);
        let shape = HandShape::of(h, &placed, side);
        let [one, two, three] = *shape.finger(f) else { continue };
        let Some(now) = anatomy::finger(h, &placed, side, f) else { continue };
        let mut neighbors = Vec::new();
        for other in Finger::ALL.into_iter().filter(|&g| g != f) {
            for (p, s) in shape.finger(other).iter().zip(rest.finger(other)) {
                let slack: [f32; 3] = std::array::from_fn(|i| clear::pills(&rest.finger(f)[i], s).min(0.));
                neighbors.push((p, slack));
            }
        }
        for (p, s) in shape.palm().iter().zip(rest.palm()).take(4) {
            let mut slack: [f32; 3] = std::array::from_fn(|i| clear::pills(&rest.finger(f)[i], s).min(0.));
            slack[0] = f32::NEG_INFINITY;
            neighbors.push((p, slack));
        }
        let [along, across, palm] = grasp::ways(h, side);
        let first = (h.still.bone(b).at - h.still.bone(a).at).normalize();
        let flex = first.cross(grasp::pad(h, &h.still, side, f).out).normalize_or(across);
        let axis = h.turned(&placed, a) * flex;
        let bounds = limits.of(f);
        let turns = |q: [f32; 5]| {
            let base = Quat::from_scaled_axis(hand * (along * q[0] + across * q[1] + palm * q[2]));
            let mid = base * Quat::from_axis_angle(axis, q[3]);
            [base, mid, mid * Quat::from_axis_angle(axis, q[4])]
        };
        let energy = |q: [f32; 5]| {
            let [base, mid, end] = turns(q);
            let dir = hand.conjugate() * (base * (one.to - one.from)).normalize();
            let ahead = first.reject_from_normalized(palm).normalize_or(along);
            let (bend, lean) = if f == Finger::Thumb {
                (dir.angle_between(first), 0.)
            } else {
                (dir.dot(palm).atan2(dir.dot(ahead)), dir.dot(palm.cross(ahead)).clamp(-1., 1.).asin())
            };
            let mut score = q.iter().map(|x| x * x * 0.1).sum::<f32>();
            for (v, [lo, hi]) in [bend.to_degrees(), lean.to_degrees(), now.middle + q[3].to_degrees(), now.last + q[4].to_degrees()].into_iter().zip(bounds) {
                score += 4. * (v - v.clamp(lo, hi)).powi(2);
            }
            let mut start = one.from;
            for (i, (bone, turn)) in [one, two, three].iter().zip([base, mid, end]).enumerate() {
                let p = Pill::new(start, start + turn * (bone.to - bone.from), bone.radius);
                start = p.to;
                for (other, slack) in &neighbors {
                    let gap = clear::pills(&p, other) - slack[i];
                    score += 2. * (gap * 1000.).min(0.).powi(2);
                }
                for &(hull, at) in obstacles {
                    let gap = clear::between(&p, hull, &at).meters - space;
                    score += (gap * 1000.).min(0.).powi(2);
                }
            }
            score
        };
        let mut q = [0.; 5];
        let mut cost = energy(q);
        if cost < 0.00001 {
            continue;
        }
        for step in [0.20, 0.10, 0.05, 0.025, 0.012, 0.006, 0.003, 0.0015, 0.0007] {
            for _ in 0..3 {
                let before = q;
                for i in [3, 4, 1, 0, 2] {
                    for dir in [step, -step] {
                        let mut trial = q;
                        trial[i] += dir;
                        let next = energy(trial);
                        if next < cost {
                            q = trial;
                            cost = next;
                        }
                    }
                }
                if q == before {
                    break;
                }
            }
        }
        let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |p| placed.bone(p).turn);
        for (bone, turn) in [a, b, c].into_iter().zip(turns(q)) {
            let world = turn * placed.bone(bone).turn;
            pose.bone(bone).turn = (parent.conjugate() * world).normalize();
            parent = world;
        }
        pose.place(&h.skeleton, &mut placed);
    }
}
/// A curved stroke can cut corners between pictures. Correct that bend
/// on the interpolated skeleton, then share it between the adjacent keys.
fn between(s: &Script, m: &Motion, r: Reach, actor: &mut Acted, start: usize, end: usize, last: usize) {
    let g = r.grasp;
    let h = &actor.human;
    let sheet = s.items[g.prop].sheet;
    let hand = g.side;
    let rate = s.rate(g.prop);
    for _ in 0..3 {
        let mut changed = false;
        for i in start + 1..end - 1 {
            let mut half = actor.take.poses[i].clone();
            half.blend(&actor.take.poses[i + 1], 0.5);
            let solids = sheet
                .solids()
                .iter()
                .map(|(solid, id)| {
                    let at = |j: usize| m.props[j][g.prop].part(sheet, *id);
                    (&solid.hull, Place::new(solid.at, solid.turn).within(&at(i).blend(&at(i + 1), 0.5)))
                })
                .collect::<Vec<_>>();
            let shape = HandShape::of(h, &h.place(&half), hand);
            let mut gap = f32::INFINITY;
            for (hull, at) in &solids {
                for p in skin(&shape) {
                    gap = gap.min(clear::between(p, hull, at).meters)
                }
            }
            if gap > 0.001 && shape.finger(Finger::Thumb).iter().all(|a| shape.finger(Finger::Index).iter().all(|b| clear::pills(a, b) > 0.001)) {
                continue;
            }
            let mut better = half.clone();
            spread(h, &mut better, &actor.limits, hand, &solids, |_| 0.0014);
            for f in Finger::ALL {
                for &j in &h.fingers[hand][f.index()] {
                    let delta = better.bone(j).turn * half.bone(j).turn.conjugate();
                    if delta.w.abs() > 0.9999999 {
                        continue;
                    }
                    for key in [i, i + 1] {
                        let bone = actor.take.poses[key].bone(j);
                        bone.turn = (delta * bone.turn).normalize();
                    }
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
        for frame in start + 1..end {
            let pp = &m.props[frame][g.prop];
            let solids =
                sheet.solids().iter().map(|(solid, id)| (&solid.hull, Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id)))).collect::<Vec<_>>();
            let gap = if frame.abs_diff(last) == 1 { if rate > s.fps { 0.006 } else { 0.0025 } } else { 0.0008 };
            spread(h, &mut actor.take.poses[frame], &actor.limits, hand, &solids, |_| gap);
        }
    }
}
/// The most restrictive part of a reach need not be at its widest
/// opening. Test the swing between keys before opening the hand further.
fn passage(s: &Script, m: &Motion, r: Reach, actor: &Acted, first: usize, last: usize) -> f32 {
    let g = r.grasp;
    let h = &actor.human;
    let sheet = s.items[g.prop].sheet;
    let mut room = f32::INFINITY;
    let still = HandShape::of(h, &h.still, g.side);
    let mut pose = actor.take.poses[first].clone();
    for frame in first.min(last)..first.max(last) {
        if frame.abs_diff(first) * 3 < first.abs_diff(last) {
            continue;
        }
        for t in [0., 0.25, 0.5, 0.75] {
            let time = (frame as f32 + t) / s.fps;
            if time >= g.from - 1e-5 && time <= g.until + 1e-5 {
                continue;
            }
            pose.clone_from(&actor.take.poses[frame]);
            pose.blend(&actor.take.poses[frame + 1], t);
            let placed = h.place(&pose);
            let hand = HandShape::of(h, &placed, g.side);
            let mut pp = m.props[frame][g.prop].clone();
            pp.place = pp.place.blend(&m.props[frame + 1][g.prop].place, t);
            room = room.min(clear::room(&hand, sheet, &pp, Default::default()));
            for (a, rest_a) in hand.finger(Finger::Thumb).iter().zip(still.finger(Finger::Thumb)) {
                for (b, rest_b) in hand.finger(Finger::Index).iter().zip(still.finger(Finger::Index)) {
                    room = room.min(2. * (clear::pills(a, b) - clear::pills(rest_a, rest_b).min(0.)));
                }
            }
        }
    }
    room
}

pub(super) fn plan(s: &Script, m: &Motion, r: Reach, people: &mut [Acted], first: usize, last: usize) {
    let g = r.grasp;
    let item = &s.items[g.prop];
    let standing = matches!(g.grip, super::Grip::Palm(_)) && g.grip.holds() && item.starts.is_some() && item.drops.is_none();
    if !standing {
        return avoid(s, m, r, people, first, last);
    }
    let at = people[g.who].take.poses[last].clone();
    let range = first.min(last)..=first.max(last);
    let mut best = None;
    let mut room = f32::NEG_INFINITY;
    for more in [0., 0.012, 0.025, 0.043] {
        let actor = &mut people[g.who];
        if more > 0. {
            actor.take.poses[last] = at.clone();
            super::travel(s, m, r, actor, first < last, more);
        }
        avoid(s, m, r, people, first, last);
        let actor = &people[g.who];
        let clearance = passage(s, m, r, actor, first, last);
        if clearance >= -0.00094 {
            return;
        }
        if clearance > room {
            best = Some(actor.take.poses[range.clone()].to_vec());
            room = clearance;
        }
    }
    if let Some(best) = best {
        people[g.who].take.poses[range].clone_from_slice(&best);
    }
}
