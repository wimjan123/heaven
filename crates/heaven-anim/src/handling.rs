//! Numbers that say whether hands really have hold of things: how far each pad is off, what slips, what goes through what, and whether
//! anything jumps when it changes hands.
//!
//! Every metric is computed directly on the final posed bones and prop transforms (never on solver claims), sampled four times per frame
//! interval so inter-frame faults are caught.

use std::{collections::BTreeMap, fmt};

use glam::{Quat, Vec2, Vec3};
use heaven_asset::{
    contact::Contact,
    ground::Ground,
    prop::{AnchorId, Hull, Prop, SlotId},
};
use serde::{Deserialize, Serialize};

use crate::{
    Human, LEFT, Place, Pose, Posed, RIGHT, Take,
    anatomy::{self, Limits},
    bed::Bed,
    clasp::{self, Between},
    clear::{self, BodyPart, BodyShape, HandShape, Pill},
    grasp,
    hold::{Finger, Fingers, Grip, Pivot},
    mass::GRAVITY,
    prop::{Mark, Marks, Parent, PropPose, Props, Somebody},
};

/// Sub-samples per frame interval (four steps between frames: 0, 1/4, 2/4, 3/4).
const SUB_STEPS: usize = 4;
/// Soft pad compression depth allowed on a prop that a finger is meant to hold, in metres (1.5 mm).
const SOFT_PAD_METERS: f32 = 0.0015;
/// Skin that is no further than this from a thing touches it, in metres.
const TOUCHES: f32 = 0.0025;
/// Small time tolerance around grasp and sheath endpoints, in seconds.
const TIME_EPS: f32 = 1e-5;
/// Maximum linear speed for a `Parent::World` prop to count as lying still, in m/s.
const STILL_SPEED: f32 = 0.02;
/// Maximum angular speed for a `Parent::World` prop to count as lying still, in rad/s.
const STILL_OMEGA: f32 = 0.2;
/// Pictures a second in which a fall is looked at.
const FALLS: f32 = 120.0;
/// Allowed acceleration deviation from gravity for a free-falling `Parent::World` prop, in m/s^2.
const GRAVITY_TOL: f32 = 1.5;

/// A thing no further than this over what is below it lies on that, in metres.
const LIES: f32 = 0.002;
/// A sole no further than this over a thing stands on it, in metres.
const STANDS: f32 = 0.004;
/// How steeply what a thing lies on may stand: the least that its normal goes up.
const BEARS: f32 = 0.2;
/// How far around a finger its soft side goes: the cosine of the angle from the middle of its pad, which is 60 degrees.
const PULP: f32 = 0.5;
/// How much two that only push have to push against each other to have a thing: the cosine of the angle, which is 60 degrees.
const AGAINST: f32 = 0.5;
/// How far up two have to push that carry a thing from below: the least that their ways go up.
const LIFTS: f32 = 0.7;
/// How far from the middle of her lips a thing may be that hangs in her mouth, in metres.
const LIPS: f32 = 0.012;
/// How far from a [`BodyShape`] a thing may be that somebody wears, in metres. That shape has no bust, belly or clothes.
const WORN: f32 = 0.10;

/// Seconds around the begin and the end of a hold of somebody in which a hand may not snap. One that begins or ends with the scene does not.
const SNAPS: f32 = 0.15;
const EDGE_EPS: f32 = 0.01;

/// Squares of the ground in which prints are looked at, in metres, and how often a second.
const SQUARE: f32 = 0.008;
const LOOKS: f32 = 15.0;
/// What went no further than this in so many seconds stands or lies there, in metres.
const STAYS: f32 = 0.003;
const STOOD: f32 = 0.25;
/// Nothing that is higher than this over ground that nobody touched stands or lies on it.
const NEAR: f32 = 0.02;

/// Metres a second below which a hand rests, and metres that it has to go for a reach.
const RESTS: f32 = 0.04;
const REACHES: f32 = 0.08;
/// The share of its highest speed that a hand has to lose and win back before that counts as another peak.
const DIP: f32 = 0.15;

/// One stretch in which some fingers have hold of a thing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grasped {
    pub who: usize,
    pub side: usize,
    pub prop: usize,
    pub anchor: AnchorId,
    pub grip: Grip,
    /// Seconds during which the grasp is closed.
    pub from: f32,
    pub until: f32,
    /// Whether the pad may roll or slide along the held surface, as on a wheel.
    pub rolls: bool,
}

impl Grasped {
    fn lasts(&self, t: f32) -> bool {
        t >= self.from - TIME_EPS && t <= self.until + TIME_EPS
    }
}

/// A thing in a slot of another one, until its tail is out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheathed {
    pub prop: usize,
    pub tail: AnchorId,
    pub carrier: usize,
    pub slot: SlotId,
    pub until: f32,
}

/// Everything needed to measure hand-object handling across a scene.
pub struct Scene<'a> {
    pub people: &'a [(&'a Human, &'a Take, Marks)],
    pub props: &'a Props,
    pub grasps: &'a [Grasped],
    pub sheathed: &'a [Sheathed],
    /// One set of per-axis joint limits for each person.
    pub limits: &'a [Limits],
}

/// What things that nobody holds lie on.
#[derive(Clone, Copy)]
pub struct World<'a> {
    /// How high the ground lies that nobody touched, in metres.
    pub ground: f32,
    /// The same at each place, for ground that is not flat.
    pub under: Option<&'a dyn Fn(Vec2) -> f32>,
    /// What it is made of when it gives way. Then feet and things have to be in the prints that `contacts` make.
    pub gives: Option<Ground>,
    /// What touched what. `source` is the number of the prop, as in a scene that was worked out, or another one for feet.
    pub contacts: &'a [Contact],
}

impl World<'_> {
    fn level(&self, at: Vec3) -> f32 {
        self.under.map_or(self.ground, |under| under(at.truncate()))
    }
}

/// Every number at every moment, for a picture or a curve. Each is the worst of all hands and things at that moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moments {
    /// Moments in a second.
    pub fps: f32,
    rows: BTreeMap<&'static str, Vec<f32>>,
}

impl Moments {
    /// A number by its name in [`METRICS`] at a second. 0 where nothing was measured.
    pub fn at(&self, metric: &str, second: f32) -> f32 {
        let row = self.rows.get(metric).map_or(&[][..], Vec::as_slice);
        row.get(((second * self.fps).round().max(0.0) as usize).min(row.len().saturating_sub(1))).copied().unwrap_or(0.0)
    }
}

/// One measured number: median (where meaningful), worst value, and where and when it was worst.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Worst {
    pub median: f32,
    pub worst: f32,
    pub who: Option<usize>,
    pub what: String,
    pub at: f32,
}

impl Worst {
    fn from_samples(mut values: Vec<f32>, worst: f32, who: Option<usize>, what: String, at: f32) -> Self {
        let median = if values.is_empty() {
            0.0
        } else {
            values.sort_by(f32::total_cmp);
            values[values.len() / 2]
        };
        Self { median, worst, who, what, at }
    }
}

/// Tracker accumulating values and remembering the worst sample.
struct Meter {
    fps: f32,
    row: Vec<f32>,
    values: Vec<f32>,
    worst: f32,
    who: Option<usize>,
    what: String,
    at: f32,
    seen: bool,
}

impl Meter {
    fn new(fps: f32, moments: usize) -> Self {
        Self { fps, row: vec![0.0; moments], values: Vec::new(), worst: 0.0, who: None, what: String::new(), at: 0.0, seen: false }
    }

    /// Only for that moment, and not for the worst of all.
    fn note(&mut self, value: f32, at: f32) {
        let last = self.row.len().saturating_sub(1);
        if let Some(it) = self.row.get_mut(((at * self.fps).round().max(0.0) as usize).min(last)) {
            *it = it.max(value);
        }
    }

    fn push(&mut self, value: f32, who: Option<usize>, what: impl FnOnce() -> String, at: f32) {
        // No number compares as too much, so it would pass every limit.
        let value = if value.is_nan() { f32::INFINITY } else { value };
        self.note(value, at);
        self.values.push(value);
        if !self.seen || value > self.worst {
            self.seen = true;
            self.worst = value;
            self.who = who;
            self.what = what();
            self.at = at;
        }
    }

    fn finish(self, name: &'static str, rows: &mut BTreeMap<&'static str, Vec<f32>>) -> Worst {
        rows.insert(name, self.row);
        Worst::from_samples(self.values, self.worst, self.who, self.what, self.at)
    }
}

/// Thresholds used by [`HandlingReport::faults`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HandlingLimits {
    /// Maximum pad gap (`pad_off` and `pad_in`), in mm.
    pub pad_gap: f32,
    /// Maximum pad slip within one non-rolling grasp, in mm.
    pub slip: f32,
    /// Maximum degrees that both pads of a pinch are away from pressing against each other. Beyond this they squeeze a thing out.
    pub opposed: f32,
    /// Maximum distance between the lines along which both pads of a pinch press, in mm. Pads give over about this much, and beyond it they
    /// turn a thing out of the hand.
    pub apart: f32,
    /// Maximum room between a palm and what it is said to hold, in mm.
    pub palm_off: f32,
    /// Maximum degrees that the two most opposite contacts of a palm grip are from pressing against each other. Skin that rubs holds a thing
    /// up to about 26 degrees off at each of them.
    pub open_grip: f32,
    /// Maximum interpenetration (`through`), in mm.
    pub through: f32,
    /// Maximum depth in a body, in mm. [`BodyShape`] is slim, so real skin is met some millimetres before this.
    pub body: f32,
    /// Maximum depth of two fingers of a hand in each other, in mm.
    pub fingers: f32,
    /// Maximum offset of a sheathed prop from its slot line or through the mouth wall, in mm.
    pub slot_off_mm: f32,
    /// Maximum angle of a sheathed prop off its slot line, in degrees.
    pub slot_off_deg: f32,
    /// Maximum position discontinuity at a change of parent, in mm.
    pub jump_mm: f32,
    /// Maximum rotation discontinuity at a change of parent, in degrees.
    pub jump_deg: f32,
    /// Maximum elbow height above both shoulder and hand in a forward reach, in metres.
    pub elbow: f32,
    /// Maximum degrees a wrist may exceed its per-axis anatomical limits.
    pub wrist: f32,
    /// Maximum degrees an ankle may exceed its per-axis anatomical limits.
    pub ankle: f32,
    /// Maximum degrees that a joint of a finger, an elbow or a knee may go beyond what it does.
    pub joints: f32,
    /// Maximum seconds a prop may be held by nothing.
    pub held_by_nothing: f32,
    /// Maximum jolt of a hand at the begin and the end of a hold of somebody, in mm for a thirtieth of a second.
    pub snap: f32,
    /// Maximum height of what stands or lies over the floor of its own print, and depth in that, in mm.
    pub over_print: f32,
    pub in_print: f32,
}

impl Default for HandlingLimits {
    fn default() -> Self {
        Self {
            pad_gap: 2.0,
            slip: 1.0,
            opposed: 20.0,
            apart: 4.0,
            palm_off: 3.0,
            open_grip: 60.0,
            through: 1.0,
            body: 3.0,
            fingers: 0.5,
            slot_off_mm: 0.5,
            slot_off_deg: 1.0,
            jump_mm: 0.5,
            jump_deg: 0.5,
            elbow: 0.10,
            wrist: 0.0,
            ankle: 0.0,
            joints: 0.5,
            held_by_nothing: 0.0,
            snap: 10.0,
            over_print: 10.0,
            in_print: 10.0,
        }
    }
}

/// One limit exceeded in a [`HandlingReport`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fault {
    pub metric: &'static str,
    pub who: Option<usize>,
    pub what: String,
    pub at: f32,
    pub value: f32,
    pub limit: f32,
    pub message: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}

/// Measured handling quality of a scene, each metric with where and when it was worst.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HandlingReport {
    /// Millimetres a holding pad is off the surface of what it holds, along its pressing direction.
    pub pad_off: Worst,
    /// Millimetres a holding pad is inside what it holds, along its pressing direction.
    pub pad_in: Worst,
    /// Millimetres a holding pad wanders over the held part within one non-rolling grasp.
    pub pad_slip: Worst,
    /// Degrees the two pads of a pinch are from pressing directly against each other.
    pub opposed: Worst,
    /// Millimetres between the lines along which the two pads of a pinch press. Two that are square to a flat thing and beside each other
    /// are opposed, and still turn it.
    pub apart: Worst,
    /// Millimetres of room between the palm and what it holds, for a grip with a palm.
    pub palm_off: Worst,
    /// Degrees that the two most opposite places where a palm and its fingers touch what they hold are from pressing against each other. When
    /// all of them push the same way, a thing falls out of a hand that touches it perfectly.
    pub open_grip: Worst,
    /// Millimetres any non-holding finger, palm, held prop or hand goes into something it should not touch,
    /// or a holding pad goes into what it holds beyond 1.5 mm.
    pub through: Worst,
    /// Millimetres a hand, a forearm or a thing goes into the body of somebody, as [`BodyShape`] says, also a foot into what it stands on or
    /// in. What is between lips may be [`clear::LIPS_DEEP`] in there.
    pub body: Worst,
    /// Millimetres two fingers of one hand go into each other, or a finger into its own palm.
    pub fingers: Worst,
    /// Millimetres a sheathed prop is off its slot line, or into the wall around the mouth.
    pub slot_off_mm: Worst,
    /// Degrees a sheathed prop is angled off its slot line.
    pub slot_off_deg: Worst,
    /// Millimetres of position jump at a change of parent, after removing motion just before and after.
    pub jump_mm: Worst,
    /// Degrees of rotation jump at a change of parent, after removing motion just before and after.
    pub jump_deg: Worst,
    /// Millimetres of largest 30 Hz second-difference jolt of any prop in its motion.
    pub flight_jolt: Worst,
    /// Metres an elbow stands above both shoulder and hand along the trunk when reaching forward.
    pub elbow: Worst,
    /// Degrees any wrist goes beyond its per-axis anatomical limits.
    pub wrist: Worst,
    /// Degrees of largest wrist turn between two pictures at 30 Hz.
    pub wrist_step: Worst,
    /// Degrees any ankle goes beyond its per-axis anatomical limits.
    pub ankle: Worst,
    /// Degrees a joint of a finger, an elbow or a knee goes beyond what it does.
    pub joints: Worst,
    /// Seconds a prop is parented to a hand without a covering grasp, to World while neither still nor in free fall, or to another prop or
    /// somebody without touching that. Whoever says what the [`World`] is also gets the seconds in which it hangs still in the air, or slides
    /// and rolls with nothing under it.
    pub held_by_nothing: Worst,
    /// Seconds in which somebody or something is nowhere, as its place is no number, and the length of a grasp or a slot that nothing was
    /// measured of: its time never comes, or it is about nobody or nothing.
    pub lost: Worst,
    /// Millimetres that a sole that stands, or the lowest place of a thing that lies, is over the floor of its print, in ground that gives way.
    pub over_print: Worst,
    /// Millimetres that such a sole or thing is in the ground below its print.
    pub in_print: Worst,
    /// Millimetres that the end of a finger or a wrist changes its way within a thirtieth of a second, on the somebody that it has, shortly
    /// before and after a hold of her begins and ends.
    pub snap: Worst,
    /// How often a hand gets faster and slower again on its way from one rest to the next. A natural reach has 1.
    pub reach_peaks: Worst,
    /// The largest change of the acceleration of a hand on such a way, from one thirtieth of a second to the next, in metres a second, a second,
    /// a second.
    pub reach_jerk: Worst,
}

/// One number of a [`HandlingReport`]: its name, what it counts, and how a sentence about it goes.
pub struct Metric {
    pub name: &'static str,
    pub unit: &'static str,
    says: &'static str,
    of: fn(&HandlingReport) -> &Worst,
    limit: fn(&HandlingLimits) -> Option<f32>,
}

impl Metric {
    pub fn of<'a>(&self, report: &'a HandlingReport) -> &'a Worst {
        (self.of)(report)
    }

    /// Nothing for a number that nobody has a limit for yet.
    pub fn limit(&self, limits: &HandlingLimits) -> Option<f32> {
        (self.limit)(limits)
    }

    pub fn find(name: &str) -> Option<&'static Self> {
        METRICS.iter().find(|it| it.name == name)
    }
}

macro_rules! metrics {
    ($($name:ident, $unit:literal, $says:literal, $limit:expr;)*) => {
        /// All numbers of a [`HandlingReport`], in the order in which anybody shows them.
        pub const METRICS: [Metric; [$($unit),*].len()] =
            [$(Metric { name: stringify!($name), unit: $unit, says: $says, of: |it| &it.$name, limit: $limit }),*];
    };
}

metrics! {
    pad_off, "mm", "is off by", |it| Some(it.pad_gap);
    pad_in, "mm", "is inside by", |it| Some(it.pad_gap);
    pad_slip, "mm", "slips", |it| Some(it.slip);
    opposed, "degrees", "is away from opposed by", |it| Some(it.opposed);
    apart, "mm", "presses beside itself by", |it| Some(it.apart);
    palm_off, "mm", "is off by", |it| Some(it.palm_off);
    open_grip, "degrees", "is open by", |it| Some(it.open_grip);
    through, "mm", "goes through by", |it| Some(it.through);
    body, "mm", "goes in by", |it| Some(it.body);
    fingers, "mm", "goes in by", |it| Some(it.fingers);
    slot_off_mm, "mm", "is off slot by", |it| Some(it.slot_off_mm);
    slot_off_deg, "degrees", "is angled off slot by", |it| Some(it.slot_off_deg);
    jump_mm, "mm", "jumps", |it| Some(it.jump_mm);
    jump_deg, "degrees", "turns abruptly by", |it| Some(it.jump_deg);
    flight_jolt, "mm", "jolts by", |_| None;
    elbow, "m", "rises above both shoulder and hand by", |it| Some(it.elbow);
    wrist, "degrees", "exceeds wrist limit by", |it| Some(it.wrist);
    wrist_step, "degrees", "steps", |_| None;
    ankle, "degrees", "exceeds ankle limit by", |it| Some(it.ankle);
    joints, "degrees", "goes too far by", |it| Some(it.joints);
    held_by_nothing, "s", "is held by nothing for", |it| Some(it.held_by_nothing);
    lost, "s", "is lost for", |_| Some(0.0);
    over_print, "mm", "hangs over its print by", |it| Some(it.over_print);
    in_print, "mm", "is under the floor of its print by", |it| Some(it.in_print);
    snap, "mm", "snaps by", |it| Some(it.snap);
    reach_peaks, "peaks", "goes in", |_| None;
    reach_jerk, "m/s3", "jerks", |_| None;
}

impl HandlingReport {
    /// Checks every metric against `limits` and returns a sentence for each fault naming who, what, when and how much.
    pub fn faults(&self, limits: &HandlingLimits) -> Vec<Fault> {
        let mut out = Vec::new();
        for metric in &METRICS {
            let (w, unit) = (metric.of(self), metric.unit);
            let Some(limit) = metric.limit(limits).filter(|limit| w.worst > *limit) else { continue };
            let who_prefix = match w.who {
                Some(person) if !w.what.starts_with("person ") => format!("person {person} "),
                _ => String::new(),
            };
            let what = if w.what.is_empty() { metric.name } else { &w.what };
            let message = format!("{who_prefix}{what} {} {:.2} {unit} at {:.2} s (limit {limit:.2} {unit})", metric.says, w.worst, w.at);
            out.push(Fault { metric: metric.name, who: w.who, what: w.what.clone(), at: w.at, value: w.worst, limit, message });
        }
        out
    }
}

impl fmt::Display for HandlingReport {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = |it: &Worst| if it.what.is_empty() { "none".to_owned() } else { it.what.clone() };
        let when = |it: &Worst| format!("{} at {:.2} s", what(it), it.at);
        let [off, inside, slip, opposed] = [&self.pad_off, &self.pad_in, &self.pad_slip, &self.opposed];
        writeln!(
            out,
            "pad gap: off {:.2} mm (median {:.2}, {}), in {:.2} mm (median {:.2}, {})",
            off.worst,
            off.median,
            when(off),
            inside.worst,
            inside.median,
            when(inside)
        )?;
        writeln!(
            out,
            "pad slip: {:.2} mm (median {:.2}, {}), pinch opposed: {:.1} deg (median {:.1}, {})",
            slip.worst,
            slip.median,
            when(slip),
            opposed.worst,
            opposed.median,
            when(opposed)
        )?;
        let mm = |it: &Worst| format!("{:.2} mm ({})", it.worst, when(it));
        let deg = |it: &Worst| format!("{:.2} deg ({})", it.worst, when(it));
        let beyond = |it: &Worst| format!("{:.1} deg beyond ({})", it.worst, when(it));
        writeln!(out, "through: {}, slot off: {} and {}", mm(&self.through), mm(&self.slot_off_mm), deg(&self.slot_off_deg))?;
        writeln!(out, "parent jump: {} and {}, flight jolt: {}", mm(&self.jump_mm), deg(&self.jump_deg), mm(&self.flight_jolt))?;
        let (step, held) = (&self.wrist_step, &self.held_by_nothing);
        write!(out, "elbow: {:.3} m ({}), ", self.elbow.worst, when(&self.elbow))?;
        write!(out, "wrist: {}, step {:.1} deg/30Hz ({}); ", beyond(&self.wrist), step.worst, when(step))?;
        writeln!(out, "ankle: {}; held by nothing: {:.3} s ({})", beyond(&self.ankle), held.worst, when(held))?;
        write!(out, "pinch apart: {}, palm off: {}, body: {}, ", mm(&self.apart), mm(&self.palm_off), mm(&self.body))?;
        write!(out, "fingers: {}, joints: {}, ", mm(&self.fingers), beyond(&self.joints))?;
        write!(out, "reach: {:.0} peaks ({}) and {:.0} m/s3", self.reach_peaks.worst, what(&self.reach_peaks), self.reach_jerk.worst)
    }
}

fn side_name(side: usize) -> &'static str {
    if side == LEFT { "left" } else { "right" }
}

/// Measures all handling metrics across a scene, sampling four times per frame interval. Nobody knows here what a thing in the world lies on,
/// so one that hangs still in the air counts as lying. [`measure_in`] finds those too.
#[must_use]
pub fn measure_handling(scene: &Scene) -> HandlingReport {
    measure_in(scene, None).0
}

/// The same with the ground and the contacts of the [`World`], and every number at every moment.
#[must_use]
pub fn measure_in(scene: &Scene, world: Option<&World>) -> (HandlingReport, Moments) {
    measure_between(scene, world, &Between::default())
}

/// The same for people who also have hold of each other, with what they wear.
#[must_use]
pub fn measure_between(scene: &Scene, world: Option<&World>, between: &Between) -> (HandlingReport, Moments) {
    let n_people = scene.people.len();
    let n_props = scene.props.len();

    let mut base_fps = 0.0f32;
    let mut end_time = 0.0f32;
    for (_, take, _) in scene.people {
        if take.fps.is_finite() && take.fps > base_fps {
            base_fps = take.fps;
        }
        end_time = end_time.max(take.seconds());
    }
    for p in 0..n_props {
        let track = scene.props.track(p);
        if track.fps().is_finite() && track.fps() > base_fps {
            base_fps = track.fps();
        }
        let dur = track.frames().saturating_sub(1) as f32 / track.fps();
        end_time = end_time.max(dur);
    }
    if base_fps <= 0.0 {
        base_fps = 30.0;
    }

    let total_frames = (end_time * base_fps).round() as usize;
    let total_samples = total_frames * SUB_STEPS + 1;
    let sub_fps = base_fps * SUB_STEPS as f32;
    let dt_sub = 1.0 / sub_fps;

    let mut times = Vec::with_capacity(total_samples);
    for i in 0..total_samples {
        times.push((i as f32 * dt_sub).min(end_time));
    }

    let mut poses: Vec<Pose> = scene.people.iter().map(|(human, _, _)| human.skeleton.rest()).collect();
    let mut poseds: Vec<Posed> = scene.people.iter().map(|(human, _, _)| human.still.clone()).collect();

    let meter = || Meter::new(sub_fps, total_samples);
    let mut m_pad_off = meter();
    let mut m_pad_in = meter();
    let mut m_opposed = meter();
    let mut m_apart = meter();
    let mut m_palm_off = meter();
    let mut m_open = meter();
    let mut m_through = meter();
    let mut m_body = meter();
    let mut m_fingers = meter();
    let mut m_slot_mm = meter();
    let mut m_slot_deg = meter();
    let mut m_elbow = meter();
    let mut m_wrist = meter();
    let mut m_ankle = meter();
    let mut m_joints = meter();

    // Slip traces: for each non-rolling grasp, per finger, store (local_point, second).
    let mut slip_traces: Vec<Vec<(Finger, Vec<(Vec3, f32)>)>> =
        scene.grasps.iter().map(|g| if g.rolls { Vec::new() } else { g.grip.fingers().iter().map(|f| (f, Vec::new())).collect() }).collect();

    let mut wrist_rel: Vec<[Vec<Quat>; 2]> = (0..n_people).map(|_| [Vec::with_capacity(total_samples), Vec::with_capacity(total_samples)]).collect();
    let mut prop_places: Vec<Vec<Place>> = (0..n_props).map(|_| Vec::with_capacity(total_samples)).collect();
    let mut carried: Vec<Vec<bool>> = (0..n_props).map(|_| Vec::with_capacity(total_samples)).collect();
    let mut prop_parents: Vec<Vec<Parent>> = (0..n_props).map(|_| Vec::with_capacity(total_samples)).collect();
    let mut lost = BTreeMap::<(bool, usize), (f32, f32)>::new();
    let mut prints = world.and_then(|world| Some(Prints::of(world, world.gives?, n_people, n_props, sub_fps)));
    let (mut m_over, mut m_under) = (meter(), meter());
    let mut seen = vec![false; scene.grasps.len()];
    let mut clasped = vec![false; between.clasps.len()];
    let mut clasp_slips: Vec<Vec<(Finger, Vec<(Vec3, f32)>)>> =
        between.clasps.iter().map(|it| it.grip.fingers().iter().map(|finger| (finger, Vec::new())).collect()).collect();
    let mut traces: Vec<Vec<[Vec3; 6]>> = vec![Vec::with_capacity(total_samples); between.clasps.len()];
    let mut slid = vec![false; scene.sheathed.len()];
    let mut prop_moves: Vec<Vec<Moved>> = (0..n_props).map(|_| Vec::with_capacity(total_samples)).collect();
    let mut hands_at: Vec<[Vec<Vec3>; 2]> = (0..n_people).map(|_| [Vec::with_capacity(total_samples), Vec::with_capacity(total_samples)]).collect();

    let mut hand_shapes: Vec<[HandShape; 2]> = Vec::with_capacity(n_people);
    let still_hands: Vec<[HandShape; 2]> =
        scene.people.iter().map(|(human, _, _)| [LEFT, RIGHT].map(|side| HandShape::of(human, &human.still, side))).collect();
    let mut bodies: Vec<BodyShape> = Vec::with_capacity(n_people);
    let mut prop_poses: Vec<PropPose> = Vec::with_capacity(n_props);
    let mut prop_sphere: Vec<(Vec3, f32)> = Vec::with_capacity(n_props);

    for &t in &times {
        for (who, (human, take, _)) in scene.people.iter().enumerate() {
            take.fill(t, &mut poses[who]);
            poses[who].place(&human.skeleton, &mut poseds[who]);
        }

        let stage: Vec<Somebody<'_>> =
            scene.people.iter().enumerate().map(|(who, (human, _, marks))| Somebody { human, posed: &poseds[who], marks: *marks }).collect();

        prop_poses.clear();
        prop_sphere.clear();
        for p in 0..n_props {
            let pp = scene.props.pose(p, t, &stage[..]);
            prop_sphere.push(clear::prop_bounds(scene.props.sheet(p), &pp));
            prop_places[p].push(pp.place);
            prop_parents[p].push(scene.props.track(p).parent(t));
            prop_poses.push(pp);
        }
        for p in 0..n_props {
            let rests = match prop_parents[p].last() {
                Some(Parent::World) => world.is_some_and(|world| rests_on_something(scene, world, &prop_poses, &prop_sphere, p, t)),
                Some(Parent::Prop(other, _)) => sheathed(scene, p, *other, t) || gap_between(scene, &prop_poses, p, *other) <= LIES,
                Some(Parent::Mark(who, mark)) => scene
                    .people
                    .get(*who)
                    .is_some_and(|(human, _, marks)| hangs_on(&BodyShape::of(human, &poseds[*who], *marks), *mark, scene.props.sheet(p), &prop_poses[p])),
                _ => false,
            };
            prop_moves[p].push(Moved::of(scene.props.sheet(p), &prop_poses[p], rests));
        }
        let nobody = poseds.iter().enumerate().filter(|(_, it)| !it.bones().iter().all(is_somewhere)).map(|(who, _)| (true, who));
        let nothing = prop_poses
            .iter()
            .enumerate()
            .filter(|(_, it)| !(is_somewhere(&it.place) && it.pieces.iter().all(is_somewhere) && it.joints.iter().all(|it| it.is_finite())));
        for it in nobody.chain(nothing.map(|(p, _)| (false, p))) {
            lost.entry(it).or_insert((0.0, t)).0 += dt_sub;
        }

        if let Some(prints) = &mut prints {
            for (what, who, off) in prints.look(scene, &poseds, &prop_poses, &prop_parents, t) {
                m_over.push((off[0] * 1000.0).max(0.0), who, || what.clone(), t);
                m_under.push((off[1] * 1000.0).max(0.0), who, || what.clone(), t);
            }
        }

        // 3. Build HandShapes and measure wrist & ankle limits (Metric 7).
        hand_shapes.clear();
        bodies.clear();
        for (who, (human, _, marks)) in scene.people.iter().enumerate() {
            let lim = scene.limits.get(who).copied().unwrap_or_default();
            let posed = &poseds[who];
            hand_shapes.push([HandShape::of(human, posed, 0), HandShape::of(human, posed, 1)]);
            bodies.push(BodyShape::of(human, posed, *marks));

            let chest = human.turned(posed, human.chest());
            let up = chest * Vec3::Z;
            for side in [0usize, 1usize] {
                let [shoulder, elbow, hand] = human.arm[side].joints(posed);
                if (hand - shoulder).dot(chest * crate::AHEAD) > 0. {
                    let lift = (elbow - shoulder).dot(up).min((elbow - hand).dot(up)).max(0.);
                    m_elbow.push(lift, Some(who), || format!("person {who} {} elbow", side_name(side)), t);
                }

                let w = anatomy::wrist(human, posed, side);
                let (w_over, w_axis) = worst_wrist_axis(&lim, &w);
                m_wrist.push(w_over, Some(who), || format!("person {who} {} wrist {w_axis}", side_name(side)), t);

                let a = anatomy::ankle(human, posed, side);
                let (a_over, a_axis) = worst_ankle_axis(&lim, &a);
                m_ankle.push(a_over, Some(who), || format!("person {who} {} ankle {a_axis}", side_name(side)), t);

                let fore_turn = human.turned(posed, human.arm[side].middle);
                let hand_turn = human.turned(posed, human.arm[side].end);
                wrist_rel[who][side].push((fore_turn.conjugate() * hand_turn).normalize());
                hands_at[who][side].push(posed.bone(human.arm[side].end).at);

                let (much, joint) = worst_joint(human, posed, side, &lim);
                m_joints.push(much, Some(who), || format!("person {who} {} {joint}", side_name(side)), t);
                match clear::crossed(&hand_shapes[who][side], &still_hands[who][side]) {
                    Some((deep, one, other)) => {
                        let other = other.map_or("palm", Finger::name);
                        m_fingers.push(deep * 1000.0, Some(who), || format!("person {who} {} {} into {other}", side_name(side), one.name()), t);
                    }
                    None => m_fingers.push(0.0, None, String::new, t),
                }
            }
        }

        // 4. Metrics 1, 2, 3: pad_gap (off & in), pad_slip traces, opposed. And who has each thing now, for metric 8.
        let mut holds = vec![false; n_props];
        let mut pushes: Vec<Vec<Vec3>> = vec![vec![]; n_props];
        for (gi, g) in scene.grasps.iter().enumerate() {
            if !g.lasts(t) {
                continue;
            }
            if g.who >= n_people || g.prop >= n_props || g.side > 1 {
                continue;
            }
            seen[gi] = true;
            let (human, _, _) = scene.people[g.who];
            let posed = &poseds[g.who];
            let prop = scene.props.sheet(g.prop);
            let ppose = &prop_poses[g.prop];
            let part_place = ppose.part(prop, prop.part_of(g.anchor));
            match g.grip {
                it if it.holds() => holds[g.prop] = true,
                Grip::Tip(finger) if prop.part_of(g.anchor).is_none() => pushes[g.prop].push(grasp::pad(human, posed, g.side, finger).out),
                Grip::Palm(_) if prop.part_of(g.anchor).is_none() => pushes[g.prop].push(grasp::palm(human, posed, g.side).1),
                _ => {}
            }

            let anchor_hulls = hulls_at_anchor(prop, ppose, g.anchor);

            let site = ppose.site(prop, g.anchor);
            let mut pads = [None; 5];
            for (fi, finger) in g.grip.fingers().iter().enumerate() {
                // Something round can lie against the curved end of a finger instead of the middle of its pad.
                let round = (site.round && matches!(g.grip, Grip::Pinch(..)))
                    .then(|| {
                        let last = hand_shapes[g.who][g.side].finger(finger).last()?;
                        on_pulp(last, grasp::flat_pad(human, posed, g.side, finger).out, &site, &anchor_hulls)
                    })
                    .flatten();
                let (pad, signed_m, surface_world) = round.unwrap_or_else(|| {
                    let pad = grasp::pad(human, posed, g.side, finger);
                    let (gap, on) = measure_pad_to_anchor(&pad, prop, ppose, g.anchor, &anchor_hulls);
                    (pad, gap, on)
                });
                pads[finger.index()] = Some(pad);
                let off_mm = (signed_m * 1000.0).max(0.0);
                let in_mm = (-signed_m * 1000.0).max(0.0);

                m_pad_off.push(off_mm, Some(g.who), || format!("person {} {} {} on prop {}", g.who, side_name(g.side), finger.name(), g.prop), t);
                m_pad_in.push(in_mm, Some(g.who), || format!("person {} {} {} on prop {}", g.who, side_name(g.side), finger.name(), g.prop), t);

                if !g.rolls {
                    let local_pt = world_to_local_point(&part_place, surface_world);
                    slip_traces[gi][fi].1.push((local_pt, t));
                }
            }

            if let Grip::Pinch(f1, f2) = g.grip
                && let (Some(p1), Some(p2)) = (pads[f1.index()], pads[f2.index()])
            {
                let angle_deg = (-p1.out.dot(p2.out)).clamp(-1.0, 1.0).acos().to_degrees();
                m_opposed.push(
                    angle_deg,
                    Some(g.who),
                    || format!("person {} {} pinch {}/{} on prop {}", g.who, side_name(g.side), f1.name(), f2.name(), g.prop),
                    t,
                );
                // Both press along the middle of their two ways, so what counts is how far they are beside each other square to that.
                let press = (p1.out - p2.out).normalize_or(p1.out);
                let across = p2.at - p1.at;
                let apart_mm = 1000.0 * (across - press * across.dot(press)).length();
                m_apart.push(
                    apart_mm,
                    Some(g.who),
                    || format!("person {} {} pinch {}/{} on prop {}", g.who, side_name(g.side), f1.name(), f2.name(), g.prop),
                    t,
                );
            }

            if let Grip::Palm(fingers) = g.grip {
                // Without fingers it only leans on something.
                if fingers.iter().next().is_some() {
                    let open = open_grip(&hand_shapes[g.who][g.side], fingers, prop, ppose);
                    m_open.push(open.to_degrees(), Some(g.who), || format!("person {} {} hand on prop {}", g.who, side_name(g.side), g.prop), t);
                }
                let room = room_to_anchor(hand_shapes[g.who][g.side].palm(), prop, ppose, g.anchor, &anchor_hulls);
                m_palm_off.push((room * 1000.0).max(0.0), Some(g.who), || format!("person {} {} palm on prop {}", g.who, side_name(g.side), g.prop), t);
            }
        }

        // 4b. The same for a hand that has somebody. Only the part that it has counts, with what she wears there.
        for (index, it) in between.clasps.iter().enumerate() {
            if it.who >= n_people || it.whose >= n_people || it.side > 1 {
                continue;
            }
            let ((human, _, _), (other, _, marks)) = (scene.people[it.who], scene.people[it.whose]);
            let (posed, held) = (&poseds[it.who], &poseds[it.whose]);
            traces[index].push(clasp::traced(it, (human, posed), (other, held)));
            if t < it.from - TIME_EPS || t > it.until + TIME_EPS {
                continue;
            }
            clasped[index] = true;
            let cover = between.worn(it.who).hands[it.side];
            let skin = it.spot.skin(other, held, marks, &between.worn(it.whose));
            let own = clasp::hulls(&skin);
            let hulls: Vec<_> = own.iter().map(|(hull, place)| (hull, *place)).collect();
            let carrier = it.spot.carrier(other, held);
            for (row, finger) in it.grip.fingers().iter().enumerate() {
                let (gap, on) = measure_pad(&covered(&grasp::pad(human, posed, it.side, finger), cover), &hulls);
                m_pad_off.push((gap * 1000.0).max(0.0), Some(it.who), || it.says(finger.name()), t);
                m_pad_in.push((-gap * 1000.0).max(0.0), Some(it.who), || it.says(finger.name()), t);
                clasp_slips[index][row].1.push((world_to_local_point(&carrier, on), t));
            }
            let hand = &hand_shapes[it.who][it.side];
            if let Grip::Palm(fingers) = it.grip {
                if fingers.has(Finger::Thumb) && it.spot.goes_round() {
                    m_open.push(open_clasp(hand, cover, fingers, &skin).to_degrees(), Some(it.who), || it.says("hand"), t);
                }
                let room = hand.palm().iter().flat_map(|a| skin.iter().map(move |b| clear::pills(a, b) - cover)).fold(f32::INFINITY, f32::min);
                m_palm_off.push((room * 1000.0).max(0.0), Some(it.who), || it.says("palm"), t);
            }
        }

        for (p, own) in carried.iter_mut().enumerate() {
            own.push(holds[p] || pushes[p].iter().enumerate().any(|(index, one)| pushes[p][index + 1..].iter().any(|other| carry(*one, *other))));
        }

        // 5. Metric 4: through (interpenetration).
        let mut frame_through = 0.0f32;
        let mut frame_who = None;
        let mut frame_what = String::new();
        let mut update_through = |depth_mm: f32, who: Option<usize>, what: &mut dyn FnMut() -> String| {
            if depth_mm > frame_through {
                frame_through = depth_mm;
                frame_who = who;
                frame_what = what();
            }
        };

        // 5a. Hand vs Prop.
        for who in 0..n_people {
            for side in [0usize, 1usize] {
                let hand = &hand_shapes[who][side];
                let (hc, hr) = hand.bounds();
                for p in 0..n_props {
                    let (pc, pr) = prop_sphere[p];
                    if hc.distance(pc) - hr - pr >= 0.0 {
                        continue;
                    }
                    let mut holding = Fingers::default();
                    let mut palm_holds = false;
                    for g in scene.grasps {
                        if g.who == who && g.side == side && g.prop == p && g.lasts(t) {
                            for f in g.grip.fingers().iter() {
                                holding = holding.with(f);
                            }
                            if matches!(g.grip, Grip::Palm(_)) {
                                palm_holds = true;
                            }
                        }
                    }

                    let prop = scene.props.sheet(p);
                    let ppose = &prop_poses[p];
                    clear::for_each_prop_hull(prop, ppose, |hull, place| {
                        let (sc, sr) = clear::hull_bounds(hull, &place);
                        if hc.distance(sc) - hr - sr >= 0.0 {
                            return;
                        }
                        let palm_allow = if palm_holds { SOFT_PAD_METERS } else { 0.0 };
                        for pill in hand.palm() {
                            let (bc, br) = pill.bounds();
                            if bc.distance(sc) - br - sr >= 0.0 {
                                continue;
                            }
                            let depth_mm = (-clear::between(pill, hull, &place).meters - palm_allow).max(0.0) * 1000.0;
                            if depth_mm > 0.0 {
                                update_through(depth_mm, Some(who), &mut || format!("person {who} {} palm into prop {p}", side_name(side)));
                            }
                        }
                        for finger in Finger::ALL {
                            let allow = if holding.has(finger) { SOFT_PAD_METERS } else { 0.0 };
                            for pill in hand.finger(finger) {
                                let (bc, br) = pill.bounds();
                                if bc.distance(sc) - br - sr >= 0.0 {
                                    continue;
                                }
                                let depth_mm = (-clear::between(pill, hull, &place).meters - allow).max(0.0) * 1000.0;
                                if depth_mm > 0.0 {
                                    update_through(depth_mm, Some(who), &mut || format!("person {who} {} {} into prop {p}", side_name(side), finger.name()));
                                }
                            }
                        }
                    });
                }
            }
        }

        // 5b. Hand vs Hand (same person and across people).
        for a_idx in 0..(n_people * 2) {
            let (wa, sa) = (a_idx / 2, a_idx % 2);
            let ha = &hand_shapes[wa][sa];
            let (ca, ra) = ha.bounds();
            for b_idx in (a_idx + 1)..(n_people * 2) {
                let (wb, sb) = (b_idx / 2, b_idx % 2);
                let hb = &hand_shapes[wb][sb];
                let (cb, rb) = hb.bounds();
                let thick = if wa == wb { 0.0 } else { between.worn(wa).hands[sa] + between.worn(wb).hands[sb] };
                if ca.distance(cb) - ra - rb >= thick {
                    continue;
                }
                let depth_mm = (thick - clear::hands(ha, hb)).max(0.0) * 1000.0;
                if depth_mm > 0.0 {
                    update_through(depth_mm, Some(wa), &mut || format!("person {wa} {} hand into person {wb} {} hand", side_name(sa), side_name(sb)));
                }
            }
        }

        // 5c. Prop vs Other Prop. What is in a slot of another one has numbers of its own.
        for a in 0..n_props {
            for b in (a + 1)..n_props {
                if sheathed(scene, a, b, t) || sheathed(scene, b, a, t) {
                    continue;
                }
                let (ca, ra) = prop_sphere[a];
                let (cb, rb) = prop_sphere[b];
                if ca.distance(cb) - ra - rb >= 0.0 {
                    continue;
                }
                let prop_a = scene.props.sheet(a);
                let prop_b = scene.props.sheet(b);
                clear::for_each_prop_hull(prop_a, &prop_poses[a], |ha, pa| {
                    let (sca, sra) = clear::hull_bounds(ha, &pa);
                    clear::for_each_prop_hull(prop_b, &prop_poses[b], |hb, pb| {
                        let (scb, srb) = clear::hull_bounds(hb, &pb);
                        if sca.distance(scb) - sra - srb >= 0.0 {
                            return;
                        }
                        let depth_mm = (-clear::hulls(ha, &pa, hb, &pb).meters).max(0.0) * 1000.0;
                        if depth_mm > 0.0 {
                            update_through(depth_mm, None, &mut || format!("prop {a} into prop {b}"));
                        }
                    });
                });
            }
        }

        // 5d. Things in the ground.
        if let Some(world) = world {
            for p in 0..n_props {
                clear::for_each_prop_hull(scene.props.sheet(p), &prop_poses[p], |hull, place| {
                    let low = clear::lowest(hull, &place);
                    let depth_mm = (world.level(low) - world.gives.map_or(0.0, |it| it.loose) - low.z) * 1000.0;
                    if depth_mm > 0.0 {
                        update_through(depth_mm, None, &mut || format!("prop {p} into the ground"));
                    }
                });
            }
        }

        m_through.push(frame_through, frame_who, || frame_what.clone(), t);

        // 5e. Hands, forearms and things that go into a body.
        let mut deepest = (0.0f32, None, String::new());
        let mut into = |deep: f32, who: Option<usize>, what: &dyn Fn() -> String| {
            if deep > deepest.0 {
                deepest = (deep, who, what());
            }
        };
        for (whose, body) in bodies.iter().enumerate() {
            let (body_at, body_wide) = body.bounds();
            for who in 0..n_people {
                for side in [LEFT, RIGHT] {
                    let hand = &hand_shapes[who][side];
                    let (at, wide) = hand.bounds();
                    let own = |part: BodyPart| who == whose && (part == BodyPart::Forearm(side) || part == BodyPart::UpperArm(side));
                    // What she wears lies around her own skin, and folds where she bends. So it only counts between two people.
                    let worn = [between.worn(who), between.worn(whose)];
                    let thick = |over: f32, part: BodyPart| if who == whose { 0.0 } else { over + worn[1].on(part) };
                    if at.distance(body_at) < wide + body_wide + 0.1 {
                        for &(part, ref pill) in body.pills().iter().filter(|it| !own(it.0)) {
                            let (pill_at, pill_wide) = pill.bounds();
                            let thick = thick(worn[0].hands[side], part);
                            if at.distance(pill_at) < wide + pill_wide + thick {
                                into(thick - hand.room_to(pill), Some(who), &|| {
                                    format!("person {who} {} hand into person {whose} {}", side_name(side), part.name())
                                });
                            }
                        }
                    }
                    for (_, fore) in bodies[who].pills().iter().filter(|it| it.0 == BodyPart::Forearm(side)) {
                        for (part, pill) in body.pills().iter().filter(|it| !own(it.0)) {
                            into(thick(worn[0].sleeves, *part) - clear::pills(fore, pill), Some(who), &|| {
                                format!("person {who} {} forearm into person {whose} {}", side_name(side), part.name())
                            });
                        }
                    }
                }
            }
            for p in 0..n_props {
                let (at, wide) = prop_sphere[p];
                // What she wears lies on her.
                let worn = matches!(scene.props.track(p).parent(t), Parent::Mark(who, mark) if who == whose && mark != Mark::Mouth);
                if worn || at.distance(body_at) >= wide + body_wide {
                    continue;
                }
                clear::for_each_prop_hull(scene.props.sheet(p), &prop_poses[p], |hull, place| {
                    let (hull_at, hull_wide) = clear::hull_bounds(hull, &place);
                    for (part, pill) in body.pills() {
                        let (pill_at, pill_wide) = pill.bounds();
                        if *part == BodyPart::Head || hull_at.distance(pill_at) >= hull_wide + pill_wide {
                            continue;
                        }
                        into(-clear::between(pill, hull, &place).meters, Some(whose), &|| format!("prop {p} into person {whose} {}", part.name()));
                    }
                    if hull_at.distance(body.mouth().at) < hull_wide + 0.25 {
                        into(body.into_head(hull, &place), Some(whose), &|| format!("prop {p} into person {whose} head"));
                    }
                });
            }
        }
        m_body.push(deepest.0 * 1000.0, deepest.1, || deepest.2.clone(), t);

        // 6. Metric 5: slot_off (mm and degrees).
        for (index, s) in scene.sheathed.iter().enumerate() {
            if t > s.until + TIME_EPS || s.prop >= n_props || s.carrier >= n_props {
                continue;
            }
            slid[index] = true;
            let (off_mm, angle_deg, hit_wall) =
                measure_slot(scene.props.sheet(s.prop), &prop_poses[s.prop], s.tail, scene.props.sheet(s.carrier), &prop_poses[s.carrier], s.slot);
            m_slot_mm.push(
                off_mm,
                None,
                || {
                    if hit_wall {
                        format!("prop {} into mouth wall of prop {}", s.prop, s.carrier)
                    } else {
                        format!("prop {} in slot of prop {}", s.prop, s.carrier)
                    }
                },
                t,
            );
            m_slot_deg.push(angle_deg, None, || format!("prop {} in slot of prop {}", s.prop, s.carrier), t);
        }
    }

    // Finish Metric 2: pad_slip from collected traces.
    let mut m_pad_slip = meter();
    for (gi, g) in scene.grasps.iter().enumerate() {
        if g.rolls {
            continue;
        }
        for (finger, pts) in &slip_traces[gi] {
            if pts.is_empty() {
                continue;
            }
            for (at, second) in pts {
                m_pad_slip.note(1000.0 * at.distance(pts[0].0), *second);
            }
            let (slip_m, at) = max_excursion(pts);
            m_pad_slip.push(slip_m * 1000.0, Some(g.who), || format!("person {} {} {} on prop {}", g.who, side_name(g.side), finger.name(), g.prop), at);
        }
    }

    for (it, slips) in between.clasps.iter().zip(&clasp_slips) {
        for (finger, pts) in slips.iter().filter(|it| !it.1.is_empty()) {
            for (at, second) in pts {
                m_pad_slip.note(1000.0 * at.distance(pts[0].0), *second);
            }
            let (slip, at) = max_excursion(pts);
            m_pad_slip.push(slip * 1000.0, Some(it.who), || it.says(finger.name()), at);
        }
    }

    // Finish Metric 6a: parent-switch jump (mm and degrees).
    let mut m_jump_mm = meter();
    let mut m_jump_deg = meter();
    for p in 0..n_props {
        let track = scene.props.track(p);
        let spans = track.spans();
        if spans.len() < 2 {
            continue;
        }
        let dt_frame = 1.0 / track.fps();
        for pair in spans.windows(2) {
            let (prev_span, next_span) = (&pair[0], &pair[1]);
            let t_k = next_span.first as f32 * dt_frame;

            let prev_dur = (prev_span.last() - prev_span.first) as f32 * dt_frame;
            let next_dur = (next_span.last() - next_span.first) as f32 * dt_frame;
            let delta_b = (0.25 * dt_frame).min(prev_dur * 0.5);
            let delta_a = (0.25 * dt_frame).min(next_dur * 0.5);
            let eps_b = (1e-4 * dt_frame).min(delta_b * 0.1);
            let eps_a = (1e-4 * dt_frame).min(delta_a * 0.1);

            let at_before = if prev_dur > 1e-6 && eps_b > 0.0 {
                let p0 = eval_prop_at(scene, p, t_k - delta_b, &mut poses, &mut poseds).place;
                let p1 = eval_prop_at(scene, p, t_k - eps_b, &mut poses, &mut poseds).place;
                extrapolate_place(p0, p1, eps_b / (delta_b - eps_b))
            } else {
                eval_prop_at(scene, p, (t_k - 1e-5 * dt_frame).max(0.0), &mut poses, &mut poseds).place
            };

            let at_after = if next_dur > 1e-6 && eps_a > 0.0 {
                let p1 = eval_prop_at(scene, p, t_k + eps_a, &mut poses, &mut poseds).place;
                let p2 = eval_prop_at(scene, p, t_k + delta_a, &mut poses, &mut poseds).place;
                extrapolate_place(p2, p1, eps_a / (delta_a - eps_a))
            } else {
                eval_prop_at(scene, p, t_k + 1e-5 * dt_frame, &mut poses, &mut poseds).place
            };

            let j_mm = 1000.0 * at_before.at.distance(at_after.at);
            let j_deg = quat_angle_deg(at_before.turn, at_after.turn);
            m_jump_mm.push(j_mm, None, || format!("prop {p} parent switch"), t_k);
            m_jump_deg.push(j_deg, None, || format!("prop {p} parent switch"), t_k);
        }
    }

    // Finish Metric 6b: largest jolt of each prop at 30 Hz (as measure.rs does for joints).
    let mut m_flight_jolt = meter();
    let step_30 = ((sub_fps / 30.0).round() as usize).max(1);
    for p in 0..n_props {
        let places = &prop_places[p];
        if places.len() <= 2 * step_30 {
            continue;
        }
        let mut best_prop_jolt = 0.0f32;
        let mut best_prop_at = 0.0f32;
        for i in step_30..(places.len() - step_30) {
            let jolt_mm = 1000.0 * (places[i + step_30].at - 2.0 * places[i].at + places[i - step_30].at).length();
            if jolt_mm > best_prop_jolt {
                best_prop_jolt = jolt_mm;
                best_prop_at = times[i];
            }
        }
        m_flight_jolt.push(best_prop_jolt, None, || format!("prop {p}"), best_prop_at);
    }

    // Finish Metric 6c: how suddenly a hand is on somebody, or off her again.
    let mut m_snap = meter();
    for (it, trace) in between.clasps.iter().zip(&traces) {
        for i in step_30..trace.len().saturating_sub(step_30) {
            let Some(edge) = [it.from, it.until].into_iter().find(|edge| *edge > EDGE_EPS && *edge < end_time - EDGE_EPS && (times[i] - edge).abs() <= SNAPS)
            else {
                continue;
            };
            let part = (0..6).map(|k| (trace[i + step_30][k] - 2.0 * trace[i][k] + trace[i - step_30][k]).length());
            let (worst, jolt) = part.enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
            let what = Finger::ALL.get(worst).map_or("hand", |it| it.name());
            m_snap.push(jolt * 1000.0, Some(it.who), || format!("{} {}", it.says(what), if edge == it.from { "coming" } else { "leaving" }), times[i]);
        }
    }

    // Finish Metric 7b: largest wrist turn between two pictures at 30 Hz.
    let mut m_wrist_step = meter();
    for who in 0..n_people {
        for side in [0usize, 1usize] {
            let qs = &wrist_rel[who][side];
            for i in 0..qs.len().saturating_sub(step_30) {
                let deg = quat_angle_deg(qs[i], qs[i + step_30]);
                m_wrist_step.push(deg, Some(who), || format!("person {who} {} wrist", side_name(side)), times[i + step_30]);
            }
        }
    }

    // Finish Metric 8: held_by_nothing (seconds).
    let mut m_held = meter();
    let weights: Vec<f32> = if total_samples <= 1 {
        vec![1.0 / base_fps]
    } else {
        (0..total_samples)
            .map(|i| {
                if i == 0 {
                    0.5 * (times[1] - times[0])
                } else if i + 1 == total_samples {
                    0.5 * (times[i] - times[i - 1])
                } else {
                    0.5 * (times[i + 1] - times[i - 1])
                }
            })
            .collect()
    };

    for p in 0..n_props {
        let track = scene.props.track(p);
        // A track finer than the fall that it is made of has straight pieces in it, so look over several of its frames.
        let frames = (track.fps() / FALLS).round().max(1.0);
        let dt_track = frames / track.fps();
        let stride = ((sub_fps * dt_track).round() as usize).max(1);
        let places = &prop_places[p];
        let parents = &prop_parents[p];
        let moves = &prop_moves[p];

        let mut bad_seconds = 0.0f32;
        let mut first_bad_at = 0.0f32;
        let mut first_reason = String::new();

        for i in 0..total_samples {
            let t = times[i];
            let bad = match parents[i] {
                Parent::Hand(who, side) => {
                    let on = |g: &&Grasped| g.prop == p && g.lasts(t);
                    let covered = scene.grasps.iter().filter(on).any(|g| g.who == who && g.side == side);
                    if !covered {
                        Some(format!("prop {p} on person {who} {} hand without grasp", side_name(side)))
                    } else if !carried[p][i] && !moves[i].rests {
                        Some(format!("prop {p} on person {who} {} hand that only pushes it", side_name(side)))
                    } else {
                        None
                    }
                }
                Parent::World => match world_motion(places, parents, moves, i, stride, dt_track, world.is_some()) {
                    Motion::Falls => None,
                    Motion::Lies if world.is_none() || moves[i].rests => None,
                    Motion::Lies => Some(format!("prop {p} hanging still in the air")),
                    Motion::Goes if moves[i].rests => None,
                    Motion::Goes => Some(format!("prop {p} floating in world")),
                },
                Parent::Prop(other, _) if !moves[i].rests && !carried[p][i] => Some(format!("prop {p} beside prop {other} that it is on")),
                Parent::Mark(who, mark) if !moves[i].rests && !carried[p][i] => Some(format!("prop {p} beside the {mark:?} of person {who}")),
                Parent::Prop(..) | Parent::Mark(..) => None,
            };

            if let Some(reason) = bad {
                if bad_seconds == 0.0 {
                    first_bad_at = t;
                    first_reason = reason;
                }
                bad_seconds += weights[i];
                m_held.note(bad_seconds, t);
            }
        }

        if bad_seconds > 0.0 {
            m_held.push(bad_seconds, None, || first_reason, first_bad_at);
        } else {
            m_held.values.push(0.0);
        }
    }

    // Whoever and whatever is nowhere, and what was said to happen and never did.
    let mut m_lost = meter();
    m_lost.values.push(0.0);
    for ((body, index), (seconds, at)) in lost {
        m_lost.push(seconds, body.then_some(index), || if body { format!("person {index}") } else { format!("prop {index}") }, at);
    }
    let long = |from: f32, until: f32| (until - from).max(1.0 / base_fps);
    for g in scene.grasps.iter().zip(&seen).filter(|it| !it.1).map(|it| it.0) {
        m_lost.push(long(g.from, g.until), Some(g.who), || format!("person {} {} hand on prop {}", g.who, side_name(g.side), g.prop), g.from);
    }
    for it in between.clasps.iter().zip(&clasped).filter(|it| !it.1).map(|it| it.0) {
        m_lost.push(long(it.from, it.until), Some(it.who), || it.says("hand"), it.from);
    }
    for s in scene.sheathed.iter().zip(&slid).filter(|it| !it.1).map(|it| it.0) {
        m_lost.push(long(0.0, s.until), None, || format!("prop {} in slot of prop {}", s.prop, s.carrier), 0.0);
    }

    // Metric 9: how hands go from one rest to the next.
    let mut m_peaks = meter();
    let mut m_jerk = meter();
    for who in 0..n_people {
        for side in [LEFT, RIGHT] {
            let at: Vec<Vec3> = hands_at[who][side].iter().step_by(SUB_STEPS).copied().collect();
            for way in reaches(&at, base_fps) {
                let second = way.at as f32 / base_fps;
                m_peaks.push(way.peaks as f32, Some(who), || format!("person {who} {} hand", side_name(side)), second);
                m_jerk.push(way.jerk, Some(who), || format!("person {who} {} hand", side_name(side)), way.jerk_at as f32 / base_fps);
            }
        }
    }

    let mut rows = BTreeMap::new();
    let mut done = |name: &'static str, meter: Meter| meter.finish(name, &mut rows);
    let report = HandlingReport {
        pad_off: done("pad_off", m_pad_off),
        pad_in: done("pad_in", m_pad_in),
        pad_slip: done("pad_slip", m_pad_slip),
        opposed: done("opposed", m_opposed),
        apart: done("apart", m_apart),
        palm_off: done("palm_off", m_palm_off),
        open_grip: done("open_grip", m_open),
        through: done("through", m_through),
        body: done("body", m_body),
        fingers: done("fingers", m_fingers),
        slot_off_mm: done("slot_off_mm", m_slot_mm),
        slot_off_deg: done("slot_off_deg", m_slot_deg),
        jump_mm: done("jump_mm", m_jump_mm),
        jump_deg: done("jump_deg", m_jump_deg),
        flight_jolt: done("flight_jolt", m_flight_jolt),
        elbow: done("elbow", m_elbow),
        wrist: done("wrist", m_wrist),
        wrist_step: done("wrist_step", m_wrist_step),
        ankle: done("ankle", m_ankle),
        joints: done("joints", m_joints),
        held_by_nothing: done("held_by_nothing", m_held),
        lost: done("lost", m_lost),
        over_print: done("over_print", m_over),
        in_print: done("in_print", m_under),
        snap: done("snap", m_snap),
        reach_peaks: done("reach_peaks", m_peaks),
        reach_jerk: done("reach_jerk", m_jerk),
    };
    (report, Moments { fps: sub_fps, rows })
}

/// Ground that gives way under a scene, and where every heel, ball and thing was of late.
struct Prints<'a> {
    bed: Bed,
    world: &'a World<'a>,
    /// Moments between two looks, and those in which something has to stay to stand there.
    every: usize,
    long: usize,
    soles: Vec<[[Vec<Vec3>; 2]; 2]>,
    things: Vec<Vec<Place>>,
}

impl<'a> Prints<'a> {
    fn of(world: &'a World<'a>, ground: Ground, people: usize, props: usize, fps: f32) -> Self {
        Self {
            bed: Bed::new(ground, SQUARE).with(world.contacts),
            world,
            every: ((fps / LOOKS).round() as usize).max(1),
            long: (STOOD * fps).ceil() as usize,
            soles: vec![Default::default(); people],
            things: vec![Vec::new(); props],
        }
    }

    /// Everything that stands or lies in the ground at the next moment: its name, whose it is, and how far it is over the floor of its print
    /// and in it, in metres.
    fn look(&mut self, scene: &Scene, poseds: &[Posed], poses: &[PropPose], parents: &[Vec<Parent>], t: f32) -> Vec<(String, Option<usize>, [f32; 2])> {
        for (own, ((human, _, _), posed)) in self.soles.iter_mut().zip(scene.people.iter().zip(poseds)) {
            for side in [LEFT, RIGHT] {
                own[side].iter_mut().zip(human.sole(posed, side)).for_each(|(all, at)| all.push(at));
            }
        }
        self.things.iter_mut().zip(poses).for_each(|(all, pose)| all.push(pose.place));
        let now = self.things.first().map(Vec::len).or_else(|| self.soles.first().map(|it| it[0][0].len())).unwrap_or(0);
        let mut out = Vec::new();
        if now <= self.long || !(now - 1).is_multiple_of(self.every) {
            return out;
        }
        self.bed.at(t);
        let since = now - 1 - self.long;
        // A foot of which any part is on a board stands on the board, also with a heel that hangs over it. What is only beside it bears nothing.
        let on_thing = |at: Vec3| {
            let point = Pill::new(at, at, 0.0);
            let mut on = false;
            for (prop, pose) in poses.iter().enumerate() {
                clear::for_each_prop_hull(scene.props.sheet(prop), pose, |hull, place| {
                    let gap = clear::between(&point, hull, &place);
                    on |= gap.meters < STANDS && gap.out.z >= BEARS;
                });
            }
            on
        };
        let borne: Vec<[bool; 2]> = scene
            .people
            .iter()
            .zip(poseds)
            .map(|((human, _, _), posed)| {
                [LEFT, RIGHT].map(|side| {
                    [Pivot::Heel, Pivot::Ball, Pivot::Toe].into_iter().any(|it| on_thing(it.point(human, posed, side)))
                        || human.sole(posed, side).into_iter().any(on_thing)
                })
            })
            .collect();
        for (who, own) in self.soles.iter().enumerate() {
            for (side, part, all) in [LEFT, RIGHT].into_iter().flat_map(|side| [("heel", &own[side][0]), ("ball", &own[side][1])].map(|it| (side, it.0, it.1)))
            {
                let at = all[now - 1];
                let level = self.world.level(at);
                if at.z > level + NEAR || all[since..].iter().any(|it| it.distance(at) > STAYS) || borne[who][side] {
                    continue;
                }
                let off = at.z - level - self.bed.high(at.truncate());
                out.push((format!("person {who} {} {part}", side_name(side)), Some(who), [off, -off]));
            }
        }
        for (prop, all) in self.things.iter().enumerate() {
            let (is, sheet) = (all[now - 1], scene.props.sheet(prop));
            let stays = |it: &Place| it.at.distance(is.at) < STAYS && quat_angle_rad(it.turn, is.turn) < 0.01;
            let alone = parents[prop][since..].iter().all(|it| *it == Parent::World);
            // What lies on another thing goes down with that.
            let on_other = || (0..poses.len()).any(|other| other != prop && lies_on(scene, poses, prop, other));
            if !alone || !all[since..].iter().all(stays) || on_other() {
                continue;
            }
            let middle = Moved::of(sheet, &poses[prop], false).middle.truncate();
            let (mut spots, mut under, mut low) = (Vec::new(), f32::NEG_INFINITY, f32::INFINITY);
            clear::for_each_prop_hull(sheet, &poses[prop], |hull, place| {
                for at in clear::spots_on(hull).into_iter().map(|at| place.point(at)) {
                    let level = self.world.level(at);
                    let off = at.z - level - self.bed.high(at.truncate());
                    spots.push((off, at.truncate() - middle));
                    (under, low) = (under.max(-off), low.min(at.z - level));
                }
            });
            if low < NEAR {
                out.push((format!("prop {prop}"), None, [bears(spots), under]));
            }
        }
        out
    }
}

/// How far a thing hangs over the ground, in metres, out of how far each spot of it does and where that is from under its middle: the least
/// height at which the spots that touch lie all around its middle. A board that only touches with one end falls over.
fn bears(mut spots: Vec<(f32, Vec2)>) -> f32 {
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    let holds = |many: usize| {
        let some = &spots[..many];
        if some.iter().any(|it| it.1.length() < 0.005) {
            return true;
        }
        let mut ways: Vec<f32> = some.iter().map(|it| it.1.to_angle()).collect();
        ways.sort_by(f32::total_cmp);
        let wrap = ways.first().zip(ways.last()).map_or(0.0, |(first, last)| first + std::f32::consts::TAU - last);
        let widest = ways.windows(2).map(|it| it[1] - it[0]).fold(wrap, f32::max);
        !ways.is_empty() && widest < std::f32::consts::PI
    };
    let (mut less, mut enough) = (0, spots.len());
    while enough - less > 1 {
        let many = (less + enough) / 2;
        if holds(many) { enough = many } else { less = many }
    }
    spots.get(enough.saturating_sub(1)).map_or(0.0, |it| it.0)
}

/// Whether a thing lies on another one.
fn lies_on(scene: &Scene, poses: &[PropPose], prop: usize, other: usize) -> bool {
    let mut lies = false;
    clear::for_each_prop_hull(scene.props.sheet(prop), &poses[prop], |hull, place| {
        let (at, wide) = clear::hull_bounds(hull, &place);
        clear::for_each_prop_hull(scene.props.sheet(other), &poses[other], |below, below_at| {
            let (under, reach) = clear::hull_bounds(below, &below_at);
            if !lies && at.distance(under) <= wide + reach + LIES {
                let gap = clear::hulls(hull, &place, below, &below_at);
                lies = gap.meters <= LIES && gap.out.z >= BEARS;
            }
        });
    });
    lies
}

fn is_somewhere(place: &Place) -> bool {
    place.at.is_finite() && place.turn.is_finite() && place.scale.is_finite()
}

/// Whether a thing is in a slot of another one.
fn sheathed(scene: &Scene, prop: usize, carrier: usize, t: f32) -> bool {
    scene.sheathed.iter().any(|it| it.prop == prop && it.carrier == carrier && t <= it.until + TIME_EPS)
}

/// Whether two that only push have a thing together: from both sides of it, or both from below.
fn carry(one: Vec3, other: Vec3) -> bool {
    one.dot(other) < -AGAINST || one.z.min(other.z) > LIFTS
}

/// Metres between two things. Less than nothing when they are in each other.
fn gap_between(scene: &Scene, poses: &[PropPose], one: usize, other: usize) -> f32 {
    let mut least = f32::INFINITY;
    clear::for_each_prop_hull(scene.props.sheet(one), &poses[one], |a, at_a| {
        clear::for_each_prop_hull(scene.props.sheet(other), &poses[other], |b, at_b| least = least.min(clear::hulls(a, &at_a, b, &at_b).meters));
    });
    least
}

/// Whether a thing is between the lips of somebody, or lies on the body that wears it.
fn hangs_on(body: &BodyShape, mark: Mark, prop: &Prop, pose: &PropPose) -> bool {
    let mouth = body.mouth().at;
    let mut hangs = false;
    clear::for_each_prop_hull(prop, pose, |hull, place| {
        hangs |= match mark {
            Mark::Mouth => clear::between(&Pill::new(mouth, mouth, 0.0), hull, &place).meters <= LIPS,
            _ => body.pills().iter().any(|(_, pill)| clear::between(pill, hull, &place).meters <= WORN),
        };
    });
    hangs
}

/// What decides about the motion of a thing by itself at one moment.
struct Moved {
    /// Where its weight is.
    middle: Vec3,
    /// Of every piece of something limp.
    pieces: Vec<Vec3>,
    /// Something bears it.
    rests: bool,
}

impl Moved {
    fn of(prop: &Prop, pose: &PropPose, rests: bool) -> Self {
        if let Some(hulls) = clear::limp_hulls(prop, pose) {
            let pieces: Vec<Vec3> = hulls.map(|it| it.1.at).collect();
            let middle = prop.pieces().iter().zip(&pieces).map(|(piece, at)| *at * piece.share).sum();
            return Self { middle, pieces, rests };
        }
        Self { middle: pose.place.point(prop.middle()), pieces: Vec::new(), rests }
    }
}

/// Whether the ground, another thing or a contact bears a thing.
fn rests_on_something(scene: &Scene, world: &World, poses: &[PropPose], spheres: &[(Vec3, f32)], p: usize, t: f32) -> bool {
    // A blow falls between two pictures, so one picture before and after it belong to it.
    let near = 1.0 / scene.props.track(p).fps().min(FALLS);
    if world.contacts.iter().any(|it| it.source as usize == p && t >= it.from - near && t <= it.until() + near) {
        return true;
    }
    let prop = scene.props.sheet(p);
    let mut rests = false;
    clear::for_each_prop_hull(prop, &poses[p], |hull, place| {
        let low = clear::lowest(hull, &place);
        rests |= low.z <= world.level(low) + LIES;
    });
    let near = |other: usize| spheres[p].0.distance(spheres[other].0) <= spheres[p].1 + spheres[other].1 + LIES;
    rests || (0..poses.len()).any(|other| other != p && near(other) && lies_on(scene, poses, p, other))
}

enum Motion {
    Lies,
    Falls,
    Goes,
}

/// What a `Parent::World` prop does at sample `i`. Uses the prop track's native frame stride `stride` so piecewise-linear `PropTrack::local`
/// interpolation evaluates exact parabolic gravity at every sub-frame. `sides` also looks at the moments only before and only after `i`,
/// which a fall that begins or ends there needs.
fn world_motion(places: &[Place], parents: &[Parent], moves: &[Moved], i: usize, stride: usize, dt_track: f32, sides: bool) -> Motion {
    let n = places.len();
    if n <= 1 {
        return Motion::Lies;
    }

    let mut start = i;
    while start > 0 && parents[start - 1] == Parent::World {
        start -= 1;
    }
    let mut end = i;
    while end + 1 < n && parents[end + 1] == Parent::World {
        end += 1;
    }
    if start == end {
        return Motion::Lies;
    }

    let (a, b) = (i.saturating_sub(stride).max(start), (i + stride).min(end));
    let dt = (b - a) as f32 / stride as f32 * dt_track;
    if dt <= 1e-6 {
        return Motion::Lies;
    }
    let far = moves[a].pieces.iter().zip(&moves[b].pieces).map(|(a, b)| a.distance(*b)).fold(moves[a].middle.distance(moves[b].middle), f32::max);
    let still = far / dt <= STILL_SPEED && quat_angle_rad(places[a].turn, places[b].turn) / dt <= STILL_OMEGA;

    // Check acceleration against GRAVITY using native frame stride `stride` strictly within `[start, end]`. A World span shorter than two
    // track frames has no second difference.
    let falls = |center: usize| {
        let center = center.clamp(start + stride, end - stride);
        let acc = (moves[center + stride].middle - 2.0 * moves[center].middle + moves[center - stride].middle) / (dt_track * dt_track);
        (acc - GRAVITY).length() <= GRAVITY_TOL
    };
    // At the top of a bounce it is still for a moment, and falls all the same. A fall ends or turns only at the ends of a stretch, or where
    // something bears it.
    let borne = moves[i.saturating_sub(stride)..=(i + stride).min(n - 1)].iter().any(|it| it.rests);
    let sides = sides && (borne || i <= start + stride || i + stride >= end);
    // Between two frames of its track there are only straight pieces, so there its own frames say more.
    let own = [i / stride * stride, i.div_ceil(stride) * stride];
    if end - start >= 2 * stride && (falls(i) || own.into_iter().any(falls) || (sides && (falls(i.saturating_sub(stride)) || falls(i + stride)))) {
        return Motion::Falls;
    }
    if still { Motion::Lies } else { Motion::Goes }
}

/// A hand on its way from one rest to the next.
struct Reached {
    peaks: usize,
    /// The frame in which it is fastest.
    at: usize,
    /// Metres a second, a second, a second, and the frame of it.
    jerk: f32,
    jerk_at: usize,
}

/// Every way of a hand that begins and ends at rest, out of where it is in each frame.
fn reaches(at: &[Vec3], fps: f32) -> Vec<Reached> {
    let step = ((fps / 30.0).round() as usize).max(1);
    let n = at.len();
    let speed: Vec<f32> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(step), (i + step).min(n - 1));
            if a == b { 0.0 } else { at[a].distance(at[b]) * fps / (b - a) as f32 }
        })
        .collect();
    let mut out = Vec::new();
    let mut first = 0;
    while first < n {
        if speed[first] <= RESTS {
            first += 1;
            continue;
        }
        let last = (first..n).take_while(|i| speed[*i] > RESTS).last().unwrap_or(first);
        let way = first..last + 1;
        let long: f32 = way.clone().map(|i| speed[i] / fps).sum();
        if first > 0 && last + 1 < n && long >= REACHES {
            let fastest = way.clone().max_by(|a, b| speed[*a].total_cmp(&speed[*b])).unwrap_or(first);
            let dip = DIP * speed[fastest];
            let (mut peaks, mut low, mut high, mut rises) = (0, 0.0f32, 0.0f32, true);
            for i in way.clone() {
                if rises {
                    high = high.max(speed[i]);
                    if speed[i] < high - dip && high > low + dip {
                        (peaks, low, rises) = (peaks + 1, speed[i], false);
                    }
                } else {
                    low = low.min(speed[i]);
                    if speed[i] > low + dip {
                        (high, rises) = (speed[i], true);
                    }
                }
            }
            peaks += usize::from(rises && high > low + dip);
            // It is hardest where a hand starts and stops, so what lies just around the way belongs to it.
            // Over the same time at any rate: between two pictures of a slow take there is no motion that anybody made.
            let fine = step;
            let dt = fine as f32 / fps;
            let jerk = |i: usize| (at[i + 2 * fine] - 3.0 * at[i + fine] + 3.0 * at[i] - at[i - fine]).length() / (dt * dt * dt);
            let around = first.saturating_sub(4 * fine).max(fine)..(last + 4 * fine).min(n.saturating_sub(2 * fine));
            let (jerk, jerk_at) = around.map(|i| (jerk(i), i)).fold((0.0, first), |a, b| if b.0 > a.0 { b } else { a });
            out.push(Reached { peaks, at: fastest, jerk, jerk_at });
        }
        first = last + 1;
    }
    out
}

/// The joint of an arm, a leg or a hand that goes furthest beyond what it does, in degrees, and its name.
fn worst_joint(human: &Human, posed: &Posed, side: usize, limits: &Limits) -> (f32, String) {
    let elbow = anatomy::beyond(anatomy::elbow(human, posed, side), limits.elbow_bends);
    let knee = anatomy::beyond(anatomy::knee(human, posed, side), limits.knee_bends);
    let mut worst = if knee > elbow { (knee, "knee".to_owned()) } else { (elbow, "elbow".to_owned()) };
    for finger in Finger::ALL {
        let Some(digit) = anatomy::finger(human, posed, side, finger) else { continue };
        let (much, joint) = limits.beyond_finger(finger, &digit);
        if much > worst.0 {
            worst = (much, format!("{} {joint}", finger.name()));
        }
    }
    worst
}

fn hulls_at_anchor<'a>(prop: &'a Prop, pose: &PropPose, anchor: AnchorId) -> Vec<(&'a Hull, Place)> {
    let site = pose.site(prop, anchor);
    let anchor_part = prop.part_of(anchor);
    let threshold = site.wide * 0.5 + 0.005;
    let pt_pill = Pill::new(site.place.at, site.place.at, 0.0);
    let mut all: Vec<(&Hull, Place)> = Vec::new();
    if let Some(hulls) = clear::limp_hulls(prop, pose) {
        all.extend(hulls);
    } else {
        let own = prop.solids().iter().filter(|it| it.1 == anchor_part);
        all.extend(own.map(|(solid, part)| (&solid.hull, Place::new(solid.at, solid.turn).within(&pose.part(prop, *part)))));
    }
    let near = |(hull, place): &(&Hull, Place)| clear::between(&pt_pill, hull, place).meters <= threshold;
    // An anchor beside its thing holds nothing, so then the thing itself counts, however far that is.
    if all.iter().any(near) {
        all.retain(near);
    }
    all
}

/// Where the last bone of a finger is nearest to something round, how many metres that is, and where on the thing: out of the bones and the
/// thing alone, and never out of what a hold was meant to be. Nothing when that is not on the soft side of the finger, as a nail holds nothing.
fn on_pulp(last: &Pill, belly: Vec3, site: &crate::hold::Site, hulls: &[(&Hull, Place)]) -> Option<(grasp::Pad, f32, Vec3)> {
    let nearest = hulls.iter().map(|(hull, place)| clear::between(last, hull, place)).min_by(|a, b| a.meters.total_cmp(&b.meters));
    let gap = nearest.unwrap_or_else(|| {
        let (hull, place) = round_anchor(site);
        clear::between(last, &hull, &place)
    });
    let pad = grasp::Pad { at: gap.on + gap.out * gap.meters, out: -gap.out, deep: last.radius };
    (pad.out.dot(belly) >= PULP).then_some((pad, gap.meters, gap.on))
}

fn round_anchor(site: &crate::hold::Site) -> (Hull, Place) {
    let hull = Hull::Round(site.wide * 0.5, (site.long * 0.5).max(site.wide * 0.5));
    // The local Z of a cylinder lies along the local X of the anchor.
    let place = Place::new(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)).within(&site.place);
    (hull, place)
}

/// The same as [`measure_pad_to_anchor`] on these hulls.
fn measure_pad(pad: &grasp::Pad, hulls: &[(&Hull, Place)]) -> (f32, Vec3) {
    let (off, on) = ray_or_closest_union(pad.at, pad.out, hulls);
    // Where it is nearest it has to be under the pad. A nail that touches is as far off as a finger is thick.
    // Out of the bone, as the skin itself can be inside a thin wall, and then the way out of that wall says nothing.
    let bone = pad.at - pad.out * pad.deep;
    let point = Pill::new(bone, bone, 0.0);
    let nearest = hulls.iter().map(|(hull, place)| clear::between(&point, hull, place)).min_by(|a, b| a.meters.total_cmp(&b.meters));
    let faces = nearest.map_or(1.0, |it| -it.out.dot(pad.out));
    let past = (PULP - faces).max(0.0) * 2.0 * pad.deep;
    (if past > 0.0 { off.abs() + past } else { off }, on)
}

/// Metres that a pad with a cover this thick is off the skin and cloth of somebody along the way it presses, and less than nothing inside.
#[must_use]
pub fn pad_on_skin(pad: &grasp::Pad, cover: f32, skin: &[Pill]) -> f32 {
    let hulls = clasp::hulls(skin);
    measure_pad(&covered(pad, cover), &hulls.iter().map(|(hull, place)| (hull, *place)).collect::<Vec<_>>()).0
}

fn covered(pad: &grasp::Pad, cover: f32) -> grasp::Pad {
    grasp::Pad { at: pad.at + pad.out * cover, deep: pad.deep + cover, ..*pad }
}

/// The same as [`open_grip`] for a hand on somebody. `cover` is how thick that hand is over its skin.
#[must_use]
pub fn open_clasp(hand: &HandShape, cover: f32, fingers: Fingers, skin: &[Pill]) -> f32 {
    let mut ways: Vec<Vec3> = Vec::new();
    let hulls = clasp::hulls(skin);
    for pill in hand.palm().iter().chain(fingers.iter().flat_map(|it| hand.finger(it))) {
        for (hull, place) in &hulls {
            let gap = clear::between(&pill.thicker(cover), hull, place);
            if gap.meters < TOUCHES {
                ways.push(-gap.out);
            }
        }
    }
    opposite(&ways)
}

/// Signed distance along `pad.out` from `pad.at` to the held surface (`> 0` off, `< 0` inside),
/// and the corresponding surface point in world space.
fn measure_pad_to_anchor(pad: &grasp::Pad, prop: &Prop, pose: &PropPose, anchor: AnchorId, anchor_hulls: &[(&Hull, Place)]) -> (f32, Vec3) {
    if !anchor_hulls.is_empty() {
        return measure_pad(pad, anchor_hulls);
    }

    // Fallback: use the anchor itself with its `wide`, `long`, and `round`.
    let site = pose.site(prop, anchor);
    if site.wide > 1e-6 {
        if site.round {
            let (hull, place) = round_anchor(&site);
            return ray_or_closest_union(pad.at, pad.out, &[(&hull, place)]);
        } else {
            let half_xy = (site.long * 0.5).max(0.01);
            let hull = Hull::Box(Vec3::new(half_xy, half_xy, site.wide * 0.5));
            return ray_or_closest_union(pad.at, pad.out, &[(&hull, site.place)]);
        }
    }

    // Flat anchor (`wide == 0`): surface is z = 0 in `site.place`.
    let inv_turn = site.place.turn.conjugate();
    let local_at = world_to_local_point(&site.place, pad.at);
    let local_dir = (inv_turn * pad.out).normalize_or(Vec3::NEG_Z);
    let (signed_m, local_on) = clear::ray_flat_anchor(local_at, local_dir, site.long * 0.5);
    (signed_m, site.place.point(local_on))
}

/// Metres that a pad is off the thing at an anchor along the way it presses, and less than nothing inside: what `pad_off` and `pad_in` of a
/// [`HandlingReport`] are made of.
#[must_use]
pub fn pad_gap(pad: &grasp::Pad, prop: &Prop, pose: &PropPose, anchor: AnchorId) -> f32 {
    measure_pad_to_anchor(pad, prop, pose, anchor, &hulls_at_anchor(prop, pose, anchor)).0
}

/// Radians that the two most opposite contacts of a palm and some fingers with a thing are from pressing against each other: what `open_grip`
/// of a [`HandlingReport`] is made of. Half a turn when it touches in less than two places.
#[must_use]
pub fn open_grip(hand: &HandShape, fingers: Fingers, prop: &Prop, pose: &PropPose) -> f32 {
    let mut ways: Vec<Vec3> = Vec::new();
    for pill in hand.palm().iter().chain(fingers.iter().flat_map(|it| hand.finger(it))) {
        clear::for_each_prop_hull(prop, pose, |hull, place| {
            let gap = clear::between(pill, hull, &place);
            if gap.meters < TOUCHES {
                ways.push(-gap.out);
            }
        });
    }
    opposite(&ways)
}

/// How far the two most opposite of some ways are from being opposite, in radians.
fn opposite(ways: &[Vec3]) -> f32 {
    let mut least = std::f32::consts::PI;
    for (index, one) in ways.iter().enumerate() {
        for other in &ways[index + 1..] {
            least = least.min((-one.dot(*other)).clamp(-1.0, 1.0).acos());
        }
    }
    least
}

/// Metres of room between some pills and what an anchor stands for. Less than nothing inside.
fn room_to_anchor(pills: &[Pill], prop: &Prop, pose: &PropPose, anchor: AnchorId, anchor_hulls: &[(&Hull, Place)]) -> f32 {
    let nearest = |hull: &Hull, place: &Place| pills.iter().map(|pill| clear::between(pill, hull, place).meters).fold(f32::INFINITY, f32::min);
    if !anchor_hulls.is_empty() {
        return anchor_hulls.iter().map(|(hull, place)| nearest(hull, place)).fold(f32::INFINITY, f32::min);
    }
    let site = pose.site(prop, anchor);
    let half = (site.wide * 0.5).max(1e-4);
    let long = (site.long * 0.5).max(0.01);
    if site.round {
        let place = Place::new(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)).within(&site.place);
        return nearest(&Hull::Round(half, long), &place);
    }
    nearest(&Hull::Box(Vec3::new(long, long, half)), &site.place)
}

fn ray_or_closest_union(origin: Vec3, dir: Vec3, hulls: &[(&Hull, Place)]) -> (f32, Vec3) {
    let mut intervals: Vec<[f32; 2]> = Vec::with_capacity(hulls.len());
    for &(hull, ref place) in hulls {
        if let Some(hit) = clear::ray_hull(origin, dir, hull, place) {
            intervals.push(hit);
        }
    }
    if !intervals.is_empty() {
        intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut merged: Vec<[f32; 2]> = Vec::with_capacity(intervals.len());
        for iv in intervals {
            if let Some(last) = merged.last_mut() {
                if iv[0] <= last[1] + 1e-6 {
                    last[1] = last[1].max(iv[1]);
                    continue;
                }
            }
            merged.push(iv);
        }

        // Case 1: origin is inside a hull along the pressing ray -> penetration is `-enter` (negative).
        for &[enter, exit] in &merged {
            if enter <= 0.0 && exit >= 0.0 {
                return (enter, origin + dir * enter);
            }
        }
        // Case 2: nearest hit ahead of the pad along `dir`.
        if let Some(&[enter, _]) = merged.iter().find(|iv| iv[0] > 0.0) {
            return (enter, origin + dir * enter);
        }
    }

    // Ray misses or prop is behind the pad: fall back to exact closest point distance (positive = off).
    let pt_pill = Pill::new(origin, origin, 0.0);
    let mut best_d = f32::INFINITY;
    let mut best_on = origin;
    for &(hull, ref place) in hulls {
        let g = clear::between(&pt_pill, hull, place);
        let d = g.meters.max(0.0);
        if d < best_d {
            best_d = d;
            best_on = g.on;
        }
    }
    (best_d, best_on)
}

fn world_to_local_point(place: &Place, world: Vec3) -> Vec3 {
    place.turn.conjugate() * (world - place.at) / place.scale
}

/// Exact maximum pairwise distance (diameter) of a sequence of 3D points, returning `(metres, time_of_furthest)`.
fn max_excursion(pts: &[(Vec3, f32)]) -> (f32, f32) {
    if pts.len() < 2 {
        return (0.0, pts.first().map_or(0.0, |p| p.1));
    }
    let mut best_d2 = 0.0f32;
    let mut best_at = pts[0].1;

    if pts.len() <= 512 {
        for i in 0..pts.len() {
            let pi = pts[i].0;
            for j in (i + 1)..pts.len() {
                let d2 = pi.distance_squared(pts[j].0);
                if d2 > best_d2 {
                    best_d2 = d2;
                    best_at = pts[j].1;
                }
            }
        }
    } else {
        // Collect extreme points along 13 fixed directions + start/end, then check all pairs against every point.
        const DIRS: [Vec3; 13] = [
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(0.0, 1.0, 1.0),
            Vec3::new(0.0, 1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, -1.0),
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(-1.0, 1.0, 1.0),
        ];
        let mut pivots = Vec::with_capacity(28);
        pivots.push(0usize);
        pivots.push(pts.len() - 1);
        for d in DIRS {
            let (mut lo_i, mut hi_i) = (0usize, 0usize);
            let (mut lo_v, mut hi_v) = (f32::INFINITY, f32::NEG_INFINITY);
            for (k, &(p, _)) in pts.iter().enumerate() {
                let v = p.dot(d);
                if v < lo_v {
                    lo_v = v;
                    lo_i = k;
                }
                if v > hi_v {
                    hi_v = v;
                    hi_i = k;
                }
            }
            pivots.push(lo_i);
            pivots.push(hi_i);
        }
        pivots.sort_unstable();
        pivots.dedup();
        for &pi_idx in &pivots {
            let pi = pts[pi_idx].0;
            for (j, &(pj, tj)) in pts.iter().enumerate() {
                let d2 = pi.distance_squared(pj);
                if d2 > best_d2 {
                    best_d2 = d2;
                    best_at = if j >= pi_idx { tj } else { pts[pi_idx].1 };
                }
            }
        }
    }
    (best_d2.sqrt(), best_at)
}

fn measure_slot(prop: &Prop, prop_pose: &PropPose, tail: AnchorId, carrier: &Prop, carrier_pose: &PropPose, slot: SlotId) -> (f32, f32, bool) {
    let slot_def = carrier.at_slot(slot);
    let slot_place = Place::new(slot_def.at, slot_def.turn()).within(&carrier_pose.part(carrier, carrier.part_of_slot(slot)));

    let tail_site = prop_pose.site(prop, tail);
    let tail_local = tail_site.place.against(&slot_place);
    let line_off_mm = 1000.0 * tail_local.at.x.hypot(tail_local.at.y);
    let along_local = (tail_local.turn * Vec3::X).normalize_or(Vec3::Z);
    // The end of a thing looks out of its slot, so one that is upside down is off by a half turn.
    let angle_deg = along_local.z.clamp(-1.0, 1.0).acos().to_degrees();

    // Check whether the prop's hull passes through any of the four walls around the mouth (`z in [-deep, 0]`).
    let hu = slot_def.size.x * 0.5;
    let hv = slot_def.size.y * 0.5;
    let hz = slot_def.deep * 0.5;
    let thick = 0.25f32;
    let walls = [
        (Hull::Box(Vec3::new(thick * 0.5, hv + thick, hz)), Place::new(Vec3::new(hu + thick * 0.5, 0.0, -hz), Quat::IDENTITY).within(&slot_place)),
        (Hull::Box(Vec3::new(thick * 0.5, hv + thick, hz)), Place::new(Vec3::new(-(hu + thick * 0.5), 0.0, -hz), Quat::IDENTITY).within(&slot_place)),
        (Hull::Box(Vec3::new(hu + thick, thick * 0.5, hz)), Place::new(Vec3::new(0.0, hv + thick * 0.5, -hz), Quat::IDENTITY).within(&slot_place)),
        (Hull::Box(Vec3::new(hu + thick, thick * 0.5, hz)), Place::new(Vec3::new(0.0, -(hv + thick * 0.5), -hz), Quat::IDENTITY).within(&slot_place)),
    ];

    let mut wall_mm = 0.0f32;
    clear::for_each_prop_hull(prop, prop_pose, |hull, place| {
        let (hc, hr) = clear::hull_bounds(hull, &place);
        for (wall_hull, wall_place) in &walls {
            let (wc, wr) = clear::hull_bounds(wall_hull, wall_place);
            if hc.distance(wc) - hr - wr >= 0.0 {
                continue;
            }
            let pen = (-clear::hulls(hull, &place, wall_hull, wall_place).meters).max(0.0) * 1000.0;
            wall_mm = wall_mm.max(pen);
        }
    });

    if wall_mm > line_off_mm { (wall_mm, angle_deg, true) } else { (line_off_mm, angle_deg, false) }
}

fn eval_prop_at(scene: &Scene, prop: usize, second: f32, poses: &mut [Pose], poseds: &mut [Posed]) -> PropPose {
    for (who, (human, take, _)) in scene.people.iter().enumerate() {
        take.fill(second, &mut poses[who]);
        poses[who].place(&human.skeleton, &mut poseds[who]);
    }
    let stage: Vec<Somebody<'_>> =
        scene.people.iter().enumerate().map(|(who, (human, _, marks))| Somebody { human, posed: &poseds[who], marks: *marks }).collect();
    scene.props.pose(prop, second, &stage[..])
}

fn extrapolate_place(from: Place, to: Place, ratio: f32) -> Place {
    let at = to.at + (to.at - from.at) * ratio;
    let dq = (to.turn * from.turn.conjugate()).normalize();
    let dq = if dq.w < 0.0 { -dq } else { dq };
    let (axis, angle) = dq.to_axis_angle();
    let turn = (Quat::from_axis_angle(axis, angle * ratio) * to.turn).normalize();
    Place { at, turn, scale: to.scale }
}

fn quat_angle_rad(a: Quat, b: Quat) -> f32 {
    2.0 * a.normalize().dot(b.normalize()).abs().clamp(0.0, 1.0).acos()
}

fn quat_angle_deg(a: Quat, b: Quat) -> f32 {
    quat_angle_rad(a, b).to_degrees()
}

fn worst_wrist_axis(lim: &Limits, w: &anatomy::Wrist) -> (f32, &'static str) {
    let b = anatomy::beyond(w.bends, lim.wrist_bends);
    let l = anatomy::beyond(w.leans, lim.wrist_leans);
    let t = w.twists.map_or(0.0, |v| anatomy::beyond(v, lim.wrist_twists));
    if b >= l && b >= t {
        (b, "bends")
    } else if l >= t {
        (l, "leans")
    } else {
        (t, "twists")
    }
}

fn worst_ankle_axis(lim: &Limits, a: &anatomy::Ankle) -> (f32, &'static str) {
    let b = anatomy::beyond(a.bends, lim.ankle_bends);
    let t = anatomy::beyond(a.tilts, lim.ankle_tilts);
    if b >= t { (b, "bends") } else { (t, "tilts") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nail_holds_nothing() {
        let last = Pill::new(Vec3::ZERO, Vec3::X * 0.012, 0.007);
        let site = crate::hold::Site { place: Place::new(Vec3::ZERO, Quat::IDENTITY), wide: 0.008, long: 0.02, round: true };
        let rod = Hull::Round(0.004, 0.04);
        // The rod lies across the end of the finger, that many degrees around it from the middle of its pad.
        let found = |degrees: f32| {
            let way = Quat::from_rotation_x(degrees.to_radians()) * Vec3::NEG_Z;
            let place = Place::new(Vec3::X * 0.006 + way * 0.0115, Quat::from_rotation_arc(Vec3::Z, way.cross(Vec3::X)));
            on_pulp(&last, Vec3::NEG_Z, &site, &[(&rod, place)]).map(|it| it.1 * 1000.0)
        };
        for degrees in [0.0, 30.0, -50.0] {
            assert!(found(degrees).is_some_and(|gap| (gap - 0.5).abs() < 0.01), "{degrees}: {:?}", found(degrees));
        }
        for degrees in [75.0, -90.0, 180.0] {
            assert_eq!(found(degrees), None, "{degrees}");
        }
    }
}
