//! A beat sheet in seconds, metres and kilograms. World axes are +X left, -Y forward and +Z up.
//! A beat cues a look and targets. Contacts and carries have their own absolute intervals, so a
//! foot can stay planted across many beats. Compile once to sample all tracks on the same clock.

use std::{collections::BTreeMap, ops::Range};

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    Human, LEFT, Posed, RIGHT, Take, Touch,
    walk::{AIMS, Eyes, Look, smooth},
    whole::{self, Goal, Part},
};
use serde::{Deserialize, Serialize};

const GRAVITY: f32 = 9.81;
/// Limit dense allocation before expanding an authored timeline.
pub(crate) const MAX_INTERVALS: f32 = 1_000_000.0;
/// Approximate distance in metres from the seat to the pelvis bone.
const SEATED_OFFSET: f32 = 0.11;

const fn fps() -> f32 {
    60.0
}
const fn up() -> Vec3 {
    Vec3::Z
}
const fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub about: String,
    #[serde(default = "fps")]
    pub fps: f32,
    pub duration: f32,
    #[serde(default)]
    pub style: StyleProfile,
    #[serde(default)]
    pub ground: Vec<Surface>,
    #[serde(default)]
    pub props: Vec<Prop>,
    pub beats: Vec<Beat>,
    /// Run the active muscle layer after balancing and before locking contacts.
    #[serde(default)]
    pub muscles: bool,
}

/// Unitless effort controls, each in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StyleProfile {
    pub effort: f32,
    pub tension: f32,
    pub haste: f32,
    pub fatigue: f32,
    pub asymmetry: f32,
    pub spine_lag: f32,
}

impl Default for StyleProfile {
    fn default() -> Self {
        Self::neutral()
    }
}

impl StyleProfile {
    pub const fn neutral() -> Self {
        Self { effort: 0.5, tension: 0.35, haste: 0.5, fatigue: 0.0, asymmetry: 0.1, spine_lag: 0.25 }
    }
    pub const fn hurried() -> Self {
        Self { effort: 0.7, tension: 0.6, haste: 0.95, asymmetry: 0.35, spine_lag: 0.1, ..Self::neutral() }
    }
    pub const fn tired() -> Self {
        Self { effort: 0.8, tension: 0.2, haste: 0.2, fatigue: 0.9, asymmetry: 0.5, spine_lag: 0.8 }
    }
    pub const fn cautious() -> Self {
        Self { tension: 0.8, haste: 0.15, asymmetry: 0.05, spine_lag: 0.45, ..Self::neutral() }
    }
    pub const fn confident() -> Self {
        Self { effort: 0.75, haste: 0.7, tension: 0.25, spine_lag: 0.15, ..Self::neutral() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceKind {
    Floor,
    Step,
    Seat,
    Table,
    Counter,
    Wall,
    Railing,
}

/// Rectangle centred at `at`. Width runs along X projected onto the plane (Y for an X-facing wall).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub kind: SurfaceKind,
    pub at: Vec3,
    pub size: Vec2,
    #[serde(default = "up")]
    pub normal: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prop {
    pub id: String,
    pub initial_at: Vec3,
    pub size: Vec3,
    pub actual_mass_kg: f32,
    /// Omit for a known weight.
    pub expected_mass_kg: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Left => LEFT,
            Self::Right => RIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactPart {
    LeftFoot,
    RightFoot,
    LeftHand,
    RightHand,
    Pelvis,
    Knee(Side),
}

/// Fixed world contact. A foot's anchor is the ground point below the heel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub part: ContactPart,
    pub at: Vec3,
    #[serde(default = "up")]
    pub normal: Vec3,
    pub friction: f32,
    /// Relative share among supports after blending.
    #[serde(default = "one")]
    pub load_share: f32,
    pub start: f32,
    pub end: f32,
}

/// One lift, even when both hands share the weight. Both masses come from the named prop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Carry {
    pub prop: String,
    pub hands: Vec<Side>,
    pub start: f32,
    pub end: f32,
    /// Seconds before lift-off during which the solver prepares for the expected weight.
    #[serde(default)]
    pub anticipation: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetPart {
    Hand(Side),
    Elbow(Side),
    Shoulder(Side),
    Chest,
    Hips,
    Head,
}

impl TargetPart {
    fn part(self) -> Part {
        match self {
            Self::Hand(side) => Part::Hand(side.index()),
            Self::Elbow(side) => Part::Elbow(side.index()),
            Self::Shoulder(side) => Part::Shoulder(side.index()),
            Self::Chest => Part::Chest,
            Self::Hips => Part::Hips,
            Self::Head => Part::Head,
        }
    }
}

/// Hold at full strength for the beat, easing in and out over the surrounding seconds.
/// Overlapping windows on one part blend their positions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub part: TargetPart,
    pub at: Vec3,
    /// For trunk and shoulder points, constrain only distance along this unit axis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub against: Option<Vec3>,
    /// For a hand, the direction of the fingers and the outward normal of the palm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing: Option<[Vec3; 2]>,
    #[serde(default)]
    pub anticipation: f32,
    #[serde(default)]
    pub follow_through: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Beat {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<[f32; 2]>,
    pub intent: String,
    pub gaze: Option<Vec3>,
    /// Seconds by which the eyes precede the beat. The head follows halfway, the trunk on the beat.
    #[serde(default)]
    pub lead: f32,
    #[serde(default)]
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub targets: Vec<Target>,
    #[serde(default)]
    pub carry: Vec<Carry>,
    pub com_hint: Option<Vec3>,
    #[serde(default)]
    pub energy: f32,
}

#[derive(Clone, Debug)]
pub struct CompiledScore {
    pub fps: f32,
    pub style: StyleProfile,
    pub ground: Vec<Surface>,
    pub props: Vec<Prop>,
    pub frames: Vec<FramePlan>,
}

#[derive(Clone, Copy, Debug)]
pub struct Support {
    pub contact: Contact,
    pub weight: f32,
    /// Fraction of total supported load, including the contact ramp.
    pub share: f32,
}

#[derive(Clone, Debug)]
pub struct PropLoad {
    /// Index in [CompiledScore::props].
    pub prop: usize,
    pub hands: Vec<Side>,
    pub actual_mass_kg: f32,
    pub expected_mass_kg: f32,
    /// False while preparing for lift-off.
    pub lifted: bool,
    /// Signed force error in newtons on the first loaded frame only. Positive Z means unexpectedly light.
    pub mismatch: Option<Vec3>,
}

#[derive(Clone, Debug, Default)]
pub struct FramePlan {
    pub time: f32,
    /// Most recent beat index in the source score.
    pub beat: Option<usize>,
    pub energy: f32,
    pub com_hint: Option<Vec3>,
    pub gaze: Option<Vec3>,
    pub head_gaze: Option<Vec3>,
    pub trunk_gaze: Option<Vec3>,
    pub contacts: Vec<Support>,
    pub targets: Vec<Goal>,
    pub carry: Vec<PropLoad>,
    /// Applied gravity force in newtons. A prop counts once regardless of hand count.
    pub external_load: Vec3,
    /// Force anticipated before lift-off, in newtons.
    pub expected_load: Vec3,
}

fn unit(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}
fn nonnegative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

fn window(start: f32, end: f32, duration: f32) -> Result<()> {
    ensure!(nonnegative(start) && start < end && end <= duration, "invalid interval [{start}, {end}] for {duration} s");
    Ok(())
}

impl Beat {
    fn interval(&self, duration: f32) -> Result<[f32; 2]> {
        match (self.time, self.span) {
            (Some(t), None) if (0.0..=duration).contains(&t) => Ok([t, t]),
            (None, Some([a, b])) => {
                window(a, b, duration)?;
                Ok([a, b])
            }
            _ => bail!("specify exactly one time or span within the score"),
        }
    }
}

impl Score {
    fn validate(&self) -> Result<(Vec<[f32; 2]>, BTreeMap<&str, usize>)> {
        ensure!(!self.about.trim().is_empty() && !self.beats.is_empty(), "a score needs a description and beats");
        ensure!(
            self.fps > 0.0 && (f32::MIN_POSITIVE..=MAX_INTERVALS).contains(&(self.fps * self.duration)) && self.fps.recip().is_finite(),
            "invalid fps, duration or too many frames"
        );
        let s = self.style;
        ensure!([s.effort, s.tension, s.haste, s.fatigue, s.asymmetry, s.spine_lag].into_iter().all(unit), "style controls must be in [0, 1]");
        for surface in &self.ground {
            ensure!(
                surface.at.is_finite() && surface.normal.is_normalized() && surface.size.is_finite() && surface.size.min_element() > 0.0,
                "invalid {:?} surface",
                surface.kind
            );
        }

        let mut props = BTreeMap::new();
        for (index, p) in self.props.iter().enumerate() {
            ensure!(!p.id.trim().is_empty() && props.insert(p.id.as_str(), index).is_none(), "empty or duplicate prop id '{}'", p.id);
            ensure!(p.initial_at.is_finite() && p.size.is_finite() && p.size.min_element() > 0.0, "invalid geometry for {}", p.id);
            ensure!(nonnegative(p.actual_mass_kg * GRAVITY) && p.expected_mass_kg.is_none_or(|m| nonnegative(m * GRAVITY)), "invalid mass for {}", p.id);
        }

        let mut intervals = Vec::new();
        let mut contacts = Vec::new();
        let mut carries = Vec::new();
        let mut previous = None;
        let mut last_look = None;
        for (i, beat) in self.beats.iter().enumerate() {
            let [start, end] = beat.interval(self.duration).with_context(|| format!("beat {i}"))?;
            ensure!(previous.is_none_or(|t| start >= t), "beat {i} is out of order");
            previous = Some(start);
            intervals.push([start, end]);
            ensure!(!beat.intent.trim().is_empty() && unit(beat.energy) && nonnegative(beat.lead), "invalid intent, energy or lead at beat {i}");
            ensure!(beat.gaze.is_none_or(Vec3::is_finite) && beat.com_hint.is_none_or(Vec3::is_finite), "invalid gaze or centre of mass at beat {i}");
            if beat.gaze.is_some() {
                let cue = (start - beat.lead).max(0.0);
                ensure!(last_look.is_none_or(|t| cue >= t), "gaze lead reverses cue order at beat {i}");
                last_look = Some(cue);
            }
            for target in &beat.targets {
                if let Some(axis) = target.against {
                    ensure!(axis.is_normalized() && !matches!(target.part, TargetPart::Hand(_) | TargetPart::Elbow(_)), "invalid target axis at beat {i}");
                }
                if let Some([along, palm]) = target.facing {
                    ensure!(
                        matches!(target.part, TargetPart::Hand(_)) && along.is_normalized() && palm.is_normalized() && along.dot(palm).abs() < 1e-4,
                        "invalid hand facing at beat {i}"
                    );
                }
                ensure!(target.at.is_finite() && nonnegative(target.anticipation) && nonnegative(target.follow_through), "invalid target at beat {i}");
            }
            for c in &beat.contacts {
                window(c.start, c.end, self.duration).with_context(|| format!("{:?} contact at beat {i}", c.part))?;
                ensure!(
                    c.at.is_finite() && c.normal.is_normalized() && nonnegative(c.friction) && unit(c.load_share),
                    "invalid {:?} contact at beat {i}",
                    c.part
                );
                contacts.push(c);
            }
            for carry in &beat.carry {
                ensure!(props.contains_key(carry.prop.as_str()), "unknown prop '{}' at beat {i}", carry.prop);
                window(carry.start, carry.end, self.duration).with_context(|| format!("carry at beat {i}"))?;
                ensure!(
                    matches!(carry.hands.as_slice(), [_]) || matches!(carry.hands.as_slice(), [a,b] if a != b),
                    "specify one or two distinct hands at beat {i}"
                );
                ensure!(nonnegative(carry.anticipation), "invalid carry anticipation at beat {i}");
                carries.push(carry);
            }
        }
        // Contacts may be declared on different beats. Compare neighbouring phases of each limb in real time.
        contacts.sort_by(|a, b| a.part.cmp(&b.part).then_with(|| a.start.total_cmp(&b.start)));
        for pair in contacts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.part == b.part {
                // A generous swing speed ceiling (m/s) also catches a changed anchor with zero flight time.
                let gap = b.start - a.end;
                ensure!(gap >= 0.0 && a.at.distance(b.at) <= 12.0 * gap, "overlapping or teleporting {:?} contact", a.part);
            }
        }
        carries.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut released = [None; 2];
        let mut set_down = BTreeMap::new();
        for carry in carries {
            ensure!(set_down.insert(&carry.prop, carry.end).is_none_or(|t| t < carry.start), "overlapping lifts of {}", carry.prop);
            for hand in &carry.hands {
                ensure!(released[hand.index()].replace(carry.end).is_none_or(|t| t < carry.start), "overlapping carries on {hand:?}");
            }
        }
        Ok((intervals, props))
    }

    /// The last sample includes the end of the score. For a fractional frame, evaluate the
    /// terminal constraints at the authored duration and pad playback to the next frame.
    pub fn compile(&self) -> Result<CompiledScore> {
        let (intervals, props) = self.validate()?;
        let last = (self.duration * self.fps).ceil() as usize;
        let mut frames: Vec<_> =
            (0..=last).map(|i| FramePlan { time: if i == last { self.duration } else { i as f32 / self.fps }, ..FramePlan::default() }).collect();

        for (i, (beat, [start, end])) in self.beats.iter().zip(&intervals).enumerate() {
            let next = intervals.get(i + 1).map_or(frames.len(), |[t, _]| first(&frames, *t));
            let from = first(&frames, *start);
            for frame in &mut frames[from..next] {
                frame.beat = Some(i);
                frame.energy = beat.energy;
                frame.com_hint = beat.com_hint;
            }
            if let Some(at) = beat.gaze {
                let eyes = first(&frames, *start - beat.lead);
                let head = first(&frames, *start - beat.lead * 0.5);
                frames[eyes].gaze = Some(at);
                frames[head].head_gaze = Some(at);
                frames[from].trunk_gaze = Some(at);
            }
            for target in &beat.targets {
                let begin = first(&frames, *start - target.anticipation);
                let until = frames.partition_point(|f| f.time <= end + target.follow_through).max(from + 1);
                for (j, frame) in frames[begin..until].iter_mut().enumerate() {
                    let t = frame.time;
                    let weight = if t < *start {
                        smooth(1.0 - (*start - t) / target.anticipation)
                    } else if t <= *end || begin + j == from {
                        1.0
                    } else {
                        smooth(1.0 - (t - *end) / target.follow_through)
                    };
                    if weight > 0.0 {
                        frame.target(target, weight)?;
                    }
                }
            }
            for c in &beat.contacts {
                let active = during(&frames, c.start, c.end)?;
                let ramp = 0.1_f32.min((c.end - c.start) * 0.5);
                for frame in &mut frames[active] {
                    let on = if c.start == 0.0 { 1.0 } else { smooth((frame.time - c.start) / ramp) };
                    let off = if c.end == self.duration { 1.0 } else { smooth((c.end - frame.time) / ramp) };
                    let weight = on * off;
                    frame.contacts.push(Support { contact: *c, weight, share: weight * c.load_share });
                }
            }
            for carry in &beat.carry {
                let prop = props[carry.prop.as_str()];
                let actual = self.props[prop].actual_mass_kg;
                let expected = self.props[prop].expected_mass_kg.unwrap_or(actual);
                let begin = first(&frames, carry.start - carry.anticipation);
                let active = during(&frames, carry.start, carry.end)?;
                for (j, frame) in frames[begin..active.end].iter_mut().enumerate() {
                    let lifted = begin + j >= active.start;
                    if lifted {
                        frame.external_load.z -= actual * GRAVITY;
                    } else {
                        let prep = smooth(1.0 - (carry.start - frame.time) / carry.anticipation);
                        frame.expected_load.z -= expected * GRAVITY * prep;
                    }
                    frame.carry.push(PropLoad {
                        prop,
                        hands: carry.hands.clone(),
                        actual_mass_kg: actual,
                        expected_mass_kg: expected,
                        lifted,
                        mismatch: (begin + j == active.start && expected != actual).then_some(Vec3::Z * ((expected - actual) * GRAVITY)),
                    });
                }
            }
        }

        let (mut eyes, mut head, mut trunk) = (None, None, None);
        for f in &mut frames {
            f.gaze = f.gaze.or(eyes);
            f.head_gaze = f.head_gaze.or(head);
            f.trunk_gaze = f.trunk_gaze.or(trunk);
            (eyes, head, trunk) = (f.gaze, f.head_gaze, f.trunk_gaze);
            let sum: f32 = f.contacts.iter().map(|c| c.share).sum();
            if sum > 0.0 {
                for support in &mut f.contacts {
                    support.share /= sum;
                }
            }
            for target in &mut f.targets {
                target.much = target.much.min(1.0);
            }
            ensure!(f.external_load.is_finite() && f.expected_load.is_finite(), "load overflow at {} s", f.time);
        }
        Ok(CompiledScore { fps: self.fps, style: self.style, ground: self.ground.clone(), props: self.props.clone(), frames })
    }
}

/// First sample on or after a cue. Compute it on the actual clock so rounding never fires a lift twice.
fn first(frames: &[FramePlan], time: f32) -> usize {
    frames.partition_point(|f| f.time < time)
}

fn during(frames: &[FramePlan], start: f32, end: f32) -> Result<Range<usize>> {
    let a = first(frames, start);
    let b = frames.partition_point(|f| f.time <= end);
    ensure!(a < b, "interval [{start}, {end}] contains no sample at this fps");
    Ok(a..b)
}

impl FramePlan {
    fn target(&mut self, target: &Target, weight: f32) -> Result<()> {
        let part = target.part.part();
        if let Some(goal) = self.targets.iter_mut().find(|g| g.part == part) {
            ensure!(goal.against == target.against && goal.hand == target.facing, "incompatible axes for {part:?} at {} s", self.time);
            goal.much += weight;
            goal.at = goal.at.lerp(target.at, weight / goal.much);
        } else {
            self.targets.push(Goal { much: weight, against: target.against, hand: target.facing, ..Goal::new(part, target.at) });
        }
        Ok(())
    }
}

impl Score {
    /// Kinematic starting point. The optimizer still owns balance, knee contacts, prop dynamics and recoil.
    pub fn seed_take(&self, human: &Human) -> Result<Take> {
        let plan = self.compile()?;
        let mut take = Take::new(human.skeleton.clone(), self.fps, Vec::with_capacity(plan.frames.len()));
        let mut look = Look::default();
        let eyes = Eyes::default();
        let mut aims = Vec::with_capacity(plan.frames.len());
        let mut posed = Posed::default();
        let mut foot_phases: [Vec<Contact>; 2] = [Vec::new(), Vec::new()];
        for beat in &self.beats {
            for &c in &beat.contacts {
                match c.part {
                    ContactPart::LeftFoot => foot_phases[LEFT].push(c),
                    ContactPart::RightFoot => foot_phases[RIGHT].push(c),
                    _ => {}
                }
            }
        }
        for phases in &mut foot_phases {
            phases.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        for frame in plan.frames {
            let mut pose = human.skeleton.rest();
            let mut touch = Touch::NONE;
            let mut goals = frame.targets;
            for support in &frame.contacts {
                let c = support.contact;
                let (part, at) = match c.part {
                    ContactPart::LeftHand => (Part::Hand(LEFT), c.at),
                    ContactPart::RightHand => (Part::Hand(RIGHT), c.at),
                    // A seat contacts the underside of the pelvis, below its joint.
                    ContactPart::Pelvis => (Part::Hips, c.at + c.normal * SEATED_OFFSET),
                    _ => continue,
                };
                if !goals.iter().any(|g| g.part == part) {
                    goals.push(Goal { much: support.weight, carries: true, ..Goal::new(part, at) });
                }
            }
            // Start the legs under the authored pelvis, so the whole-body solver only has
            // to settle the pose and can keep both ankles fixed even in a deep crouch.
            if let Some(hips) = goals.iter_mut().find(|g| g.part == Part::Hips) {
                let rest = human.still.bone(human.pelvis).at;
                let shift = hips.at - rest;
                hips.at = rest + hips.against.map_or(shift, |axis| axis * shift.dot(axis)) * hips.much;
                human.shift(&mut pose, hips.at - rest);
            }
            pose.place(&human.skeleton, &mut posed);
            for (side, part) in [(LEFT, ContactPart::LeftFoot), (RIGHT, ContactPart::RightFoot)] {
                let leg = human.leg[side];
                let ankle = human.still.bone(leg.end);
                let mut at = ankle.at;
                let mut turn = ankle.turn;
                if let Some(s) = frame.contacts.iter().find(|s| s.contact.part == part && s.weight > 0.0) {
                    let rotation = Quat::from_rotation_arc(Vec3::Z, s.contact.normal);
                    at = s.contact.at + rotation * (ankle.at - human.sole(&human.still, side)[0]);
                    turn = rotation * turn;
                    touch = touch.with(Touch::HEEL[side]).with(Touch::BALL[side]);
                } else if let Some(&[prev, next]) = foot_phases[side].windows(2).find(|w| frame.time >= w[0].end && frame.time <= w[1].start) {
                    // Leave and return to the ground with zero vertical speed.
                    let span = (next.start - prev.end).max(1e-4);
                    let u = ((frame.time - prev.end) / span).clamp(0.0, 1.0);
                    let s = smooth(u);
                    let lift = 0.058 * (std::f32::consts::PI * u).sin().powi(2);
                    let sole_at = prev.at.lerp(next.at, s) + Vec3::Z * lift;
                    let normal = prev.normal.lerp(next.normal, s).normalize_or(Vec3::Z);
                    let rotation = Quat::from_rotation_arc(Vec3::Z, normal);
                    at = sole_at + rotation * (ankle.at - human.sole(&human.still, side)[0]);
                    turn = rotation * turn;
                }
                leg.reach(&human.skeleton, &mut pose, &mut posed, at, turn);
            }
            look.turn(human, &eyes, frame.head_gaze.map(|at| (at, 1.0)), 1.0 / self.fps, &mut pose, &mut posed);
            // Arc the hand on approach so a fully extended resting arm does not jerk the trunk down.
            for goal in &mut goals {
                if matches!(goal.part, Part::Hand(_)) {
                    goal.lifts = 0.12;
                }
            }
            whole::meet(human, &mut pose, &mut posed, &goals);
            ensure!(pose.bones().iter().all(|b| b.at.is_finite() && b.turn.is_finite() && b.scale.is_finite()), "invalid seed pose at {} s", frame.time);
            aims.push(frame.gaze.map_or([0.0; 8], |at| eyes.aim(human, &posed, at)));
            take.poses.push(pose);
            take.touches.push(touch);
        }
        for (i, name) in AIMS.iter().enumerate() {
            take.curves.insert((*name).to_owned(), aims.iter().map(|row| row[i]).collect());
        }
        Ok(take)
    }
}

fn floor() -> Surface {
    Surface { kind: SurfaceKind::Floor, at: Vec3::ZERO, normal: Vec3::Z, size: Vec2::splat(4.0) }
}

fn support(part: ContactPart, at: Vec3, end: f32, load_share: f32) -> Contact {
    Contact { part, at, normal: Vec3::Z, friction: 0.75, load_share, start: 0.0, end }
}

fn feet(duration: f32, share: f32) -> Vec<Contact> {
    vec![support(ContactPart::LeftFoot, Vec3::X * 0.12, duration, share), support(ContactPart::RightFoot, Vec3::NEG_X * 0.12, duration, share)]
}

fn target(part: TargetPart, at: Vec3, anticipation: f32, follow_through: f32) -> Target {
    Target { part, at, against: None, facing: None, anticipation, follow_through }
}

impl Score {
    /// Bend, secure a two-handed grip, lift and hold. Only the expected weight affects preparation.
    pub fn crate_lift(actual_kg: f32, expected_kg: f32) -> Self {
        let duration = 3.0;
        let grip = 1.0;
        let lift = 1.3;
        let stand = 2.5;
        let initial_at = Vec3::new(0.0, -0.36, 0.24);
        let size = Vec3::new(0.42, 0.32, 0.48);
        let effort = (expected_kg / 30.0).clamp(0.0, 1.0);
        let mut ready = Beat { time: Some(0.0), intent: "Brace both feet".into(), contacts: feet(duration, 0.5), energy: 0.25, ..Beat::default() };
        let mut grasp = Beat {
            span: Some([grip, lift]),
            intent: "Bend and secure both sides".into(),
            gaze: Some(initial_at),
            lead: 0.7,
            com_hint: Some(Vec3::new(0.0, -0.04, 0.63)),
            energy: 0.4 + 0.4 * effort,
            ..Beat::default()
        };
        let raise = Beat {
            time: Some(lift),
            intent: "Drive through the legs".into(),
            energy: 0.5 + 0.5 * effort,
            carry: vec![Carry { prop: "crate".into(), hands: vec![Side::Left, Side::Right], start: lift, end: duration, anticipation: lift - grip }],
            com_hint: Some(Vec3::new(0.0, -0.05, 0.68)),
            ..Beat::default()
        };
        let mut hold = Beat {
            span: Some([stand, duration]),
            intent: "Settle the load close to the trunk".into(),
            gaze: Some(Vec3::new(0.0, -2.0, 1.5)),
            lead: 0.45,
            energy: 0.2 + 0.45 * effort,
            com_hint: Some(Vec3::new(0.0, 0.0, 0.96)),
            ..Beat::default()
        };
        let rise = stand - lift;
        let hips = TargetPart::Hips;
        ready.targets.push(target(hips, Vec3::Z * 0.94, 0.0, grip));
        grasp.targets.push(target(hips, Vec3::new(0.0, 0.12, 0.54 - 0.06 * effort), grip, rise));
        hold.targets.push(target(hips, Vec3::new(0.0, 0.03, 0.93), rise, 0.0));
        for (side, sign) in [(Side::Left, 1.0), (Side::Right, -1.0)] {
            let offset = Vec3::X * (size.x * 0.5 * sign);
            let hand = TargetPart::Hand(side);
            grasp.targets.push(target(hand, initial_at + offset, 0.85, rise));
            hold.targets.push(target(hand, Vec3::new(0.0, -0.27, 1.02) + offset, rise, 0.0));
        }
        Self {
            about: "Lift a crate from the floor".into(),
            fps: fps(),
            duration,
            style: StyleProfile { effort, ..StyleProfile::neutral() },
            ground: vec![floor()],
            props: vec![Prop { id: "crate".into(), initial_at, size, actual_mass_kg: actual_kg, expected_mass_kg: Some(expected_kg) }],
            muscles: false,
            beats: vec![ready, grasp, raise, hold],
        }
    }

    /// Shift weight over the feet, unload a 45 cm seat and straighten.
    pub fn chair_rise(style: StyleProfile) -> Self {
        let duration = 2.8 - 1.4 * style.haste + style.fatigue;
        let lean = duration * 0.32;
        let stand = duration * 0.84;
        let seat = Vec3::new(0.0, 0.24, 0.45);
        let mut contacts = feet(duration, 0.16);
        contacts.push(support(ContactPart::Pelvis, seat, lean, 0.68));
        let hips = TargetPart::Hips;
        let seated = seat + Vec3::Z * SEATED_OFFSET;
        let shift = seated + Vec3::X * (0.06 * style.asymmetry);
        let upright = Vec3::Z * 0.94;
        let rise = stand - lean;
        Self {
            about: "Rise from a chair".into(),
            fps: fps(),
            duration,
            style,
            ground: vec![floor(), Surface { kind: SurfaceKind::Seat, at: seat, normal: Vec3::Z, size: Vec2::new(0.48, 0.44) }],
            props: vec![],
            muscles: false,
            beats: vec![
                Beat {
                    time: Some(0.0),
                    intent: "Sit with both heels planted".into(),
                    contacts,
                    targets: vec![target(hips, seated, 0.0, lean)],
                    com_hint: Some(seated),
                    energy: 0.15,
                    ..Beat::default()
                },
                Beat {
                    time: Some(lean),
                    intent: "Lean forward and unload the seat".into(),
                    gaze: Some(Vec3::new(0.0, -1.2, 0.8)),
                    lead: 0.24,
                    targets: vec![
                        target(hips, shift, lean, rise),
                        Target {
                            part: TargetPart::Chest,
                            at: Vec3::new(shift.x, -0.04 - 0.09 * style.fatigue, 0.93),
                            against: Some(Vec3::Y),
                            facing: None,
                            anticipation: lean,
                            follow_through: rise * (0.6 + 0.4 * style.spine_lag),
                        },
                    ],
                    com_hint: Some(Vec3::new(shift.x, 0.04, 0.68)),
                    energy: style.effort,
                    ..Beat::default()
                },
                Beat {
                    span: Some([stand, duration]),
                    intent: "Straighten and settle".into(),
                    gaze: Some(Vec3::new(0.0, -2.0, 1.6)),
                    lead: 0.35,
                    targets: vec![target(hips, upright, rise, 0.0)],
                    com_hint: Some(upright),
                    energy: 0.25,
                    ..Beat::default()
                },
            ],
        }
    }
}
