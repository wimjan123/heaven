//! Positions in the world while solving. Only the last pass converts them to local tracks.

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    LEFT, Place, Posed, grasp,
    handling::{Sheathed, pad_gap},
    hold::{Grip, Site},
    prop::{Mark, Parent, PropPose, Props, Somebody, Stage, Tracker},
};
use heaven_asset::{Contact, prop::facing};
use heaven_tumble::{Assist, Drop, Fall, Lay, Rest, Solids, fall};
use std::sync::Arc;

use super::{
    Acted, Lands,
    script::{Path, Script, Target, ease},
};

/// Seconds in which a foot already looks for the place where it steps.
pub(super) const COMES: f32 = 0.7;

pub(super) struct Motion {
    pub props: Vec<Vec<PropPose>>,
    parents: Vec<Vec<Parent>>,
    pub sheathed: Vec<Sheathed>,
}

fn turn(site: Site, along: Option<Vec3>, out: Option<Vec3>) -> Quat {
    match (along, out) {
        (Some(a), Some(b)) => facing(a, b),
        (Some(a), _) => Quat::from_rotation_arc(site.along().normalize(), a) * site.place.turn,
        (_, Some(b)) => Quat::from_rotation_arc(site.out().normalize(), b) * site.place.turn,
        _ => site.place.turn,
    }
    .normalize()
}

/// Estimate how the forearm swings from a relaxed elbow. A sideways
/// swing turns the underside down as well. Close to vertical only
/// the swing is defined.
fn swing(person: &Acted, posed: &Posed, side: usize, from: Vec3, to: Vec3) -> Quat {
    let h = &person.human;
    let [shoulder, elbow, _] = h.arm[side].joints(posed);
    let trunk = h.turned(posed, h.chest());
    let outward = if side == LEFT { 0.25 } else { -0.25 };
    let pivot = shoulder + trunk * Vec3::new(outward, 0., -0.8) * shoulder.distance(elbow);
    let (Some(a), Some(b)) = ((from - pivot).try_normalize(), (to - pivot).try_normalize()) else { return Quat::IDENTITY };
    let direct = Quat::from_rotation_arc(a, b);
    let down = trunk * Vec3::NEG_Z;
    let underside = |axis| down.reject_from_normalized(axis);
    let (start, end) = (underside(a), underside(b));
    // Swinging out beside the shoulder also turns the forearm.
    // In front of the chest it stays closer to its original roll.
    let sideways = (to - from).dot(trunk * Vec3::X).abs() / shoulder.distance(elbow);
    let amount = 0.5 * ease(sideways) * ease(start.length().min(end.length()) / 0.25);
    if amount == 0. {
        return direct;
    }
    let level = facing(b, end.normalize()) * facing(a, start.normalize()).conjugate();
    direct.slerp(level, amount).normalize()
}

fn pose_at(site: Site, at: Vec3, turn: Quat) -> Place {
    Place::HERE.against(&site.place).within(&Place::new(at, turn))
}

fn show(people: &[Acted], frame: usize) -> Vec<Posed> {
    people.iter().map(|it| it.human.place(&it.take.poses[frame])).collect()
}
fn stage<'a>(people: &'a [Acted], posed: &'a [Posed]) -> Vec<Somebody<'a>> {
    people.iter().zip(posed).map(|(person, posed)| Somebody { human: &person.human, posed, marks: person.marks }).collect()
}

impl Motion {
    pub fn new(s: &Script, people: &[Acted]) -> Result<Self> {
        let base = Self::build(s, people, &[])?;
        let mut tilts = Vec::new();
        for (p, item) in s.items.iter().enumerate() {
            for (i, &path) in item.paths.iter().enumerate() {
                if path.along.is_some() || path.out.is_some() {
                    continue;
                }
                let Some(&r) = s.lead(p, path.from) else { continue };
                let g = r.grasp;
                // Keep the initial orientation of a placed object on an
                // unauthored lift. The hand must be able to set it back.
                if item.starts.is_some()
                    || !g.grip.holds()
                    || !matches!(g.grip, Grip::Palm(_))
                    || path.anchor != g.anchor
                    || r.palm.is_some()
                    || g.until < path.until
                {
                    continue;
                }
                let until = item.paths.get(i + 1).map_or(g.until, |next| g.until.min(next.from));
                if let Some(angle) = super::hands::offer(s, &base, &people[g.who], r, path, until) {
                    tilts.push((p, path.from, angle));
                }
            }
        }
        if tilts.is_empty() { Ok(base) } else { Self::build(s, people, &tilts) }
    }

    fn build(s: &Script, people: &[Acted], tilts: &[(usize, f32, f32)]) -> Result<Self> {
        let mut made = Self { props: vec![], parents: vec![], sheathed: s.items.iter().filter_map(|it| it.slot.map(|slot| slot.sheath)).collect() };
        let mut starts = vec![Place::HERE; s.items.len()];
        let mut bites = vec![Place::HERE; s.items.len()];
        for frame in 0..s.frames {
            let time = s.time(frame);
            let posed = show(people, frame);
            let stage = stage(people, &posed);
            let mut props: Vec<_> = s.items.iter().map(|it| PropPose { joints: it.joints[frame * it.ticks].clone(), ..Default::default() }).collect();
            let mut parents = vec![Parent::World; s.items.len()];
            let mut ready = vec![false; s.items.len()];
            // The dependencies belong to this instant. Two objects can take turns leading.
            for _ in 0..s.items.len() {
                let next = s
                    .items
                    .iter()
                    .enumerate()
                    .find(|(p, item)| {
                        if ready[*p] {
                            return false;
                        }
                        let path = item.paths.iter().rev().find(|a| a.from <= time);
                        let waits = matches!(path.map(|a|a.to),Some(Target::Site(other,..)) if !ready[other]);
                        let inside = item.slot.is_some_and(|slot| !ready[slot.sheath.carrier] && path.is_none_or(|a| time <= a.until));
                        !waits && !inside
                    })
                    .context("two props depend on each other at the same time")?;
                let (p, item) = next;
                ready[p] = true;
                let local = |anchor| props[p].site(item.sheet, anchor);
                let lead = s.lead(p, time);
                let path = item.paths.iter().rev().find(|a| a.from <= time);
                let lips = item.lips_at(time);
                let last = made.props.last().map(|row| row[p].place);
                let mut parent = lead.map_or(Parent::World, |r| r.parent());
                let mut place = if let Some(slot) = item.slot {
                    let carrier = slot.sheath.carrier;
                    if path.is_none() {
                        parent = Parent::Prop(carrier, slot.part);
                    }
                    slot.slide.sunk(slot.deep, &props[carrier].part(s.items[carrier].sheet, slot.part))
                } else if let Some(place) = item.starts {
                    place
                } else if let Some(last) = last
                    && s.lead(p, 0.0).is_none()
                {
                    // It began between lips, and stays where those let go of it.
                    last
                } else if let Some((who, ..)) = lips {
                    stage[..].mark(who, Mark::Mouth)
                } else {
                    let first = s.lead(p, 0.0).with_context(|| format!("{} needs a hand on its body", item.name))?;
                    let g = first.grasp;
                    let chest = stage[..].mark(g.who, Mark::Chest);
                    let sign = if g.side == LEFT { 1.0 } else { -1.0 };
                    let anchor = local(g.anchor);
                    let at = chest.point(Vec3::new(sign * 0.15, -0.295, -0.15));
                    let along = chest.turn * Vec3::Z * if first.flips { -1.0 } else { 1.0 };
                    let out = chest.turn * Vec3::new(sign * 0.96, 0.28, 0.0);
                    let out = if matches!(g.grip, Grip::Pinch(..)) { -out } else { out };
                    if item.sheet.is_limp() {
                        let upright = chest.turn * Quat::from_rotation_z(-sign * 0.4);
                        pose_at(anchor, at, upright * anchor.place.turn)
                    } else {
                        pose_at(anchor, at, facing(along, out))
                    }
                };
                if frame == 0 {
                    starts[p] = place;
                }
                if let Some(path) = path {
                    // Also when it is out before the next picture.
                    let mut inside = false;
                    let first = s.frame(path.from);
                    if frame == first || frame == first + 1 && s.time(first) < path.from {
                        starts[p] = last.unwrap_or(place);
                    }
                    let start = starts[p];
                    let site = local(path.anchor);
                    let mut global = site;
                    global.place = site.place.within(&start);
                    let between_lips = matches!(path.to, Target::Mark(who, Mark::Mouth, _) if item.lips.iter().any(|l| l.0 == who && l.1 == path.anchor));
                    let to = match path.to {
                        Target::World(at) => Place::new(at, Quat::IDENTITY),
                        Target::Site(other, id, off) => {
                            let other = props[other].site(s.items[other].sheet, id).place;
                            Place::new(other.point(off), other.turn)
                        }
                        Target::Mark(who, mark, off) => {
                            let goal = stage[..].mark(who, mark);
                            let depth = if between_lips { Vec3::Y * 0.008 } else { Vec3::ZERO };
                            Place::new(goal.point(off + depth), goal.turn)
                        }
                    };
                    // Meet the lips already aligned. Otherwise the rod would snap
                    // back to the mouth axis in the frame it changes parent.
                    let along = path.along.or((between_lips && path.out.is_none()).then_some(Vec3::Y));
                    let mut destination = turn(global, along.map(|v| to.turn * v), path.out.map(|v| to.turn * v));
                    if path.out.is_none()
                        && along.is_none()
                        // Whoever takes it over later turns nothing any more.
                        && let Some(r) = s.lead(p, path.from).or(lead)
                        && item.starts.is_none()
                        && r.grasp.grip.holds()
                        && matches!(r.grasp.grip, Grip::Palm(_))
                        && path.anchor == r.grasp.anchor
                    {
                        let g = r.grasp;
                        let shoulder = posed[g.who].bone(people[g.who].human.arm[g.side].root).at;
                        let sign = if (g.side == LEFT) ^ r.flips { 1.0 } else { -1.0 };
                        let up = global.along();
                        let normal = sign * up.cross(to.at - shoulder).normalize_or(global.out());
                        destination = facing(up, normal);
                        if let Some(&(_, _, tilt)) = tilts.iter().find(|it| it.0 == p && it.1 == path.from) {
                            destination *= Quat::from_rotation_z(tilt);
                        }
                    }
                    // With no prescribed turn a rod drawn from the mouth
                    // can swing with the hand instead of bending the wrist.
                    if path.out.is_none()
                        && along.is_none()
                        && let Some(r) = s.lead(p, path.from)
                        && matches!(r.grasp.grip, Grip::Pinch(..))
                        && item.lips_at(r.grasp.from).is_some()
                    {
                        let g = r.grasp;
                        destination = swing(&people[g.who], &posed[g.who], g.side, global.place.at, to.at) * global.place.turn;
                    }
                    let end = pose_at(site, to.at, destination);
                    let u = ((time - path.from) / (path.until - path.from)).clamp(0.0, 1.0);
                    place = arc(start, end, path, u);
                    if let Some(slot) = item.slot
                        && path.from == item.paths[0].from
                        && time <= path.until
                    {
                        let carrier = slot.sheath.carrier;
                        let on = props[carrier].part(s.items[carrier].sheet, slot.part);
                        // Withdraw in a straight line. Begin the turn beyond the rim, after
                        // at least a whole frame of travel. Blend velocity across the join.
                        let lift = slot.deep + 0.035;
                        let exit = slot.slide.sunk(slot.deep - lift, &on);
                        let distance = exit.at.distance(end.at);
                        let split = ((lift / (distance + lift)).sqrt() * 0.5).clamp(0.20, 0.55);
                        let speed = 1.875 * lift / ((path.until - path.from) * split);
                        let clear = speed / s.fps;
                        let slide = slot.slide.eased(clear, (lift - slot.deep - clear).max(0.001));
                        let up = lift * ease(u / split);
                        place = if u <= split {
                            let wish = slide.sunk(slot.deep - up, &on);
                            slide.allow(&wish, &on)
                        } else {
                            arc(exit, end, path, (u - split) / (1.0 - split))
                        };
                        if up < slot.deep {
                            parent = Parent::Prop(carrier, slot.part);
                        }
                        inside = up < slot.deep;
                    }
                    if !inside
                        && item.slot.is_some()
                        && time > path.from
                        && let Some(sheath) = made.sheathed.iter_mut().find(|a| a.prop == p)
                    {
                        sheath.until = sheath.until.min(time);
                    }
                }
                // Whoever steps on something that fell steps on it where it lies.
                if let Some((from, Lands::At { at, turn, .. })) = item.drops
                    && s.steps.iter().any(|it| it.prop == p && it.from > from && it.from - COMES <= time && from < time)
                {
                    (place, parent) = (Place::new(at, turn), Parent::World);
                }
                if let Some((who, id, from, _)) = lips {
                    let mouth = stage[..].mark(who, Mark::Mouth);
                    parent = Parent::Mark(who, Mark::Mouth);
                    if frame == 0 || s.time(frame - 1) < from {
                        let site = local(id);
                        let mut held = site;
                        held.place = site.place.within(&place);
                        let rotation = turn(held, Some(mouth.turn * Vec3::Y), None);
                        let at = mouth.point(Vec3::Y * 0.008);
                        bites[p] = pose_at(site, at, rotation).against(&mouth);
                    }
                    place = bites[p].within(&mouth);
                }
                if let Some(last) = last
                    && parent == Parent::World
                    && path.is_none()
                {
                    place = last;
                }
                if item.sheet.is_limp() && props[p].pieces.is_empty() {
                    props[p].pieces = vec![place; item.sheet.pieces().len()];
                }
                place.turn = place.turn.normalize();
                props[p].place = place;
                parents[p] = parent;
            }
            made.props.push(props);
            made.parents.push(parents);
        }
        Ok(made)
    }

    pub fn parent(&self, i: usize, p: usize) -> Parent {
        self.parents[i][p]
    }

    pub(super) fn sample(&self, s: &Script, p: usize, t: f32) -> PropPose {
        let at = (t * s.fps).min((s.frames - 1) as f32);
        let i = at.floor() as usize;
        let a = &self.props[i][p];
        let b = &self.props[(i + 1).min(s.frames - 1)][p];
        let f = at - i as f32;
        let item = &s.items[p];
        let tick = at * item.ticks as f32;
        let j = (tick.floor() as usize).min(item.joints.len() - 1);
        let before = &item.joints[j];
        let after = &item.joints[(j + 1).min(item.joints.len() - 1)];
        PropPose {
            place: a.place.blend(&b.place, f),
            joints: before.iter().zip(after).map(|(x, y)| x + (y - x) * (tick - j as f32)).collect(),
            pieces: a.pieces.iter().zip(&b.pieces).map(|(x, y)| x.blend(y, f)).collect(),
        }
    }

    /// At an intermediate tick the arm and the joint turn about different
    /// centres. While a pad still pushes, let its actual contact lead the
    /// hinge between the two body poses. The spring runs alone on release.
    fn press(&self, s: &Script, people: &[Acted], p: usize, t: f32, pp: &mut PropPose) {
        let item = &s.items[p];
        let j = (t * s.fps).floor() as usize;
        if j + 1 >= s.frames {
            return;
        }
        for r in &s.reaches {
            let g = r.grasp;
            let Grip::Tip(f) = g.grip else {
                continue;
            };
            if g.prop != p || g.from >= t - 1e-5 || g.until <= t + 1e-5 {
                continue;
            }
            let Some(id) = item.sheet.part_of(g.anchor) else {
                continue;
            };
            let i = id.index();

            let start = self.props[j][p].joints[i];
            let stop = self.props[j + 1][p].joints[i];
            if (start - stop).abs() < 1e-6 {
                continue;
            }
            let person = &people[g.who];
            let h = &person.human;
            let mut pose = h.skeleton.rest();
            person.take.fill(t, &mut pose);
            let pad = grasp::pad(h, &h.place(&pose), g.side, f);
            let old = pp.joints[i];
            let site = pp.site(item.sheet, g.anchor);
            pp.joints[i] += 0.001;
            let arm = pp.site(item.sheet, g.anchor).place.at.distance(site.place.at) * 1000.;
            let mut best = old;
            let mut least = f32::INFINITY;
            // Sample by distance at the pad, irrespective of the radius
            // of a lever. Keep its travel between the two solved keys.
            let step = 0.00015 / arm.max(1e-5);
            for j in -9..=9 {
                let angle = old + j as f32 * step;
                if angle < start.min(stop) || angle > start.max(stop) {
                    continue;
                }
                pp.joints[i] = angle;
                let site = pp.site(item.sheet, g.anchor);
                let gap = pad_gap(&pad, item.sheet, pp, g.anchor);
                let at = pad.at + pad.out * gap;
                let cost = at.distance_squared(site.place.at) + 0.06 * (gap - 0.0003).powi(2) + 0.03 * ((angle - old) * arm).powi(2);
                if cost < least {
                    best = angle;
                    least = cost;
                }
            }
            pp.joints[i] = best;
        }
    }

    /// Keep a hand-over on its own clock if it falls between body frames. The
    /// previous parent is sampled at the very same instant as the next one.
    pub fn tracks(&self, s: &Script, people: &[Acted], ground: Option<&dyn Fn(Vec2) -> f32>) -> Result<(Props, Vec<Contact>)> {
        let mut contacts = Vec::new();
        let mut all = Vec::new();
        for (p, item) in s.items.iter().enumerate() {
            // Resolve the release at least twice per picture and at 60 Hz
            // or more. A track aligned to an off-frame release may already
            // be finer than that clock.
            let rate = s.rate(p);
            let fps = if item.drops.is_some() { rate * (2. * s.fps.max(30.) / rate).ceil() } else { rate };
            let mut track = Tracker::new(fps, self.parent(0, p), Place::HERE);
            let mut falling: Option<(usize, Fall)> = None;
            let mut history = Vec::new();
            let frames = (s.last() * fps + 1e-4).floor() as usize;
            for frame in 0..=frames {
                let t = (frame as f32 / fps).min(s.last());
                let mut pp = self.sample(s, p, t);
                let parent_at = |parent, t: f32| match parent {
                    Parent::World => Place::HERE,
                    Parent::Hand(who, _) | Parent::Mark(who, _) => {
                        let a = &people[who];
                        let mut pose = a.human.skeleton.rest();
                        a.take.fill(t, &mut pose);
                        let posed = a.human.place(&pose);
                        let stage = [Somebody { human: &a.human, posed: &posed, marks: a.marks }];
                        match parent {
                            Parent::Hand(_, side) => stage[..].hand(0, side),
                            Parent::Mark(_, mark) => stage[..].mark(0, mark),
                            _ => Place::HERE,
                        }
                    }
                    Parent::Prop(other, part) => self.sample(s, other, t).part(s.items[other].sheet, part),
                };
                let on = |parent| parent_at(parent, t);
                // Between body keys a held object interpolates relative to the
                // hand. In world coordinates a chord cuts through the grip.
                if (item.ticks > 1 || item.drops.is_some())
                    && falling.is_none()
                    && let Parent::Hand(..) = track.parent()
                {
                    let at = t * s.fps;
                    let i = at.floor() as usize;
                    if i + 1 < s.frames && self.parent(i, p) == track.parent() && self.parent(i + 1, p) == track.parent() {
                        let local = |i: usize| self.props[i][p].place.against(&parent_at(track.parent(), s.time(i)));
                        let carried = local(i).blend(&local(i + 1), at - i as f32).within(&on(track.parent()));
                        // Close to release, take speed and spin from the
                        // smooth path. Blend off the grip correction before
                        // the velocity samples used by Tracker::let_go.
                        let weight = item.drops.map_or(1., |(from, _)| ease((from - t - 0.1) / 0.07));
                        let world = pp.place;
                        pp.place = if weight == 1. {
                            carried
                        } else if weight > 0. {
                            world.blend(&carried, weight)
                        } else {
                            world
                        };
                        for piece in &mut pp.pieces {
                            *piece = piece.against(&world).within(&pp.place);
                        }
                    }
                }
                if item.ticks > 1 && frame % item.ticks != 0 {
                    self.press(s, people, p, t, &mut pp);
                }
                if let Some((first, drop)) = &falling {
                    let index = (frame - first).min(drop.lays.len() - 1);
                    let lay = drop.lays[index];
                    pp.place = Place::new(lay.at, lay.turn);
                    if !drop.pieces.is_empty() {
                        pp.pieces = drop.pieces[index].iter().map(|lay| Place::new(lay.at, lay.turn)).collect();
                    }
                    track.stay(pp.place);
                } else {
                    let was = on(track.parent());
                    let local = pp.place.against(&was);
                    if frame == 0 {
                        track = Tracker::new(fps, track.parent(), local);
                    } else {
                        track.stay(local);
                    }
                    if let Some((from, lands)) = item.drops
                        && frame as f32 >= (from * fps).round()
                    {
                        let (speed, spin) = track.let_go(&was, &history);
                        let drop = Drop {
                            prop: item.sheet,
                            joints: &pp.joints,
                            from: Lay::new(pp.place.at, pp.place.turn),
                            speed: speed + spin.cross(pp.place.turn * item.sheet.middle()),
                            spin,
                            pieces: None,
                            second: from,
                            source: p as u32,
                        };
                        let fallen = release(&drop, ground, lands, fps).with_context(|| format!("{} falls at {from} s", item.name))?;
                        contacts.extend(fallen.contacts.iter().filter(|c| c.from <= s.seconds).copied());
                        falling = Some((frame, fallen));
                    } else {
                        let mut parent = self.parent((t * s.fps).floor() as usize, p);
                        if matches!(parent, Parent::World | Parent::Hand(..)) {
                            parent = s.lead(p, t).map_or(Parent::World, |r| r.parent());
                        }
                        if parent != track.parent() {
                            track.saw(&history).pass(parent, &was, &on(parent));
                        }
                        history.push(on(parent));
                    }
                }
                if !pp.joints.is_empty() {
                    track.joints(pp.joints);
                }
                if !pp.pieces.is_empty() {
                    track.pieces(pp.pieces.iter().map(|it| it.against(&pp.place)).collect());
                }
            }
            all.push((Arc::new(item.sheet.clone()), track.done()?));
        }
        Ok((Props::new(all)?, contacts))
    }
}

fn release(drop: &Drop, ground: Option<&dyn Fn(Vec2) -> f32>, lands: Lands, fps: f32) -> Result<Fall> {
    let rest = match lands {
        Lands::Free => Rest::Free,
        Lands::At { at, turn, metres, degrees } => {
            Rest::At { lay: Lay::new(at, turn), budget: Assist { metres, degrees, speed: metres * 2.0, spin: degrees.to_radians() * 2.0 } }
        }
    };
    let centre = drop.from.at.truncate();
    let size = Vec2::splat(3.0) + drop.speed.truncate().abs() * 2.0;
    ensure!(size.max_element() < 1000.0, "release speed is too high");
    let solids = Solids::field(centre - size, centre + size, if ground.is_some() { 0.05 } else { size.min_element() }, ground.unwrap_or(&|_| 0.0));
    fall(drop, &solids, &rest, fps)
}

fn arc(start: Place, end: Place, path: &Path, u: f32) -> Place {
    let f = if matches!(path.to, Target::Mark(_, Mark::Mouth, _)) { super::script::turn_time(u) } else { ease(u) };
    Place::new(start.at.lerp(end.at, f) + path.over * (4.0 * f * (1.0 - f)), start.turn.slerp(end.turn, f).normalize())
}
