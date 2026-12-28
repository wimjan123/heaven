//! Somebody who moves while the game goes on: walks, runs, sets off, stops, turns, steps aside and idles.
//!
//! The recorded rounds decide how a body goes: hips, back, arms and how a foot rolls and flies. Where a foot stands is planned in
//! the world, so it stays there until it leaves, however speed and direction change. Numbers in and a pose out.

mod horizon;
mod leap;
mod look;
mod low;
mod melt;
mod pass;
mod plain;
mod round;
mod tread;

use std::{cell::Cell, sync::Arc};

use glam::{Affine3A, Quat, Vec2, Vec3};

use crate::{
    Place, Pose, Posed,
    human::{AHEAD, Human, LEFT, RIGHT},
    take::{Take, Touch},
};

pub use horizon::{Anticipation, FutureStep, Horizon, HorizonConfig};
pub use leap::{Air, Eases, Haul, Leaps, Vaults};
pub use look::{AIMS, Eyes, Look};
pub use low::Low;
pub use melt::Melt;
pub use round::{Round, Swing};

pub(crate) use look::around;
pub use look::smooth;
use tread::settle;

const GRAVITY: f32 = 9.81;
/// Slower than this, in metres a second, somebody stops, and faster than this she sets off.
const STOPS: f32 = 0.1;
const GOES: f32 = 0.16;
/// Between these speeds a walk becomes a run.
const RUNS: [f32; 2] = [2.1, 2.9];
/// Radians that the feet leave to the back and the neck before they turn along, how long they wait, and when they do not wait.
const TWIST: f32 = 0.8;
/// More than this and the feet follow after a while.
const FOLLOWS: f32 = 0.45;
const WAIT: f32 = 0.45;
const FAR: f32 = 1.35;
/// Radians a second that somebody turns on the spot, and while she walks.
const TURNS: [f32; 2] = [2.9, 6.0];
/// A foot that stands this far from where it should, in metres and in radians, steps there.
const OFF: [f32; 2] = [0.05, 0.3];
/// Seconds of a step on the spot, and how high it goes in metres.
const STEP: f32 = 0.4;
/// The same for somebody whom a player steers, and how fast he turns, in radians a second.
const BRISK: f32 = 0.27;
/// How fast his own way of walking comes and goes with that, a second.
const KEEN: f32 = 8.0;
const SPINS: f32 = 8.0;
/// His hips turn this far against a foot that stands, in radians, and slower over the last part. And a step that turns him opens so far.
const WRINGS: [f32; 2] = [1.15, 0.5];
const OPENS: f32 = 1.35;
/// Metres that a foot has to be ahead of him to catch him.
const CATCHES: f32 = 0.03;
/// How much of what pushes him his trunk leans into, setting off, braking and in a curve, and how far at most, in radians. Whoever
/// brakes puts his feet ahead and keeps his trunk over them. In Epic's recording of a stop it even comes forward.
const LEANS: [f32; 3] = [0.85, 0.0, 0.85];
const TIPS: f32 = 0.5;
/// Whoever goes through a curve puts his feet on that curve, and not where he would be straight on: up to this much of a push, in
/// metres a second squared, and for so many seconds ahead.
const CURVES: (f32, f32) = (8.0, 0.45);
/// A foot of his that pulls his hips down by the first, in metres, lets go once the other one can nearly carry him, and by the second at
/// once. They never go down by more than the last.
const PULLS: [f32; 3] = [0.075, 0.11, 0.14];
/// He leaves a foot as far behind him as his step does by itself and a little more, between these, in metres.
const TRAILS: [f32; 2] = [0.5, 0.62];
const SPARES: f32 = 0.08;
/// How smoothly he notices that the ground goes up, how fast that counts at most, and how many seconds ahead of the treads his hips are.
/// Slower than CURB it is no stair but the stones of a street, and nothing changes.
const CURB: f32 = 0.3;
const RISES: (f32, f32, f32) = (9.0, 2.6, 0.18);
/// Metres to the nearest place with room for his foot from which on it does not stay where it is.
const ROOM: f32 = 0.02;
/// No step of his takes less than a share of a second.
const HURRIES: f32 = 6.5;
/// The same for a foot that he waits for with both of them off the ground.
const HOPS: f32 = 9.0;
/// How fast his hips go down at most, in metres a second.
const FALLS: f32 = 0.9;
/// And no foot of his comes down where it would need more than this of that.
const GIVES: f32 = 0.02;
const HIGH: f32 = 0.045;
/// The steepest that a heel comes up to reach the ground behind her, in radians.
const TIPTOE: f32 = 0.85;
/// And how fast, in radians a second.
const QUICK: f32 = 6.0;
/// How fast a foot rolls, in radians a second.
const ROLLS: f32 = 9.0;
/// The last part of the length of a leg, over which it goes straight ever more slowly.
const SOFT: f32 = 0.05;
/// How much of a leg somebody uses who steps down, because nobody lands on a straight one.
const EASY: f32 = 0.985;
/// Metres that her hips come down at most for a foot that lands.
const DIPS: f32 = 0.09;
/// Metres that a leg reaches less far with a foot behind her than with one ahead.
const HEELS: f32 = 0.13;
/// How fast a foot flies, in metres a second in the mean.
const SWINGS: f32 = 6.5;
/// The furthest that a foot points down from its shin, in radians.
const POINTS: f32 = 1.2;
/// Metres from which on the ground is not flat for a foot.
const ROUGH: f32 = 0.002;
/// How far behind her a foot lets go when she darts into a run, in lengths of a leg.
const DARTS: f32 = 0.52;
/// How much more of a step her hips go up by as soon as one foot is on it.
const PUSHES: f32 = 0.35;
/// Metres between the balls of both feet of somebody who stands where there is little room.
const STANCE: f32 = 0.14;
/// Metres from the joint of the toes to the end of a shoe.
const TIP: f32 = 0.07;
/// The furthest that hips turn along with a way that goes aside, in radians.
const SLANTS: f32 = 0.75;
/// Metres further from his middle that a foot stands of somebody who crouches.
const SPREADS: f32 = 0.16;
/// The longest picture in seconds. Whatever took longer was a pause.
const LONGEST: f32 = 0.27;
/// Metres between the balls of both feet of somebody who shuffles aside.
const BESIDE: f32 = 0.13;
/// Seconds that somebody who stands still trusts the ground below her.
const KEEPS: f32 = 0.3;
/// Metres that a sole keeps from the edge of a tread it flies over.
const SPARE: f32 = 0.035;
/// Whoever stops may stand with one foot this much further ahead than she does at rest, so that the last step can end where it was going.
const AHEAD_OF: f32 = 0.17;
/// How much of what she turns ahead of a turn her hips, her chest and her neck do. Her hips only while she walks.
const LEADS: [f32; 3] = [0.3, 0.7, 0.3];
/// Metres that her knees give before a stop, and before ground that goes up or down.
const BRACES: [f32; 2] = [0.02, 0.03];
/// The height in metres from which on they give all of that.
const SURPRISES: f32 = 0.2;
/// How much of a coming stop keeps her feet on the ground for longer, and how much of a coming stair shortens her steps.
const READIES: [f32; 2] = [0.5, 0.6];

/// Everything recorded that somebody moves with, on her own bones. Shared by all who are built like her.
pub struct Moves {
    pub human: Human,
    pub idle: Take,
    /// Ahead, to her left, back and to her right.
    pub walk: [Round; 4],
    pub run: [Round; 4],
    /// Other rounds, walking and running, for somebody whom a player steers.
    pub keen: Option<Box<[[Round; 4]; 2]>>,
    /// What somebody jumps, falls and lands with whom a player steers.
    pub leaps: Option<Box<Leaps>>,
    /// And what he crouches with.
    pub low: Option<Box<Low>>,
    pub eyes: Eyes,
}

/// What the game wants of her in one frame. She is where the game says, so no wall can be walked through.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    /// On the ground.
    pub at: Vec2,
    pub speed: Vec2,
    /// Which way she should face, in radians to the left of [`AHEAD`].
    pub faces: f32,
    /// A point in the world she looks at, and how much from 0 to 1.
    pub looks: Option<(Vec3, f32)>,
}

/// Goes to a value without swinging past it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring<T> {
    pub at: T,
    speed: T,
}

impl<T: Copy + std::ops::Add<Output = T> + std::ops::Sub<Output = T> + std::ops::Mul<f32, Output = T>> Spring<T> {
    /// `quick` is about how many times a second it covers two thirds of the way.
    pub fn go(&mut self, to: T, quick: f32, dt: f32) -> T {
        // The exact answer of a critically damped spring, so a slow computer gets the same motion.
        let fade = (-quick * dt).exp();
        let off = self.at - to;
        let push = (self.speed + off * quick) * dt;
        self.at = to + (off + push) * fade;
        self.speed = (self.speed - push * quick) * fade;
        self.at
    }

    pub fn still(at: T, none: T) -> Self {
        Self { at, speed: none }
    }
}

impl Spring<Vec2> {
    /// Goes along with something that moves under it at this height, and keeps its own speed on that.
    pub fn carried(&self, by: &Affine3A, high: f32) -> Self {
        Self { at: by.transform_point3(self.at.extend(high)).truncate(), speed: by.transform_vector3(self.speed.extend(0.0)).truncate() }
    }
}

/// A foot flat on the ground: where its ball is, and which way it points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Print {
    ball: Vec3,
    turn: f32,
    /// How much lower the ground is at the toes than at the heel, as an angle, and how much higher it is at its left than at its right.
    tilt: f32,
    roll: f32,
}

/// A foot in the air.
#[derive(Clone, Copy, Debug)]
struct Flight {
    from: Print,
    to: Print,
    /// How fast the place moves where it will come down.
    drift: (Spring<Vec3>, Spring<f32>),
    /// From 0 to 1, and how much of it goes by in a second.
    share: f32,
    rate: f32,
    /// How it was turned when it left, which the way of the recording does not know.
    pitch: f32,
    /// On which side it passes the other foot.
    passes: Option<f32>,
    /// How high the ground comes on its way, against where it left, and what it lifts itself for by now.
    tops: [f32; tread::LOOKS + 1],
    over: [f32; tread::LOOKS + 1],
    /// The place it holds on to, on ground that is not flat.
    aim: Option<Print>,
    /// How high it goes against the recording, because a hasty step stays low.
    high: f32,
    /// A step on the spot, and not one of a walk.
    small: bool,
    /// It has to be down sooner than its round says, so the round goes along with it.
    hastes: bool,
}

#[derive(Clone, Copy, Debug)]
struct Foot {
    print: Print,
    flight: Option<Flight>,
    pitch: f32,
    /// How much further its heel came up in the last picture, because the leg had to reach.
    raised: f32,
    /// How far it goes around the other one.
    round: Spring<Vec2>,
    /// It stood here before the round began, so it has no landing behind it and does not leave before the round comes by again.
    waits: bool,
    /// It came down in this round, on its heel or its toes as the recording has it.
    fresh: bool,
}

pub struct Walker {
    moves: Arc<Moves>,
    /// A player steers him, who changes his mind faster than anybody who goes somewhere. His feet let go sooner and close up faster.
    pub brisk: bool,
    /// What he does off the ground now, as the game has it. Whoever never leaves it goes as if this were not here.
    pub air: Air,
    leap: leap::Leaping,
    neck: Vec<Quat>,
    /// He crouches, and how far he is down.
    pub crouches: bool,
    low: Spring<f32>,
    /// How much of the rounds are those of somebody whom a player steers.
    keen: Spring<f32>,
    ready: bool,
    seconds: f32,
    /// The part of a round. The left foot lands at 0 and the right one at a half.
    phase: f32,
    goes: bool,
    feet: [Foot; 2],
    speed: Spring<Vec2>,
    /// The way she goes, or last went. A speed that dies away has no direction any more, and her arms still swing.
    way: Spring<Vec2>,
    /// How much of the way she goes is a run, and how large her steps are against the recording.
    size: Spring<f32>,
    runs: Spring<f32>,
    /// Which way her hips and her chest face.
    hips: Spring<f32>,
    chest: Spring<f32>,
    turning: Option<f32>,
    waited: f32,
    /// The height of the ground below her hips, and how far they come down for a leg that has to reach.
    ground: Spring<f32>,
    /// How fast the ground below him goes up, in metres a second.
    rise: Spring<f32>,
    sinks: Spring<f32>,
    lean: Spring<Vec2>,
    /// How hard she brakes or sets off, from 0 to 1.
    hard: Spring<f32>,
    /// To the leg she stands on.
    weight: Spring<Vec2>,
    /// Below her hips. There is always something to stand on.
    home: Vec3,
    /// How far her hips turn along with a way that goes aside.
    slant: Spring<f32>,
    /// Where each foot found room last, for which spot and turn, and when.
    kept: [Cell<Option<(Vec2, f32, f32, Print)>>; 2],
    look: Look,
    /// What is about to happen to her.
    horizon: Horizon,
    /// How far each foot that stands pulled her hips down in the last picture.
    pulls: [f32; 2],
    /// Where each ankle had to be in the last picture, also when a leg was too short for that.
    ankles: Option<[Place; 2]>,
    pose: Pose,
    posed: Posed,
}

impl Print {
    fn turned(&self) -> Quat {
        Quat::from_rotation_z(self.turn)
    }

    /// From a foot that lies flat to one that lies along the ground below this one.
    fn lies(&self) -> Quat {
        let turned = self.turned();
        let slope = Quat::from_axis_angle(turned * Vec3::X, self.tilt);
        if self.roll == 0.0 { slope } else { Quat::from_axis_angle(turned * AHEAD, self.roll) * slope }
    }
}

/// The ground as somebody gives it. A height that is no number is no ground.
fn real<'a>(ground: &'a dyn Fn(Vec2) -> f32) -> impl Fn(Vec2) -> f32 + 'a {
    |at| Some(ground(at)).filter(|high| !high.is_nan()).unwrap_or(f32::NEG_INFINITY)
}

impl Walker {
    pub fn new(moves: Arc<Moves>) -> Self {
        let pose = moves.human.skeleton.rest();
        let foot = Foot { print: Print::default(), flight: None, pitch: 0.0, raised: 0.0, round: Spring::default(), waits: false, fresh: false };
        Self {
            posed: moves.human.place(&pose),
            pose,
            moves,
            brisk: false,
            air: Air::default(),
            leap: leap::Leaping::default(),
            neck: Vec::new(),
            crouches: false,
            low: Spring::default(),
            keen: Spring::default(),
            ready: false,
            seconds: 0.0,
            phase: 0.0,
            goes: false,
            feet: [foot; 2],
            speed: Spring::default(),
            way: Spring::still(AHEAD.truncate(), Vec2::ZERO),
            size: Spring::default(),
            runs: Spring::default(),
            hips: Spring::default(),
            chest: Spring::default(),
            turning: None,
            waited: 0.0,
            ground: Spring::default(),
            rise: Spring::default(),
            sinks: Spring::default(),
            lean: Spring::default(),
            hard: Spring::default(),
            weight: Spring::default(),
            home: Vec3::ZERO,
            slant: Spring::default(),
            kept: Default::default(),
            look: Look::default(),
            horizon: Horizon::default(),
            pulls: [0.0; 2],
            ankles: None,
        }
    }

    /// Goes on from a pose that somebody else made, with both feet where they stand in it.
    pub fn take_over(&mut self, pose: &Pose, now: &Now, ground: &dyn Fn(Vec2) -> f32) {
        self.stand(now, ground);
        let human = &self.moves.human;
        let posed = human.place(pose);
        for side in [LEFT, RIGHT] {
            let (_, ball, pitch) = round::sole(human, &posed, side);
            let way = human.turned(&posed, human.leg[side].end) * AHEAD;
            let print = Print {
                ball: ball.with_z(Some(ground(ball.truncate())).filter(|high| high.is_finite()).unwrap_or(self.home.z)),
                turn: around(crate::heading(way)),
                tilt: 0.0,
                roll: 0.0,
            };
            if ball.z - print.ball.z < 0.12 && ball.truncate().distance(now.at) < 0.9 {
                self.feet[side] = Foot { print, flight: None, pitch: pitch.max(0.0), raised: 0.0, round: Spring::default(), waits: false, fresh: false };
            }
        }
    }

    /// Puts her there at once, as after a cut.
    pub fn stand(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32) {
        let (now, ground) = (&self.whole(now), &real(ground));
        let look = std::mem::take(&mut self.look);
        let home = self.level(now.at, ground);
        *self = Self {
            ready: true,
            brisk: self.brisk,
            air: self.air,
            crouches: self.crouches,
            low: self.low,
            keen: self.keen,
            look,
            horizon: Horizon::new(self.horizon.config),
            seconds: self.seconds,
            home,
            ..Self::new(self.moves.clone())
        };
        // Where she is now, or the next step would take her for somebody who was put elsewhere.
        *self.pose.bone(self.moves.human.root) = Place::new(home, Quat::from_rotation_z(now.faces));
        self.hips = Spring::still(now.faces, 0.0);
        self.chest = Spring::still(now.faces, 0.0);
        for side in [LEFT, RIGHT] {
            self.feet[side].print = self.rests(side, now.at, now.faces, ground);
        }
        self.ground = Spring::still((self.feet[LEFT].print.ball.z + self.feet[RIGHT].print.ball.z) / 2.0, 0.0);
    }

    /// What she stands on, below her hips. When there is nothing it is where it was.
    fn level(&self, at: Vec2, ground: &dyn Fn(Vec2) -> f32) -> Vec3 {
        Some(ground(at)).filter(|high| high.is_finite()).map_or(at.extend(self.home.z), |high| at.extend(high))
    }

    /// What the game wants, without a number that is none. Such a one is as it was.
    fn whole(&self, now: &Now) -> Now {
        let or = |value: f32, before: f32| if value.is_finite() { value } else { before };
        Now {
            at: Vec2::new(or(now.at.x, self.home.x), or(now.at.y, self.home.y)),
            speed: if now.speed.is_finite() { now.speed } else { Vec2::ZERO },
            faces: or(now.faces, self.hips.at),
            looks: now.looks.filter(|(at, much)| at.is_finite() && much.is_finite()),
        }
    }

    /// What she stands on goes somewhere and takes her along, with her feet, the ground below them and everything she is about to do.
    /// It can only turn about what is up.
    pub fn carry(&mut self, by: &Affine3A) {
        let (_, turn, _) = by.to_scale_rotation_translation();
        let turned = crate::heading(turn * AHEAD);
        let point = |at: Vec3| by.transform_point3(at);
        let way = |way: Vec2| (turn * way.extend(0.0)).truncate();
        let print = |it: Print| Print { ball: point(it.ball), turn: it.turn + turned, ..it };
        for foot in &mut self.feet {
            foot.print = print(foot.print);
            foot.round = Spring { at: way(foot.round.at), speed: way(foot.round.speed) };
            if let Some(flight) = &mut foot.flight {
                (flight.from, flight.to, flight.aim) = (print(flight.from), print(flight.to), flight.aim.map(print));
                flight.drift.0 = Spring { at: point(flight.drift.0.at), speed: turn * flight.drift.0.speed };
                flight.drift.1.at += turned;
            }
        }
        for spring in [&mut self.speed, &mut self.way, &mut self.lean, &mut self.weight] {
            *spring = Spring { at: way(spring.at), speed: way(spring.speed) };
        }
        self.hips.at += turned;
        self.chest.at += turned;
        self.turning = self.turning.map(|it| it + turned);
        let home = point(self.home);
        self.ground.at += home.z - self.home.z;
        self.home = home;
        self.kept = Default::default();
        self.horizon.carry(by);
        let root = self.pose.bone(self.moves.human.root);
        (root.at, root.turn) = (point(root.at), (turn * root.turn).normalize());
        self.pose.place(&self.moves.human.skeleton, &mut self.posed);
    }

    /// Where a foot stands when she stands there and faces that way. The faster she goes, the more it is where the recording has it.
    fn rests(&self, side: usize, at: Vec2, faces: f32, ground: &dyn Fn(Vec2) -> f32) -> Print {
        let (spot, turn) = self.spot(side, at, faces);
        // Whoever stands asks for the same place in every picture. Where there is room it has to be the very same one.
        let kept = self.kept[side].get().filter(|(at, faces, when, print)| {
            self.seconds - when < KEEPS
                && if print.ball.truncate() == *at { (*at, *faces) == (spot, turn) } else { at.distance(spot) < 0.003 && (faces - turn).abs() < 0.01 }
        });
        if let Some(kept) = kept {
            return kept.3;
        }
        let made = settle(spot, turn, self.home, self.beside(side), ground);
        self.kept[side].set(Some((spot, turn, self.seconds, made)));
        made
    }

    /// Which side a foot is on, for somebody who stands still and wants both on one level.
    fn beside(&self, side: usize) -> Option<f32> {
        (!self.goes).then_some(if side == LEFT { 1.0 } else { -1.0 })
    }

    /// The same before anybody looked at the ground.
    fn spot(&self, side: usize, at: Vec2, faces: f32) -> (Vec2, f32) {
        let (still, turn) = self.stance(side);
        let recorded = || self.moves.mix(self.hips.at, self.way.at, self.runs.at.clamp(0.0, 1.0), self.keen.at, self.low.at).rests(side);
        let (shuffles, size) = (self.shuffles(), self.size.at.clamp(0.0, 1.0));
        let ball = if self.goes { still.lerp(recorded(), size * (1.0 - shuffles)) } else { still };
        let place = |ball: Vec2| at + (Quat::from_rotation_z(faces) * ball.extend(0.0)).truncate();
        let aside = self.aside();
        if !self.goes {
            // When the other foot had to come over to find room on this level, this one makes room for it.
            let spot = place(ball);
            let left = (Quat::from_rotation_z(faces) * Vec3::X).truncate() * if side == LEFT { 1.0 } else { -1.0 };
            let other = self.kept[1 - side]
                .get()
                .filter(|(at, _, when, print)| self.seconds - when < 2.0 * KEEPS && print.ball.truncate() != *at)
                .map(|it| it.3.ball.truncate());
            let short = other.map_or(0.0, |other| (STANCE - (spot - other).dot(left)).clamp(0.0, 0.16));
            return (if short > 0.0 { spot + left * short } else { spot }, faces + turn);
        }
        if aside <= 0.0 {
            return (place(ball), faces + turn);
        }
        // Whoever crosses her legs has one foot in front of the other from the first step on, or they would go through each other.
        let ahead = ball.y + (recorded().y - ball.y) * aside * smooth(size / 0.2) * (1.0 - shuffles.powi(3));
        let spot = place(ball.with_y(ahead));
        // And who does not cross them puts a foot down beside the other one, never on it.
        let other = self.feet[1 - side];
        let other = other.flight.map_or(other.print, |flight| flight.to).ball.truncate();
        let left = (Quat::from_rotation_z(faces) * Vec3::X).truncate() * if side == LEFT { 1.0 } else { -1.0 };
        let short = (BESIDE - (spot - other).dot(left)).clamp(0.0, 0.4);
        (spot + left * short * smooth(2.0 * shuffles - 0.5), faces + turn)
    }

    /// What of each foot is on the ground.
    pub fn touch(&self) -> Touch {
        if self.leap.flies {
            return Touch::NONE;
        }
        // Closer than this to flat, in radians, the whole sole is down.
        const FLAT: f32 = 0.005;
        [LEFT, RIGHT].into_iter().filter(|side| self.feet[*side].flight.is_none()).fold(Touch::NONE, |mut sum, side| {
            // The heel of somebody whose leg came up short has gone further than planned, and the pose knows.
            let pitch = round::sole(&self.moves.human, &self.posed, side).2 - self.feet[side].print.tilt;
            if pitch < FLAT {
                sum = sum.with(Touch::HEEL[side]);
            }
            if pitch > -FLAT {
                sum = sum.with(Touch::BALL[side]);
            }
            sum
        })
    }

    /// Whether each foot stands, for the sound of steps.
    pub fn stands(&self) -> [bool; 2] {
        self.feet.map(|foot| foot.flight.is_none() && !self.leap.flies)
    }

    /// The part of a round that is on, when she walks. The left foot lands at 0 and the right one at a half.
    pub fn phase(&self) -> Option<f32> {
        self.goes.then_some(self.phase)
    }

    /// Where both ankles belong for the feet that she planned, for whoever moves her hips after this. Off the ground it is where they are.
    pub fn ankles(&self) -> [Place; 2] {
        self.ankles.unwrap_or_else(|| self.moves.human.leg.map(|leg| *self.posed.bone(leg.end)))
    }

    pub fn moves(&self) -> &Moves {
        &self.moves
    }

    /// The pose of the last step, with its root in the world.
    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    /// The pose of the last step on the axes of the world.
    pub fn posed(&self) -> &Posed {
        &self.posed
    }

    /// How far she looks ahead from now on, and how much she makes of it.
    pub fn set_horizon(&mut self, config: HorizonConfig) {
        self.horizon.config = config;
    }

    /// What she did in the last step for what comes.
    pub fn anticipation(&self) -> Anticipation {
        self.horizon.anticipation()
    }

    /// One frame on. `ground` gives the height of the floor. The root of the pose is in the world.
    pub fn step(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32, dt: f32, out: &mut Pose) {
        self.step_with_future(now, &[], ground, dt, out);
    }

    /// The same for somebody of whom the game knows where she will be in the next second, the soonest first. Without any of that she
    /// goes by how her speed and her turn have been changing.
    pub fn step_with_future(&mut self, now: &Now, future: &[FutureStep], ground: &dyn Fn(Vec2) -> f32, dt: f32, out: &mut Pose) {
        let passed = dt;
        let (now, ground) = (&self.whole(now), &real(ground));
        let dt = if dt.is_finite() { dt.clamp(0.0, LONGEST) } else { 0.0 };
        if !self.ready || now.at.distance(self.pose.bones()[usize::from(self.moves.human.root)].at.truncate()) > 1.0 {
            self.stand(now, ground);
        }
        self.horizon.update(now, future, ground, passed);
        if self.leaps(now, ground, dt) {
            self.ankles = None;
            out.clone_from(&self.pose);
            return;
        }
        // A picture that took long must not throw a foot past its place.
        let parts = (dt / 0.034).ceil().clamp(1.0, 8.0);
        let part = dt / parts;
        for index in 1..=parts as usize {
            let at = now.at - now.speed * (dt - part * index as f32);
            self.part(&Now { at, ..*now }, ground, part);
        }
        self.shape(now, dt);
        out.clone_from(&self.pose);
    }

    /// Time goes on: her pace, which way she faces and where her feet go.
    fn part(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32, dt: f32) {
        self.seconds += dt;
        let coming = self.horizon.anticipation();
        let was_home = self.home.z;
        self.home = self.level(now.at, ground);
        let was = self.speed.at;
        let speed = self.speed.go(now.speed, 14.0, dt);
        let pace = speed.length();
        self.turn(now, pace, dt);

        let asked = now.speed.length();
        if self.goes && asked < STOPS && pace < 0.45 {
            self.goes = false;
        } else if !self.goes && asked > GOES {
            self.goes = true;
            self.set_off(speed);
        }
        let to = if pace > 0.3 { speed / pace } else { self.way.at };
        let way = self.way.go(to, 10.0, dt);
        let runs = self.runs.go(smooth((pace - RUNS[0]) / (RUNS[1] - RUNS[0])), 8.0, dt);
        let moves = self.moves.clone();
        if self.brisk || self.keen.at != 0.0 {
            let keen = self.keen.go(f32::from(u8::from(self.brisk)), KEEN, dt);
            if !self.brisk && keen < 0.002 {
                self.keen = Spring::default();
            }
        }
        self.goes_low(dt);
        let mix = moves.mix(self.hips.at, way, runs, self.keen.at, self.low.at);
        let own = mix.sum(|round| round.speed.length());
        self.size.go(if self.goes { (pace / own.max(0.1)).clamp(0.0, 1.15).powf(0.75) } else { 0.0 }, if self.goes || self.brisk { 9.0 } else { 6.0 }, dt);

        // Slower steps are shorter and take longer, about as much of each.
        // Aside at an easy pace nobody crosses her legs, and on a stair every tread gets a foot. Both are short quick steps.
        let steep = self.ground.speed.abs() / pace.max(0.3);
        // How much further up or down it goes than it does already. On a stair that goes on she has nothing to get ready for.
        let far = (pace * self.horizon.config.window()).max(0.3);
        let surprise = (coming.ground_delta.abs() - steep * far).max(0.0);
        let (shuffles, climbs) = (self.shuffles(), smooth((steep + READIES[1] * surprise / far) / 0.45));
        // Both at once is a stair sideways, and there a foot takes its time to come down beside the other one.
        let short = (1.0 - 0.5 * shuffles.max(climbs)) * (1.0 + 0.4 * shuffles * climbs);
        // Whoever brakes hard or darts off keeps a foot on the ground, because nothing else can push her.
        let hard = self.hard.go(smooth((((speed - was) / dt.max(1e-4)).length() - 3.5) / 4.0) * smooth(pace - 0.6), 12.0, dt).clamp(0.0, 1.0);
        let round = mix.sum(|round| round.seconds) * (own / pace.max(0.25)).powf(0.5).clamp(0.82, 1.7) * short;
        let stands = (mix.sum(|round| round.stands) + 0.06 * (1.0 - pace / own.max(0.1)).clamp(0.0, 1.0)).min(0.68);
        let stands = stands + (0.58 - stands).max(0.0) * hard.max(READIES[0] * coming.braking);
        let before = self.phase;
        if self.goes {
            let hurries = self.hurries().min(3.0 / round);
            // Written so that nobody else gets another last digit.
            self.phase = (self.phase + if hurries > 1.0 / round { dt * hurries } else { dt / round }).fract();
        }
        let before = if self.falls(now.at) { self.steps_now(speed, stands) } else { before };
        for side in [LEFT, RIGHT] {
            self.foot(side, now, before, round, stands, &mix, ground, dt);
        }
        if !self.goes {
            self.shuffle(now, ground);
        }

        // The leg on top gets straight while the other foot is still on its way up to it.
        let height = |foot: &Foot| {
            foot.flight.map_or(foot.print.ball.z, |flight| {
                flight.from.ball.z
                    + (flight.to.ball.z - flight.from.ball.z) * smooth(if flight.to.ball.z > flight.from.ball.z { 2.0 * flight.share } else { flight.share })
            })
        };
        let (left, right) = (height(&self.feet[LEFT]), height(&self.feet[RIGHT]));
        // On a stair she hangs a little nearer to the lower foot, because that leg has to reach.
        // Up a step she pushes herself onto the foot that is there already.
        let (top, below) = if left > right { (LEFT, RIGHT) } else { (RIGHT, LEFT) };
        let climbs = (self.feet[top].print.ball - self.feet[below].print.ball).truncate().dot(self.way.at) > 0.0;
        let pushes = if self.goes && climbs && self.feet[top].flight.is_none() { PUSHES * (left - right).abs() } else { 0.0 };
        let under = (left + right) / 2.0 - 0.15 * (left - right).abs() + pushes;
        // A spring stays behind what goes up all the time. Who runs up a stair would sag through his knees.
        let under = if self.brisk {
            let rise = self.rise.go((self.home.z - was_home) / dt.max(1e-4), RISES.0, dt);
            under + (rise.abs() - CURB).clamp(0.0, RISES.1) * rise.signum() * RISES.2
        } else {
            under
        };
        // Whoever knows that she has to stop or step up or down goes there with soft knees.
        let braces = if self.goes { BRACES[0] * coming.braking + BRACES[1] * smooth(surprise / SURPRISES) } else { 0.0 };
        self.ground.go(under - braces, 11.0, dt);

        let push = (speed - was) / dt.max(1e-4) / GRAVITY;
        let curve = Vec2::new(-speed.y, speed.x) * self.hips.speed / GRAVITY;
        // Into what pushes her, a little ahead all the time, and more up a stair. Down one she leans back.
        let climbs = if pace > 0.2 { (self.ground.speed / pace).clamp(-0.6, 0.6) } else { 0.0 };
        let into = if self.brisk {
            // Whoever sets off falls into it with all of his body, or his legs would run away from under him.
            let ahead = push.dot(self.way.at);
            (self.way.at * ahead * LEANS[usize::from(ahead < 0.0)] + curve * LEANS[2]).clamp_length_max(TIPS)
        } else {
            (push * 0.3 + curve * 0.3).clamp_length_max(0.1)
        };
        let into = into + self.leans_ahead(coming.lean, into);
        self.lean.go(
            into + self.way.at * self.size.at.min(1.0) * (0.03 + if climbs > 0.0 { 0.32 } else { 0.1 } * climbs),
            if self.brisk { 10.0 } else { 6.0 },
            dt,
        );
        // Whoever lifts a foot first leans over the other one.
        let over = |side: usize| (self.feet[side].print.ball.truncate() - now.at) * 0.32;
        let to = match self.stands() {
            _ if self.goes => Vec2::ZERO,
            [true, false] => over(LEFT),
            [false, true] => over(RIGHT),
            _ => Vec2::ZERO,
        };
        self.weight.go(to, 9.0, dt);
    }

    /// What is missing from how she leans already for what is about to push her. In a curve that goes on that is nothing.
    fn leans_ahead(&self, coming: Vec2, into: Vec2) -> Vec2 {
        // Whoever a player steers keeps his trunk over his feet when he brakes, as in the recordings.
        let back = coming.dot(self.way.at).min(0.0);
        let coming = if self.brisk { coming - self.way.at * back } else { coming.clamp_length_max(0.1) };
        let way = coming.normalize_or_zero();
        way * (coming.length() - into.dot(way).max(0.0)).max(0.0)
    }

    /// Her chest goes first and her hips follow. On the spot they only do when the back cannot do it alone.
    fn turn(&mut self, now: &Now, pace: f32, dt: f32) {
        let hips = self.hips.at;
        // Aside nobody walks with her hips square to where she looks. They turn half way along, or half way back when she goes back.
        let goes = if now.speed.length() > STOPS { now.speed } else { self.way.at };
        let way = around(crate::heading(goes.extend(0.0)) - now.faces);
        let back = std::f32::consts::PI - way.abs();
        let slants = if way.abs() < 1.75 { way } else { -back * way.signum() };
        let much = if self.goes { smooth((way.abs().min(back) - 0.3) / 0.3) * smooth((pace - 0.9) / 0.5) } else { 0.0 };
        let slant = if much > 0.0 || self.slant.at != 0.0 { self.slant.go(slants.clamp(-SLANTS, SLANTS) * much, 5.0, dt) } else { 0.0 };
        if slant.abs() < 1e-4 && much <= 0.0 {
            self.slant = Spring::default();
        }
        let faces = hips + around(now.faces - hips);
        let lead = self.horizon.anticipation().yaw_lead;
        let goal = faces + slant + if self.goes { LEADS[0] * lead } else { 0.0 };
        let off = goal - hips;
        if self.goes {
            self.turning = Some(goal);
            self.waited = 0.0;
        } else {
            self.waited = if off.abs() > FOLLOWS { self.waited + dt } else { 0.0 };
            if self.waited > WAIT || off.abs() > FAR || self.brisk && off.abs() > FOLLOWS {
                self.turning = Some(goal);
            } else if let Some(turning) = &mut self.turning {
                // Once she turns she turns all the way.
                *turning = goal;
                if off.abs() < 0.03 && self.hips.speed.abs() < 0.1 {
                    self.turning = None;
                }
            }
        }
        let most = if self.brisk {
            SPINS
        } else if self.goes {
            TURNS[1] - 2.0 * (pace / 4.0).min(1.0)
        } else {
            TURNS[0]
        };
        let to = self.turning.unwrap_or(hips);
        let most = if self.brisk { most * self.wrings(to - hips) } else { most };
        // A spring towards a goal far away would whirl her around.
        let near = to.clamp(hips - most * 0.28, hips + most * 0.28);
        self.hips.go(
            near,
            if self.brisk {
                15.0
            } else if self.goes {
                9.0
            } else {
                7.0
            },
            dt,
        );
        let chest = self.chest.at;
        // The chest goes nearly all the way back to where she looks.
        let follows = 0.62 + 0.36 * (slant.abs() / SLANTS).min(1.0);
        let ahead = self.hips.at + ((faces - self.hips.at).clamp(-TWIST, TWIST) * follows + LEADS[1] * lead).clamp(-TWIST, TWIST);
        self.chest.go(ahead.clamp(chest - 2.0, chest + 2.0), if self.brisk { 13.0 } else { 8.0 }, dt);
        // Both count on, so neither ever jumps by a whole turn.
    }

    /// How much of his turn that way his feet allow. A foot that stands does not turn along, and legs that are wrung go through each other.
    fn wrings(&self, to: f32) -> f32 {
        let wrung = self.feet.iter().filter(|it| it.flight.is_none()).map(|it| around(self.hips.at - it.print.turn) * to.signum()).fold(f32::MIN, f32::max);
        smooth((WRINGS[0] - wrung) / WRINGS[1]).max(0.05)
    }

    /// Which way his feet have to point once he stands in the way that he turns to.
    fn opens(&self) -> f32 {
        self.turning.map_or(self.hips.at, |to| self.hips.at + (to - self.hips.at).clamp(-OPENS, OPENS))
    }

    /// How much of her way goes aside and not ahead or back.
    fn aside(&self) -> f32 {
        let way = Quat::from_rotation_z(-self.hips.at) * self.way.at.extend(0.0);
        smooth((way.x.abs() - 0.45) / 0.35)
    }

    /// How much of her way is a shuffle aside, with feet that close up and never cross.
    fn shuffles(&self) -> f32 {
        self.aside() * (1.0 - smooth((self.speed.at.length() - 1.0) / 0.7))
    }

    /// He goes on, and neither foot is ahead of him any more to catch him.
    fn falls(&self, at: Vec2) -> bool {
        let way = self.speed.at.normalize_or_zero();
        self.brisk
            && self.goes
            && self.speed.at.length() > 0.3
            && self.feet.iter().all(|it| it.flight.is_none() && (it.print.ball.truncate() - at).dot(way) < CATCHES)
    }

    /// So he does not wait until it is the turn of a foot. Gives where the round is just before that.
    fn steps_now(&mut self, speed: Vec2, stands: f32) -> f32 {
        // When the feet are level on a tread, keep the foot that was due to lift.
        // Taking the other one twice in a row would throw his hips and arms half a cycle ahead.
        let next = if (self.phase - stands + 0.25).rem_euclid(1.0) < 0.5 { LEFT } else { RIGHT };
        let first = self.first(speed, next);
        self.feet[first].waits = false;
        self.feet[1 - first].waits = false;
        self.phase = (stands + 0.01 + 0.5 * first as f32).fract();
        (stands - 0.01 + 0.5 * first as f32).rem_euclid(1.0)
    }

    /// Her round begins just before the first foot leaves.
    fn set_off(&mut self, speed: Vec2) {
        if self.size.at < 0.1 {
            self.way = Spring::still(speed.normalize_or(self.way.at), Vec2::ZERO);
        }
        let stands = self.moves.mix(self.hips.at, speed, 0.0, self.keen.at, self.low.at).sum(|round| round.stands);
        if let Some((side, flight)) = [LEFT, RIGHT].into_iter().find_map(|side| Some((side, self.feet[side].flight?))) {
            self.phase = (stands + flight.share * (1.0 - stands) + 0.5 * side as f32).fract();
            return;
        }
        let first = self.first(speed, RIGHT);
        // Just before it leaves, so that her weight goes over first.
        self.phase = (stands - 0.03 + 0.5 * first as f32).rem_euclid(1.0);
        self.feet[first].waits = false;
        self.feet[1 - first].waits = (stands - 0.03 + 0.5).fract() > 0.5;
        self.feet.iter_mut().for_each(|foot| foot.fresh = false);
    }

    /// The foot that goes first: the one on the side she goes to, or the one that is further behind.
    fn first(&self, speed: Vec2, tied: usize) -> usize {
        let way = speed.normalize_or_zero();
        let along = |side: usize| self.feet[side].print.ball.truncate().dot(way);
        let to_left = (Quat::from_rotation_z(-self.hips.at) * way.extend(0.0)).x;
        if to_left.abs() > 0.5 {
            if to_left > 0.0 { LEFT } else { RIGHT }
        } else if along(LEFT) < along(RIGHT) - 0.02 {
            LEFT
        } else if along(RIGHT) < along(LEFT) - 0.02 {
            RIGHT
        } else {
            tied
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn foot(&mut self, side: usize, now: &Now, before: f32, round: f32, stands: f32, mix: &Mix, ground: &dyn Fn(Vec2) -> f32, dt: f32) {
        let clock = |phase: f32| (phase - 0.5 * side as f32).rem_euclid(1.0);
        let (was, own) = (clock(before), clock(self.phase));
        let speed = self.speed.at;
        let size = self.size.at.min(1.0);
        let foot = self.feet[side];
        if foot.flight.is_none() && self.goes {
            if own < was {
                self.feet[side].waits = false;
            }
            let leaves = own >= stands && own < 0.9 && !self.feet[side].waits;
            // A foot that set off in the middle of a round, or a sudden dash, would be torn off her leg otherwise.
            let away = foot.print.ball.truncate().distance(now.at) / self.moves.human.leg_length();
            // One that landed ahead of somebody who stops after all is not torn off, and waits for her.
            let behind = (foot.print.ball.truncate() - now.at).dot(self.way.at) < 0.0 || self.runs.at > 0.1;
            let far = away > 0.6 && own < 0.9 && behind;
            let hard = self.hard.at > 0.25;
            let other = self.feet[1 - side].flight.is_none_or(|flight| flight.share > if hard { 0.85 } else { 0.5 });
            // While she brakes or darts off the other foot has to carry her first.
            // Whoever darts into a run lets go of the ground, or that leg would pull her down.
            let darts = away > DARTS && now.speed.length() > RUNS[1];
            if (leaves && (other || !hard))
                || darts
                || (far && (other || (!hard && speed.length() > 1.8)))
                || away > 0.75
                || (self.brisk && self.drags(side, now.at))
            {
                let rate = 1.0 / (1.0 - own).max(0.18) / round;
                let (at, faces) = self.lands(now, 1.0 / rate, stands * round);
                let to = self.rests(side, at, faces, ground);
                self.feet[side].flight = Some(Flight {
                    from: foot.print,
                    to,
                    drift: (Spring::still(to.ball, Vec3::ZERO), Spring::still(to.turn, 0.0)),
                    share: 0.0,
                    rate,
                    pitch: foot.pitch + foot.raised - mix.fly(side, 0.0).pitch * size,
                    passes: None,
                    tops: [0.0; tread::LOOKS + 1],
                    over: [0.0; tread::LOOKS + 1],
                    aim: None,
                    high: ((1.0 / rate) / ((1.0 - stands) * round)).min(1.0).powi(2),
                    small: false,
                    hastes: false,
                });
            }
        }
        if let Some(mut flight) = self.feet[side].flight {
            // Whoever stops in the middle of a step takes a moment longer to put that foot somewhere else.
            let off = if self.goes || flight.small {
                0.0
            } else if self.runs.at > 0.1 {
                (self.rests(side, now.at, self.hips.at, ground).ball - flight.to.ball).truncate().length()
            } else {
                (self.ends(side, self.rests(side, now.at, self.hips.at, ground), flight.to.ball, ground).ball - flight.to.ball).truncate().length()
            };
            if !flight.small && self.goes {
                // It lands when its round begins again, also when that round has become a longer or a shorter one.
                let due = ((1.0 - own).max(0.02) * round).recip() * (1.0 - flight.share);
                flight.rate = due.clamp(0.6 * flight.rate, 1.5 * flight.rate).clamp(1.2, 9.0).max(6.5 * self.hard.at.clamp(0.0, 1.0));
                let due = flight.rate;
                // Whoever darts off or turns around has to be on this foot before the other leg is too short for where he is by then.
                let other = &self.feet[1 - side];
                if self.brisk && other.flight.is_none() && speed.length() > 0.3 {
                    let behind = (now.at - other.print.ball.truncate()).dot(speed.normalize());
                    // A step that goes as it was recorded is never in a hurry, or his feet would get ahead of him with every one.
                    let own = 0.5 * stands * round * speed.length() + SPARES;
                    let runs_out = (own.clamp(TRAILS[0], TRAILS[1]) - behind).max(0.01) / speed.length();
                    flight.rate = flight.rate.max(((1.0 - flight.share) / runs_out).min(HURRIES));
                }
                // A walk is no jump: with both feet off the ground the first one comes down at once.
                if self.brisk && (self.runs.at < 0.5 || self.hard.at > 0.25) && other.flight.is_some_and(|it| (it.share, side) < (flight.share, 1 - side)) {
                    flight.rate = flight.rate.max(HOPS);
                }
                flight.hastes = flight.rate > due;
                // No foot flies faster than a leg can swing it.
                flight.rate = flight.rate.min(SWINGS / (flight.to.ball - flight.from.ball).truncate().length().max(0.3));
            }
            let slow = 1.0
                - if self.runs.at > 0.1 {
                    0.85
                } else if self.brisk {
                    0.25
                } else {
                    0.6
                } * smooth((off - 0.05) / 0.2)
                    * smooth((flight.share - 0.3) / 0.3);
            // Whoever stops with both feet off the ground puts the first one down where it is.
            let lone = !self.brisk || self.feet[1 - side].flight.is_none_or(|it| (it.share, side) >= (flight.share, 1 - side));
            let slow = if lone { slow } else { 1.0 };
            if !lone && !self.goes {
                flight.rate = flight.rate.max(HURRIES);
            }
            flight.share = (flight.share + flight.rate * slow * dt).min(1.0);
            let left = (1.0 - flight.share) / flight.rate;
            let (at, faces) = if self.goes {
                self.lands(now, left, stands * round)
            } else {
                (now.at + speed * left * 0.5, if self.brisk { self.opens() } else { self.hips.at + self.hips.speed * left * 0.5 })
            };
            // Where it comes down.
            let hips = now.at + speed * left;
            // On rough ground it chooses its place half way and holds on to it, or it would change from tread to tread until it is down.
            // Somebody who stops when it is nearly there puts it down first and closes up after that.
            let holds = flight.aim.filter(|aim| flight.share > 0.5 && (flight.share > 0.8 || aim.ball.truncate().distance(self.spot(side, at, faces).0) < 0.4));
            let goal = holds.unwrap_or_else(|| {
                let goal = self.rests(side, at, faces, ground);
                let goal = if self.goes || flight.small || self.runs.at > 0.1 { goal } else { self.ends(side, goal, flight.to.ball, ground) };
                if flight.aim.is_some() { self.within(side, goal, hips, ground) } else { goal }
            });
            // It may still change its mind in the air, but less and less.
            let quick = 24.0 * (1.0 - flight.share) + if self.goes { 2.0 } else { 9.0 };
            let quick = if flight.aim.is_some() { quick.max(4.5 * slow / left.max(dt)) } else { quick };
            let mut ball = flight.drift.0.go(goal.ball, quick, dt);
            // Somebody who stops dead does not put a foot down where she would have been.
            let hard = self.hard.at.clamp(0.0, 1.0);
            let most = (0.3 - 0.05 * hard) * self.moves.human.leg_length() + (0.55 - 0.2 * hard) * speed.length() * stands * round;
            let most = most + SPREADS * self.low.at.clamp(0.0, 1.0);
            // And while she braces herself not further than a leg goes without pulling her down.
            let (hip, leg) = (self.posed.bone(self.moves.human.leg[side].root).at.z - self.ground.at, self.moves.human.leg_length());
            let braced = (leg * leg - (hip - 0.13).min(leg).powi(2)).max(0.0).sqrt() + 0.08;
            let most = most + (most.min(braced) - most) * smooth(2.0 * hard);
            // Backward her heel goes first, and it is that much further away than her toes. She would drop onto it.
            let away = (ball.truncate() - hips).normalize_or_zero();
            let back = smooth(-(Quat::from_rotation_z(flight.to.turn) * AHEAD).truncate().dot(away) * 2.0);
            let most = if back > 0.0 {
                most + (most.min(self.reaches(side, flight.to.ball.z) - HEELS) - most) * back * smooth(2.0 * flight.share - 0.4)
            } else {
                most
            };
            ball = (hips + (ball.truncate() - hips).clamp_length_max(most)).extend(ball.z);
            flight.drift.0.at = ball;
            flight.to.ball = ball;
            flight.to.turn = flight.drift.1.go(flight.to.turn + around(goal.turn - flight.to.turn), quick, dt);
            // Pulled away from its place it needs another one.
            let pulled = goal.ball.truncate().distance(hips) > most + 0.02;
            if flight.aim.is_none() || (pulled && holds.is_none()) {
                let held = settle(ball.truncate(), flight.to.turn, self.home, self.beside(side), ground);
                let rough = held.ball.truncate().distance(ball.truncate()) > 1e-4
                    || (held.ball.z - goal.ball.z).abs().max((goal.ball.z - flight.from.ball.z).abs()) > ROUGH;
                if flight.aim.is_some() || rough {
                    flight.aim = Some(if pulled { held } else { goal });
                }
            } else {
                flight.aim = Some(goal);
            }
            flight.to.tilt += (goal.tilt - flight.to.tilt) * (1.0 - (-dt * quick).exp());
            flight.to.roll += (goal.roll - flight.to.roll) * (1.0 - (-dt * quick).exp());
            if holds.is_none() {
                flight.tops = tread::between(&flight.from, &flight.to, ground);
            }
            let soon = if flight.share <= flight.rate * slow * dt { 1.0 } else { 1.0 - (-dt * 20.0).exp() };
            for (now, top) in flight.over.iter_mut().zip(flight.tops) {
                *now += (top - *now) * soon;
            }
            let (reach, home, beside) = (self.reaches(side, flight.to.ball.z), self.home, self.beside(side));
            let foot = &mut self.feet[side];
            if flight.share >= 1.0 {
                // On a tread the ground counts, and not how far it still was from it.
                foot.print = flight.to;
                // And it comes down where the leg can carry her, not where that would pull her down.
                foot.print.ball = (now.at + (flight.to.ball.truncate() - now.at).clamp_length_max(reach)).extend(flight.to.ball.z);
                foot.print = match flight.aim {
                    Some(aim) if aim.ball.truncate().distance(foot.print.ball.truncate()) < 0.01 => Print { turn: foot.print.turn, ..aim },
                    _ => settle(foot.print.ball.truncate(), foot.print.turn, home, beside, ground),
                };
                foot.flight = None;
                foot.raised = 0.0;
                // Down before its round begins, it waits for that.
                foot.waits = self.goes && own > 0.3 && own < 0.95;
                foot.fresh = !flight.small;
                foot.pitch = if flight.small { 0.0 } else { mix.rolls(side, 0.0) * size };
            } else {
                foot.flight = Some(flight);
            }
        } else if self.goes {
            // Just before a round begins the foot may already be down.
            let share = if own > 0.9 { 0.0 } else { (own / stands).min(1.0) };
            let foot = &mut self.feet[side];
            // Without a landing it is flat until its heel comes up.
            let goal = if foot.waits || (!foot.fresh && share < 0.35) { 0.0 } else { mix.rolls(side, share) * size };
            foot.pitch += (goal - foot.pitch).clamp(-ROLLS * dt, ROLLS * dt);
        } else {
            // What is left of the roll goes away while she stands still.
            self.feet[side].pitch *= (-dt * 9.0).exp();
            self.heel_low(side, dt);
        }
    }

    /// How much of a round goes by in a second for a step of his that has to be down sooner. His arms and his other foot keep time with it,
    /// or it would land and wait there until he has walked away from it.
    fn hurries(&self) -> f32 {
        let flies = |side: usize| self.feet[side].flight.filter(|it| it.hastes && self.feet[1 - side].flight.is_none());
        let clock = |side: usize| (self.phase - 0.5 * side as f32).rem_euclid(1.0);
        [LEFT, RIGHT]
            .into_iter()
            .filter_map(|side| flies(side).filter(|_| clock(side) > 0.4).map(|it| (1.0 - clock(side)) * it.rate / (1.0 - it.share).max(0.05)))
            .fold(0.0, f32::max)
    }

    /// He changed his mind, and this foot still stands for where he went before. It lets go before it pulls him down.
    fn drags(&self, side: usize, at: Vec2) -> bool {
        let leaves = (at - self.feet[side].print.ball.truncate()).dot(self.speed.at) > 0.0;
        let other = self.feet[1 - side].flight.is_none_or(|it| it.share > 0.7);
        // Never with the other one still in the air, or he would hop.
        leaves && self.pulls[side] > PULLS[0] && other || self.pulls[side] > PULLS[1] && other
    }

    /// The same place, or the nearest one that this leg can reach from there.
    fn within(&self, side: usize, goal: Print, hips: Vec2, ground: &dyn Fn(Vec2) -> f32) -> Print {
        let (way, most) = (goal.ball.truncate() - hips, self.reaches(side, goal.ball.z) - 0.01);
        if way.length() <= most { goal } else { settle(hips + way.clamp_length_max(most), goal.turn, self.home, self.beside(side), ground) }
    }

    /// How far from below her hips a leg puts a foot down on something this high without pulling her down.
    fn reaches(&self, side: usize, high: f32) -> f32 {
        let leg = self.moves.human.leg_length();
        let hip = self.posed.bone(self.moves.human.leg[side].root).at.z - high;
        (leg * leg - (hip - 0.08 - if self.brisk { GIVES } else { DIPS }).clamp(0.0, leg).powi(2)).sqrt() + 0.13
    }

    /// Where she is and which way she faces when a foot comes down in `left` seconds that then carries her for `stands`.
    fn lands(&self, now: &Now, left: f32, stands: f32) -> (Vec2, f32) {
        // Half of what she goes over it lies ahead of her hips, and half behind.
        // Whoever is slowing down already plans for where she will be, and not for where she would have been. A run takes longer to stop.
        let brakes = (now.speed.length() / self.speed.at.length().max(0.01)).min(1.0).max(self.runs.at.min(1.0));
        let long = left + 0.5 * stands;
        let ahead = self.speed.at * brakes * long;
        let ahead = if self.brisk {
            let way = self.speed.at.normalize_or_zero();
            let pace = self.speed.at.length();
            let brakes = -self.speed.speed.dot(way);
            let push = self.speed.speed + way * brakes;
            // Whoever brakes comes no further than he still goes, so his last foot does not end up in front of him.
            let gone = if brakes > 1.0 {
                let until = long.min(pace / brakes);
                pace * until - 0.5 * brakes * until * until
            } else {
                pace * long
            };
            way * gone + push.clamp_length_max(CURVES.0) * 0.5 * long.min(CURVES.1).powi(2)
        } else {
            ahead
        };
        let turns = (self.hips.speed * (left + 0.3 * stands)).clamp(-1.0, 1.0);
        (now.at + ahead + self.horizon.anticipation().next_foot_bias, self.hips.at + turns)
    }

    /// Where the last step of a walk ends: on its own side, and no further from where that foot rests than somebody stands.
    fn ends(&self, side: usize, rests: Print, ball: Vec3, ground: &dyn Fn(Vec2) -> f32) -> Print {
        let own = Quat::from_rotation_z(-rests.turn) * (ball - rests.ball).with_z(0.0);
        let ball = rests.ball + Quat::from_rotation_z(rests.turn) * Vec3::new(0.0, own.y.clamp(-AHEAD_OF, AHEAD_OF), 0.0);
        let made = settle(ball.truncate(), rests.turn, self.home, self.beside(side), ground);
        // On her own level, where the other foot comes to stand as well.
        if tread::apart(&made, self.home) { rests } else { made }
    }

    /// Steps on the spot: to close up after a stop, and to turn.
    fn shuffle(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32) {
        if self.feet.iter().any(|foot| foot.flight.is_some_and(|flight| flight.share < if self.brisk { 0.95 } else { 0.7 }))
            || self.feet.iter().all(|foot| foot.flight.is_some())
        {
            return;
        }
        let turns = self.hips.speed;
        let ahead = if self.brisk { self.opens() } else { self.hips.at + turns * STEP * 0.6 };
        let goals = [LEFT, RIGHT].map(|side| self.rests(side, now.at, ahead, ground));
        let off = |side: usize| {
            let (foot, goal) = (&self.feet[side], &goals[side]);
            if foot.flight.is_some() {
                return 0.0;
            }
            // One foot may stay a little ahead where the last step ended.
            let own = Quat::from_rotation_z(-goal.turn) * (foot.print.ball - goal.ball).with_z(0.0);
            let much = (Vec2::new(own.x, (own.y.abs() - AHEAD_OF - 0.02).max(0.0)).length() / OFF[0]).max(around(goal.turn - foot.print.turn).abs() / OFF[1]);
            // And nobody rests with one foot higher than the other when there is room beside it.
            let much = if tread::apart(goal, foot.print.ball) { much.max(2.0) } else { much };
            // Nor with his toes on a rail or his heel over an edge, when the last step ended there.
            let much = if self.brisk
                && settle(foot.print.ball.truncate(), foot.print.turn, self.home, None, ground).ball.truncate().distance(foot.print.ball.truncate()) > ROOM
            {
                much.max(2.0)
            } else {
                much
            };
            // Nor with one foot against the other.
            let much = if foot.print.ball.distance(self.feet[1 - side].print.ball) < 0.12 { much.max(2.0) } else { much };
            // The foot on the side she turns to opens first.
            let opens = if turns.abs() > 0.2 && (turns > 0.0) == (side == LEFT) { 1.25 } else { 1.0 };
            if much > 1.0 { much * opens } else { 0.0 }
        };
        // A foot never lands on the other one, so that one goes first when it stands in the way.
        let free = |side: usize| (goals[side].ball - self.feet[1 - side].print.ball).truncate().length() > 0.1;
        let off = [LEFT, RIGHT].map(|side| if free(side) { off(side) } else { 0.0 });
        let off = |side: usize| off[side];
        let side = if off(LEFT) >= off(RIGHT) { LEFT } else { RIGHT };
        if off(side) > 0.0 {
            let foot = &mut self.feet[side];
            foot.flight = Some(Flight {
                from: foot.print,
                to: goals[side],
                drift: (Spring::still(goals[side].ball, Vec3::ZERO), Spring::still(goals[side].turn, 0.0)),
                share: 0.0,
                rate: 1.0 / if self.brisk { BRISK } else { STEP },
                pitch: foot.pitch + foot.raised,
                passes: None,
                tops: [0.0; tread::LOOKS + 1],
                over: [0.0; tread::LOOKS + 1],
                aim: None,
                high: 1.0,
                small: true,
                hastes: false,
            });
        }
    }

    /// The pose for this moment.
    fn shape(&mut self, now: &Now, dt: f32) {
        let moves = self.moves.clone();
        let human = &moves.human;
        let (runs, size) = (self.runs.at.clamp(0.0, 1.0), self.size.at.clamp(0.0, 1.0));
        let mix = moves.mix(self.hips.at, self.way.at, runs, self.keen.at, self.low.at);
        let mut pose = std::mem::take(&mut self.pose);
        moves.idle.fill(self.seconds % moves.idle.seconds().max(0.1), &mut pose);
        self.waits_low(&mut pose);
        *pose.bone(human.root) = Place::HERE;
        if size > 0.001 {
            // Whoever turns back on her heel goes no way at all for a moment, and her arms hang.
            mix.pose(self.phase, size * smooth(self.way.at.length() / 0.9), &mut pose);
        }
        let base = self.ground.at;
        *pose.bone(human.root) = Place::new(now.at.extend(base), Quat::from_rotation_z(self.hips.at));
        human.shift(&mut pose, self.weight.at.extend(-0.12 * self.weight.at.length()));
        self.gives(&mut pose, dt);

        let mut posed = std::mem::take(&mut self.posed);
        pose.place(&human.skeleton, &mut posed);
        // The whole trunk leans into what pushes it, and the chest is ahead of the hips in a turn.
        let lean = self.lean.at;
        let tip = Quat::from_scaled_axis(Vec3::new(-lean.y, lean.x, 0.0));
        let twist = (self.chest.at - self.hips.at).clamp(-TWIST, TWIST);
        let spine = human.spine.len() as f32;
        human.stand(&mut pose, &posed, human.pelvis, Quat::IDENTITY.slerp(tip, 0.4) * Quat::from_rotation_z(0.12 * twist) * posed.bone(human.pelvis).turn);
        pose.place(&human.skeleton, &mut posed);
        let each = Quat::IDENTITY.slerp(tip, 0.6 / spine) * Quat::from_rotation_z(0.88 * twist / spine);
        for bone in &human.spine {
            human.stand(&mut pose, &posed, *bone, each * posed.bone(*bone).turn);
            pose.place(&human.skeleton, &mut posed);
        }

        let feet = [LEFT, RIGHT].map(|side| {
            let (mut print, pitch) = self.goal(side, &mix, size);
            print.ball += self.passes(side, &mix, size, dt).extend(0.0);
            (print, pitch)
        });
        // A heel behind her comes up as far as the leg needs, and what is left the hips do.
        let mut feet = feet;
        for (side, (print, pitch)) in feet.iter_mut().enumerate() {
            let hip = posed.bone(human.leg[side].root).at;
            let long = human.leg[side].longest(&posed);
            let short = |pitch: f32| ankle(human, side, *print, pitch).at.distance(hip) - long;
            let planned = *pitch;
            let before = self.feet[side].raised;
            // A foot that has just come down on its heel rolls flat first.
            if self.feet[side].flight.is_none() && planned > -0.1 && short(planned) > 0.0 {
                let (mut low, mut high) = (planned.max(0.0), TIPTOE.max(planned));
                for _ in 0..7 {
                    let middle = (low + high) / 2.0;
                    if short(middle) > 0.0 { low = middle } else { high = middle }
                }
                // Muscles do that and not a switch. As long as the heel is on its way the hips give way.
                *pitch = high.min(planned + before + QUICK * dt);
            } else if self.feet[side].flight.is_none() {
                *pitch = planned + (before - QUICK * dt).max(0.0);
            }
            self.feet[side].raised = *pitch - planned;
        }
        let ankles = [LEFT, RIGHT].map(|side| {
            let mut ankle = ankle(human, side, feet[side].0, feet[side].1);
            // Nobody stretches a leg in the air until it snaps straight. Near both ends of its way the foot has to be exact.
            if let Some(flight) = self.feet[side].flight {
                let (hip, long) = (posed.bone(human.leg[side].root).at, human.leg[side].longest(&posed));
                let way = ankle.at - hip;
                let (far, free) = (way.length(), long * (1.0 - SOFT));
                if far > free {
                    let kept = free + long * SOFT * (1.0 - (-(far - free) / (long * SOFT)).exp());
                    let much = smooth(flight.share / 0.25) * smooth((1.0 - flight.share) / 0.25);
                    ankle.at = hip + way / far * (far + (kept - far) * much);
                }
            }
            ankle
        });
        self.ankles = Some(ankles);
        let mut soon = 0.0f32;
        let need = [LEFT, RIGHT].map(|side| {
            let (hip, long) = (posed.bone(human.leg[side].root).at, human.leg[side].longest(&posed));
            // To a lower tread her hips are on their way down before the foot is there, as far as that leg will need.
            let lower = |aim: &Print| smooth((self.feet[1 - side].print.ball.z - aim.ball.z - 0.015) / 0.06);
            if let Some((flight, aim, lower)) =
                self.feet[side].flight.and_then(|flight| Some((flight, flight.aim?, lower(&flight.aim?)))).filter(|it| it.2 > 0.0)
            {
                let left = (1.0 - flight.share) / flight.rate;
                let there = hip + (self.speed.at * left).extend(0.0) - ankle(human, side, aim, 0.0).at;
                let long = long * EASY;
                let low = there.z - (long * long - there.truncate().length_squared()).max(0.0).sqrt();
                soon = soon.max(low.clamp(0.0, 0.35) * smooth(1.1 * flight.share) * lower);
                if lower >= 1.0 {
                    return 0.0;
                }
            }
            let way = hip - ankles[side].at;
            let lands = self.feet[side].flight.map_or(1.0, |flight| smooth(2.0 * flight.share - 1.0));
            (way.z - (long * long - way.truncate().length_squared()).max(0.0).sqrt()).clamp(0.0, if self.feet[side].flight.is_some() { DIPS } else { 0.35 })
                * lands
        });
        self.pulls = [LEFT, RIGHT].map(|side| if self.feet[side].flight.is_none() { need[side] } else { 0.0 });
        let need = need[LEFT].max(need[RIGHT]).min(if self.brisk && self.goes { PULLS[2] } else { f32::MAX });
        // Down at once, because a leg does not grow, and up again without haste.
        let before = self.sinks.at;
        let sinks = self.sinks.go(need.max(soon) + 0.004, 14.0, dt).max(need);
        // He turns so suddenly that a leg would tear him down within a picture. His weight takes a moment, and that foot is about to go.
        let sinks = if self.brisk { sinks.min(before.max(0.0) + FALLS * dt) } else { sinks };
        if self.brisk {
            self.sinks.at = sinks;
        }
        human.shift(&mut pose, Vec3::NEG_Z * sinks);
        pose.place(&human.skeleton, &mut posed);
        for side in [LEFT, RIGHT] {
            let (print, pitch) = feet[side];
            human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, ankles[side].at, ankles[side].turn);
            if self.feet[side].flight.is_some() {
                // A foot in the air points as far as an ankle goes.
                let shin = human.turned(&posed, human.leg[side].middle);
                let own = shin.conjugate() * human.turned(&posed, human.leg[side].end);
                let far = Quat::IDENTITY.angle_between(own);
                if far > POINTS {
                    let foot = human.leg[side].end;
                    human.stand(
                        &mut pose,
                        &posed,
                        foot,
                        shin * Quat::IDENTITY.slerp(if own.w < 0.0 { -own } else { own }, POINTS / far) * human.still.bone(foot).turn,
                    );
                    pose.place(&human.skeleton, &mut posed);
                }
            }
            // The toes stay flat while the heel comes up.
            let toes = print.turned() * Quat::from_rotation_x(print.tilt + if self.feet[side].flight.is_some() { pitch * 0.6 } else { pitch.min(0.0) });
            let toes = if print.roll == 0.0 { toes } else { Quat::from_axis_angle(print.turned() * AHEAD, print.roll) * toes };
            human.stand(&mut pose, &posed, human.ball[side], toes * human.still.bone(human.ball[side]).turn);
        }
        self.swings_on(&mut pose);
        pose.place(&human.skeleton, &mut posed);
        // She looks where she is about to go before the rest of her turns there.
        let lead = LEADS[2] * self.horizon.anticipation().yaw_lead / human.neck.len() as f32;
        if lead != 0.0 {
            for bone in &human.neck {
                human.stand(&mut pose, &posed, *bone, Quat::from_rotation_z(lead) * posed.bone(*bone).turn);
                pose.place(&human.skeleton, &mut posed);
            }
        }

        self.keeps_neck(&pose);
        let mut look = std::mem::take(&mut self.look);
        look.turn(human, &moves.eyes, now.looks, dt, &mut pose, &mut posed);
        self.look = look;
        (self.pose, self.posed) = (pose, posed);
    }

    /// How far a foot in the air goes around the one that stands. It chooses the side when it leaves.
    fn passes(&mut self, side: usize, mix: &Mix, size: f32, dt: f32) -> Vec2 {
        let (Some(flight), other) = (self.feet[side].flight, self.feet[1 - side]) else {
            self.feet[side].round = Spring::default();
            return Vec2::ZERO;
        };
        let aside = |share: f32| {
            let row = if flight.small { Swing { along: smooth(share), ..Swing::default() } } else { mix.fly(side, share) };
            (row.aside * size, row.along)
        };
        let way =
            pass::Way { from: &flight.from, to: &flight.to, aside: &aside, turns: smooth((self.hips.speed.abs() - 0.25) / 0.5), goes_aside: self.aside() };
        // One that is in the air as well is where it lands, or on its way there.
        let stands = other.flight.map_or(other.print, |flight| flight.to);
        let passes = flight.passes.unwrap_or_else(|| way.side(&stands));
        let round = way.around(&stands, passes, flight.share);
        let foot = &mut self.feet[side];
        if let Some(flight) = &mut foot.flight {
            flight.passes = Some(passes);
        }
        foot.round.go(round, 22.0, dt) * pass::ends(flight.share)
    }

    /// A foot on the ground or in the air, and how far it is pitched against that.
    fn goal(&self, side: usize, mix: &Mix, size: f32) -> (Print, f32) {
        let foot = &self.feet[side];
        let Some(flight) = foot.flight else { return (foot.print, foot.pitch) };
        let share = flight.share;
        let own = if flight.small {
            let bell = (std::f32::consts::PI * share).sin();
            Swing { along: smooth(share), aside: 0.0, clear: HIGH * bell * bell.sqrt(), pitch: 0.22 * bell * (1.0 - share) }
        } else {
            let row = mix.fly(side, share);
            Swing { along: row.along, aside: row.aside * size, clear: row.clear * (0.35 + 0.65 * size) * flight.high, pitch: row.pitch * size }
        };
        let (a, b) = (flight.from, flight.to);
        let line = b.ball - a.ball;
        let across = Vec3::new(-line.y, line.x, 0.0).normalize_or_zero();
        let rise = tread::rise(&a, &b, share);
        let bell = (std::f32::consts::PI * share).sin().max(0.0).sqrt();
        let over = tread::over(&flight.over, line.z.max(0.0), line.z * rise, own.along, share);
        let spare = SPARE * smooth((line.z.abs().max(flight.over.iter().copied().fold(0.0, f32::max)) - 0.01) / 0.04);
        // The turn it left with goes away in the first part of the way.
        let more = flight.pitch * (1.0 - smooth(share / 0.35)) + tread::points(&a, &b, share);
        // Toes that point further down than they were recorded hang lower.
        let lift = over + spare * bell + own.clear - TIP * more.max(0.0).sin();
        let along = if flight.over.iter().any(|top| top - (line.z * rise + lift) > 0.0) {
            tread::clears(&flight.over, line.z.max(0.0), line.z * rise + lift, own.along.clamp(0.0, 1.0), share)
        } else {
            own.along
        };
        let flat = a.ball + line.with_z(0.0) * along + across * own.aside + Vec3::Z * (line.z * rise + over + spare * bell);
        let turn = a.turn + around(b.turn - a.turn) * smooth(share);
        let pitch = own.pitch + more;
        (
            Print {
                ball: flat + Vec3::Z * own.clear,
                turn,
                tilt: a.tilt + (b.tilt - a.tilt) * smooth(share),
                roll: a.roll + (b.roll - a.roll) * smooth(share),
            },
            pitch,
        )
    }
}

/// Where the ankle is of a foot whose flat print is known, when it is pitched about its heel or its ball.
fn ankle(human: &Human, side: usize, print: Print, pitch: f32) -> Place {
    let still = |bone: u16| *human.still.bone(bone);
    let (foot, toes) = (still(human.leg[side].end), still(human.ball[side]));
    // The rest pose may point its foot a little outward, and `turn` counts from straight ahead.
    let own = Quat::from_rotation_z(-crate::heading((toes.at - foot.at).with_z(0.0)));
    let yaw = print.turned() * own;
    let left = print.turned() * Vec3::X;
    let tilt = Quat::from_axis_angle(left, pitch);
    let slope = print.lies();
    let from_ball = foot.at - toes.at.with_z(0.0);
    // On her toes she turns about the joint of the toes, which stay flat, and otherwise about the edge of the heel.
    let pivot = if pitch < 0.0 { foot.at.with_z(0.0) - toes.at.with_z(0.0) } else { Vec3::Z * toes.at.z };
    Place::new(print.ball + slope * (yaw * pivot + tilt * (yaw * (from_ball - pivot))), slope * tilt * yaw * foot.turn)
}

impl Moves {
    /// `idle` stands wherever its feet were. Here they come below her hips, and she stands as straight as before.
    pub fn new(human: Human, mut idle: Take, walk: [Round; 4], run: [Round; 4], eyes: Eyes) -> Self {
        let made = Self { idle: idle.clone(), human, walk, run, keen: None, leaps: None, low: None, eyes };
        let human = &made.human;
        let posed = human.place(&idle.poses[0]);
        let rises = [LEFT, RIGHT].map(|side| {
            let [hip, _, ankle] = human.leg[side].joints(&posed);
            let far = hip.distance(ankle);
            let (spot, turn) = made.stance(side);
            let own = self::ankle(human, side, Print { ball: spot.extend(0.0), turn, tilt: 0.0, roll: 0.0 }, 0.0).at;
            (far * far - (hip - own).truncate().length_squared()).max(0.0).sqrt() - (hip.z - own.z)
        });
        let up = Vec3::Z * rises[LEFT].min(rises[RIGHT]);
        idle.poses.iter_mut().for_each(|pose| human.shift(pose, up));
        Self { idle, ..made }
    }

    /// Which rounds play and how much of each, for a way in the world and hips that face so.
    fn mix(&self, hips: f32, way: Vec2, runs: f32, keen: f32, low: f32) -> Mix<'_> {
        let own = Quat::from_rotation_z(-hips) * way.extend(0.0);
        let angle = own.x.atan2(-own.y).rem_euclid(std::f32::consts::TAU) / std::f32::consts::FRAC_PI_2;
        let (first, share) = (angle as usize % 4, smooth(angle.fract()));
        let next = (first + 1) % 4;
        let four = |much: f32| [(1.0 - share) * (1.0 - runs), share * (1.0 - runs), (1.0 - share) * runs, share * runs].map(|it| it * much);
        let (own, keen) = self.keen.as_ref().map_or((1.0, 0.0), |_| (1.0 - keen.clamp(0.0, 1.0), keen.clamp(0.0, 1.0)));
        let [walk, run] = self.keen.as_deref().map_or([&self.walk, &self.run], |it| [&it[0], &it[1]]);
        // Whoever crouches does that whatever way he walks.
        let low = if self.low.is_some() { low.clamp(0.0, 1.0) } else { 0.0 };
        let under = self.low.as_deref().map_or(&self.walk, |it| &it.walk);
        let ([a, b, c, d], [e, f, g, h]) = if low > 0.0 { (four(own * (1.0 - low)), four(keen * (1.0 - low))) } else { (four(own), four(keen)) };
        Mix([
            (&under[first], (1.0 - share) * low),
            (&under[next], share * low),
            (&self.walk[first], a),
            (&self.walk[next], b),
            (&self.run[first], c),
            (&self.run[next], d),
            (&walk[first], e),
            (&walk[next], f),
            (&run[first], g),
            (&run[next], h),
        ])
    }

    /// The ball of a foot against her root when she stands, and how far it points outward. Her own bones say how wide.
    fn stance(&self, side: usize) -> (Vec2, f32) {
        let human = &self.human;
        let still = |bone: u16| human.still.bone(bone).at;
        let (ball, ankle) = (still(human.ball[side]), still(human.leg[side].end));
        let outward = if side == LEFT { 1.0 } else { -1.0 };
        // One foot a little ahead of the other and both a little open, because nobody stands like a tripod.
        let (ahead, open) = if side == LEFT { (0.03, 9.0f32) } else { (-0.02, 13.0) };
        let hips = human.hips(&human.still);
        let turn = outward * open.to_radians();
        let spot = Vec3::new(ankle.x * 0.92, hips.y, 0.0) + Quat::from_rotation_z(turn) * (AHEAD * ((ball - ankle).truncate().length() - 0.03)) + AHEAD * ahead;
        (spot.truncate(), turn)
    }
}

/// Rounds with how much of each plays.
struct Mix<'a>([(&'a Round, f32); 10]);

impl Mix<'_> {
    fn sum(&self, of: impl Fn(&Round) -> f32) -> f32 {
        self.0.iter().map(|(round, share)| of(round) * share).sum()
    }

    fn fly(&self, side: usize, share: f32) -> Swing {
        self.0.iter().filter(|it| it.1 > 0.0).fold(Swing::default(), |sum, (round, much)| sum.plus(round.fly(side, share).scaled(*much)))
    }

    fn rests(&self, side: usize) -> Vec2 {
        self.0.iter().map(|(round, much)| round.rests[side] * *much).sum()
    }

    fn rolls(&self, side: usize, share: f32) -> f32 {
        self.0.iter().filter(|it| it.1 > 0.0).map(|(round, much)| round.rolls(side, share) * much).sum()
    }

    /// Lays all of them over a pose that stands, as far as `size` says.
    fn pose(&self, phase: f32, size: f32, pose: &mut Pose) {
        let rows: Vec<_> = self.0.iter().filter(|it| it.1 > 0.001).map(|(round, much)| (round.row(phase), *much)).collect();
        for bone in 1..pose.bones().len() {
            let still = pose.bones()[bone];
            let (mut at, mut turn) = (Vec3::ZERO, glam::Vec4::ZERO);
            for ((a, b, share), much) in &rows {
                let here = a.bones()[bone].blend(&b.bones()[bone], *share);
                let own = glam::Vec4::from(here.turn);
                at += here.at * *much;
                turn += own * if own.dot(glam::Vec4::from(still.turn)) < 0.0 { -*much } else { *much };
            }
            let to = Place { at, turn: Quat::from_vec4(turn.normalize_or(glam::Vec4::W)), scale: still.scale };
            let own = still.blend(&to, size);
            *pose.bone(bone as u16) = Place { turn: own.turn.normalize(), ..own };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catch_step_with_the_feet_level_keeps_the_stride_on_either_side() {
        let mut walker = Walker::new(Arc::new(Moves::plain(crate::mannequin::human())));
        let speed = AHEAD.truncate() * 1.4;
        // The feet have landed less than a centimetre apart along the way down a stair.
        walker.feet[LEFT].print.ball = Vec3::new(0.10, 0.037, 0.0);
        walker.feet[RIGHT].print.ball = Vec3::new(-0.10, 0.030, 0.0);
        for phase in [0.55_f32, 0.05] {
            walker.phase = phase;
            walker.steps_now(speed, 0.61);
            assert!((walker.phase - phase).abs() < 0.1);
        }
        // When one leg trails, it still has to catch up first.
        walker.feet[LEFT].print.ball.y += 0.15;
        walker.phase = 0.05;
        walker.steps_now(speed, 0.61);
        assert!(walker.phase > 0.6);
    }
}
