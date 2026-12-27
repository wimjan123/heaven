//! Resolve names and independent clocks once. A grasp and the parent of a prop are
//! different during an exchange, and while a hand rides a part of something fixed.

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{
    Place,
    clasp::Clasped,
    handling::{Grasped, Sheathed},
    hinge::{Hinge, Push},
    hold::{Freedom, Grip, Pivot},
    prop::{Mark, Parent, PropPose, Slide},
};
use heaven_asset::{AnchorId, JointId, Prop};

use super::{Act, Goal, Lands, Palm, Scene, Snapped, Start};

/// How much of the way of a part may lead away from under a fingertip, as a cosine.
const PULLS: f32 = 0.2;
/// A part of a thing that is asked to go less than this stays where it is, in radians or metres.
const STAYS: f32 = 0.001;
/// A part of a thing has arrived when no more than this is left, in radians or metres.
const ARRIVES: f32 = 0.02;

#[derive(Clone, Copy)]
pub(super) struct Reach {
    pub grasp: Grasped,
    pub comes: f32,
    pub goes: f32,
    pub free: Freedom,
    pub flips: bool,
    pub palm: Option<Palm>,
    pub elbow: Option<Vec3>,
}

impl Reach {
    pub fn parent(&self) -> Parent {
        Parent::Hand(self.grasp.who, self.grasp.side)
    }
}

/// A hand that has somebody.
#[derive(Clone, Copy)]
pub(super) struct Clasp {
    pub hold: Clasped,
    pub comes: f32,
    pub goes: f32,
    pub gives: f32,
    /// In radians.
    pub across: Option<f32>,
    pub elbow: Option<Vec3>,
}

impl Clasp {
    /// Seconds from when until when it needs the arm.
    pub fn span(&self) -> [f32; 2] {
        [self.hold.from - self.comes, self.hold.until + self.goes]
    }
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    Mark(usize, Mark, Vec3),
    Site(usize, AnchorId, Vec3),
    World(Vec3),
}

#[derive(Clone, Copy)]
pub(super) struct Path {
    pub anchor: AnchorId,
    pub to: Target,
    pub from: f32,
    pub until: f32,
    pub along: Option<Vec3>,
    pub out: Option<Vec3>,
    pub over: Vec3,
}

#[derive(Clone, Copy)]
pub(super) struct Step {
    pub who: usize,
    pub side: usize,
    pub prop: usize,
    pub anchor: AnchorId,
    pub pivot: Pivot,
    pub from: f32,
    pub until: f32,
    pub lifts: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub sheath: Sheathed,
    pub slide: Slide,
    pub deep: f32,
    pub part: Option<JointId>,
}

pub(super) struct Item<'a> {
    pub name: &'a str,
    pub sheet: &'a Prop,
    pub starts: Option<Place>,
    pub slot: Option<Slot>,
    pub paths: Vec<Path>,
    pub lips: Vec<(usize, AnchorId, f32, f32)>,
    pub drops: Option<(f32, Lands)>,
    pub joints: Vec<Vec<f32>>,
    /// Number of joint samples per body frame.
    pub ticks: usize,
}

impl Item<'_> {
    pub fn lips_at(&self, time: f32) -> Option<(usize, AnchorId, f32, f32)> {
        self.lips.iter().copied().find(|&(_, _, from, until)| from <= time && time <= until)
    }
}

pub(super) struct Script<'a> {
    pub fps: f32,
    pub seconds: f32,
    pub frames: usize,
    pub items: Vec<Item<'a>>,
    pub reaches: Vec<Reach>,
    pub clasps: Vec<Clasp>,
    pub steps: Vec<Step>,
    pub snaps: Vec<Snapped>,
    /// What cannot be done as it is written. The rest of the scene can still be looked at.
    pub faults: Vec<String>,
}

impl<'a> Script<'a> {
    pub fn read(scene: &'a Scene) -> Result<Self> {
        scene.check()?;
        let (seconds, fps) = scene.clock()?;
        let frames = (seconds * fps).ceil() as usize + 1;
        // An open hold spans the last picture even when the score ends
        // partway through it. Keep explicit seconds on the author's clock.
        let last = (frames - 1) as f32 / fps;
        let prop = |name: &str| scene.props.keys().position(|it| it == name).context("unknown prop");
        let who = |name: &str| scene.people.keys().position(|it| it == name).context("unknown person");
        let mut items = Vec::new();
        for (i, (name, it)) in scene.props.iter().enumerate() {
            let sheet = &it.is;
            let mut item =
                Item { name, sheet, starts: None, slot: None, paths: vec![], lips: vec![], drops: None, joints: vec![sheet.rests(); frames], ticks: 1 };
            match &it.starts {
                Start::Lies { at, turn } => item.starts = Some(Place::new(*at, *turn)),
                Start::Held => {}
                Start::In { prop: name, slot, tail, deep } => {
                    let carrier = prop(name)?;
                    let other = &scene.props[name].is;
                    let slot = other.slot(slot)?;
                    let tail = sheet.anchor(tail)?;
                    item.slot = Some(Slot {
                        sheath: Sheathed { prop: i, carrier, tail, slot, until: last },
                        deep: *deep,
                        part: other.part_of_slot(slot),
                        slide: Slide::new(other.at_slot(slot), sheet.at_anchor(tail)),
                    });
                }
            }
            items.push(item);
        }
        let mut reaches = Vec::new();
        let mut clasps = Vec::new();
        let mut steps = Vec::new();
        let mut works = Vec::new();
        let mut acts: Vec<_> = scene.acts.iter().collect();
        // Acts may stand in any order, so two that begin at once are told apart by what they say.
        acts.sort_by(|a, b| a.seconds().0.total_cmp(&b.seconds().0).then_with(|| format!("{a:?}").cmp(&format!("{b:?}"))));
        for act in acts {
            if let Act::Holds { who: name, hand, whose, part, grip, from, until, comes, goes, gives, across, elbow } = act {
                let hold = Clasped {
                    who: who(name)?,
                    side: hand.index(),
                    whose: who(whose)?,
                    spot: part.spot(),
                    grip: *grip,
                    from: *from,
                    until: until.unwrap_or(last),
                };
                let turn = Quat::from_rotation_z(scene.people[name].faces.to_radians());
                let across = across.map(f32::to_radians);
                clasps.push(Clasp { hold, comes: *comes, goes: *goes, gives: *gives, across, elbow: elbow.map(|v| turn * v) });
                continue;
            }
            let i = prop(act.prop().context("it is about nothing")?)?;
            let item = &mut items[i];
            let sheet = item.sheet;
            let (from, until) = act.seconds();
            let until = until.unwrap_or(last);
            match act {
                Act::Holds { .. } => {}
                Act::Takes { who: name, hand, anchor, grip, comes, goes, flips, palm, elbow, free, .. } => {
                    let grasp = Grasped { who: who(name)?, side: hand.index(), prop: i, anchor: sheet.anchor(anchor)?, grip: *grip, from, until, rolls: false };
                    let turn = Quat::from_rotation_z(scene.people[name].faces.to_radians());
                    reaches.push(Reach { grasp, comes: *comes, goes: *goes, free: *free, flips: *flips, palm: *palm, elbow: elbow.map(|v| turn * v) });
                }
                Act::Goes { anchor, to, along, out, over, .. } => {
                    ensure!(item.paths.last().is_none_or(|path| path.until <= from), "{} goes two ways at {from} s", item.name);
                    let to = match to {
                        Goal::Mouth { who: name, off } => Target::Mark(who(name)?, Mark::Mouth, *off),
                        Goal::Chest { who: name, off } => Target::Mark(who(name)?, Mark::Chest, *off),
                        Goal::Anchor { prop: name, anchor, off } => Target::Site(prop(name)?, scene.props[name].is.anchor(anchor)?, *off),
                        Goal::World { at } => Target::World(*at),
                    };
                    item.paths.push(Path { anchor: sheet.anchor(anchor)?, to, from, until, along: *along, out: *out, over: *over });
                }
                Act::Lips { who: name, anchor, .. } => {
                    ensure!(item.lips.last().is_none_or(|p| p.3 <= from), "two mouths hold {} at {from} s", item.name);
                    item.lips.push((who(name)?, sheet.anchor(anchor)?, from, until));
                }
                Act::Works { joint, to, .. } => works.push((i, sheet.joint(joint)?, from, until, *to)),
                Act::Falls { lands, .. } => ensure!(item.drops.replace((from, *lands)).is_none(), "{} falls twice", item.name),
                Act::Steps { who: name, foot, anchor, pivot, lifts, .. } => {
                    steps.push(Step { who: who(name)?, side: foot.index(), prop: i, anchor: sheet.anchor(anchor)?, pivot: *pivot, from, until, lifts: *lifts })
                }
            }
        }
        for i in 0..reaches.len() {
            let (before, after) = reaches.split_at_mut(i);
            let r = &mut after[0];
            let g = &mut r.grasp;
            if let Some((at, _)) = items[g.prop].drops {
                ensure!(at >= g.from, "{} falls before it is taken", items[g.prop].name);
                g.until = g.until.min(at);
            }
            for other in before.iter_mut().filter(|old| old.parent() == Parent::Hand(g.who, g.side)) {
                let a = other.grasp;
                if a.until > g.from {
                    ensure!(
                        !a.grip.fingers().meets(g.grip.fingers()) && !matches!((a.grip, g.grip), (Grip::Palm(_), Grip::Palm(_))),
                        "a hand cannot take {} and {} with the same fingers at {} s",
                        items[a.prop].name,
                        items[g.prop].name,
                        g.from
                    );
                } else {
                    let pause = g.from - a.until;
                    let share = (pause / (other.goes + r.comes)).min(1.0);
                    other.goes *= share;
                    r.comes *= share;
                }
            }
        }
        // A hand that has somebody has nothing else, and the pause before and after it is shared like any other.
        for i in 0..clasps.len() {
            let (before, after) = clasps.split_at_mut(i);
            let c: &mut Clasp = &mut after[0];
            let own = (c.hold.who, c.hold.side);
            let name = scene.people.keys().nth(own.0).map_or("", String::as_str);
            let mut meet = |from: f32, until: f32, comes: &mut f32, goes: &mut f32| -> Result<()> {
                ensure!(
                    until <= c.hold.from || from >= c.hold.until,
                    "the {} hand of {name} has two things at {} s",
                    ["left", "right"][own.1],
                    c.hold.from.max(from)
                );
                let (pause, one, other) =
                    if until <= c.hold.from { (c.hold.from - until, goes, &mut c.comes) } else { (from - c.hold.until, comes, &mut c.goes) };
                // Nothing to share when another pause took all of it.
                let share = if *one + *other > 0.0 { (pause / (*one + *other)).min(1.0) } else { 1.0 };
                *one *= share;
                *other *= share;
                Ok(())
            };
            for r in reaches.iter_mut().filter(|r: &&mut Reach| (r.grasp.who, r.grasp.side) == own) {
                meet(r.grasp.from, r.grasp.until, &mut r.comes, &mut r.goes)?;
            }
            for old in before.iter_mut().filter(|old| (old.hold.who, old.hold.side) == own) {
                meet(old.hold.from, old.hold.until, &mut old.comes, &mut old.goes)?;
            }
            for old in before.iter().filter(|old| old.hold.until > c.hold.from && old.hold.from < c.hold.until) {
                let ring =
                    (old.hold.whose, old.hold.spot.arm()) == (own.0, Some(own.1)) && (c.hold.whose, c.hold.spot.arm()) == (old.hold.who, Some(old.hold.side));
                ensure!(!ring, "two hands that have each other are one hold: say it once, and the fingers of the other hand close as well");
            }
        }
        let mut made = Self { fps, seconds, frames, items, reaches, clasps, steps, snaps: vec![], faults: vec![] };
        made.parts(&works)?;
        Ok(made)
    }

    /// The score clock or a finer one for a hinge or a change of parent.
    pub fn rate(&self, p: usize) -> f32 {
        self.track_rate(p, self.items[p].ticks)
    }

    fn track_rate(&self, p: usize, minimum: usize) -> f32 {
        let changes: Vec<_> = self
            .reaches
            .iter()
            .filter(|a| a.grasp.prop == p)
            .flat_map(|a| [a.grasp.from, a.grasp.until])
            .chain(self.items[p].drops.map(|it| it.0))
            .chain(self.items[p].lips.iter().flat_map(|it| [it.2, it.3]))
            .filter(|&t| t > 0.0 && t < self.last())
            .collect();
        for n in minimum..=8 {
            let fps = self.fps * n as f32;
            if changes.iter().all(|t| (t * fps - (t * fps).round()).abs() < 1e-4) {
                return fps;
            }
        }
        if let Some((from, _)) = self.items[p].drops
            && from > 1.0 / self.fps
        {
            return (from * self.fps).ceil() / from;
        }
        self.fps * 8.0
    }

    pub fn last(&self) -> f32 {
        (self.frames - 1) as f32 / self.fps
    }
    pub fn time(&self, i: usize) -> f32 {
        (i as f32 / self.fps).min(self.seconds)
    }
    pub fn frame(&self, t: f32) -> usize {
        ((t * self.fps).round() as usize).min(self.frames - 1)
    }
    /// The first picture in which something that begins at a second has begun.
    pub fn since(&self, t: f32) -> usize {
        ((t * self.fps - 1e-3).ceil().max(0.0) as usize).min(self.frames - 1)
    }
    /// Whoever has the body of a thing at a second. Hands that only push have it when there are two of them.
    pub fn lead(&self, p: usize, t: f32) -> Option<&Reach> {
        let on = |r: &&Reach| {
            r.grasp.prop == p
                && r.grasp.from <= t
                && (r.grasp.until > t || t == self.last() && r.grasp.until == t)
                && self.items[p].sheet.part_of(r.grasp.anchor).is_none()
        };
        self.reaches.iter().filter(on).find(|it| it.grasp.grip.holds()).or_else(|| {
            let mut pushes = self.reaches.iter().filter(on);
            pushes.next().filter(|_| pushes.next().is_some())
        })
    }

    fn parts(&mut self, works: &[(usize, JointId, f32, f32, f32)]) -> Result<()> {
        for p in 0..self.items.len() {
            // Preserve the bend of a fast part on the same clock as its
            // fingertip, including a press that ends between body frames.
            if works.iter().any(|w| w.0 == p) && self.reaches.iter().any(|r| r.grasp.prop == p && matches!(r.grasp.grip, Grip::Tip(_))) {
                let minimum = (60. / self.fps).ceil().clamp(1., 8.) as usize;
                self.items[p].ticks = (self.track_rate(p, minimum) / self.fps).round().max(1.) as usize;
            }
        }
        for (p, item) in self.items.iter_mut().enumerate() {
            item.joints.resize((self.frames - 1) * item.ticks + 1, item.sheet.rests());
            let rate = self.fps * item.ticks as f32;
            let hz = rate * 8.;
            let mut strokes = Vec::new();
            for &id in item.sheet.joints() {
                let joint = item.sheet.at_joint(id);
                let mut hinge = Hinge::new(joint);
                let mut pushes = Vec::new();
                for &(_, _, from, until, to) in works.iter().filter(|w| w.0 == p && w.1 == id) {
                    ensure!(pushes.last().is_none_or(|(_, end, _, _, _)| *end <= from), "overlapping pushes on {}", item.name);
                    let mut held = false;
                    let mut pushed = false;
                    let mut contact = from;
                    for r in &self.reaches {
                        let g = r.grasp;
                        if g.prop != p || g.from > from || g.until < from {
                            continue;
                        }
                        let mut on = item.sheet.part_of(g.anchor);
                        while let Some(part) = on {
                            if part == id {
                                contact = contact.max(g.until);
                                if g.grip.holds() { held = true } else { pushed = true }
                            }
                            on = item.sheet.carrier(part);
                        }
                    }
                    ensure!(held || pushed, "nobody works {} on {} at {from} s", item.sheet.name_of(id), item.name);
                    // A hand keeps the lever in place between pushes. A fingertip
                    // only drives the spring while the stroke and contact overlap.
                    pushes.push((from, until, to, held, if held { contact } else { contact.min(until) }));
                }
                let mut start = hinge.at();
                let mut active = None;
                for i in 1..item.joints.len() {
                    for sub in 1..=8 {
                        let time = ((i - 1) * 8 + sub) as f32 / hz;
                        let mut push = Push::Free;
                        if let Some(&(from, until, to, held, _)) = pushes.iter().rev().find(|w| w.0 < time && (time - 1.0 / hz) < w.4 - 1e-6) {
                            if active != Some(from) {
                                start = hinge.at();
                                active = Some(from);
                                if !held && (to - start).abs() > STAYS {
                                    strokes.push((id, from, until, (to - start).signum()));
                                }
                            }
                            let at = start + (to - start) * ease((time - from) / (until - from));
                            push = if held { Push::Held { at } } else { Push::Finger { at, way: (to - start).signum() } };
                        }
                        for mut click in hinge.step(joint, push, 1.0 / hz) {
                            click.second += time - 1.0 / hz;
                            self.snaps.push(Snapped { prop: p, joint: id.index(), click });
                        }
                    }
                    item.joints[i][id.index()] = hinge.at();
                }
                // Whoever works it may let go before, when a snap or its own speed takes it on. What counts is where it gets.
                for (from, until, to, ..) in pushes {
                    let name = item.sheet.name_of(id);
                    let at = |t: f32| item.joints[((t * rate).round() as usize).min(item.joints.len() - 1)][id.index()];
                    let short = (to - at(until)) * (to - at(from)).signum();
                    if short > ARRIVES {
                        self.faults.push(format!("the {name} of {} is {short:.3} short of {to} at {until:.2} s", item.name));
                    }
                }
            }
            // A fingertip or a flat hand pushes, and rubs along a wheel, and never pulls. Asked once every part has moved, as what it is on may
            // hang on this part and have turned by itself.
            for (id, from, until, way) in strokes {
                for g in self.reaches.iter().map(|it| it.grasp).filter(|g| g.prop == p && g.from <= from && g.until >= from) {
                    let rows = [from, g.until.min(until)].map(|t| ((t * rate).round() as usize).min(item.joints.len() - 1));
                    let pulls = item.joints[rows[0]..=rows[1]].iter().any(|row| {
                        let mut pose = PropPose { place: Place::HERE, joints: row.clone(), pieces: vec![] };
                        let on = pose.site(item.sheet, g.anchor);
                        pose.joints[id.index()] += way * 0.001;
                        let goes = pose.site(item.sheet, g.anchor).place.at - on.place.at;
                        goes.normalize_or_zero().dot(on.out()) > PULLS
                    });
                    if pulls {
                        let what = if matches!(g.grip, Grip::Tip(_)) { "a fingertip" } else { "a flat hand" };
                        let name = item.sheet.name_of(id);
                        self.faults.push(format!("{what} cannot pull the {name} of {} at {from:.2} s: it goes away from under it", item.name));
                    }
                }
            }
        }
        self.snaps.sort_by(|a, b| a.click.second.total_cmp(&b.click.second));
        Ok(())
    }
}

pub(super) fn ease(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * x * (10.0 + x * (6.0 * x - 15.0))
}

/// A long turn spends most of its time at a steady angular velocity.
/// Integrate a smoothstep at both ends so it enters and leaves at rest.
pub(super) fn turn_time(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let margin = 0.14;
    let x = t.min(1.0 - t);
    let u = x / margin;
    let distance = if x < margin { margin * u * u * u * (1.0 - u * 0.5) } else { x - 0.5 * margin };
    let f = distance / (1.0 - margin);
    if t < 0.5 { f } else { 1.0 - f }
}
