//! Muscles between what a body is told to do and what it does. Any motion goes in as a goal, and out comes what somebody with this
//! weight and this strength makes of it: a head that comes after the chest, a stop that swings on, and a push that she has to catch.
//!
//! The body is the tree of [`BodyMass`]: hips that move freely with fifteen joints on them. Each step solves the whole tree at once with
//! the articulated bodies of R. Featherstone, "Rigid Body Dynamics Algorithms" (2008), so a hand that snaps pulls at the hips as well.
//! The muscles are the stable PD of J. Tan, K. Liu and G. Turk, "Stable Proportional-Derivative Controllers" (2011): they answer to where
//! a joint will be at the end of the step. That only adds to the inertia of a joint, and the ground does the same to a foot. Neither can
//! blow up, however stiff it is.
//!
//! A game moves somebody along a path that no muscle would choose, and a chair or a wall is not in a pose. So there is a hand at the hips
//! after all. It gives what the goal itself asks for beyond what its feet could give, and it draws the hips back to their path as a soft
//! spring does. Somebody who stands has nothing of it.
//!
//! The numbers inside are doubles, because stiff ground a few hundred metres from the middle of the world leaves too little of a single.

use std::array::from_fn;

use glam::{DMat3, DQuat, DVec2, DVec3, Quat, Vec2, Vec3};

use crate::{
    BodyMass, Human, LEFT, Place, Pose, Posed, RIGHT,
    mass::{GRAVITY, Segment, SegmentId},
    repair::find_touches,
    swing::{STEP, steps},
    take::{Take, Touch},
};

const COUNT: usize = SegmentId::ALL.len();
/// On which part each one hangs, in the order of [`SegmentId::ALL`]. It always comes first.
const PARENT: [usize; COUNT] = [0, 0, 1, 2, 2, 2, 4, 5, 6, 7, 0, 0, 10, 11, 12, 13];
const CHEST: usize = 2;
const HEAD: usize = 3;
/// The left ones. The right one comes next, and everything from the first thigh on is a leg.
const THIGH: usize = 10;
const SHANK: usize = 12;
const FOOT: usize = 14;

/// Everything that [`Kind`] says in newton metres is for somebody of this weight, in kilograms.
const ORDINARY: f64 = 70.0;
/// How often the forces of one step are weighed against what a muscle and a sole can give.
const ROUNDS: usize = 4;
/// Nobody turns a part of her body faster than this, in radians a second.
const FASTEST: f64 = 45.0;
/// Further than this from her goal somebody was put there, in metres and in metres a second.
const CUT: f32 = 1.2;
const RUNS: f32 = 14.0;

/// The ground: how hard it stops a point, in newtons for each metre a second and kilogram of the body, how quickly it brings a point back
/// that went into it, in 1/s, and never faster than so many metres a second.
const FIRM: f64 = 280.0;
const RISES: f64 = 40.0;
const PUSH_OUT: f64 = 0.4;
/// As in [`crate::mass`].
const GRIP: f64 = 0.7;
/// Of a foot that is on its way and only grazes the ground.
const GRAZE: f64 = 0.15;
/// Metres over the ground from which on a foot that is to stand pushes down.
const HOVERS: f64 = 0.02;
/// Shares of the weight on a foot from which on it stands. With less it still looks for its place.
const STANDS: f64 = 0.2;
/// Deeper than this there is nothing, in metres.
const BOTTOM: f64 = -1e4;
/// A goal lower than this over the ground stands on it, in metres.
const NEAR: f64 = 0.015;
/// A sole against the way from its ankle to the joint of its toes, as in [`crate::mass`].
const HEEL: f32 = 0.375;
const TOES: f32 = 0.56;
const HEEL_WIDE: f32 = 0.25;
const TOES_WIDE: f32 = 0.35;

/// The points of a body that can lie on the ground: six below each foot, and after them those of [`RESTS`].
const SOLE: usize = 6;
const POINTS: usize = 2 * SOLE + RESTS.len();
/// Joints and middles that rest on the ground, the part they belong to, and how high they lie then.
const RESTS: [(usize, f64); 9] = [(0, 0.09), (CHEST, 0.11), (HEAD, 0.1), (6, 0.045), (7, 0.045), (8, 0.03), (9, 0.03), (SHANK, 0.07), (SHANK + 1, 0.07)];

/// The reflex that keeps the middle of the body where the goal has it, in 1/s2 and 1/s.
const LEANS_BACK: f64 = 20.0;
const SLOWS: f64 = 7.0;
/// The hand at the hips: how quickly it draws, in rad/s, aside, up and in turning.
const DRAWS: f64 = 3.0;
const LIFTS: f64 = 7.0;
const TURNS: f64 = 5.0;
/// How quickly somebody takes over what her goal speeds up with, and weight from one foot to the other, in 1/s.
const FEELS: f64 = 20.0;
const LOADS: f64 = 40.0;
/// The most the hand gives beyond what the goal itself asks of it, in times the weight of the body.
const HOLDS: f64 = 1.0;
/// Metres that a leg goes to another place than its goal, and how much of the way and of the speed that the hips are off a foot goes along
/// with them, because it has to come down below them.
const REACHES: f64 = 0.3;
const CATCHES: [f64; 2] = [0.4, 0.1];
/// How far from its middle a sole holds against turning on the spot, in metres.
const YAWS: f64 = 0.05;
/// The part of a sole that somebody presses on by herself. On its edge it tips.
const INNER: f64 = 0.75;
/// How long a blow takes to go in, in 1/s.
const BLOW: f64 = 100.0;

/// What the muscles around one joint do in an ordinary adult.
#[derive(Clone, Copy, Debug)]
struct Kind {
    /// How quickly it comes back when it carries only what hangs on it, in rad/s.
    quick: f64,
    /// The most it turns with, in newton metres.
    strong: f64,
    /// Radians a second. A goal that goes faster jumps, and nobody aims at the speed of a jump.
    fast: f64,
    /// The same as the first, but standing on it: how stiff, in newton metres a radian, and how quick with the body on top.
    bears: [f64; 2],
    /// Degrees it goes away from the rest pose. A hinge goes from straight up to this.
    reach: f64,
    hinge: bool,
    /// How much it keeps its own place in the world when the hips tip over.
    level: f64,
    /// How much it comes along late with a back that lags.
    lags: f64,
}

impl Kind {
    fn of(id: SegmentId) -> Self {
        let base = Self { quick: 18.0, strong: 100.0, fast: 8.0, bears: [0.0, 1.0], reach: 180.0, hinge: false, level: 0.0, lags: 0.0 };
        match id {
            SegmentId::Pelvis => base,
            SegmentId::Abdomen => Self { quick: 19.0, strong: 220.0, fast: 3.0, reach: 60.0, level: 0.1, lags: 1.0, ..base },
            SegmentId::Thorax => Self { quick: 17.0, strong: 180.0, fast: 3.0, reach: 60.0, level: 0.25, lags: 1.0, ..base },
            SegmentId::Head => Self { quick: 15.0, strong: 45.0, fast: 8.0, reach: 85.0, level: 0.5, lags: 1.0, ..base },
            SegmentId::UpperArm(_) => Self { quick: 17.0, strong: 90.0, fast: 18.0, lags: 0.4, ..base },
            SegmentId::Forearm(_) => Self { quick: 21.0, strong: 65.0, fast: 25.0, reach: 152.0, hinge: true, lags: 0.3, ..base },
            SegmentId::Hand(_) => Self { quick: 24.0, strong: 14.0, fast: 25.0, reach: 88.0, lags: 0.3, ..base },
            SegmentId::Thigh(_) => Self { quick: 32.0, strong: 220.0, fast: 14.0, bears: [1500.0, 15.0], reach: 128.0, ..base },
            SegmentId::Shank(_) => Self { quick: 34.0, strong: 220.0, fast: 20.0, bears: [1500.0, 12.0], reach: 154.0, hinge: true, ..base },
            SegmentId::Foot(_) => Self { quick: 38.0, strong: 150.0, fast: 15.0, bears: [1000.0, 6.0], reach: 68.0, ..base },
        }
    }
}

/// How somebody moves, whatever she does. 1 is ordinary where nothing else is said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MuscleProfile {
    /// How hard a joint pulls towards its goal. Twice as much pulls twice as hard.
    pub stiffness: f32,
    /// With 1 a joint comes to rest without swinging past its goal. With less it swings on.
    pub damping: f32,
    /// How strong she is. No joint turns with more than an ordinary one times this.
    pub torque_scale: f32,
    /// From 0 to 1: how late back, neck and arms come after the hips.
    pub spine_lag: f32,
    /// From 0 to 1. It takes up to half of the strength, and lets back and arms hang.
    pub fatigue: f32,
    /// How quickly she notices that she loses her balance, in 1/s.
    pub reaction_rate: f32,
    /// How hard she works to keep her balance.
    pub balance_gain: f32,
}

impl MuscleProfile {
    pub const fn neutral() -> Self {
        Self { stiffness: 1.0, damping: 0.75, torque_scale: 1.0, spine_lag: 0.3, fatigue: 0.0, reaction_rate: 12.0, balance_gain: 1.0 }
    }

    /// Everything comes late, swings on and hangs.
    pub const fn heavy_tired() -> Self {
        Self { stiffness: 0.45, damping: 0.5, torque_scale: 0.75, spine_lag: 0.85, fatigue: 0.6, reaction_rate: 6.0, balance_gain: 0.8 }
    }

    /// Quick, exact and never loose.
    pub const fn light_tense() -> Self {
        Self { stiffness: 2.6, damping: 1.0, torque_scale: 1.1, spine_lag: 0.05, fatigue: 0.0, reaction_rate: 20.0, balance_gain: 1.2 }
    }

    /// Strong, with a little spring.
    pub const fn athletic() -> Self {
        Self { stiffness: 1.6, damping: 0.8, torque_scale: 1.5, spine_lag: 0.2, fatigue: 0.0, reaction_rate: 16.0, balance_gain: 1.4 }
    }

    /// Gives way to whatever pushes, without swinging.
    pub const fn yielding() -> Self {
        Self { stiffness: 0.4, damping: 0.9, torque_scale: 0.6, spine_lag: 0.5, fatigue: 0.2, reaction_rate: 8.0, balance_gain: 0.8 }
    }

    /// The same within what a body can be, and ordinary where a number is none.
    fn sane(self) -> Self {
        let ordinary = Self::neutral();
        let within = |value: f32, from: f32, to: f32, else_: f32| if value.is_finite() { value.clamp(from, to) } else { else_ };
        Self {
            stiffness: within(self.stiffness, 0.02, 20.0, ordinary.stiffness),
            damping: within(self.damping, 0.05, 4.0, ordinary.damping),
            torque_scale: within(self.torque_scale, 0.0, 10.0, ordinary.torque_scale),
            spine_lag: within(self.spine_lag, 0.0, 1.0, ordinary.spine_lag),
            fatigue: within(self.fatigue, 0.0, 1.0, ordinary.fatigue),
            reaction_rate: within(self.reaction_rate, 0.5, 100.0, ordinary.reaction_rate),
            balance_gain: within(self.balance_gain, 0.0, 4.0, ordinary.balance_gain),
        }
    }
}

impl Default for MuscleProfile {
    fn default() -> Self {
        Self::neutral()
    }
}

/// One part of the body with the joint it hangs on.
#[derive(Clone, Debug)]
struct Link {
    segment: Segment,
    /// The bones from the part before it up to its own. Those from `bends` on share what the joint does.
    path: Vec<u16>,
    bends: usize,
    kind: Kind,
    /// Newton metres for this body.
    strong: f64,
    /// How it stands on the part before it at rest.
    still: DQuat,
}

/// What a pose asks of every part. Joints lie on the axes of the part before them, and everything else on the axes of its own part, from
/// its joint.
#[derive(Clone, Debug)]
struct Aim {
    hips: DVec3,
    /// Against the part before it. The hips against the world.
    turn: [DQuat; COUNT],
    joint: [DVec3; COUNT],
    bone: [DVec3; COUNT],
    com: [DVec3; COUNT],
    /// How hard it is to turn everything from this joint on.
    inertia: [DMat3; COUNT],
    /// About which axis a hinge bends, on the axes of the part before it.
    hinge: [DVec3; COUNT],
    /// How far a joint may go, in radians. The goal itself always may.
    reach: [[f64; 2]; COUNT],
    points: [DVec3; POINTS],
    /// How high over the ground each point comes to rest.
    lift: [f64; POINTS],
    /// Whether the goal wants to stand on it.
    stands: [bool; POINTS],
    /// The middle of the whole body, and the ground below it.
    middle: DVec3,
    /// Where the soles of the goal stand.
    prints: [Option<Print>; 2],
}

/// How fast a goal changes.
#[derive(Clone, Debug)]
struct Pace {
    hips: DVec3,
    /// On the axes of the part before it.
    turn: [DVec3; COUNT],
    middle: DVec3,
    /// How the middle speeds up.
    rises: DVec3,
    /// The share of the weight that the feet of the goal cannot carry.
    lacks: f64,
}

/// What is known of the ground below one point.
#[derive(Clone, Copy, Debug, Default)]
struct Contact {
    /// Newtons that the ground pushes up with. 0 is in the air.
    push: f64,
    /// How much of the hold a sole asks for it gets.
    grip: f64,
    /// Where it holds.
    hold: DVec2,
    /// Where somebody last asked how high the ground is, and the answer.
    asked: Option<(DVec2, f64)>,
    /// How fast the ground itself goes up there, in metres a second.
    rises: f64,
}

/// The place of a sole seen from above: a box on the axes of the foot.
#[derive(Clone, Copy, Debug)]
struct Print {
    middle: DVec2,
    way: DVec2,
    half: DVec2,
    high: f64,
}

impl Print {
    fn of(points: impl Iterator<Item = DVec3>, way: DVec2) -> Option<Self> {
        let none = (DVec2::MAX, DVec2::MIN, 0.0, 0.0);
        let (low, high, up, count) = points.fold(none, |(low, high, up, count), at| {
            let on = DVec2::new(at.truncate().dot(way), at.truncate().dot(way.perp()));
            (low.min(on), high.max(on), up + at.z, count + 1.0)
        });
        let middle = (low + high) / 2.0;
        (count > 0.0).then(|| Self { middle: way * middle.x + way.perp() * middle.y, way, half: (high - low) * (INNER / 2.0), high: up / count })
    }

    /// The nearest place in it, as a way from its middle.
    fn within(&self, by: DVec2) -> DVec2 {
        let on = DVec2::new(by.dot(self.way), by.dot(self.way.perp())).clamp(-self.half, self.half);
        self.way * on.x + self.way.perp() * on.y
    }
}

/// How two feet share a force that should press at `at`, and where it does so in each of them.
fn share_out(prints: &[Option<Print>; 2], loads: [f64; 2], at: DVec2) -> [(f64, DVec2); 2] {
    match (prints[LEFT], prints[RIGHT]) {
        (Some(left), Some(right)) => {
            let way = right.middle - left.middle;
            let to = ((at - left.middle).dot(way) / way.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let (a, b) = ((1.0 - to) * loads[LEFT], to * loads[RIGHT]);
            // Whoever has only one foot down stands on that one.
            let (a, b) = if a + b > 1e-6 { (a / (a + b), b / (a + b)) } else { (loads[LEFT], loads[RIGHT]) };
            let rest = at - left.middle.lerp(right.middle, b);
            [(a, left.middle + left.within(rest)), (b, right.middle + right.within(rest))]
        }
        (Some(left), None) => [(1.0, left.middle + left.within(at - left.middle)), (0.0, DVec2::ZERO)],
        (None, Some(right)) => [(0.0, DVec2::ZERO), (1.0, right.middle + right.within(at - right.middle))],
        (None, None) => [(0.0, DVec2::ZERO); 2],
    }
}

/// A force with its moment about the hips.
#[derive(Clone, Copy, Debug, Default)]
struct Wrench {
    turns: DVec3,
    pulls: DVec3,
}

impl Wrench {
    fn at(at: DVec3, force: DVec3) -> Self {
        Self { turns: at.cross(force), pulls: force }
    }
}

impl std::ops::AddAssign for Wrench {
    fn add_assign(&mut self, by: Self) {
        self.turns += by.turns;
        self.pulls += by.pulls;
    }
}

/// How hard something is to turn and to move, about the hips: the upper left, the upper right and the lower right of a matrix of six
/// rows. The lower left mirrors the upper right.
#[derive(Clone, Copy, Debug)]
struct Inertia {
    turn: DMat3,
    mixed: DMat3,
    mass: DMat3,
}

impl Inertia {
    fn of(mass: f64, com: DVec3, own: DMat3) -> Self {
        Self { turn: own + spread(mass, com), mixed: cross(com) * mass, mass: DMat3::from_diagonal(DVec3::splat(mass)) }
    }

    /// Something at a point that holds against every speed, stronger along some axes of the world than along others.
    fn hold(at: DVec3, much: DVec3) -> Self {
        let (arm, much) = (cross(at), DMat3::from_diagonal(much));
        Self { turn: -(arm * much * arm), mixed: arm * much, mass: much }
    }

    fn times(&self, turns: DVec3, moves: DVec3) -> Wrench {
        Wrench { turns: self.turn * turns + self.mixed * moves, pulls: self.mixed.transpose() * turns + self.mass * moves }
    }
}

impl std::ops::AddAssign for Inertia {
    fn add_assign(&mut self, by: Self) {
        self.turn += by.turn;
        self.mixed += by.mixed;
        self.mass += by.mass;
    }
}

/// The matrix that does `v.cross(..)`.
fn cross(v: DVec3) -> DMat3 {
    DMat3::from_cols(DVec3::new(0.0, v.z, -v.y), DVec3::new(-v.z, 0.0, v.x), DVec3::new(v.y, -v.x, 0.0))
}

/// `a` times `b` turned on its side.
fn outer(a: DVec3, b: DVec3) -> DMat3 {
    DMat3::from_cols(a * b.x, a * b.y, a * b.z)
}

/// What a mass at a point adds to an inertia.
fn spread(mass: f64, at: DVec3) -> DMat3 {
    (DMat3::from_diagonal(DVec3::splat(at.length_squared())) - outer(at, at)) * mass
}

/// The short way around.
fn vector(turn: DQuat) -> DVec3 {
    if turn.w < 0.0 { -turn } else { turn }.to_scaled_axis()
}

/// What is left of something that may not go beyond `most`. Up to half of it nearly everything is, and there is no corner on the way.
fn eased(much: f64, most: f64) -> f64 {
    if most <= 0.0 { 0.0 } else { (1.0 + (much / most).powi(4)).powf(-0.25) }
}

fn smooth(at: f64) -> f64 {
    let at = at.clamp(0.0, 1.0);
    at * at * (3.0 - 2.0 * at)
}

/// As [`crate::swing::fade`].
fn fade(rate: f64, seconds: f64) -> f64 {
    1.0 - (-rate * seconds).exp()
}

/// What turns two parts of a leg so that its end comes to `goal`. All of them are ways from the hip, and `axis` is that of the knee.
fn reach(upper: DVec3, lower: DVec3, axis: DVec3, goal: DVec3) -> [DQuat; 2] {
    let (a, b, was) = (upper.length(), lower.length(), upper + lower);
    let least = (a - b).abs() + 1e-3;
    let far = goal.length().clamp(least, (0.9985 * (a + b)).max(was.length()).max(least));
    let way = goal.normalize_or(was.normalize_or(DVec3::NEG_Z));
    let swing = DQuat::from_rotation_arc(was.normalize_or(way), way);
    let side = way.cross(swing * axis).normalize_or_zero();
    let along = (a * a - b * b + far * far) / (2.0 * far);
    let knee = way * along + side * (a * a - along * along).max(0.0).sqrt();
    let turned = |from: DVec3, to: DVec3| DQuat::from_rotation_arc((swing * from).normalize_or(way), to.normalize_or(way)) * swing;
    [turned(upper, knee), turned(lower, way * far - knee)]
}

/// How high the ground is. Nobody stands on a hole or a wall without an end.
fn level(ground: &dyn Fn(Vec2) -> f32, at: DVec2) -> f64 {
    let high = f64::from(ground(at.as_vec2()));
    if high.is_finite() { high.max(BOTTOM) } else { BOTTOM }
}

/// The signed way a hinge is bent, from one part along `upper` to the next along `lower`.
fn bend(axis: DVec3, upper: DVec3, lower: DVec3) -> f64 {
    upper.cross(lower).dot(axis).atan2(upper.dot(lower))
}

impl Aim {
    fn between(&self, to: &Self, share: f64) -> Self {
        let rows = |a: &[DVec3; COUNT], b: &[DVec3; COUNT]| from_fn(|at| a[at].lerp(b[at], share));
        Self {
            hips: self.hips.lerp(to.hips, share),
            turn: from_fn(|at| self.turn[at].slerp(to.turn[at], share)),
            joint: rows(&self.joint, &to.joint),
            bone: rows(&self.bone, &to.bone),
            com: rows(&self.com, &to.com),
            points: from_fn(|at| self.points[at].lerp(to.points[at], share)),
            lift: from_fn(|at| self.lift[at] + (to.lift[at] - self.lift[at]) * share),
            reach: from_fn(|at| from_fn(|end| self.reach[at][end] + (to.reach[at][end] - self.reach[at][end]) * share)),
            middle: self.middle.lerp(to.middle, share),
            ..to.clone()
        }
    }

    fn finite(&self) -> bool {
        self.hips.is_finite()
            && self.middle.is_finite()
            && self.turn.iter().all(|it| it.is_finite())
            && self.joint.iter().chain(&self.com).chain(&self.bone).chain(&self.points).all(|it| it.is_finite())
            && self.lift.iter().all(|it| it.is_finite())
            && self.inertia.iter().all(|it| it.is_finite() && it.determinant() > 0.0)
    }

    /// Where a hinge goes from here on.
    fn lower(&self, link: usize) -> DVec3 {
        self.joint[link + 2].normalize_or(DVec3::NEG_Z)
    }

    /// How far a joint is beyond its reach when it stands as `turn` says: the axis of the way back, on the axes of the part before it, and
    /// the radians.
    fn beyond(&self, link: &Link, at: usize, turn: DQuat) -> Option<(DVec3, f64)> {
        let [least, most] = self.reach[at];
        if link.kind.hinge {
            let bent = bend(self.hinge[at], self.joint[at].normalize_or(DVec3::NEG_Z), turn * self.lower(at));
            let back = bent.clamp(least, most) - bent;
            (back != 0.0).then(|| (self.hinge[at] * back.signum(), back.abs()))
        } else {
            let away = vector(turn * link.still.conjugate());
            let far = away.length();
            (far > most).then(|| (-away / far, far - most))
        }
    }
}

/// Where every part is and how fast it goes. The joints hold by themselves, because only turns are kept.
#[derive(Clone, Debug)]
struct Body {
    hips: DVec3,
    speed: DVec3,
    turn: [DQuat; COUNT],
    spin: [DVec3; COUNT],
}

/// The same with every place against the hips.
struct Shape {
    joint: [DVec3; COUNT],
    com: [DVec3; COUNT],
    /// How fast each part would go at the hips if it reached there.
    flow: [DVec3; COUNT],
    middle: DVec3,
    speed: DVec3,
}

impl Body {
    fn shape(&self, links: &[Link], aim: &Aim, total: f64) -> Shape {
        let mut joint = [DVec3::ZERO; COUNT];
        let mut bone = joint;
        let mut flow = [self.speed; COUNT];
        for at in 1..COUNT {
            let up = PARENT[at];
            joint[at] = bone[up] + self.turn[up] * aim.joint[at];
            bone[at] = joint[at] + self.turn[at] * aim.bone[at];
            flow[at] = flow[up] + joint[at].cross(self.spin[at] - self.spin[up]);
        }
        let com = from_fn(|at| joint[at] + self.turn[at] * aim.com[at]);
        let mean = |of: &dyn Fn(usize) -> DVec3| (0..COUNT).map(|at| of(at) * f64::from(links[at].segment.mass)).sum::<DVec3>() / total;
        let middle = mean(&|at| com[at]);
        let speed = mean(&|at| flow[at] + self.spin[at].cross(com[at]));
        Shape { joint, com, flow, middle, speed }
    }

    fn finite(&self) -> bool {
        self.hips.is_finite() && self.speed.is_finite() && self.turn.iter().all(|it| it.is_finite()) && self.spin.iter().all(|it| it.is_finite())
    }
}

/// Muscles over the motion of one body.
///
/// It goes on from one picture to the next. The goal is what [`crate::walk`], [`crate::seat`], [`crate::whole`] or a clip made of a pose,
/// and the pose that comes out has the bones of the goal with other turns, and other hips.
#[derive(Clone, Debug)]
pub struct MuscleLayer {
    links: Vec<Link>,
    /// The bone that carries each point of a sole, and the point on it.
    soles: [[(u16, Vec3); SOLE]; 2],
    total: f64,
    profile: MuscleProfile,
    body: Body,
    contacts: [Contact; POINTS],
    /// What a muscle gave of what it was asked for in the last step.
    gives: [f64; COUNT],
    /// How much a foot stands, and how much it pushes down, from 0 to 1.
    loads: [f64; 2],
    presses: [f64; 2],
    /// How she speeds up to keep her balance.
    reflex: DVec3,
    /// The middle of the goal, slowed down, from which it follows how that speeds up.
    pace: Option<DVec3>,
    lacks: f64,
    /// Blows that are still going in, in newton seconds.
    blows: [DVec3; COUNT],
    aim: Option<Aim>,
    posed: Posed,
    /// See [`Self::support`].
    ground: DVec3,
    help: DVec3,
    /// What the hand gives of what it would like to.
    holds: f64,
}

impl MuscleLayer {
    /// She stands as at rest until the first pose comes.
    pub fn new(human: &Human, body: BodyMass, profile: MuscleProfile) -> Self {
        let turn = |bone: u16| human.still.bone(bone).turn.as_dquat();
        let total = f64::from(body.total());
        let links = SegmentId::ALL
            .iter()
            .enumerate()
            .map(|(at, id)| {
                let segment = *body.segment(*id);
                let above = body.segment(SegmentId::ALL[PARENT[at]]).bone;
                let mut path: Vec<u16> =
                    std::iter::successors(Some(segment.bone), |bone| human.skeleton.parent(*bone)).take_while(|bone| *bone != above).collect();
                path.reverse();
                if at == 0 {
                    path.clear();
                }
                // The shoulders move with the chest, so only the neck bends for the head and only the upper arm for the arm.
                let bends = match id {
                    SegmentId::Head => path.iter().position(|bone| human.neck.contains(bone)).unwrap_or(0),
                    SegmentId::Abdomen | SegmentId::Thorax => 0,
                    _ => path.len().saturating_sub(1),
                };
                let kind = Kind::of(*id);
                Link { segment, path, bends, kind, strong: kind.strong * total / ORDINARY, still: (turn(above).conjugate() * turn(segment.bone)).normalize() }
            })
            .collect();
        let soles = [LEFT, RIGHT].map(|side| {
            let bones = [human.leg[side].end, human.ball[side]];
            let [ankle, ball] = bones.map(|bone| human.still.bone(bone).at.truncate());
            let way = ball - ankle;
            [(0, -HEEL, HEEL_WIDE), (1, 1.0, TOES_WIDE), (1, 1.0 + TOES, TOES_WIDE)]
                .map(|(bone, ahead, wide)| {
                    [wide, -wide].map(|aside| {
                        let corner = ankle + way * ahead + way.perp() * aside;
                        (bones[bone], Place::new(corner.extend(0.0), Quat::IDENTITY).against(human.still.bone(bones[bone])).at)
                    })
                })
                .concat()
                .try_into()
                .expect("three pairs of points")
        });
        let rest = Body { hips: DVec3::ZERO, speed: DVec3::ZERO, turn: [DQuat::IDENTITY; COUNT], spin: [DVec3::ZERO; COUNT] };
        let mut out = Self {
            links,
            soles,
            total,
            profile: profile.sane(),
            body: rest,
            contacts: [Contact::default(); POINTS],
            gives: [1.0; COUNT],
            loads: [0.0; 2],
            presses: [0.0; 2],
            reflex: DVec3::ZERO,
            pace: None,
            lacks: 0.0,
            blows: [DVec3::ZERO; COUNT],
            aim: None,
            posed: Posed::default(),
            ground: DVec3::ZERO,
            help: DVec3::ZERO,
            holds: 1.0,
        };
        out.reset(human, &human.skeleton.rest());
        out.aim = None;
        out
    }

    /// She is there from now on and stands still. For a cut, or a jump in time.
    pub fn reset(&mut self, human: &Human, pose: &Pose) {
        pose.place(&human.skeleton, &mut self.posed);
        let aim = self.aim(human, Touch::NONE, &|_| f32::NEG_INFINITY);
        if aim.finite() {
            self.settle(aim);
        }
    }

    pub fn set_profile(&mut self, profile: MuscleProfile) {
        self.profile = profile.sane();
    }

    /// Hits, shoves or pulls a part of the body at its centre of mass, in newton seconds on the axes of the world. It goes in within a few
    /// hundredths of a second from the next step on.
    pub fn apply_impulse(&mut self, segment: SegmentId, impulse: Vec3) {
        if let Some(at) = SegmentId::ALL.iter().position(|id| *id == segment)
            && impulse.is_finite()
        {
            self.blows[at] += impulse.as_dvec3();
        }
    }

    /// What carried her in the last step, in newtons on the axes of the world: the ground, and the hand at her hips. As long as the second is
    /// much, no body could do by itself what she is told to. A game may let her take a step then.
    pub fn support(&self) -> [Vec3; 2] {
        [self.ground.as_vec3(), self.help.as_vec3()]
    }

    /// One picture of `dt` seconds on. `target` is where she would be without any weight, `touches` says what of her stands on the ground
    /// there, and `ground` how high that is. `out` is where she is.
    pub fn step(&mut self, human: &Human, target: &Pose, touches: Touch, ground: &dyn Fn(Vec2) -> f32, dt: f32, out: &mut Pose) {
        out.clone_from(target);
        target.place(&human.skeleton, &mut self.posed);
        let next = self.aim(human, touches, ground);
        // Whoever gives no numbers gets them back, and she goes on from where she was.
        if !next.finite() {
            return;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let near =
            |last: &Aim| (next.hips - last.hips).length() < f64::from(CUT + RUNS * dt) && (next.hips - self.body.hips).length() < f64::from(CUT + RUNS * dt);
        match self.aim.take().filter(near) {
            None => self.settle(next.clone()),
            Some(last) if dt > 0.0 => {
                if self.pace.is_none() {
                    self.loads = next.prints.map(|print| f64::from(u8::from(print.is_some())));
                    self.presses = self.loads;
                }
                self.go(&last, &next, ground, dt);
                if self.body.finite() {
                    self.aim = Some(next.clone());
                } else {
                    self.settle(next.clone());
                }
            }
            last => self.aim = last,
        }
        self.write(human, &next, out);
    }

    /// She is already on her way to a pose that comes `dt` seconds later.
    fn follow(&mut self, human: &Human, pose: &Pose, dt: f32) {
        pose.place(&human.skeleton, &mut self.posed);
        let next = self.aim(human, Touch::NONE, &|_| f32::NEG_INFINITY);
        let Some(last) = self.aim.as_ref().filter(|_| next.finite() && dt > 0.0) else { return };
        let turns = self.turning(last, &next, f64::from(dt));
        self.body.speed = ((next.hips - last.hips) / f64::from(dt)).clamp_length_max(f64::from(RUNS));
        self.body.spin[0] = turns[0];
        for at in 1..COUNT {
            let up = PARENT[at];
            self.body.spin[at] = self.body.spin[up] + self.body.turn[up] * turns[at];
        }
    }

    /// How fast every joint of a goal turns, as far as a body can.
    fn turning(&self, last: &Aim, next: &Aim, seconds: f64) -> [DVec3; COUNT] {
        from_fn(|at| (vector(next.turn[at] * last.turn[at].conjugate()) / seconds).clamp_length_max(self.links[at].kind.fast))
    }

    /// Exactly at a goal, without any speed.
    fn settle(&mut self, aim: Aim) {
        self.body.hips = aim.hips;
        self.body.speed = DVec3::ZERO;
        for at in 0..COUNT {
            self.body.turn[at] = if at == 0 { aim.turn[0] } else { (self.body.turn[PARENT[at]] * aim.turn[at]).normalize() };
        }
        self.body.spin = [DVec3::ZERO; COUNT];
        self.contacts = [Contact::default(); POINTS];
        self.gives = [1.0; COUNT];
        self.loads = [0.0; 2];
        self.presses = [0.0; 2];
        self.holds = 1.0;
        self.reflex = DVec3::ZERO;
        self.pace = None;
        self.lacks = 0.0;
        self.blows = [DVec3::ZERO; COUNT];
        (self.ground, self.help) = (DVec3::ZERO, DVec3::ZERO);
        self.aim = Some(aim);
    }

    /// What the pose in `posed` asks for.
    fn aim(&self, human: &Human, touches: Touch, ground: &dyn Fn(Vec2) -> f32) -> Aim {
        let posed = &self.posed;
        assert_eq!(posed.bones().len(), human.skeleton.len(), "this pose is of another skeleton");
        let bones: [Place; COUNT] = from_fn(|at| *posed.bone(self.links[at].segment.bone));
        let turns: [DQuat; COUNT] = from_fn(|at| bones[at].turn.as_dquat().normalize());
        let joints: [DVec3; COUNT] = from_fn(|at| {
            let bends = &self.links[at].path[self.links[at].bends..];
            if bends.is_empty() {
                bones[at].at.as_dvec3()
            } else {
                bends.iter().map(|bone| posed.bone(*bone).at.as_dvec3()).sum::<DVec3>() / bends.len() as f64
            }
        });
        let coms: [DVec3; COUNT] = from_fn(|at| self.links[at].segment.com(posed).as_dvec3());
        let own = |link: usize, at: DVec3| turns[link].conjugate() * (at - joints[link]);
        let turn = from_fn(|at| if at == 0 { turns[0] } else { (turns[PARENT[at]].conjugate() * turns[at]).normalize() });
        let joint = from_fn(|at| if at == 0 { DVec3::ZERO } else { turns[PARENT[at]].conjugate() * (joints[at] - bones[PARENT[at]].at.as_dvec3()) });
        // Everything from a joint on, as one stiff piece: its mass, its middle and its inertia.
        let mut whole: [(f64, DVec3, DMat3); COUNT] = from_fn(|at| {
            let segment = &self.links[at].segment;
            let axes = DMat3::from_quat((turns[at] * segment.axes_local.as_dquat()).normalize());
            (f64::from(segment.mass), coms[at], axes * DMat3::from_diagonal(segment.inertia_local.as_dvec3()) * axes.transpose())
        });
        for at in (1..COUNT).rev() {
            let ((m, a, i), (n, b, j)) = (whole[PARENT[at]], whole[at]);
            let middle = (a * m + b * n) / (m + n);
            whole[PARENT[at]] = (m + n, middle, i + j + spread(m, a - middle) + spread(n, b - middle));
        }
        let inertia = from_fn(|at| {
            let (mass, middle, own) = whole[at];
            let axes = DMat3::from_quat(turns[at]);
            axes.transpose() * (own + spread(mass, middle - joints[at])) * axes
        });
        let mut points = [DVec3::ZERO; POINTS];
        let (mut lift, mut stands) = ([0.0; POINTS], [false; POINTS]);
        let clear = |at: DVec3| at.z - level(ground, at.truncate());
        let mut prints = [None; 2];
        for side in [LEFT, RIGHT] {
            let world = self.soles[side].map(|(bone, at)| posed.bone(bone).point(at).as_dvec3());
            for (index, at) in world.into_iter().enumerate() {
                let (point, clear) = (side * SOLE + index, clear(at));
                let stood = touches.has(if index < 2 { Touch::HEEL } else { Touch::BALL }[side]);
                points[point] = own(FOOT + side, at);
                lift[point] = if stood { clear.max(0.0) } else { 0.0 };
                stands[point] = stood || clear < NEAR;
            }
            let on = (0..SOLE).filter(|index| stands[side * SOLE + index]).map(|index| world[index]);
            prints[side] = Print::of(on, (world[4] + world[5] - world[0] - world[1]).truncate().normalize_or(DVec2::X));
        }
        for (index, (link, high)) in RESTS.into_iter().enumerate() {
            let point = 2 * SOLE + index;
            let at = if link == CHEST || link == HEAD { coms[link] } else { joints[link] };
            let clear = clear(at);
            points[point] = own(link, at);
            // What lies lower in the goal may do so.
            lift[point] = clear.clamp(0.0, high);
            stands[point] = clear < high + NEAR;
        }
        let mut out = Aim {
            hips: joints[0],
            turn,
            joint,
            bone: from_fn(|at| own(at, bones[at].at.as_dvec3())),
            com: from_fn(|at| own(at, coms[at])),
            inertia,
            hinge: [DVec3::X; COUNT],
            reach: [[0.0; 2]; COUNT],
            points,
            lift,
            stands,
            middle: whole[0].1,
            prints,
        };
        for (at, link) in self.links.iter().enumerate().skip(1) {
            let most = link.kind.reach.to_radians();
            if link.kind.hinge {
                let (limb, knee) = match link.segment.id {
                    SegmentId::Shank(side) => (human.leg[side], true),
                    SegmentId::Forearm(side) => (human.arm[side], false),
                    _ => continue,
                };
                let (upper, lower) = (out.joint[at].normalize_or(DVec3::NEG_Z), out.turn[at] * out.lower(at));
                let own = -upper.cross(limb.pole.as_dvec3()).normalize_or(upper.any_orthonormal_vector());
                let seen = upper.cross(lower);
                // A straight limb does not say about which axis it bends. A knee knows it anyway, and an arm turns with its shoulder.
                let clear = if knee { seen.dot(own) } else { seen.length() };
                out.hinge[at] = own.lerp(seen.normalize_or(own), smooth((clear - 0.05) / 0.15)).normalize_or(own);
                let bent = bend(out.hinge[at], upper, lower);
                out.reach[at] = [bent.min(0.0), bent.max(most)];
            } else {
                out.reach[at] = [0.0, vector(out.turn[at] * link.still.conjugate()).length().max(most)];
            }
        }
        out
    }

    /// From one goal to the next, in steps short enough.
    fn go(&mut self, last: &Aim, next: &Aim, ground: &dyn Fn(Vec2) -> f32, dt: f32) {
        let seconds = f64::from(dt);
        let middle = (next.middle - last.middle) / seconds;
        let was = self.pace.unwrap_or(middle);
        let now = was.lerp(middle, fade(FEELS, seconds));
        self.pace = Some(now);
        let weight = f64::from(-GRAVITY.z);
        let rises = (now - was) / seconds;
        let rises = rises.truncate().clamp_length_max(0.8 * weight).extend(rises.z.clamp(-weight, 1.8 * weight));
        let lacks = self.lacking(next, rises);
        self.lacks += (lacks - self.lacks) * fade(FEELS, seconds);
        let pace = Pace { hips: (next.hips - last.hips) / seconds, turn: self.turning(last, next, seconds), middle, rises, lacks: self.lacks };
        let (count, step) = steps(dt, STEP);
        let all = f64::from(step) * count as f64;
        for contact in &mut self.contacts {
            // A lift takes along whoever stands on it. Only the same place tells that apart from a stair.
            let Some((at, was)) = contact.asked else { continue };
            let now = level(ground, at);
            let rises = (now - was) / all;
            (contact.asked, contact.rises) = (Some((at, now)), if rises.abs() < f64::from(RUNS) { rises } else { 0.0 });
        }
        for index in 1..=count {
            self.solve(last.between(next, index as f64 / count as f64), &pace, ground, all * (count + 1 - index) as f64 / count as f64, f64::from(step));
            // Whoever asked for this puts her back on her goal.
            if !self.body.finite() {
                return;
            }
        }
    }

    /// The share of the weight that the feet of a goal cannot carry, because it sits, leans on something or hangs.
    fn lacking(&self, aim: &Aim, rises: DVec3) -> f64 {
        if aim.prints.iter().all(Option::is_none) {
            return 1.0;
        }
        let floor = aim.prints.iter().flatten().map(|print| print.high).fold(f64::MAX, f64::min);
        let up = rises.z - f64::from(GRAVITY.z);
        let asks = aim.middle.truncate() - rises.truncate() * ((aim.middle.z - floor) / up.max(3.0));
        let at = share_out(&aim.prints, [1.0; 2], asks).map(|(share, at)| at * share);
        let nearest = at[LEFT] + at[RIGHT];
        // Somebody who walks is out of balance for a moment, but nobody sits by accident.
        let leg = aim.joint[SHANK].length() + aim.joint[FOOT].length();
        let low = smooth((0.85 - (aim.hips.z - floor) / leg.max(0.1)) / 0.25);
        let lacks = smooth((asks.distance(nearest) - (0.12 - 0.1 * low)) / 0.08);
        let (hips, foot) = (aim.hips.truncate(), nearest);
        let carries = ((asks - hips).dot(foot - hips) / (foot - hips).length_squared().max(1e-4)).clamp(0.0, 1.0);
        lacks * (1.0 - carries)
    }

    /// One short step. `left` is how many seconds are left before it until the ground is where it says.
    fn solve(&mut self, mut aim: Aim, pace: &Pace, ground: &dyn Fn(Vec2) -> f32, left: f64, h: f64) {
        let gravity = GRAVITY.as_dvec3();
        let weight = self.total * gravity.length();
        let profile = self.profile;
        let of = f64::from;
        let shape = self.body.shape(&self.links, &aim, self.total);
        let turns: [DMat3; COUNT] = from_fn(|at| DMat3::from_quat(self.body.turn[at]));

        // Every part by itself: what it weighs, and what carries on by itself.
        let mut inertias: [Inertia; COUNT] = from_fn(|at| {
            let segment = &self.links[at].segment;
            let axes = turns[at] * DMat3::from_quat(segment.axes_local.as_dquat().normalize());
            Inertia::of(of(segment.mass), shape.com[at], axes * DMat3::from_diagonal(segment.inertia_local.as_dvec3()) * axes.transpose())
        });
        let mut loose: [Wrench; COUNT] = from_fn(|at| {
            let (spin, flow) = (self.body.spin[at], shape.flow[at]);
            let has = inertias[at].times(spin, flow);
            let blow = self.blows[at] * fade(BLOW, h);
            self.blows[at] -= blow;
            let mut out = Wrench { turns: spin.cross(has.turns) + flow.cross(has.pulls), pulls: spin.cross(has.pulls) };
            let pulls = gravity * of(self.links[at].segment.mass) + blow / h;
            out += Wrench::at(shape.com[at], -pulls);
            out
        });

        // The ground below every point.
        let points: [DVec3; POINTS] = from_fn(|point| {
            let link = owner(point);
            shape.joint[link] + self.body.turn[link] * aim.points[point]
        });
        let firm = FIRM * self.total;
        let floors: [f64; POINTS] =
            from_fn(|point| self.floor(point, self.body.hips + points[point], ground) - self.contacts[point].rises * left + aim.lift[point]);

        // What the feet do about it.
        for side in [LEFT, RIGHT] {
            let sole = side * SOLE..(side + 1) * SOLE;
            let wants = sole.clone().any(|point| aim.stands[point]);
            let push: f64 = self.contacts[sole.clone()].iter().map(|contact| contact.push).sum();
            let on = if wants { smooth(push / (STANDS * weight)) } else { 0.0 };
            self.loads[side] += (on - self.loads[side]) * fade(LOADS, h);
            // A foot that is nearly there already pushes down. Otherwise it could go on hovering over its place.
            let over = sole.filter(|point| aim.stands[*point]).map(|point| self.body.hips.z + points[point].z - floors[point]).fold(f64::MAX, f64::min);
            self.presses[side] += (on.max(smooth(1.0 - over / HOVERS)) - self.presses[side]) * fade(LOADS, h);
        }
        let away = (self.body.hips + shape.middle, shape.speed);
        let reflex = (aim.middle - away.0) * LEANS_BACK + (pace.middle - away.1) * SLOWS;
        let reflex = (reflex * of(profile.balance_gain)).clamp_length_max(0.5 * gravity.length());
        self.reflex = self.reflex.lerp(reflex, fade(of(profile.reaction_rate), h));
        let carried = (pace.rises - gravity) * self.total;
        let steps_on = (carried * (1.0 - pace.lacks) + self.reflex * self.total).max(DVec3::new(f64::MIN, f64::MIN, 0.0));
        let steps_on = steps_on.with_z(steps_on.z.min(2.8 * weight));
        let feet = self.feet(&aim, &shape, &points, &floors, steps_on);

        // The hand at the hips, which is a spring as well.
        let give = 2.0 * of(profile.damping).max(0.7);
        let quick = DVec3::new(DRAWS, DRAWS, LIFTS);
        let stiff = quick * quick * self.total;
        let slow = quick * give * self.total;
        let about = turns[0] * aim.inertia[0] * turns[0].transpose();
        let draws = stiff * (aim.hips - self.body.hips - self.body.speed * h) + slow * (pace.hips - self.body.speed);
        let rights = about
            * (vector(aim.turn[0] * self.body.turn[0].conjugate()) * TURNS * TURNS - self.body.spin[0] * (h * TURNS * TURNS)
                + (pace.turn[0] - self.body.spin[0]) * (give * TURNS));
        loose[0] += Wrench { turns: -rights, pulls: carried * -pace.lacks };
        inertias[0].turn += about * (h * (h * TURNS * TURNS + give * TURNS));
        let yields = (stiff * h + slow) * h;

        // What holds her up by itself: the weight of whatever hangs on a joint, and the push of the ground below it.
        let borne = ((feet.iter().map(|(force, _)| force.z).sum::<f64>() + (carried.z * pace.lacks).max(0.0)) / weight).clamp(0.0, 1.0);
        let droops = 1.0 - 0.35 * of(profile.fatigue);
        let mut hangs: [Wrench; COUNT] = from_fn(|at| {
            let much = if at < THIGH { borne * droops } else { borne };
            let mut out = Wrench::at(shape.com[at], gravity * (of(self.links[at].segment.mass) * much));
            if at >= FOOT {
                let (force, at) = feet[at - FOOT];
                out += Wrench::at(at, force);
            }
            out
        });
        for at in (1..COUNT).rev() {
            let below = hangs[at];
            hangs[PARENT[at]] += below;
        }

        self.place_legs(&mut aim, pace, &shape);
        // Where the goal stands in the world.
        let mut level = [aim.turn[0]; COUNT];
        for at in 1..COUNT {
            level[at] = level[PARENT[at]] * aim.turn[at];
        }
        let strength = of(profile.torque_scale) * (1.0 - 0.5 * of(profile.fatigue));
        let mut muscles = [Muscle::NONE; COUNT];
        for at in 1..COUNT {
            let holds = shape.joint[at].cross(hangs[at].pulls) - hangs[at].turns;
            let press = if at < FOOT { 0.0 } else { self.contacts[(at - FOOT) * SOLE..][..SOLE].iter().map(|contact| contact.push).sum() };
            muscles[at] = self.muscle(at, &aim, pace, &turns, level[at], holds, press, h);
        }

        let mut touch: [Hold; POINTS] = from_fn(|point| {
            let link = owner(point);
            let (spin, at) = (self.body.spin[link], points[point]);
            let speed = shape.flow[link] + spin.cross(at);
            let deep = floors[point] - self.body.hips.z - at.z;
            let contact = &mut self.contacts[point];
            let here = (self.body.hips + at).truncate();
            if contact.push <= 0.0 {
                (contact.hold, contact.grip) = (here, 1.0);
            }
            // It may come as far as the ground, and what is in it comes out.
            let out = if deep > 0.0 { (deep * RISES).min(PUSH_OUT) } else { deep / h };
            let aims = ((contact.hold - here) * RISES).extend(out + contact.rises) - speed - spin.cross(speed) * h;
            let grips = if aim.stands[point] { GRIP } else { GRAZE };
            Hold { link, at, aims, on: aims.z > 0.0 || (contact.push > 0.0 && deep > -NEAR), grip: contact.grip, grips, force: DVec3::ZERO }
        });

        // Everything at once. A muscle and a sole give no more than they have, and how much that is depends on the answer.
        let mut speeds = [(DVec3::ZERO, DVec3::ZERO); COUNT];
        for round in 0..ROUNDS {
            let (mut own, mut force) = (inertias, loose);
            own[0].mass += DMat3::from_diagonal(yields * self.holds);
            force[0].pulls -= draws * self.holds;
            for hold in touch.iter().filter(|hold| hold.on) {
                let much = DVec3::new(hold.grip, hold.grip, 1.0) * firm;
                own[hold.link] += Inertia::hold(hold.at, much * h);
                force[hold.link] += Wrench::at(hold.at, -(hold.aims * much));
            }
            speeds = self.swing(&shape, own, force, &muscles);
            for hold in &mut touch {
                let (turns, moves) = speeds[hold.link];
                let asks = (hold.aims - (moves + turns.cross(hold.at)) * h) * firm;
                hold.force = if hold.on { asks * DVec3::new(hold.grip, hold.grip, 1.0) } else { DVec3::ZERO };
                if round + 1 < ROUNDS {
                    // The last answer lets nothing go any more. A sole that sticks for one short step is better than one in the ground.
                    hold.on = asks.z > 0.0 || (hold.on && round + 2 == ROUNDS);
                    hold.grip = (hold.grips * asks.z.max(0.0) / asks.truncate().length().max(1e-9)).min(1.0);
                }
            }
            let asks = draws - yields * speeds[0].1;
            self.help = carried * pace.lacks + asks * self.holds;
            if round + 1 < ROUNDS {
                self.holds = eased(asks.length(), HOLDS * weight);
                for at in 1..COUNT {
                    let asks = muscles[at].pulls - muscles[at].soft * (speeds[at].0 - speeds[PARENT[at]].0);
                    self.gives[at] = eased(asks.length(), self.links[at].strong * strength);
                    muscles[at].gives = self.gives[at];
                }
            }
        }

        self.ground = touch.iter().map(|hold| hold.force).sum();
        for (contact, hold) in self.contacts.iter_mut().zip(&touch) {
            contact.push = hold.force.z.max(0.0);
            contact.grip = hold.grip;
            if hold.grip < 1.0 {
                // It slips, and holds on again where it has come to.
                let here = (self.body.hips + hold.at).truncate();
                contact.hold = here + (contact.hold - here).clamp_length_max(hold.grips * contact.push / (firm * RISES));
            }
        }
        for at in 0..COUNT {
            self.body.spin[at] = (self.body.spin[at] + speeds[at].0 * h).clamp_length_max(FASTEST);
        }
        let goes = self.body.speed + speeds[0].1 * h;
        self.body.hips += goes * h;
        self.body.speed = goes + self.body.spin[0].cross(goes * h);
        for at in 0..COUNT {
            self.body.turn[at] = if at > 0 && self.links[at].path.is_empty() {
                self.body.turn[PARENT[at]] * aim.turn[at]
            } else {
                DQuat::from_scaled_axis(self.body.spin[at] * h) * self.body.turn[at]
            }
            .normalize();
        }
    }

    /// How high the ground is below a point at the end of this picture. Whoever stands does not ask twice.
    fn floor(&mut self, point: usize, at: DVec3, ground: &dyn Fn(Vec2) -> f32) -> f64 {
        let (here, contact) = (at.truncate(), &mut self.contacts[point]);
        if let Some((asked, high)) = contact.asked
            && here.distance(asked) < if at.z - high < 0.2 { 0.002 } else { 0.1 }
        {
            return high;
        }
        let high = level(ground, here);
        contact.asked = Some((here, high));
        high
    }

    /// What each foot should press on the ground with, and where, against the hips. The force goes through the middle of the body, so it
    /// tips nobody over.
    fn feet(&self, aim: &Aim, shape: &Shape, points: &[DVec3; POINTS], floors: &[f64; POINTS], force: DVec3) -> [(DVec3, DVec3); 2] {
        let prints = [LEFT, RIGHT].map(|side| {
            let own = &points[side * SOLE..(side + 1) * SOLE];
            let wants = (0..SOLE).any(|index| aim.stands[side * SOLE + index]);
            let on = (0..SOLE)
                .filter(|index| self.presses[side] > 0.0 && (!wants || aim.stands[side * SOLE + index]))
                // Over a hole a foot presses where it is, and not at the bottom.
                .map(|index| own[index].with_z((floors[side * SOLE + index] - self.body.hips.z).max(own[index].z - 5.0 * HOVERS)));
            Print::of(on, (own[4] + own[5] - own[0] - own[1]).truncate().normalize_or(DVec2::X))
        });
        let count = prints.iter().flatten().count().max(1) as f64;
        let floor = prints.iter().flatten().map(|print| print.high).sum::<f64>() / count;
        let high = (shape.middle.z - floor).max(0.1);
        let middle = shape.middle.truncate();
        let up = force.z.max(1.0);
        let level = force.truncate().clamp_length_max(0.9 * GRIP * up);
        let shares = share_out(&prints, self.presses, middle - level * (high / up));
        let at = shares.map(|(share, at)| at * share);
        let level = (middle - at[LEFT] - at[RIGHT]) * (up / high);
        let whole = level.clamp_length_max(0.9 * GRIP * up).extend(force.z);
        [LEFT, RIGHT].map(|side| {
            let (share, at) = shares[side];
            (whole * share * self.presses[side], at.extend(prints[side].map_or(floor, |print| print.high)))
        })
    }

    /// Gives the legs a goal that fits where she is. One that stands brings the hips to their path from wherever its foot is, and one that
    /// swings brings its foot to its place in the world from wherever the hips are.
    fn place_legs(&self, aim: &mut Aim, pace: &Pace, shape: &Shape) {
        let (goal, own) = (aim.turn[0], self.body.turn[0]);
        let off = (self.body.hips - aim.hips) * CATCHES[0] + (self.body.speed - pace.hips) * CATCHES[1];
        let legs: [[DQuat; 3]; 2] = [LEFT, RIGHT].map(|side| {
            let [thigh, shank, foot] = [THIGH, SHANK, FOOT].map(|part| part + side);
            let first = goal * aim.turn[thigh];
            let second = first * aim.turn[shank];
            let sole = second * aim.turn[foot];
            let (upper, lower) = (first * aim.joint[shank], second * aim.joint[foot]);
            let axis = first * aim.hinge[shank];
            let hip = aim.hips + goal * aim.joint[thigh];
            let leg = |hips: DQuat, by: DVec3| {
                let along = hips * goal.conjugate();
                let (upper, lower) = (along * upper, along * lower);
                let was = upper + lower;
                let [a, b] = reach(upper, lower, along * axis, was + (by - was).clamp_length_max(REACHES));
                let (first, second) = (a * along * first, b * along * second);
                [hips.conjugate() * first, first.conjugate() * second, second.conjugate() * sole]
            };
            let stands = leg(goal, self.body.hips + shape.joint[foot] - hip);
            let swings = leg(own, hip + upper + lower + off.with_z(0.0) - self.body.hips - shape.joint[thigh]);
            from_fn(|at| swings[at].slerp(stands[at], self.loads[side]).normalize())
        });
        for side in [LEFT, RIGHT] {
            for part in 0..3 {
                aim.turn[THIGH + 2 * part + side] = legs[side][part];
            }
        }
    }

    /// The muscles around one joint. `level` is how the goal stands in the world, and `holds` the torque that only keeps things up.
    /// `press` is what the ground pushes against a foot with.
    fn muscle(&self, at: usize, aim: &Aim, pace: &Pace, turns: &[DMat3; COUNT], level: DQuat, holds: DVec3, press: f64, h: f64) -> Muscle {
        let (link, up, of) = (&self.links[at], PARENT[at], f64::from);
        let kind = link.kind;
        let profile = &self.profile;
        let (own, above) = (self.body.turn[at], self.body.turn[up]);
        let spin = self.body.spin[at] - self.body.spin[up];
        let goal = (above * aim.turn[at]).slerp(level, (kind.level * of(profile.balance_gain)).min(0.9));
        let off = vector(goal * own.conjugate());
        let lag = kind.lags * of(profile.spine_lag);
        let quick = kind.quick * of(profile.stiffness).sqrt() * (1.0 - 0.35 * lag);
        let inertia = turns[at] * aim.inertia[at] * turns[at].transpose();
        // A little of the rest about every axis, because nothing real turns about its length without any effort.
        let inertia = inertia + DMat3::from_diagonal(DVec3::splat(0.02 * (inertia.x_axis.x + inertia.y_axis.y + inertia.z_axis.z)));
        let load = if at < THIGH { 0.0 } else { self.loads[at % 2] };
        let (bears, body) = (kind.bears[0] * self.total / ORDINARY * of(profile.stiffness).sqrt(), kind.bears[1]);
        let speed = above * pace.turn[at] * (1.0 - lag);
        let firm = 2.0 * of(profile.damping).max(0.6) / body;
        let stands = if at < FOOT {
            DMat3::from_diagonal(DVec3::splat(load * bears))
        } else {
            // An ankle that pulls harder than the sole is long and wide only tips the foot. What it gives about each axis of the foot stays
            // within that, so a foot that stands lies flat.
            let axes = turns[at] * DMat3::from_quat(link.segment.axes_local.as_dquat());
            let long = of(link.segment.length);
            let sole = DVec3::new(YAWS, long * 0.5 * INNER, long * 0.16 * INNER) * press;
            let asks = axes.transpose() * (off * bears + (speed - spin) * (firm * bears));
            let gives = DVec3::from_array(from_fn(|axis| eased(asks[axis].abs(), sole[axis])));
            axes * DMat3::from_diagonal(gives * (load * bears)) * axes.transpose()
        };
        let stiff = inertia * (quick * quick * (1.0 - load)) + stands;
        let slow = inertia * (2.0 * of(profile.damping) * quick * (1.0 - load)) + stands * firm;
        let soft = stiff * h + slow;
        let mut out = Muscle { pulls: holds + stiff * off - (stiff * spin) * h + slow * (speed - spin), soft: soft * h, gives: self.gives[at], ..Muscle::NONE };
        // A joint that is at its end holds by itself, and so does a hinge against everything but its own bend.
        let hard = 12.0 * kind.strong * self.total / ORDINARY;
        if kind.hinge {
            let axis = above * aim.hinge[at];
            let aside = DMat3::IDENTITY - outer(axis, axis);
            let calm = 0.2 * hard * h.max(1.0 / 120.0);
            out.binds += aside * (off * (0.2 * hard) - spin * (0.2 * hard * h) + (above * pace.turn[at] - spin) * calm);
            out.stops += aside * ((0.2 * hard * h + calm) * h);
        }
        if let Some((axis, far)) = aim.beyond(link, at, above.conjugate() * own) {
            let axis = above * axis;
            let calm = hard * h.max(1.0 / 60.0);
            out.binds += axis * (hard * far - (hard * h + calm) * spin.dot(axis));
            out.stops += outer(axis, axis) * ((hard * h + calm) * h);
        }
        out
    }

    /// How every part speeds up, in turning and in moving at the hips. Up the tree goes what each joint feels of everything behind it, and
    /// down again goes the answer.
    fn swing(&self, shape: &Shape, mut own: [Inertia; COUNT], mut force: [Wrench; COUNT], muscles: &[Muscle; COUNT]) -> [(DVec3, DVec3); COUNT] {
        let mut kept = [(DMat3::ZERO, DMat3::ZERO, DMat3::ZERO, DVec3::ZERO, DVec3::ZERO); COUNT];
        for at in (1..COUNT).rev() {
            let up = PARENT[at];
            let (inertia, loose) = (own[at], force[at]);
            if self.links[at].path.is_empty() {
                own[up] += inertia;
                force[up] += loose;
                continue;
            }
            let joint = shape.joint[at];
            let arm = cross(joint);
            let turns = inertia.turn + inertia.mixed * arm;
            let moves = inertia.mixed.transpose() + inertia.mass * arm;
            let muscle = &muscles[at];
            let back = (turns - arm * moves + muscle.soft * muscle.gives + muscle.stops).inverse();
            let left = muscle.pulls * muscle.gives + muscle.binds - (loose.turns - joint.cross(loose.pulls));
            // The joint itself goes around with the part before it.
            let goes = (shape.flow[up] + self.body.spin[up].cross(joint)).cross(self.body.spin[at] - self.body.spin[up]);
            let (a, b) = (turns * back, moves * back);
            let rest = Inertia {
                turn: inertia.turn - a * turns.transpose(),
                mixed: inertia.mixed - a * moves.transpose(),
                mass: inertia.mass - b * moves.transpose(),
            };
            own[up] += rest;
            force[up] += loose;
            force[up] += rest.times(DVec3::ZERO, goes);
            force[up] += Wrench { turns: a * left, pulls: b * left };
            kept[at] = (turns, moves, back, left, goes);
        }
        let mut out = [(DVec3::ZERO, DVec3::ZERO); COUNT];
        let free = own[0].mass.inverse();
        let through = own[0].mixed * free;
        let turned = (own[0].turn - through * own[0].mixed.transpose()).inverse() * (through * force[0].pulls - force[0].turns);
        out[0] = (turned, free * (-force[0].pulls - own[0].mixed.transpose() * turned));
        for at in 1..COUNT {
            let (turned, moved) = out[PARENT[at]];
            if self.links[at].path.is_empty() {
                out[at] = (turned, moved);
                continue;
            }
            let (turns, moves, back, left, goes) = kept[at];
            let moved = moved + goes;
            let bends = back * (left - turns.transpose() * turned - moves.transpose() * moved);
            out[at] = (turned + bends, moved + shape.joint[at].cross(bends));
        }
        out
    }

    /// Puts the body into a pose that has the goal. The bones between two parts share what the joint does, and all others keep what they have.
    fn write(&self, human: &Human, aim: &Aim, out: &mut Pose) {
        let hips = self.links[0].segment.bone;
        let parent = human.skeleton.parent(hips).map_or(Place::HERE, |bone| *self.posed.bone(bone));
        let place = Place { at: self.body.hips.as_vec3(), turn: self.body.turn[0].as_quat(), scale: self.posed.bone(hips).scale };
        let place = place.against(&parent);
        *out.bone(hips) = Place { turn: place.turn.normalize(), ..place };
        for (at, link) in self.links.iter().enumerate().skip(1).filter(|(_, link)| !link.path.is_empty()) {
            let turn = (self.body.turn[PARENT[at]].conjugate() * self.body.turn[at]).normalize();
            let turn = aim.beyond(link, at, turn).map_or(turn, |(axis, far)| DQuat::from_axis_angle(axis, far) * turn);
            let share = (link.path.len() - link.bends) as f64;
            let each = DQuat::from_scaled_axis(vector(turn * aim.turn[at].conjugate()) / share);
            let mut stands = DQuat::IDENTITY;
            for (index, bone) in link.path.iter().enumerate() {
                let before = stands;
                let place = out.bone(*bone);
                stands *= place.turn.as_dquat();
                if index >= link.bends {
                    stands = (each * stands).normalize();
                    place.turn = (before.conjugate() * stands).as_quat().normalize();
                }
            }
        }
    }
}

/// The part that a point belongs to.
fn owner(point: usize) -> usize {
    if point < 2 * SOLE { FOOT + point / SOLE } else { RESTS[point - 2 * SOLE].0 }
}

/// What turns one joint in a step, on the axes of the world. The first two may not be more than a muscle has, and the last two hold by
/// themselves. `soft` and `stops` say how much less it is for each radian a second squared that the joint speeds up.
#[derive(Clone, Copy, Debug)]
struct Muscle {
    pulls: DVec3,
    soft: DMat3,
    gives: f64,
    binds: DVec3,
    stops: DMat3,
}

impl Muscle {
    /// A matrix is by default the one that changes nothing, and here it has to be none.
    const NONE: Self = Self { pulls: DVec3::ZERO, soft: DMat3::ZERO, gives: 1.0, binds: DVec3::ZERO, stops: DMat3::ZERO };
}

/// The ground at one point in a step.
#[derive(Clone, Copy, Debug)]
struct Hold {
    link: usize,
    at: DVec3,
    /// The speed it should have against the one it has.
    aims: DVec3,
    on: bool,
    grip: f64,
    grips: f64,
    force: DVec3,
}

/// A whole take as this body would really do it, over ground at height 0. Faces, touches and which bones somebody recorded stay as they
/// are. If nobody looked for touches yet, they are found for this and not kept.
///
/// Experimental for fast-travelling locomotion clips: softer profiles lag behind the target's horizontal root trajectory relative to
/// the original `touches` schedule, so callers baking clips with planted feet should run [`crate::repair::plant`] afterwards and
/// verify the resulting slide and joint limits with [`crate::measure_with_mass`].
#[must_use]
pub fn physicalize(take: &Take, human: &Human, body: &BodyMass, profile: MuscleProfile) -> Take {
    let mut out = take.clone();
    let looked = take.touches.is_empty().then(|| {
        let mut take = take.clone();
        find_touches(&mut take, human);
        take.touches
    });
    let touches = looked.as_ref().unwrap_or(&take.touches);
    let mut layer = MuscleLayer::new(human, body.clone(), profile);
    let dt = 1.0 / take.fps;
    layer.reset(human, &take.poses[0]);
    if let Some(next) = take.poses.get(1) {
        layer.follow(human, next, dt);
    }
    for ((pose, touch), out) in take.poses.iter().zip(touches).zip(&mut out.poses).skip(1) {
        layer.step(human, pose, *touch, &|_| 0.0, dt, out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Skeleton;

    /// Only the bones that a human has, about as long as they are.
    fn somebody() -> Human {
        let mut names: Vec<String> = Vec::new();
        let (mut parents, mut places) = (Vec::new(), Vec::new());
        let mut bone = |name: &str, parent: Option<&str>, at: [f32; 3]| {
            parents.push(parent.map(|it| names.iter().position(|name| name == it).unwrap() as u16));
            names.push(name.into());
            places.push(Place::new(Vec3::from(at), Quat::IDENTITY));
        };
        bone("root", None, [0.0; 3]);
        bone("pelvis", Some("root"), [0.0, 0.0, 0.95]);
        for (index, name) in ["spine_01", "spine_02", "spine_03"].iter().enumerate() {
            bone(name, Some(["pelvis", "spine_01", "spine_02"][index]), [0.0, 0.0, 0.12]);
        }
        bone("neck_01", Some("spine_03"), [0.0, 0.0, 0.2]);
        bone("head", Some("neck_01"), [0.0, 0.0, 0.1]);
        for (side, x) in [("l", 1.0), ("r", -1.0)] {
            let of = |name: &str| format!("{name}_{side}");
            bone(&of("clavicle"), Some("spine_03"), [0.03 * x, 0.0, 0.15]);
            bone(&of("upperarm"), Some(&of("clavicle")), [0.15 * x, 0.0, 0.0]);
            bone(&of("lowerarm"), Some(&of("upperarm")), [0.0, 0.01, -0.27]);
            bone(&of("hand"), Some(&of("lowerarm")), [0.0, -0.02, -0.25]);
            bone(&of("thigh"), Some("pelvis"), [0.09 * x, 0.0, -0.05]);
            bone(&of("calf"), Some(&of("thigh")), [0.0, -0.01, -0.41]);
            bone(&of("foot"), Some(&of("calf")), [0.0, 0.01, -0.41]);
            bone(&of("ball"), Some(&of("foot")), [0.0, -0.14, -0.06]);
        }
        Human::of(&Skeleton::new(names, parents, places).unwrap()).unwrap()
    }

    fn layer(human: &Human, profile: MuscleProfile) -> MuscleLayer {
        MuscleLayer::new(human, BodyMass::standard(human), profile)
    }

    /// The same row of numbers for everybody who asks, between -1 and 1.
    struct Dice(u32);

    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            f64::from(self.0) / f64::from(u32::MAX) * 2.0 - 1.0
        }

        fn way(&mut self) -> DVec3 {
            DVec3::new(self.roll(), self.roll(), self.roll())
        }
    }

    impl MuscleLayer {
        fn aim_at_rest(&mut self, human: &Human) -> Aim {
            self.posed.clone_from(&human.still);
            self.aim(human, Touch::NONE, &|_| f32::NEG_INFINITY)
        }

        /// What every part weighs in turning and moving, and what goes on by itself without any force.
        fn parts(&self, shape: &Shape) -> ([Inertia; COUNT], [Wrench; COUNT]) {
            let inertias: [Inertia; COUNT] = from_fn(|at| {
                let segment = &self.links[at].segment;
                let axes = DMat3::from_quat((self.body.turn[at] * segment.axes_local.as_dquat()).normalize());
                Inertia::of(f64::from(segment.mass), shape.com[at], axes * DMat3::from_diagonal(segment.inertia_local.as_dvec3()) * axes.transpose())
            });
            let loose = from_fn(|at| {
                let (spin, flow) = (self.body.spin[at], shape.flow[at]);
                let has = inertias[at].times(spin, flow);
                Wrench { turns: spin.cross(has.turns) + flow.cross(has.pulls), pulls: spin.cross(has.pulls) }
            });
            (inertias, loose)
        }
    }

    /// The equations of Newton and Euler, from the outside in, ask for the torques that went into the answer.
    #[test]
    fn every_joint_turns_with_the_torque_it_was_given_and_nothing_else_pushes() {
        let human = somebody();
        let mut layer = layer(&human, MuscleProfile::neutral());
        let aim = layer.aim_at_rest(&human);
        let mut dice = Dice(7);
        for _ in 0..50 {
            layer.settle(aim.clone());
            layer.body.speed = dice.way() * 3.0;
            for at in 0..COUNT {
                layer.body.turn[at] = DQuat::from_scaled_axis(dice.way()) * layer.body.turn[at];
                layer.body.spin[at] = dice.way() * 6.0;
            }
            let shape = layer.body.shape(&layer.links, &aim, layer.total);
            let (inertias, loose) = layer.parts(&shape);
            let muscles: [Muscle; COUNT] = from_fn(|_| Muscle { pulls: dice.way() * 40.0, ..Muscle::NONE });
            let speeds = layer.swing(&shape, inertias, loose, &muscles);
            let mut needs: [Wrench; COUNT] = from_fn(|at| {
                let mut out = inertias[at].times(speeds[at].0, speeds[at].1);
                out += loose[at];
                out
            });
            for at in (1..COUNT).rev() {
                let own = needs[at];
                let torque = own.turns - shape.joint[at].cross(own.pulls);
                assert!(torque.distance(muscles[at].pulls) < 1e-8, "joint {at}: {torque} and not {}", muscles[at].pulls);
                needs[PARENT[at]] += own;
            }
            // Muscles only pull at her own bones, so nobody moves her middle or gives her a turn.
            assert!(needs[0].pulls.length() < 1e-8 && needs[0].turns.length() < 1e-8, "{:?}", needs[0]);
        }
    }

    /// What a shoulder really turned with, out of nothing but how fast everything behind it went before and after.
    #[test]
    fn no_muscle_is_stronger_than_it_is() {
        let human = somebody();
        for (profile, share) in [(MuscleProfile::neutral(), 1.0), (MuscleProfile { fatigue: 1.0, torque_scale: 0.8, ..MuscleProfile::neutral() }, 0.4)] {
            let mut layer = layer(&human, profile);
            let mut aim = layer.aim_at_rest(&human);
            layer.settle(aim.clone());
            let shoulder = 4;
            aim.turn[shoulder] = DQuat::from_rotation_x(-2.4) * aim.turn[shoulder];
            let pace = Pace { hips: DVec3::ZERO, turn: [DVec3::ZERO; COUNT], middle: DVec3::ZERO, rises: DVec3::ZERO, lacks: 1.0 };
            let (h, most) = (f64::from(STEP), layer.links[shoulder].strong * share);
            let mut worst = 0.0_f64;
            for _ in 0..200 {
                let shape = layer.body.shape(&layer.links, &aim, layer.total);
                let (inertias, loose) = layer.parts(&shape);
                let before = layer.body.clone();
                layer.solve(aim.clone(), &pace, &|_| -10.0, 0.0, h);
                // The field of speeds at the place where the hips were.
                let speeds: Vec<(DVec3, DVec3)> = {
                    let turns: [DVec3; COUNT] = from_fn(|at| (layer.body.spin[at] - before.spin[at]) / h);
                    let hips = ((layer.body.hips - before.hips) / h - before.speed) / h;
                    let mut out = vec![(turns[0], hips)];
                    for at in 1..COUNT {
                        let up = PARENT[at];
                        let goes = (shape.flow[up] + before.spin[up].cross(shape.joint[at])).cross(before.spin[at] - before.spin[up]);
                        out.push((turns[at], out[up].1 + shape.joint[at].cross(turns[at] - turns[up]) + goes));
                    }
                    out
                };
                let torque: DVec3 = [shoulder, 6, 8]
                    .map(|at| {
                        let mut needs = inertias[at].times(speeds[at].0, speeds[at].1);
                        needs += loose[at];
                        needs += Wrench::at(shape.com[at], -GRAVITY.as_dvec3() * f64::from(layer.links[at].segment.mass));
                        needs.turns - shape.joint[shoulder].cross(needs.pulls)
                    })
                    .iter()
                    .sum();
                worst = worst.max(torque.length());
            }
            println!("a shoulder of at most {most:.1} Nm turned with {worst:.1} Nm");
            assert!(worst < 1.02 * most && worst > 0.8 * most, "{worst} of {most}");
            let left = vector(aim.turn[shoulder] * (layer.body.turn[2].conjugate() * layer.body.turn[shoulder]).conjugate()).length();
            assert!(left < 1.2, "it gets there all the same: {left}");
        }
    }

    /// The report looks only at the poses that come out. What it calls a ghost is the hand at the hips, and the ground gives the rest.
    #[test]
    fn the_ghost_in_a_report_is_the_hand_at_her_hips() {
        let human = somebody();
        let body = BodyMass::standard(&human);
        let mut layer = layer(&human, MuscleProfile::neutral());
        let rest = human.skeleton.rest();
        layer.reset(&human, &rest);
        let (mut poses, mut helps, mut grounds) = (Vec::new(), Vec::new(), Vec::new());
        for frame in 0..150 {
            if frame == 10 {
                layer.apply_impulse(SegmentId::Thorax, Vec3::new(15.0, 20.0, 0.0));
            }
            let mut out = Pose::default();
            layer.step(&human, &rest, Touch(0b1111), &|_| 0.0, 1.0 / 60.0, &mut out);
            poses.push(out);
            let [ground, help] = layer.support().map(|force| force.as_dvec3());
            helps.push(help);
            grounds.push(ground);
        }
        let mut take = Take::new(human.skeleton.clone(), 60.0, poses);
        take.touches = vec![Touch(0b1111); 150];
        let frames = body.inverse_dynamics_residual(&human, &take, GRAVITY).frames;
        let weight = layer.total * 9.81;
        assert!((grounds[5].z - weight).abs() < 1.0 && helps[5].length() < 1.0, "she carries herself: {} and {}", grounds[5], helps[5]);
        let mut most = 0.0_f64;
        // From where the blow has gone in, and a report looks two pictures ahead and back.
        for frame in 22..146 {
            let mean = |of: &[DVec3]| of[frame - 1..=frame + 2].iter().sum::<DVec3>() / 4.0;
            let all = frames[frame].ground.as_dvec3() + frames[frame].force.as_dvec3();
            let gave = mean(&grounds) + mean(&helps);
            most = most.max(mean(&helps).length());
            assert!(all.distance(gave) < 0.03 * weight, "picture {frame}: the poses ask for {all}, and she had {gave}");
        }
        println!("the hand gave {most:.0} N at most, and she weighs {weight:.0} N");
        assert!(most < 0.25 * weight);
    }

    #[test]
    fn a_knee_and_a_neck_stop_where_they_end() {
        let human = somebody();
        let mut layer = layer(&human, MuscleProfile::neutral());
        let aim = layer.aim_at_rest(&human);
        for (at, turn, much) in [(12, -0.6, 0.55), (12, 0.6, 0.0), (12, 3.0, 0.36), (HEAD, 1.2, 0.0), (HEAD, 1.8, 0.31)] {
            let link = &layer.links[at];
            let bent = DQuat::from_rotation_x(turn) * link.still;
            let beyond = aim.beyond(link, at, bent).map_or(0.0, |(_, far)| far);
            assert!((beyond - much).abs() < 0.06, "{:?} turned by {turn} is {beyond} too far", link.segment.id);
            if let Some((axis, far)) = aim.beyond(link, at, bent) {
                let back = DQuat::from_axis_angle(axis, far) * bent;
                assert!(aim.beyond(link, at, back).is_none_or(|(_, far)| far < 1e-6));
            }
        }
    }
}
