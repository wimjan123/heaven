//! Off the ground and on it again: how somebody whom a player steers gets ready to jump, flies, falls and lands. Recordings decide how
//! his body goes. The game says how high he is and when he lands, and from then on his feet are planned again by whoever walks him.

use std::f32::consts::PI;

use glam::{Quat, Vec2, Vec3};

use crate::{
    Place, Pose,
    human::{AHEAD, Human, LEFT, RIGHT},
    take::Take,
    whole::{self, Goal, Part},
};

use super::{Foot, GOES, Now, RUNS, Spring, Walker, around, round, smooth, tread::settle};

/// Seconds in which the foot that pushes him off lets go of the ground.
const PUSHES: f32 = 0.12;
/// Radians that he leans ahead in the air for every metre a second, and at most.
const TIPS: (f32, f32) = (0.045, 0.16);
/// How far his legs are apart when he lands in a run, against the recording, which lands on the spot.
const STRIDES: f32 = 1.9;
/// The height of his hips when his feet touch the ground, against how he stands.
const LONG: f32 = 0.92;
/// How much of the speed with which he comes down goes into his knees.
const TAKES: f32 = 0.85;
/// How fast his hips catch up with a body that goes up all at once, a second. His leg pushes them in that time.
const SPRINGS: f32 = 12.0;
/// Seconds in which he comes from how he stood into a climb.
const HAULS: f32 = 0.24;
/// How much slower a climb begins and ends.
const EASES: f32 = 0.75;
/// And seconds in which he stands up again on top.
const RISES: f32 = 0.42;
/// Seconds that a leg in the air takes to come from how it landed into its next step.
const SWINGS: f32 = 0.2;

/// Timing parameters for the stages of a leap.
#[derive(Clone, Copy, Debug)]
pub struct Eases {
    pub winds: f32,
    pub reaches: f32,
    pub melts: f32,
    pub eases: [f32; 2],
    pub deepest: f32,
}

/// The recordings of it, each pushing off with the left foot and with the right one. Their root stands on the ground below the hips.
#[derive(Clone, Debug)]
pub struct Leaps {
    pub jump: [Take; 2],
    pub fall: [Take; 2],
    pub land: [Take; 2],
    pub vaults: Vaults,
    /// The second of the jump at which he goes up.
    pub leaves: f32,
    pub eases: Eases,
}

/// Somebody who gets onto an edge. In the recording that is `edge` metres ahead of its middle and `high` over the ground. His first foot
/// is `on` it at that second, and he is up at `until`.
#[derive(Clone, Debug)]
pub struct Vaults {
    pub take: [Take; 2],
    pub edge: f32,
    pub high: f32,
    pub on: f32,
    pub until: f32,
}

/// The edge that he is on his way onto: a point of it, which way he faces there, its height over where he came from, where he began,
/// where he will stand, and how far he is from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Haul {
    pub edge: Vec3,
    pub faces: f32,
    pub high: f32,
    pub from: Vec3,
    /// Metres that he still comes along on the speed he had.
    pub comes: Vec2,
    pub to: Vec3,
    pub share: f32,
}

/// What the game knows of somebody off the ground.
#[derive(Clone, Copy, Debug, Default)]
pub struct Air {
    /// He gets ready to jump.
    pub winds: bool,
    /// Seconds in the air, and whether he jumped.
    pub flies: Option<f32>,
    pub jumped: bool,
    /// The height that his feet would have if he stood, and seconds until he lands.
    pub high: f32,
    /// Metres a second up.
    pub up: f32,
    pub lands: Option<f32>,
    /// How fast he came down the last time, in metres a second.
    pub hit: f32,
    /// He climbs.
    pub hauls: Option<Haul>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Leaping {
    pub(super) flies: bool,
    /// The foot that pushes him off, which is also the one that lands ahead.
    side: usize,
    /// The pose before this one began, what differs from it, and for how long that has been melting.
    before: Option<Pose>,
    off: Vec<Place>,
    age: f32,
    /// Where the foot stood that pushes him off.
    held: Option<Place>,
    /// How far he is with getting ready, and seconds since he landed.
    winds: f32,
    lands: Option<f32>,
    /// He came up onto something, so nothing hit him.
    climbed: bool,
    /// How fast his hips went in the last picture of a climb, and what is left of that over the ground.
    went: Vec3,
    slides: Spring<Vec2>,
    /// How far his hips are down.
    dips: Spring<f32>,
    /// And how far they are behind a body that has just gone up.
    late: Spring<f32>,
    /// What his legs still have of how they landed.
    legs: Vec<(u16, Quat)>,
}

fn short(turn: Quat) -> Quat {
    if turn.w < 0.0 { -turn } else { turn }
}

/// What has to be added to `new` to get `old`.
fn apart(old: &Place, new: &Place) -> Place {
    Place::new(old.at - new.at, short(old.turn * new.turn.conjugate()))
}

fn add(own: &mut Place, off: &Place, much: f32) {
    own.turn = (Quat::IDENTITY.slerp(off.turn, much) * own.turn).normalize();
    own.at += off.at * much;
}

fn legs(human: &Human, side: usize) -> [u16; 4] {
    let leg = human.leg[side];
    [leg.root, leg.middle, leg.end, human.ball[side]]
}

fn is_leg(human: &Human, bone: u16) -> bool {
    [LEFT, RIGHT].iter().any(|side| legs(human, *side).contains(&bone))
}

impl Walker {
    /// How his neck was before he turned his head to what he looks at.
    pub(super) fn keeps_neck(&mut self, pose: &Pose) {
        if self.moves.leaps.is_some() {
            self.neck.clear();
            self.neck.extend(self.moves.human.neck.iter().map(|bone| pose.bones()[usize::from(*bone)].turn));
        }
    }

    /// The last pose without that, for whoever goes on from it and looks there again.
    fn unlooking(&self) -> Pose {
        let mut pose = self.pose.clone();
        for (bone, turn) in self.moves.human.neck.iter().zip(&self.neck) {
            pose.bone(*bone).turn = *turn;
        }
        pose
    }

    /// Takes over while he is off the ground. True when that made the pose of this picture.
    pub(super) fn leaps(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32, dt: f32) -> bool {
        let moves = self.moves.clone();
        let Some(leaps) = &moves.leaps else { return false };
        if let Some(since) = self.air.flies {
            self.fly(leaps, now, since, dt);
            return true;
        }
        if let Some(haul) = self.air.hauls {
            self.climb(&leaps.vaults, now, &haul, dt);
            return true;
        }
        if self.leap.flies {
            self.comes_down(now, ground);
        }
        false
    }

    /// The foot that carries him now, or the one that is about to.
    fn pushes(&self) -> usize {
        let along = |side: usize| self.feet[side].print.ball.truncate().dot(self.way.at);
        match self.feet.map(|foot| foot.flight.map(|it| it.share)) {
            [None, Some(_)] => LEFT,
            [Some(_), None] => RIGHT,
            [Some(left), Some(right)] => {
                if left >= right {
                    LEFT
                } else {
                    RIGHT
                }
            }
            _ if self.goes && along(RIGHT) > along(LEFT) => RIGHT,
            _ => LEFT,
        }
    }

    fn fly(&mut self, leaps: &Leaps, now: &Now, since: f32, dt: f32) {
        let moves = self.moves.clone();
        let human = &moves.human;
        let air = self.air;
        let root = |hips: f32| Place::new(now.at.extend(air.high), Quat::from_rotation_z(hips));
        let first = !self.leap.flies;
        if first {
            let side = if self.leap.winds > 0.0 { self.leap.side } else { self.pushes() };
            let held = (air.jumped && self.feet[side].flight.is_none()).then(|| *self.posed.bone(human.leg[side].end));
            self.leap = Leaping { flies: true, side, held, before: Some(self.unlooking()), ..Leaping::default() };
        }
        self.seconds += dt;
        let turns = 1.0 - (-8.0 * dt).exp();
        self.hips = Spring::still(self.hips.at + around(now.faces - self.hips.at) * turns, 0.0);
        self.chest = self.hips;
        let side = self.leap.side;
        let [jump, fall, land] = [&leaps.jump, &leaps.fall, &leaps.land].map(|it| &it[side]);

        let mut pose = human.skeleton.rest();
        let mut other = pose.clone();
        fall.fill(since % fall.seconds().max(0.1), &mut pose);
        if air.jumped {
            let (at, long) = (leaps.leaves + since, jump.seconds());
            jump.fill(at, &mut other);
            pose.blend(&other, 1.0 - smooth((at - long + 0.25) / 0.25));
        }
        let pace = now.speed.length();
        let runs = smooth((pace - 1.0) / 2.0);
        pose.bone(human.pelvis).turn = Quat::from_rotation_x((pace * TIPS.0).min(TIPS.1)) * pose.bones()[usize::from(human.pelvis)].turn;
        // His legs reach for the ground before he is there, and his hips are up, so that his knees have something to give.
        let reach = air.lands.map_or(0.0, |left| smooth(1.2 * (1.0 - left / leaps.eases.reaches)));
        let mut posed = human.place(&pose);
        if reach > 0.0 {
            land.fill(0.0, &mut other);
            let there = human.place(&other);
            let ankles = [LEFT, RIGHT].map(|side| {
                let bone = human.leg[side].end;
                let (own, to) = (*posed.bone(bone), *there.bone(bone));
                let to = Place { at: to.at * Vec3::new(1.0, 1.0 + (STRIDES - 1.0) * runs, 1.0), ..to };
                (own.at.lerp(to.at, reach), own.turn.slerp(to.turn, reach))
            });
            let hips = LONG * human.still.bone(human.pelvis).at.z;
            other.bone(human.pelvis).at.z = hips;
            pose.blend(&other, reach);
            pose.place(&human.skeleton, &mut posed);
            for side in [LEFT, RIGHT] {
                human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, ankles[side].0, ankles[side].1);
            }
        }
        *pose.bone(human.root) = root(self.hips.at);

        // On from the pose that he was in.
        if let Some(before) = self.leap.before.take() {
            self.leap.off = before.bones().iter().zip(pose.bones()).map(|(old, new)| apart(old, new)).collect();
            self.leap.off[usize::from(human.root)] = Place::HERE;
            // Along the ground he goes on as he went. Up he gets by what his leg does.
            let off = &mut self.leap.off[usize::from(human.pelvis)].at;
            let up = off.z + before.bones()[usize::from(human.root)].at.z - air.high;
            off.z = 0.0;
            jump.fill(leaps.leaves + 0.05, &mut other);
            let rises =
                if air.jumped { air.up + (other.bones()[usize::from(human.pelvis)].at.z - pose.bones()[usize::from(human.pelvis)].at.z) / 0.05 } else { 0.0 };
            self.leap.late = Spring { at: up + rises * dt, speed: -rises };
        } else {
            self.leap.age += dt;
        }
        let left = 1.0 - smooth(self.leap.age / if air.jumped { leaps.eases.melts } else { 2.0 * leaps.eases.melts });
        if left > 0.0 {
            for (bone, off) in self.leap.off.iter().enumerate().skip(1) {
                add(pose.bone(bone as u16), off, left);
            }
        }
        human.shift(&mut pose, Vec3::Z * self.leap.late.go(0.0, SPRINGS, dt));
        pose.place(&human.skeleton, &mut posed);
        // The foot that pushes him off stays on its toes until his leg is long.
        let holds = 1.0 - smooth(since / PUSHES);
        if let Some(held) = self.leap.held.filter(|_| holds > 0.0) {
            let leg = human.leg[side];
            let own = *posed.bone(leg.end);
            leg.reach(&human.skeleton, &mut pose, &mut posed, own.at.lerp(held.at, holds), own.turn);
        }
        self.keeps_neck(&pose);
        let mut look = std::mem::take(&mut self.look);
        look.turn(human, &moves.eyes, now.looks, dt, &mut pose, &mut posed);
        self.look = look;
        self.speed = Spring::still(now.speed, Vec2::ZERO);
        (self.pose, self.posed) = (pose, posed);
    }

    /// Up onto an edge: the recording, stretched to how far away and how high this one is, with his hands on it and his feet where they
    /// come down.
    fn climb(&mut self, vaults: &Vaults, now: &Now, haul: &Haul, dt: f32) {
        let moves = self.moves.clone();
        let human = &moves.human;
        if !self.leap.climbed {
            // The recording pushes off with the right foot and puts the left one on top.
            let side = if self.pushes() == RIGHT || self.leap.flies { LEFT } else { RIGHT };
            let held = (!self.leap.flies).then(|| *self.posed.bone(human.leg[1 - side].end));
            self.leap = Leaping { flies: true, climbed: true, side, held, before: Some(self.unlooking()), ..Leaping::default() };
        }
        self.seconds += dt;
        let side = self.leap.side;
        let take = &vaults.take[side];
        // The recording begins and ends in the middle of a movement, and he does not.
        let share = haul.share.clamp(0.0, 1.0);
        let second = (share - EASES * (2.0 * PI * share).sin() / (2.0 * PI)) * vaults.until;
        let mut pose = human.skeleton.rest();
        take.fill(0.0, &mut pose);
        let hips = pose.bones()[usize::from(human.pelvis)].at;
        take.fill(second, &mut pose);

        // The edge of the recording lies on the real one. Before he is there he comes from where he was, and the ground is where it is.
        let turn = Quat::from_rotation_z(haul.faces);
        let ahead = turn * AHEAD;
        let there = smooth(second / vaults.on);
        let begins = haul.edge + turn * Vec3::new(hips.x, hips.y + vaults.edge, 0.0);
        let from = (haul.from - begins).with_z(0.0) * (1.0 - there) + haul.comes.extend(0.0);
        let lower = (vaults.high - haul.high) * (1.0 - there);
        let spot = |more: f32| haul.edge + turn * Vec3::Y * vaults.edge + from + Vec3::Z * (lower - vaults.high) + ahead * more;
        // On something narrow he stops sooner, and onto something low he does not have to bend so far.
        take.fill(vaults.until, &mut self.pose);
        let goes = -self.pose.bones()[usize::from(human.pelvis)].at.y - vaults.edge;
        let late = smooth((second - vaults.on) / (vaults.until - vaults.on));
        let sooner = ((haul.to - haul.edge).dot(ahead) - goes) * late;
        *pose.bone(human.root) = Place::new(spot(0.0), turn);
        let mut posed = human.place(&pose);
        let feet = [LEFT, RIGHT].map(|side| *posed.bone(human.leg[side].end));
        let easy = 0.5 * (1.0 - haul.high / vaults.high).clamp(0.0, 1.0) * there;
        *pose.bone(human.root) = Place::new(spot(sooner) + Vec3::Z * easy, turn);

        // From here on his root is on the ground below him, as everybody expects.
        let body = Place::new(now.at.extend(self.air.high), turn);
        let hips = pose.bones()[usize::from(human.pelvis)].within(&pose.bones()[usize::from(human.root)]);
        (*pose.bone(human.root), *pose.bone(human.pelvis)) = (body, hips.against(&body));
        if let Some(before) = self.leap.before.take() {
            let hips = human.place(&before).bone(human.pelvis).against(&body);
            self.leap.off = before.bones().iter().zip(pose.bones()).map(|(old, new)| apart(old, new)).collect();
            self.leap.off[usize::from(human.root)] = Place::HERE;
            self.leap.off[usize::from(human.pelvis)] = apart(&hips, &pose.bones()[usize::from(human.pelvis)]);
            // He is on his way already.
            self.leap.off[usize::from(human.pelvis)].at += turn.conjugate() * now.speed.extend(0.0) * dt;
        } else {
            self.leap.age += dt;
        }
        let left = 1.0 - smooth(self.leap.age / HAULS);
        if left > 0.0 {
            for (bone, off) in self.leap.off.iter().enumerate().skip(1) {
                add(pose.bone(bone as u16), off, left);
            }
        }
        pose.place(&human.skeleton, &mut posed);
        let was = human.hips(&self.posed);
        self.leap.went = if dt > 0.0 && self.leap.age > 0.0 { (human.hips(&posed) - was) / dt } else { Vec3::ZERO };
        for (foot, own) in feet.into_iter().enumerate() {
            let mut goal = own;
            // The one that comes second lands as much sooner as he does.
            if foot != side {
                goal.at += ahead * sooner;
            }
            let much = if foot == side { there } else { late };
            let leg = human.leg[foot];
            let now = *posed.bone(leg.end);
            let mut to = Place { at: now.at.lerp(goal.at, much), turn: now.turn.slerp(goal.turn, much), ..now };
            if let Some(held) = self.leap.held.filter(|_| foot != side) {
                let holds = 1.0 - smooth(second / 0.13);
                to.at = to.at.lerp(held.at, holds);
            }
            leg.reach(&human.skeleton, &mut pose, &mut posed, to.at, to.turn);
        }
        // Both hands take hold of a high edge, and one of them stays until he is over it.
        let high = smooth((haul.high - 0.55) / 0.25);
        let share = second / vaults.until;
        let holds = |until: f32| high * smooth((share - 0.04) / 0.14) * (1.0 - smooth((share - until) / 0.2));
        let goals: Vec<Goal> = [LEFT, RIGHT]
            .into_iter()
            .map(|hand| {
                let aside = turn * Vec3::X * if hand == LEFT { 0.24 } else { -0.24 };
                let at = haul.edge + aside + ahead * 0.05 + Vec3::Z * 0.02;
                Goal { hand: Some([ahead, Vec3::NEG_Z]), much: holds(if hand == side { 0.42 } else { 0.68 }), gives: 0.0, ..Goal::new(Part::Hand(hand), at) }
            })
            .filter(|it| it.much > 0.001)
            .collect();
        whole::meet(human, &mut pose, &mut posed, &goals);
        self.keeps_neck(&pose);
        let mut look = std::mem::take(&mut self.look);
        look.turn(human, &moves.eyes, now.looks, dt, &mut pose, &mut posed);
        self.look = look;
        (self.hips, self.chest) =
            (Spring::still(self.hips.at + around(haul.faces - self.hips.at), 0.0), Spring::still(self.hips.at + around(haul.faces - self.hips.at), 0.0));
        self.speed = Spring::still(Vec2::ZERO, Vec2::ZERO);
        (self.pose, self.posed) = (pose, posed);
    }

    /// His feet touch the ground, and stand where they are. Whoever goes on lands in the middle of a step.
    fn comes_down(&mut self, now: &Now, ground: &dyn Fn(Vec2) -> f32) {
        let moves = self.moves.clone();
        let human = &moves.human;
        let (climbed, went) = (self.leap.climbed, self.leap.went);
        let (front, hips, last) = (self.leap.side, self.hips.at, self.unlooking());
        let (soles, high) = ([LEFT, RIGHT].map(|side| round::sole(human, &self.posed, side)), self.air.high);
        let ways = [LEFT, RIGHT].map(|side| crate::heading(human.turned(&self.posed, human.leg[side].end) * AHEAD));
        self.stand(now, ground);
        (self.hips, self.chest) = (Spring::still(hips, 0.0), Spring::still(hips, 0.0));
        for side in [LEFT, RIGHT] {
            let (_, ball, pitch) = soles[side];
            let print = settle(ball.truncate(), around(ways[side]), self.home, None, ground);
            if (print.ball.z - high).abs() < 0.35 {
                self.feet[side] =
                    Foot { print, flight: None, pitch: pitch.clamp(0.0, 0.6), raised: 0.0, round: Spring::default(), waits: false, fresh: side == front };
            }
        }
        let pace = now.speed.length();
        if pace > GOES {
            self.goes = true;
            self.speed = Spring::still(now.speed, Vec2::ZERO);
            self.way = Spring::still(now.speed / pace, Vec2::ZERO);
            self.runs = Spring::still(smooth((pace - RUNS[0]) / (RUNS[1] - RUNS[0])), 0.0);
            self.size = Spring::still((pace / RUNS[0]).min(1.0), 0.0);
            self.phase = 0.5 * front as f32;
        }
        self.ground = Spring::still(self.home.z, 0.0);
        self.leap = Leaping { side: front, before: Some(last), lands: Some(0.0), climbed, went, ..Leaping::default() };
    }

    /// What getting ready and landing do to a body that stands or walks: his hips go down, and his trunk and his arms go along.
    pub(super) fn gives(&mut self, pose: &mut Pose, dt: f32) {
        let moves = self.moves.clone();
        let Some(leaps) = &moves.leaps else { return };
        if self.air.winds && self.leap.winds <= 0.0 && self.leap.lands.is_none_or(|it| it > 0.1) {
            (self.leap.side, self.leap.lands, self.leap.off) = (self.pushes(), None, Vec::new());
        }
        let winds = if self.air.winds { dt / 0.06 } else { -dt / 0.2 };
        self.leap.winds = (self.leap.winds + winds).clamp(0.0, 1.0);
        if self.leap.winds <= 0.0 && self.leap.lands.is_none() && self.leap.dips.at == 0.0 {
            return;
        }
        let human = &moves.human;
        let upper = |bone: u16| bone != human.root && !is_leg(human, bone);
        let mut lay = |take: &Take, second: f32, much: f32| {
            let mut other = human.skeleton.rest();
            take.fill(second, &mut other);
            for bone in (0..pose.bones().len() as u16).filter(|it| upper(*it)) {
                let to = other.bones()[usize::from(bone)].turn;
                let own = pose.bone(bone);
                own.turn = own.turn.slerp(to, much);
            }
        };
        if self.leap.winds > 0.0 {
            // Out of a run his arms have no time for all of it.
            lay(&leaps.jump[self.leap.side], 0.0, (0.85 - 0.45 * self.runs.at.clamp(0.0, 1.0)) * smooth(self.leap.winds));
        }
        let size = self.size.at.clamp(0.0, 1.0);
        let mut quick = 30.0;
        if let Some(since) = self.leap.lands {
            let long = leaps.land[LEFT].seconds();
            let fades = 1.0 - smooth((since - 0.35 * long) / (0.6 * long));
            let going = (1.0 - smooth(since / 0.35)) * (1.0 - 0.6 * self.runs.at.clamp(0.0, 1.0));
            if !self.leap.climbed {
                lay(&leaps.land[self.leap.side], since, fades * (1.0 + (going - 1.0) * size));
            }
            quick = leaps.eases.eases[0] + (leaps.eases.eases[1] - leaps.eases.eases[0]) * size;
        }
        if let Some(before) = self.leap.before.take() {
            self.leap.off = before.bones().iter().zip(pose.bones()).map(|(old, new)| apart(old, new)).collect();
            let off = &mut self.leap.off[usize::from(human.pelvis)].at;
            let root = usize::from(human.root);
            self.leap.dips = Spring {
                at: pose.bones()[root].at.z - before.bones()[root].at.z - off.z,
                speed: if self.leap.climbed { -self.leap.went.z } else { self.air.hit * TAKES },
            };
            off.z = 0.0;
            if self.leap.climbed {
                let own = pose.bones()[root].turn.conjugate() * self.leap.went;
                self.leap.slides = Spring { at: off.truncate(), speed: own.truncate() };
                *off = Vec3::ZERO;
            }
            self.leap.legs = [LEFT, RIGHT].iter().flat_map(|side| legs(human, *side)).map(|bone| (bone, before.bones()[usize::from(bone)].turn)).collect();
        } else {
            self.leap.age += dt;
            self.leap.lands = self.leap.lands.map(|it| it + dt);
        }
        let left = 1.0 - smooth(self.leap.age / if self.leap.climbed { RISES } else { leaps.eases.melts });
        if self.leap.climbed {
            pose.bone(human.pelvis).at += self.leap.slides.go(Vec2::ZERO, quick, dt).extend(0.0);
        }
        if left > 0.0 {
            for (bone, off) in self.leap.off.iter().enumerate().filter(|it| upper(it.0 as u16)) {
                add(pose.bone(bone as u16), off, left);
            }
        }
        let goal = leaps.eases.winds * smooth(self.leap.winds);
        let dips = self.leap.dips.go(goal, quick, dt);
        // Deeper than his knees can bend nobody goes, and he comes to that softly.
        let most = if self.leap.climbed { human.leg_length() } else { leaps.eases.deepest };
        let half = if self.leap.climbed { 0.8 * most } else { 0.5 * most };
        let dips = if dips > half { half + (most - half) * (((dips - half) / (most - half)) * PI / 2.0).atan() * 2.0 / PI } else { dips };
        human.shift(pose, Vec3::NEG_Z * dips);
        if self.leap.lands.is_some_and(|it| it > leaps.land[LEFT].seconds()) {
            self.leap.lands = None;
        }
        if self.leap.lands.is_none() && self.leap.winds <= 0.0 && dips.abs() < 0.002 {
            self.leap = Leaping::default();
        }
    }

    /// A leg that is in the air when he lands goes on from where it was.
    pub(super) fn swings_on(&mut self, pose: &mut Pose) {
        if self.leap.legs.is_empty() {
            return;
        }
        let moves = self.moves.clone();
        let human = &moves.human;
        if self.leap.age <= 0.0 {
            let flies = [LEFT, RIGHT].map(|side| self.feet[side].flight.is_some());
            self.leap.legs.retain(|(bone, _)| [LEFT, RIGHT].iter().any(|side| flies[*side] && legs(human, *side).contains(bone)));
            for (bone, turn) in &mut self.leap.legs {
                *turn = short(*turn * pose.bones()[usize::from(*bone)].turn.conjugate());
            }
        }
        let left = 1.0 - smooth(self.leap.age / SWINGS);
        if left <= 0.0 {
            self.leap.legs.clear();
        }
        for (bone, off) in &self.leap.legs {
            let own = pose.bone(*bone);
            own.turn = (Quat::IDENTITY.slerp(*off, left) * own.turn).normalize();
        }
    }
}
