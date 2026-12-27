//! What is about to happen to somebody who moves: a turn, a stop, a dash or a step in the ground, up to a second before it is there.
//!
//! Either the game says where she will be, or it follows from how her speed and her turn have been changing. Whoever goes evenly
//! straight on over flat ground has nothing ahead of her, and then every number here is zero.

use glam::{Affine3A, Vec2};

use super::{AHEAD, GRAVITY, LONGEST, Now, Spring, around, smooth};

/// The most places ahead of her that it looks at.
const MOST: usize = 16;
/// The longest look ahead, in seconds, and the fastest that anybody goes, in metres a second.
const FURTHEST: f32 = 2.0;
const FASTEST: f32 = 20.0;
/// How fast it notices that she speeds up or turns, and how fast its answer follows, a second.
const NOTICES: f32 = 14.0;
const ANSWERS: f32 = 16.0;
/// A change of speed or turn faster than this, in metres a second squared and in radians a second, is no movement that goes on but one
/// that is over already.
const JOLTS: (f32, f32) = (25.0, 15.0);
/// Slower than this, in metres a second, a speed has no direction to turn from, and further than this in one picture, in radians, it did
/// not turn but went back.
const TURNS: (f32, f32) = (0.3, 1.5);
/// Seconds in which a dash or a turn dies away that nobody said anything about. Whoever brakes is taken to go on until she stands.
const FADES: f32 = 0.5;
/// How much less the end of the look ahead counts than its beginning.
const LATER: f32 = 0.5;
/// At most this much of an answer: a lean and a turn in radians, and a foot in metres.
const LEANS: f32 = 0.2;
const LOOKS: f32 = 0.5;
const REACHES: f32 = 0.12;
/// How much of her step goes against a turn. More than that and her feet would cross.
const ASIDE: f32 = 0.4;
/// Losing less than the first share of her pace is no braking yet, and past the second it is a stop.
const BRAKES: [f32; 2] = [0.1, 0.9];
/// The highest edge that somebody walks over, in metres, on top of a slope as steep as this. Behind a higher one she does not go.
const EDGE: f32 = 0.45;
const STEEP: f32 = 1.0;
/// Further than this from where she was going, in metres, she was put there.
const CUT: f32 = 1.0;

/// How far ahead somebody looks and how much she makes of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizonConfig {
    /// Seconds that it looks ahead, up to 2. At 0 nothing is ever ahead of her.
    pub seconds: f32,
    /// Places on that way that it looks at, up to 16.
    pub steps: usize,
    /// Radians that her trunk leans for what is about to push her as hard as her own weight.
    pub lean: f32,
    /// The share of a coming turn that she already turns to.
    pub yaw: f32,
    /// Metres that a foot goes further out to catch a push as hard as her own weight.
    pub step: f32,
    /// How much of a coming stop she gets ready for, from 0 to 1.
    pub brake: f32,
}

impl Default for HorizonConfig {
    fn default() -> Self {
        Self { seconds: 0.75, steps: 8, lean: 0.3, yaw: 0.45, step: 0.35, brake: 1.0 }
    }
}

impl HorizonConfig {
    /// The seconds that it really looks ahead.
    pub(super) fn window(&self) -> f32 {
        if self.seconds.is_finite() { self.seconds.clamp(0.0, FURTHEST) } else { 0.0 }
    }
}

/// Where somebody will be, as whoever steers her knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FutureStep {
    /// Seconds from now, and not from the step before this one.
    pub dt: f32,
    /// On the ground, in the world.
    pub at: Vec2,
    pub speed: Vec2,
    /// Which way she will face, as in [`Now::faces`].
    pub faces: f32,
}

/// What she does now for what comes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anticipation {
    /// Where her trunk leans to, on the axes of the world, in radians.
    pub lean: Vec2,
    /// How far she turns ahead of where she faces, in radians to the left.
    pub yaw_lead: f32,
    /// How much further out her next foot comes down, on the axes of the world, in metres. Ahead of her when she is about to brake,
    /// and on the outside of a turn.
    pub next_foot_bias: Vec2,
    /// Metres that the ground goes up or down on her way, against where she is.
    pub ground_delta: f32,
    /// How sure it is that she stops or turns back, from 0 to 1.
    pub braking: f32,
}

/// Looks ahead for one person. Tell it every picture.
#[derive(Clone, Debug, Default)]
pub struct Horizon {
    pub config: HorizonConfig,
    before: Option<Now>,
    changes: Changes,
    lean: Spring<Vec2>,
    yaw: Spring<f32>,
    step: Spring<Vec2>,
    ground: Spring<f32>,
    brake: Spring<f32>,
}

/// How her pace, her way and where she faces change: in metres a second squared and in radians a second.
#[derive(Clone, Copy, Debug, Default)]
struct Changes {
    pace: f32,
    way: f32,
    faces: f32,
}

/// Where it takes her to go.
enum Intent<'a> {
    Told(&'a [FutureStep]),
    Guessed(Changes),
}

impl FutureStep {
    fn real(&self) -> bool {
        self.dt.is_finite() && self.dt > 0.0 && self.at.is_finite() && self.speed.is_finite() && self.faces.is_finite()
    }

    /// The place between this one and a later one.
    fn between(&self, to: &Self, dt: f32) -> Self {
        let share = ((dt - self.dt) / (to.dt - self.dt)).clamp(0.0, 1.0);
        Self { dt, at: self.at.lerp(to.at, share), speed: self.speed.lerp(to.speed, share), faces: self.faces + around(to.faces - self.faces) * share }
    }
}

impl Intent<'_> {
    /// Where she is at `dt`, when she was at `from` a moment earlier.
    fn next(&self, now: &FutureStep, from: &FutureStep, dt: f32) -> FutureStep {
        match self {
            Self::Told(steps) => {
                let mut last = *now;
                for step in steps.iter().filter(|it| it.real()) {
                    if step.dt <= last.dt {
                        continue;
                    }
                    let step = FutureStep { speed: slowed(step.speed), ..*step };
                    if step.dt >= dt {
                        return last.between(&step, dt);
                    }
                    last = step;
                }
                // Behind the last place that anybody told she goes on as she went there.
                FutureStep { dt, at: last.at + last.speed * (dt - last.dt), ..last }
            }
            Self::Guessed(changes) => {
                let long = dt - from.dt;
                let fades = (-(from.dt + 0.5 * long) / FADES).exp() * long;
                let pace = from.speed.length();
                let faster = (pace + if changes.pace > 0.0 { changes.pace * fades } else { changes.pace * long }).clamp(0.0, FASTEST);
                let way = Vec2::from_angle(changes.way * fades).rotate(from.speed.normalize_or_zero());
                let speed = way * faster;
                FutureStep { dt, at: from.at + (from.speed + speed) * 0.5 * long, speed, faces: from.faces + changes.faces * fades }
            }
        }
    }
}

impl Changes {
    fn see(&mut self, before: &Now, now: &Now, dt: f32) {
        let real = |rate: f32, most: f32| if rate.abs() > most { 0.0 } else { rate };
        let (was, pace) = (before.speed.length(), now.speed.length());
        let turned = if was.min(pace) > TURNS.0 { before.speed.angle_to(now.speed) } else { 0.0 };
        let turned = if turned.abs() > TURNS.1 { 0.0 } else { turned };
        let soon = 1.0 - (-NOTICES * dt).exp();
        self.pace += (real((pace - was) / dt, JOLTS.0) - self.pace) * soon;
        self.way += (real(turned / dt, JOLTS.1) - self.way) * soon;
        self.faces += (real(around(now.faces - before.faces) / dt, JOLTS.1) - self.faces) * soon;
    }
}

/// A speed that somebody can have.
fn slowed(speed: Vec2) -> Vec2 {
    speed.clamp_length_max(FASTEST)
}

impl Horizon {
    pub fn new(config: HorizonConfig) -> Self {
        Self { config, ..Self::default() }
    }

    /// Forgets everything, as after a cut.
    pub fn reset(&mut self) {
        *self = Self::new(self.config);
    }

    /// The answer of the last picture.
    pub fn anticipation(&self) -> Anticipation {
        Anticipation {
            lean: self.lean.at,
            yaw_lead: self.yaw.at,
            next_foot_bias: self.step.at,
            ground_delta: self.ground.at,
            braking: self.brake.at.clamp(0.0, 1.0),
        }
    }

    /// What she stands on goes somewhere and takes her along, with everything that is ahead of her. It can only turn about what is up.
    pub fn carry(&mut self, by: &Affine3A) {
        let (_, turn, _) = by.to_scale_rotation_translation();
        let way = |way: Vec2| (turn * way.extend(0.0)).truncate();
        if let Some(before) = &mut self.before {
            before.at = by.transform_point3(before.at.extend(0.0)).truncate();
            before.speed = way(before.speed);
            before.faces += crate::heading(turn * AHEAD);
        }
        for spring in [&mut self.lean, &mut self.step] {
            *spring = Spring { at: way(spring.at), speed: way(spring.speed) };
        }
    }

    /// One picture on. `future` is where she will be, the soonest first, or empty when nobody knows. `ground` gives the height of the
    /// floor, infinitely high where a wall stands and infinitely low where there is nothing.
    pub fn update(&mut self, now: &Now, future: &[FutureStep], ground: &dyn Fn(Vec2) -> f32, dt: f32) -> Anticipation {
        if !(now.at.is_finite() && now.speed.is_finite() && now.faces.is_finite()) {
            return self.anticipation();
        }
        let now = &Now { speed: slowed(now.speed), ..*now };
        let long = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if self.before.is_some_and(|it| now.at.distance(it.at) > CUT + it.speed.length().max(now.speed.length()) * long) {
            self.reset();
        }
        let before = *self.before.get_or_insert(*now);
        if long <= 0.0 {
            return self.anticipation();
        }
        // Whatever took longer was a pause, and nobody saw what she did in it.
        if long <= LONGEST {
            self.changes.see(&before, now, long);
        } else {
            self.changes = Changes::default();
        }
        self.before = Some(*now);
        let goal = self.looks(now, future, ground);
        let dt = long.min(LONGEST);
        self.lean.go(goal.lean, ANSWERS, dt);
        self.yaw.go(goal.yaw_lead, ANSWERS, dt);
        self.step.go(goal.next_foot_bias, ANSWERS, dt);
        self.ground.go(goal.ground_delta, ANSWERS, dt);
        self.brake.go(goal.braking, ANSWERS, dt);
        self.anticipation()
    }

    /// The same for this moment alone.
    fn looks(&self, now: &Now, future: &[FutureStep], ground: &dyn Fn(Vec2) -> f32) -> Anticipation {
        let config = &self.config;
        let seconds = config.window();
        if seconds <= 0.0 {
            return Anticipation::default();
        }
        let count = config.steps.clamp(1, MOST);
        let part = seconds / count as f32;
        let intent = if future.iter().any(FutureStep::real) { Intent::Told(future) } else { Intent::Guessed(self.changes) };

        let here = FutureStep { dt: 0.0, at: now.at, speed: now.speed, faces: now.faces };
        let (pace, way) = (now.speed.length(), now.speed.normalize_or_zero());
        let floor = Some(ground(now.at)).filter(|high| high.is_finite());
        let (mut last, mut high) = (here, floor);
        let (mut all, mut push, mut turn, mut turned, mut loses, mut rises) = (0.0, Vec2::ZERO, 0.0, 0.0, 0.0f32, 0.0f32);
        for index in 1..=count {
            let next = intent.next(&here, &last, part * index as f32);
            let much = 1.0 - LATER * index as f32 / count as f32;
            all += much;
            push += (next.speed - last.speed) / part * much;
            turned += around(next.faces - last.faces);
            turn += turned * much;
            // Whoever goes round a corner keeps her pace, and whoever goes back has to lose all of it first.
            let keeps = next.speed.length() + 2.0 * next.speed.dot(way).min(0.0);
            loses = loses.max(1.0 - keeps / pace.max(1e-3));
            // Up to the first wall or the first drop. Behind that she never comes.
            high = high.and_then(|before| {
                let there = ground(next.at);
                ((there - before).abs() < EDGE + STEEP * next.at.distance(last.at)).then_some(there)
            });
            if let (Some(floor), Some(high)) = (floor, high) {
                rises = if (high - floor).abs() > rises.abs() { high - floor } else { rises };
            }
            last = next;
        }
        let push = push / all / GRAVITY;
        // Only against what brakes her does a foot go ahead. Whoever sets off needs none behind her.
        let brakes = (-push.dot(way)).max(0.0);
        let aside = way.perp() * push.dot(way.perp());
        let real = |weight: f32| if weight.is_finite() { weight } else { 0.0 };
        Anticipation {
            lean: (push * real(config.lean)).clamp_length_max(LEANS),
            yaw_lead: (turn / all * real(config.yaw)).clamp(-LOOKS, LOOKS),
            next_foot_bias: ((way * brakes - aside * ASIDE) * real(config.step)).clamp_length_max(REACHES),
            ground_delta: rises,
            braking: smooth((loses - BRAKES[0]) / (BRAKES[1] - BRAKES[0])) * smooth(pace / TURNS.0 - 0.3) * real(config.brake).clamp(0.0, 1.0),
        }
    }
}
