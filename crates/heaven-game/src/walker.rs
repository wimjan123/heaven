//! The body of the player: he walks, stops at walls and edges, climbs a stair, and looks through his own eyes or from behind.

use std::path::Path;

use anyhow::Result;
use glam::{EulerRot, Quat, Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use heaven_asset::Camera;
use heaven_scene::{
    Air, Beat, Goes, Haul, Lies,
    atlas::ahead,
    solid::{Body, Solids},
};

use crate::{
    About,
    leap::{self, Edge, Leap},
};

/// Metres above his feet: his eyes, the top of the body that walls stop, and the highest step he takes.
pub const EYES: f32 = 1.51;
const TALL: f32 = 1.52;
const STEP: f32 = 0.28;
/// He is lower than he looks, so he comes under the ribs of an old vault while a step lifts him.
pub const BODY: Body = [(STEP, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, TALL, 0.22)];
/// The same while he crouches, and how high his eyes are then.
const LOW: Body = [(STEP, 0.5, 0.22), (0.5, 0.85, 0.3), (0.85, 1.12, 0.22)];
const LOW_EYES: f32 = 1.02;
/// Where nothing may be on what he climbs onto.
const ANKLES: Body = [(0.07, 0.14, 0.17), (0.14, 0.21, 0.17), (0.21, 0.3, 0.2)];
/// How fast he goes down and comes up again, a second.
const LOWERS: f32 = 9.0;
/// He stands with this much of his feet on the ground at least.
const STANDS: f32 = 0.12;
/// A body needs a moment to set off and to stop. It is a step, and not a skate.
const HASTE: f32 = 6.2;
const GRIP: f32 = 8.0;
const HALT: f32 = 1.2;
/// Metres a second at which a walk becomes a run.
pub const RUNS: f32 = 2.35;
/// Slower than this he stands.
pub const STILL: f32 = 0.12;
/// Where he goes on when something is in his way: radians beside it, and how much of it is left.
const AROUND: [(f32, f32); 7] = [(0.0, 1.0), (0.5, 0.8), (-0.5, 0.8), (1.0, 0.5), (-1.0, 0.5), (1.4, 0.17), (-1.4, 0.17)];
/// The longest way between two looks at the walls.
const LEAST: f32 = 0.08;
/// Metres of a pair of steps, for a walk and a run. His eyes nod with them.
const PAIRS: [f32; 2] = [1.8, 2.99];
/// And of a pair while he crouches.
const LOW_PAIR: f32 = 1.12;
/// How much slower he turns then.
const LOW_TURNS: f32 = 0.7;
/// Metres that a step moves his eyes up and down, and to the leg that stands.
const NODS: f32 = 0.013;
const SWAYS: f32 = 0.011;
/// Radians across the picture.
const WIDE: f32 = 85.0_f32.to_radians();
/// How much of the picture lies above and below the middle, against its width. A thing at the edge still counts.
const HIGH: f32 = 9.0 / 16.0;
const EDGE: f32 = 1.12;
/// Beside him, behind him and above his feet: all of him is in the picture, also while he walks.
const BOOM: Vec3 = vec3(0.42, -3.3, 1.4);
/// How much of a jump the view from behind goes along with.
const HANGS: f32 = 0.4;
/// It lags behind him no further than this when he walks towards it, in metres.
const GIVES_WAY: f32 = 0.08;
/// This much further when he runs.
const DRAWS: f32 = 0.35;
const PROBE: f32 = 0.14;
/// Radians beside the way to the camera in which it looks for a wall that is about to come in between, and how much each one counts.
const WHISKERS: [(f32, f32); 4] = [(0.22, 0.75), (-0.22, 0.75), (0.45, 0.35), (-0.45, 0.35)];
/// How far above his feet the camera stays, in metres.
const LOWEST: f32 = 0.3;
/// How fast the camera comes nearer for something that is about to be in the way, goes back again, and changes shoulders, a second.
const COMES: f32 = 7.0;
const LEAVES: f32 = 2.2;
const CHANGES: f32 = 6.0;
/// The camera stays this far from the middle of somebody, begins to make room this much before that, and people are this high.
const PERSON: f32 = 0.42;
const SOON: f32 = 0.55;
const PEOPLE: f32 = 1.9;
/// From this near the camera somebody begins to fade.
const FADES: f32 = 0.95;
/// People bring the camera no nearer than this, in metres. Whoever is still in the way is left out of the picture, and so is he himself
/// when a wall brings it nearer than the second.
const NEAREST: f32 = 1.25;
const INSIDE: f32 = 0.4;
/// This much less room over one shoulder than over the other and the camera looks over that one, until its own has this much again.
const NARROW: f32 = 0.25;
/// Radians a second that his body turns to where he goes, from a stand and in a run.
const TURNS: [f32; 2] = [7.5, 5.0];
/// What his soles hold in a curve, in metres a second squared. So the faster he goes the wider he turns, and who wants to turn around
/// has to brake first.
const HOLDS: f32 = 7.0;
/// Further from where he wants to go than the first he only turns, and from the second on he goes at full speed. For a stand and a run.
const OFF: [[f32; 2]; 2] = [[1.4, 0.55], [2.2, 0.4]];
/// How fast somebody gets faster whom one sees from behind, in metres a second squared, as Epic's recordings of a start have it: up to
/// the first pace at once, because the weight only has to fall ahead, then a walk, and a run once he leans into it.
const SETS_OFF: (f32, f32) = (0.55, 8.0);
const WALKS: f32 = 3.4;
const DASHES: f32 = 7.5;
/// And how fast he slows down at most. A walk stops as fast as before, and a run takes two steps for it.
const BRAKES: f32 = 8.0;
/// Metres up for each metre ahead that count as a whole stair and still as a street, and how much slower he runs up that stair.
const STEEP: f32 = 0.55;
const LEVEL: f32 = 0.2;
const UPHILL: f32 = 0.35;
/// He never looks further up or down.
const PITCH: f32 = 1.55;

/// How a player moves.
#[derive(Clone, Debug, PartialEq)]
pub struct Gait {
    pub name: String,
    /// Metres a second.
    pub speed: f32,
    pub run_speed: f32,
    pub own_eyes: bool,
    /// This near nobody can stand in somebody else.
    pub room: f32,
    /// How he jumps and falls.
    pub leap: leap::Numbers,
}

impl Gait {
    pub fn open(root: &Path, about: &About) -> Result<Self> {
        let About { player, walk, .. } = about;
        Ok(Self { name: player.clone(), speed: walk.speed, run_speed: walk.run, own_eyes: true, room: walk.room, leap: leap::Numbers::open(root)? })
    }
}

/// A height that follows another one without the jolt of a tread: a spring that does not swing past.
#[derive(Clone, Copy, Debug, Default)]
pub struct Soft {
    at: Option<f32>,
    pub speed: f32,
}

impl Soft {
    const PULL: f32 = 15.0;
    const LATE: f32 = 0.55;

    pub fn go(&mut self, to: f32, seconds: f32) -> f32 {
        let Some(mut at) = self.at.filter(|at| (to - at).abs() <= 0.6) else {
            // Put somewhere else, or a drop. That is no tread.
            (self.at, self.speed) = (Some(to), 0.0);
            return to;
        };
        let mut left = seconds.min(0.1);
        while left > 0.0 {
            let step = left.min(0.008);
            self.speed += (Self::PULL * Self::PULL * (to - at) - 2.0 * Self::PULL * self.speed) * step;
            at += self.speed * step;
            left -= step;
        }
        self.at = Some(at);
        at
    }

    /// The same for whoever goes along with a fall, which is no cut.
    fn calm(&mut self, to: f32, seconds: f32) -> f32 {
        self.at = self.at.map(|at| at.clamp(to - Self::LATE, to + Self::LATE));
        self.go(to, seconds)
    }
}

/// From here to there, a share of the way in every second.
pub(crate) fn near(from: f32, to: f32, seconds: f32, haste: f32) -> f32 {
    from + (to - from) * (seconds * haste).clamp(0.0, 1.0)
}

/// How far to turn to the left to look that way, never more than half around.
pub fn around(yaw: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    (yaw + whole / 2.0).rem_euclid(whole) - whole / 2.0
}

/// How far somebody has turned to the left who looks that way.
pub fn course(way: Vec3) -> f32 {
    (-way.x).atan2(way.y)
}

/// What somebody sits in who drives: how high his eyes are over his feet then, where the camera behind him hangs, which solid is his own, how
/// it leans to port, and whether he steps over its edge now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cabin {
    pub eyes: f32,
    pub camera: Vec3,
    pub piece: Option<usize>,
    pub rolls: f32,
    pub wades: bool,
}

/// What the player wants in one picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steer {
    /// To the right and ahead, up to a length of 1.
    pub way: Vec2,
    /// Radians to the left and up since the last picture.
    pub look: Vec2,
    pub hurries: bool,
    /// Where his body has to face, whatever way he goes: to something that he reaches for or aims at.
    pub faces: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Walker {
    pub gait: Gait,
    pub feet: Vec3,
    /// Where he looks: radians to the left from +Y, and up.
    pub yaw: f32,
    pub pitch: f32,
    pub speed: Vec3,
    /// Which way his body faces while somebody sees him from behind. Through his own eyes that is where he looks.
    body: f32,
    /// How many metres the ground went up for each metre ahead, of late.
    climbs: f32,
    /// He looks through his own eyes.
    pub own_eyes: bool,
    /// The solid under his feet, or none while he falls.
    pub on: Option<usize>,
    /// Where the thing under him was, to come along with it.
    under: Option<glam::Affine3A>,
    /// That moved in the last step.
    pub rides: bool,
    /// How that took him along in the last step.
    rode: Option<glam::Affine3A>,
    stood: Option<Vec3>,
    /// He wants to crouch, he does, and how far his eyes are down with it, from 0 to 1.
    pub wants_low: bool,
    pub low: bool,
    lowered: f32,
    /// What he does off the ground.
    pub leap: Leap,
    /// The height at which somebody put him down.
    from: f32,
    /// Pairs of steps. The left foot lands at every whole one, the right one halfway.
    pub paces: f64,
    /// How the feet go that one sees below him. Without a body he counts by the ground that he covers.
    beat: Option<Beat>,
    /// How what he stands on took him along since somebody last asked.
    took: Option<glam::Affine3A>,
    eyes: Soft,
    /// The height of whoever films him from behind, and the ground he jumped from.
    films: Soft,
    jumps_from: f32,
    swing: f32,
    leans: f32,
    looked: f32,
    breath: f64,
    /// Metres his eyes are lowered below standing height, and where that is heading.
    drop: f32,
    goal_drop: f32,
    drop_rate: f32,
    /// Where the view behind him hangs, which comes after him.
    boom: Option<(Vec3, f32, f32)>,
    /// How far away it is of what it could be, and over which shoulder it looks: 1 is the right one.
    out: f32,
    shoulder: f32,
    pub left_shoulder: bool,
    /// A wall is in the way of that one, so it looks over the other one for now.
    other: bool,
    /// The camera is so near that he would fill the picture.
    pub too_near: bool,
    view: Option<Camera>,
    /// Let the shoulders follow a deep downward look over a visible body.
    pub leans_over: bool,
    lean: Vec2,
    /// What he drives, and how far he sits, from 0 to 1.
    pub seat: Option<Cabin>,
    pub sits: f32,
}

impl Walker {
    pub fn new(gait: Gait, lies: Lies) -> Self {
        let own_eyes = gait.own_eyes;
        Self {
            wants_low: false,
            low: false,
            lowered: 0.0,
            leap: Leap::new(gait.leap, lies.at),
            gait,
            feet: lies.at,
            yaw: lies.yaw,
            pitch: 0.0,
            speed: Vec3::ZERO,
            body: lies.yaw,
            climbs: 0.0,
            own_eyes,
            on: None,
            under: None,
            rides: false,
            rode: None,
            stood: None,
            from: lies.at.z,
            paces: 0.3,
            beat: None,
            took: None,
            eyes: Soft::default(),
            films: Soft::default(),
            jumps_from: lies.at.z,
            swing: 0.0,
            leans: 0.0,
            looked: lies.yaw,
            breath: 0.0,
            drop: 0.0,
            goal_drop: 0.0,
            drop_rate: 4.0,
            boom: None,
            out: 1.0,
            shoulder: 1.0,
            left_shoulder: false,
            other: false,
            too_near: false,
            view: None,
            leans_over: false,
            lean: Vec2::ZERO,
            seat: None,
            sits: 0.0,
        }
    }

    /// Puts him somewhere else at once.
    pub fn put(&mut self, lies: Lies) {
        (self.feet, self.yaw, self.pitch) = (lies.at, around(lies.yaw), 0.0);
        (self.speed, self.body) = (Vec3::ZERO, self.yaw);
        (self.rides, self.from) = (false, lies.at.z);
        (self.on, self.under, self.stood, self.boom, self.view) = (None, None, None, None, None);
        (self.eyes, self.looked, self.swing, self.leans) = (Soft::default(), self.yaw, 0.0, 0.0);
        (self.films, self.jumps_from) = (Soft::default(), lies.at.z);
        (self.drop, self.goal_drop) = (0.0, 0.0);
        self.straighten();
        self.leap.put(lies.at);
        (self.wants_low, self.low, self.lowered) = (false, false, 0.0);
        (self.seat, self.sits) = (None, 0.0);
        (self.beat, self.took) = (None, None);
    }

    /// The world lies elsewhere from now on. He goes on as he walked, and nobody sees it.
    pub fn shift(&mut self, by: &Lies) {
        let high = by.at.z;
        self.takes(glam::Affine3A::from_translation(by.at) * glam::Affine3A::from_rotation_z(by.yaw));
        self.feet = by.point(self.feet);
        self.lean = Vec2::from_angle(by.yaw).rotate(self.lean);
        self.speed = Lies::new(Vec3::ZERO, by.yaw).point(self.speed);
        (self.yaw, self.looked, self.body) = (around(self.yaw + by.yaw), around(self.looked + by.yaw), around(self.body + by.yaw));
        (self.on, self.under) = (None, None);
        self.stood = self.stood.map(|it| by.point(it));
        self.from += high;
        self.leap.shift(by);
        self.eyes.at = self.eyes.at.map(|it| it + high);
        self.films.at = self.films.at.map(|it| it + high);
        self.jumps_from += high;
        self.boom = self.boom.map(|(at, yaw, pitch)| (by.point(at), around(yaw + by.yaw), pitch));
        self.view = None;
    }

    /// Which way his body faces.
    pub fn faces(&self) -> f32 {
        if self.own_eyes { self.yaw } else { self.body }
    }

    /// Past a downward glance the shoulders follow the gaze. Limit their speed
    /// even when the mouse turns all the way around in one frame.
    fn lean_over(&mut self, seconds: f32) {
        let much = crate::ink::soft((-self.pitch - 0.8) / (PITCH - 0.8));
        let free = self.leans_over && self.own_eyes && self.seat.is_none() && self.goal_drop == 0.0;
        let target = if free { ahead(self.yaw).xy() * (Goes::LEAN * much) } else { Vec2::ZERO };
        let dt = seconds.max(0.0);
        self.lean += ((target - self.lean) * (1.0 - (-16.0 * dt).exp())).clamp_length_max(dt);
    }

    pub(crate) fn straighten(&mut self) {
        self.lean = Vec2::ZERO;
    }

    pub(crate) fn bow(&self) -> Vec3 {
        if self.own_eyes { self.lean.extend(-0.06 * self.lean.length() / Goes::LEAN) } else { Vec3::ZERO }
    }

    /// The mount solves the hands and feet after this, against their original grips and soles.
    pub fn bend_mount(&self, mount: &mut heaven_scene::Mount) {
        let Some(eyes) = &mut mount.eyes else { return };
        let bow = self.bow();
        if bow == Vec3::ZERO {
            return;
        }
        *eyes += bow;
        let tilt = Vec3::Z.cross(bow) * (Goes::BEND / Goes::LEAN);
        mount.hips.turn = Quat::from_scaled_axis(tilt * 0.5) * mount.hips.turn;
        mount.chest = Quat::from_scaled_axis(tilt) * mount.chest;
    }

    /// Staged grips stay put even while he straightens up at the start of a cue.
    pub fn carry_eye(&self, camera: &Camera, staged: bool) -> Vec3 {
        if staged { camera.eye - self.bow() } else { camera.eye }
    }

    pub fn eye(&self) -> Vec3 {
        self.feet + Vec3::Z * (self.tall() - self.drop) + self.bow()
    }

    /// How high his eyes are over his feet, standing or crouching.
    pub fn tall(&self) -> f32 {
        let stands = EYES + (LOW_EYES - EYES) * self.lowered;
        self.seat.map_or(stands, |it| stands + (it.eyes - stands) * crate::ink::soft(self.sits))
    }

    fn body(&self) -> &'static Body {
        if self.low { &LOW } else { &BODY }
    }

    /// Whether he could stand up here.
    fn has_room(&self, solids: &Solids) -> bool {
        solids.push(self.feet, &BODY, &|_| false).is_none_or(|way| way.length() < 0.02) && leap::clear(solids, self.feet, self.gait.leap.head - 0.05)
    }

    /// Something that he drives has him: his feet are there, it turned by so much, and he looks around on top of that. His head does not turn
    /// further than a neck goes.
    pub(crate) fn carried(&mut self, feet: Vec3, look: Vec2, turned: f32, seconds: f32) {
        self.yaw = around(self.yaw + look.x + turned);
        self.pitch = (self.pitch + look.y).clamp(-1.1, 1.1);
        self.leans_over = false;
        self.lean_over(seconds);
        (self.feet, self.speed, self.on, self.under) = (feet, Vec3::ZERO, Some(0), None);
        self.leap.put(feet);
    }

    /// Where the camera hangs behind him, from above his feet.
    fn boom(&self) -> Vec3 {
        self.seat.map_or(BOOM, |it| BOOM.lerp(it.camera, crate::ink::soft(self.sits)))
    }

    /// He crouches as long as he wants to, and longer when there is something over him. Whoever wants to run or to jump gets up.
    fn crouches(&mut self, solids: &Solids, hurries: bool, seconds: f32) {
        if self.wants_low && (hurries || self.leap.is_asked()) && self.has_room(solids) {
            self.wants_low = false;
        }
        self.low = self.wants_low || self.low && !self.has_room(solids);
        self.lowered = near(self.lowered, f32::from(u8::from(self.low)), seconds, LOWERS);
    }

    /// Lowers his eyes (for example when pushed to the ground) or brings them back to standing height.
    pub fn hold_eye(&mut self, eye: Option<f32>, seconds: f32) {
        self.goal_drop = eye.map_or(0.0, |it| (EYES - it).clamp(0.0, EYES - 0.3));
        self.drop_rate = 3.0 / seconds.max(0.05);
    }

    /// Whether a point is in the picture that he sees through his own eyes.
    pub fn sees(&self, at: Vec3) -> bool {
        let own = Quat::from_euler(EulerRot::ZXY, self.yaw, self.pitch, 0.0).inverse() * (at - self.eye());
        let wide = (WIDE / 2.0).tan() * EDGE * own.y;
        own.y > 0.02 && own.x.abs() <= wide && own.z.abs() <= wide * HIGH
    }

    /// Where he looks.
    pub fn aim(&self) -> Vec3 {
        ahead(self.yaw) * self.pitch.cos() + Vec3::Z * self.pitch.sin()
    }

    pub fn look_at(&mut self, at: Vec3) {
        let way = at - self.eye();
        (self.yaw, self.pitch) = (course(way), way.z.atan2(way.xy().length()).clamp(-PITCH, PITCH));
    }

    /// He falls and never stood anywhere, so there is no place to bring him back to.
    pub fn is_lost(&self) -> bool {
        self.on.is_none() && self.stood.is_none() && self.from - self.feet.z > 15.0
    }

    /// Metres a second over the ground.
    pub fn pace(&self) -> f32 {
        if self.on.is_some() { self.speed.xy().length() } else { 0.0 }
    }

    /// One step in time. `others` stand somewhere and make room for nobody. True when he puts a foot down.
    pub fn step(&mut self, solids: &Solids, others: &[Vec3], steer: &Steer, seconds: f32) -> bool {
        self.yaw = around(self.yaw + steer.look.x);
        self.pitch = (self.pitch + steer.look.y).clamp(-PITCH, PITCH);
        self.lean_over(seconds);
        self.ride(solids);
        let was = self.feet;
        self.leap.numbers = self.gait.leap;
        self.leap.tick(seconds);
        if self.leap.climbs.is_some() {
            self.climbs_on(solids, seconds);
            return false;
        }
        // Something that he reaches for keeps him on the ground, and so does what carries him along.
        if steer.faces.is_some() || self.rides {
            self.leap.forget();
        }
        self.crouches(solids, steer.hurries && steer.way != Vec2::ZERO, seconds);
        let steer = &Steer { hurries: steer.hurries && !self.low, ..*steer };
        if self.on.is_some() && !self.low && leap::headroom(solids, self.feet, self.gait.leap.head, 0.15) > 0.1 {
            self.leap.begins();
        }
        let steer = &Steer { way: steer.way * if self.leap.rests > 0.0 { 0.0 } else { 1.0 }, ..*steer };
        if self.leap.goes_up() {
            (self.on, self.under, self.speed.z) = (None, None, self.gait.leap.springs());
            self.leap.from = self.feet.z;
        }
        if self.on.is_none() {
            self.steers_in_the_air(steer, seconds);
        } else if self.own_eyes {
            self.body = self.yaw;
            self.haste(steer, seconds);
        } else if let Some(faces) = steer.faces {
            // Aside and back in small steps, because he keeps facing what he does. His hips take their own time to follow.
            self.body = faces;
            self.haste(&Steer { hurries: false, ..*steer }, seconds);
        } else {
            self.stride(steer, seconds);
        }
        let far = self.speed.xy() * seconds;
        let parts = (far.length() / LEAST).ceil().max(1.0);
        for _ in 0..parts as usize {
            self.go(solids, others, far / parts, seconds / parts, steer.hurries);
        }
        let gone = (self.feet - was).xy().length();
        if self.on.is_some() && gone > 1e-4 {
            self.climbs = near(self.climbs, (self.feet.z - was.z) / gone, gone, 2.5);
        } else {
            self.climbs = near(self.climbs, 0.0, seconds, 3.0);
        }
        self.room(solids, others, seconds);
        if self.on.is_none() {
            self.leap.looks_ahead(solids, self.feet, self.speed, STANDS);
        }
        match self.stood {
            // A hole in a map. Nobody falls out of the world for good.
            Some(stood) if self.on.is_none() && stood.z - self.feet.z > 15.0 => (self.feet, self.speed) = (stood, Vec3::ZERO),
            _ if self.on.is_some() => self.stood = Some(self.feet),
            _ => {}
        }
        self.march(seconds)
    }

    /// He jumps as soon as he can, when that is soon.
    pub fn jump(&mut self) {
        self.leap.ask();
    }

    /// The edge in front of him that he could climb onto, if there is one with room on top.
    pub fn edge(&self, solids: &Solids) -> Option<Edge> {
        let [least, most] = self.gait.leap.climbs;
        let flies = self.on.is_none();
        let ahead = ahead(self.faces()).xy();
        // In the air he can still get hold of one that he jumped at.
        let reach = if flies { 0.45 } else { self.gait.leap.grasps + 0.08 * self.speed.xy().length() };
        let least = if flies { 0.25 } else { least };
        let top = |at: Vec2, wide: f32| solids.floor(at.extend(self.feet.z + (least + most) / 2.0), (most - least) / 2.0, (most - least) / 2.0, wide);
        let first = |aside: f32| {
            (4..)
                .map(|it| it as f32 * 0.03)
                .take_while(|it| *it < reach)
                .find_map(|far| top(self.feet.xy() + ahead.perp() * aside + ahead * far, 0.02).map(|it| (far, it)))
        };
        let (far, floor) = first(0.0)?;
        let ((left, one), (right, two)) = (first(0.17)?, first(-0.17)?);
        let high = floor.high - self.feet.z;
        if solids.is_unseen(floor.piece) || solids.moves(floor.piece) || (one.high - floor.high).abs().max((two.high - floor.high).abs()) > 0.14 {
            return None;
        }
        // He turns square to it.
        let slant = ((left - right) / 0.34).atan();
        if slant.abs() > 0.7 {
            return None;
        }
        let way = Vec2::from_angle(-slant).rotate(ahead);
        let edge = self.feet.xy() + ahead * (far - 0.015);
        let depth = (1..=17)
            .map(|it| it as f32 * 0.05)
            .take_while(|deep| top(edge + way * *deep, 0.03).is_some_and(|it| (it.high - floor.high).abs() < 0.08))
            .last()
            .unwrap_or(0.0);
        if depth < 0.38 {
            return None;
        }
        let up = Vec3::Z * (high + 0.4);
        let rises = solids.clear(self.feet + Vec3::Z * 0.5, self.feet + Vec3::Z * (high + 0.9), &|_| false);
        let spot = |deep: f32| -> Option<Edge> {
            // As high as he will stand there, on whatever lies under his feet.
            let to = (edge + way * deep).extend(floor.high);
            let to = to.with_z(solids.floor(to, 0.1, 0.1, STANDS)?.high);
            // Flat and wide enough for both his feet. A rail or a post is no place to be.
            let flat = [vec2(0.14, 0.0), vec2(-0.14, 0.0), vec2(0.0, 0.14), vec2(0.0, -0.12), vec2(0.12, 0.12), vec2(-0.12, 0.12)].iter().all(|it| {
                let foot = to + (way.perp() * it.x + way * it.y).extend(0.0);
                solids.floor(foot, 0.07, 0.07, 0.0).is_some()
            });
            // And empty: no fire, no ornament and nobody's goods around his feet.
            if !flat || solids.push(to, &ANKLES, &|_| false).is_some() {
                return None;
            }
            let free = |low: bool| {
                solids.push(to, if low { &LOW } else { &BODY }, &|_| false).is_none_or(|it| it.length() < 0.03)
                    && leap::clear(solids, to, if low { 1.2 } else { self.gait.leap.head - 0.05 })
            };
            let low = !free(false);
            let open = (!low || free(true)) && solids.clear(self.feet + up, to + Vec3::Z * 0.4, &|_| false);
            (open && self.leap.is_near_home(to, most + 0.1)).then(|| Edge { at: edge.extend(floor.high), way, high, to, low })
        };
        // Well in over the edge where there is room for that, and rather upright nearer to it than crouched.
        let spots: Vec<Edge> = [0.5, 0.42, 0.34, 0.26].into_iter().filter(|it| *it <= depth - 0.15).filter_map(spot).collect();
        spots.iter().find(|it| !it.low).or(spots.first()).copied().filter(|_| rises)
    }

    pub fn climb(&mut self, edge: Edge) {
        self.leap.climbs(edge, self.feet, self.speed.xy());
        (self.on, self.under, self.low, self.wants_low) = (None, None, false, false);
    }

    fn climbs_on(&mut self, solids: &Solids, seconds: f32) {
        let Some(climb) = self.leap.climbs.as_mut() else { return };
        climb.since += seconds;
        let climb = *climb;
        let was = self.feet;
        self.feet = climb.feet();
        self.speed = (self.feet - was) / seconds.max(1e-4);
        if !self.own_eyes {
            let off = around(course(climb.edge.way.extend(0.0)) - self.body);
            self.body = around(self.body + off * (1.0 - (-12.0 * seconds).exp()));
        } else {
            self.body = self.yaw;
        }
        if climb.since < climb.long {
            return;
        }
        self.leap.climbs = None;
        (self.speed, self.wants_low, self.low) = (Vec3::ZERO, climb.edge.low, climb.edge.low);
        match solids.floor(self.feet, 0.1, 0.1, STANDS) {
            Some(floor) => {
                self.land(self.feet, floor, solids);
                self.stood = Some(self.feet);
            }
            None => self.leap.drops(),
        }
    }

    /// Nothing to push himself off from, so he only changes his way a little.
    fn steers_in_the_air(&mut self, steer: &Steer, seconds: f32) {
        let way = steer.way.clamp_length_max(1.0);
        let wish = (ahead(self.yaw) * way.y + ahead(self.yaw - std::f32::consts::FRAC_PI_2) * way.x).xy();
        let speed = self.speed.xy();
        let most = speed.length().max(self.gait.speed);
        self.speed = (speed + (wish * most - speed).clamp_length_max(self.gait.leap.steers * wish.length() * seconds)).extend(self.speed.z);
        if self.own_eyes {
            self.body = self.yaw;
        } else if wish.length() > 1e-3 {
            // His body turns along with it, slowly.
            self.body = around(self.body + around(course(wish.extend(0.0)) - self.body).clamp(-1.5 * seconds, 1.5 * seconds));
        }
    }

    /// Whatever he stands on takes him along.
    fn ride(&mut self, solids: &Solids) {
        (self.rides, self.rode) = (false, None);
        let Some(piece) = self.on else { return };
        let now = solids.place(piece);
        if let Some(was) = self.under.filter(|was| *was != now) {
            self.rides = true;
            let change = now * was.inverse();
            self.feet = change.transform_point3(self.feet);
            let turn = course(change.transform_vector3(Vec3::Y));
            (self.yaw, self.body) = (around(self.yaw + turn), around(self.body + turn));
            self.rode = Some(change);
            self.takes(change);
        }
        self.under = Some(now);
    }

    fn takes(&mut self, change: glam::Affine3A) {
        self.took = Some(self.took.map_or(change, |before| change * before));
    }

    /// Where he is for the body below this view, whose turn is that of a camera. Ask it once for every picture.
    pub fn goes(&mut self, eye: &Camera) -> Goes {
        // A body at rest faces the other way than a view does.
        let round = std::f32::consts::PI;
        let leap = &self.leap;
        let hauls = leap.climbs.map(|it| Haul {
            edge: it.edge.at,
            faces: around(course(it.edge.way.extend(0.0)) + round),
            high: it.edge.high,
            from: it.from,
            comes: it.carries(),
            to: it.edge.to,
            share: it.since / it.long,
        });
        let lands = leap.lands.map(|it| it.0);
        let air = Air { winds: leap.winds.is_some(), flies: leap.flies, jumped: leap.jumped, high: self.feet.z, up: self.speed.z, lands, hit: leap.hit, hauls };
        Goes {
            feet: self.feet,
            speed: self.speed.xy(),
            faces: around(self.yaw + round),
            eyes: eye.eye,
            looks: eye.turn * Quat::from_rotation_z(round),
            low: self.low,
            air,
            rode: self.took.take(),
        }
    }

    /// He counts his steps by the feet that one sees from now on, so that they sound when they land and his eyes nod with them.
    pub fn treads(&mut self, beat: Option<Beat>) {
        if let Some(begins) = beat.filter(|it| it.begins) {
            self.paces = self.paces.floor() + f64::from(begins.phase);
        }
        self.beat = beat;
    }

    /// Where this point is after what he stands on took it along in the last step.
    pub fn ridden(&self, at: Vec3) -> Vec3 {
        self.rode.map_or(at, |it| it.transform_point3(at))
    }

    /// Turns his body, at once when he stands and with more care the faster he goes. Gives how far it still has to go.
    fn turn_to(&mut self, goal: f32, seconds: f32) -> f32 {
        let hurry = (self.speed.xy().length() / self.gait.run_speed).min(1.0);
        let off = around(goal - self.body);
        let most = (TURNS[0] + (TURNS[1] - TURNS[0]) * hurry).min(HOLDS / self.speed.xy().length().max(0.1)) * if self.low { LOW_TURNS } else { 1.0 } * seconds;
        // The last bit goes softly.
        self.body = around(self.body + (off * (14.0 * seconds).min(1.0)).clamp(-most, most));
        around(goal - self.body)
    }

    /// Seen from behind he goes where his body faces, and that turns to where the player wants to go. Whoever turns around brakes on the
    /// foot that is ahead, turns on it and sets off again.
    fn stride(&mut self, steer: &Steer, seconds: f32) {
        let way = steer.way.clamp_length_max(1.0);
        let much = way.length();
        if much < 1e-3 {
            return self.haste(steer, seconds);
        }
        let off = self.turn_to(around(self.yaw + course(way.extend(0.0))), seconds).abs();
        let hurry = (self.speed.xy().length() / self.gait.run_speed).min(1.0);
        let [none, all] = [0, 1].map(|it| OFF[0][it] + (OFF[1][it] - OFF[0][it]) * hurry);
        // Nobody runs up a stair as fast as along the street.
        let steep = ((self.climbs - LEVEL) / (STEEP - LEVEL)).clamp(0.0, 1.0) * f32::from(u8::from(steer.hurries));
        let share = ((none - off) / (none - all)).clamp(0.0, 1.0) * (1.0 - UPHILL * steep);
        let own = Vec2::from_angle(self.body - self.yaw).rotate(Vec2::Y) * much * share;
        self.haste(&Steer { way: own, ..*steer }, seconds);
    }

    /// How fast he gets faster. Through his own eyes, and when he steps up to what he reaches for, that is as it always was.
    fn gains(&self, steer: &Steer) -> f32 {
        if self.own_eyes || steer.faces.is_some() {
            HASTE
        } else if self.speed.xy().length() < SETS_OFF.0 {
            SETS_OFF.1
        } else if steer.hurries {
            DASHES
        } else {
            WALKS
        }
    }

    fn haste(&mut self, steer: &Steer, seconds: f32) {
        let most = if steer.hurries {
            self.gait.run_speed
        } else if self.low {
            self.gait.leap.crouches
        } else {
            self.gait.speed
        };
        let way = steer.way.clamp_length_max(1.0);
        let wish = (ahead(self.yaw) * way.y + ahead(self.yaw - std::f32::consts::FRAC_PI_2) * way.x).xy();
        let mut speed = self.speed.xy();
        let pace = speed.length();
        if wish.length() < 1e-3 || pace > most * 1.01 {
            // Slower, by what his soles and his legs do.
            let brakes = if self.own_eyes || steer.faces.is_some() { HALT * pace + HASTE } else { (HALT * pace + HASTE).min(BRAKES) };
            let slower = (pace - brakes * seconds).max(if wish.length() < 1e-3 { 0.0 } else { most });
            speed = speed.normalize_or_zero() * slower.min(pace);
        }
        if wish.length() >= 1e-3 {
            let much = wish.length();
            let toward = wish / much;
            speed -= (speed - toward * speed.length()) * (GRIP * seconds).min(1.0);
            speed = (speed + toward * self.gains(steer) * much * seconds).clamp_length_max((most * much).max(speed.length().min(pace)));
        }
        self.speed = speed.extend(self.speed.z);
    }

    /// Out of every wall, or nowhere when there is no room.
    fn free(&self, solids: &Solids, mut feet: Vec3) -> Option<Vec3> {
        for _ in 0..6 {
            match solids.push(feet, self.body(), &|_| false) {
                Some(way) => feet += (way * 1.001).extend(0.0),
                None => return Some(feet),
            }
        }
        None
    }

    /// The ground at a place, no more than a step up or down.
    fn ground(solids: &Solids, feet: Vec3) -> Option<heaven_scene::solid::Floor> {
        solids.floor(feet, STEP, STEP, STANDS)
    }

    /// On through the air, along walls and past people, and never over ground where he may not come down.
    fn fly(&mut self, solids: &Solids, others: &[Vec3], far: Vec2, seconds: f32) {
        let before = self.speed.z;
        self.speed.z -= self.gait.leap.falls * seconds;
        let mut up = (before + self.speed.z) / 2.0 * seconds;
        let mut to = self.feet;
        let touches = |to: Vec2| {
            others
                .iter()
                .any(|it| (it.z - self.feet.z).abs() < 1.5 && to.distance(it.xy()) < self.gait.room && to.distance(it.xy()) < self.feet.xy().distance(it.xy()))
        };
        for (turn, share) in AROUND {
            let part = far.rotate(Vec2::from_angle(turn)) * share;
            let Some(there) = self.free(solids, self.feet + part.extend(0.0)) else { continue };
            // Somebody who was put in the air falls wherever that is.
            if far == Vec2::ZERO || !touches(there.xy()) && self.leap.may_land(solids, there, self.gait.leap.runs_off, STANDS).is_some() {
                to = there;
                break;
            }
        }
        let took = to.xy() - self.feet.xy();
        if seconds > 0.0 && took.distance(far) > 0.1 * far.length() {
            self.speed = (took / seconds).clamp_length_max(self.speed.xy().length()).extend(self.speed.z);
        }
        if up > 0.0 {
            let free = leap::headroom(solids, to, self.gait.leap.head, up);
            if free < up {
                (up, self.speed.z) = (free, 0.0);
            }
        }
        match solids.floor(to, self.gait.leap.catches, (-up).max(0.0) + 0.02, STANDS) {
            Some(floor) if self.speed.z <= 0.0 && up <= 0.0 => {
                let hit = -self.speed.z;
                self.land(to, floor, solids);
                self.leap.touches(hit);
                if self.leap.rests > 0.0 {
                    self.speed *= 0.3;
                }
            }
            _ => self.feet = to + Vec3::Z * up,
        }
    }

    fn go(&mut self, solids: &Solids, others: &[Vec3], far: Vec2, seconds: f32, hurries: bool) {
        if self.on.is_none() {
            return self.fly(solids, others, far, seconds);
        }
        // He stops at an edge that is too deep, and goes along it when he does not walk straight at it. Off a lower one he drops.
        let deep = if hurries { self.gait.leap.runs_off } else { self.gait.leap.steps_off };
        for (turn, share) in AROUND {
            let part = far.rotate(Vec2::from_angle(turn)) * share;
            let Some(to) = self.free(solids, self.feet + part.extend(0.0)) else { continue };
            // What floats is no place to walk onto. One gets into it another way.
            let ground = Self::ground(solids, to);
            if ground.is_some_and(|it| self.leap.shuns.contains(&it.piece)) {
                continue;
            }
            if let Some(floor) = ground {
                // Nobody gets through a ceiling by climbing a step.
                let up = to.with_z(floor.high);
                if solids.push(up, self.body(), &|_| false).is_some_and(|way| way.length() > 0.02) && floor.high > self.feet.z + 0.02 {
                    continue;
                }
                let took = up.xy() - self.feet.xy();
                self.leap.strolls(self.feet, up);
                self.land(up, floor, solids);
                // A wall takes the part of his speed that went into it.
                if seconds > 0.0 && took.distance(far) > 0.1 * far.length() {
                    self.speed = (took / seconds).clamp_length_max(self.speed.xy().length()).extend(0.0);
                }
                return;
            }
            if turn == 0.0 && far != Vec2::ZERO && self.leap.may_land(solids, to, deep, STANDS).is_some() {
                (self.feet, self.on, self.under) = (to, None, None);
                return self.leap.drops();
            }
        }
        if Self::ground(solids, self.feet).is_some() {
            self.speed = Vec3::ZERO;
        } else {
            (self.on, self.under) = (None, None);
            self.leap.drops();
        }
    }

    fn land(&mut self, to: Vec3, floor: heaven_scene::solid::Floor, solids: &Solids) {
        self.feet = to.with_z(floor.high);
        self.speed.z = 0.0;
        if self.on != Some(floor.piece) {
            self.under = Some(solids.place(floor.piece));
        }
        self.on = Some(floor.piece);
    }

    /// Slides him out of somebody he stands in. Softly, and never faster than he walks.
    fn room(&mut self, solids: &Solids, others: &[Vec3], seconds: f32) {
        for other in others {
            if (other.z - self.feet.z).abs() > 1.5 {
                continue;
            }
            let away = (self.feet - *other).xy();
            let far = away.length();
            if far >= self.gait.room {
                continue;
            }
            let way = if far < 0.01 { -ahead(self.yaw).xy() } else { away / far };
            let step = way * (1.5 * seconds).min((self.gait.room - far) * (12.0 * seconds).min(1.0));
            if let Some((to, floor)) = self.free(solids, self.feet + step.extend(0.0)).and_then(|to| Some((to, Self::ground(solids, to)?))) {
                // Nobody is pushed over an edge.
                self.feet = to.with_z(floor.high);
            }
        }
    }

    /// Counts his steps by the ground he covers.
    fn march(&mut self, seconds: f32) -> bool {
        let pace = self.pace();
        if pace < STILL {
            // From a stand the first foot is already on its way.
            self.paces = (self.paces * 2.0).floor() / 2.0 + 0.3;
            return false;
        }
        let was = self.paces;
        self.paces += match self.beat {
            Some(beat) => {
                // Never back, or a step would sound twice.
                let late = (f64::from(beat.phase) - self.paces + 0.5).rem_euclid(1.0) - 0.5;
                f64::from(beat.rate * seconds) * (1.0 + (4.0 * late).clamp(-0.5, 0.5))
            }
            None => f64::from(pace * seconds / if self.low { LOW_PAIR } else { PAIRS[usize::from(pace > RUNS)] }),
        };
        (was * 2.0).floor() != (self.paces * 2.0).floor()
    }

    /// What he sees now. Call it once for every picture, `seconds` after the last one.
    pub fn view(&mut self, solids: &Solids, others: &[Vec3], seconds: f32) -> Camera {
        let soft = self.level(seconds);
        let made = if self.own_eyes { self.from_his_eyes(soft, seconds) } else { self.from_behind(solids, others, soft, seconds) };
        self.view = Some(made);
        made
    }

    /// What he sees from his own eyes, without the way they give in a step.
    pub fn camera(&self) -> Camera {
        let turn = Quat::from_rotation_z(self.yaw) * Quat::from_rotation_x(self.pitch);
        Camera { eye: self.eye(), turn, width: self.view.map_or(1.3, |it| it.width), lens: None }
    }

    /// The height below his eyes. In the air they go exactly as he does, and when he lands his knees take that speed out of them. Whoever
    /// films him from behind goes along with a jump only in part.
    fn level(&mut self, seconds: f32) -> f32 {
        if self.on.is_none() && self.leap.flies.is_some() {
            (self.eyes.at, self.eyes.speed) = (Some(self.feet.z), self.speed.z);
        }
        let own = self.eyes.go(self.feet.z, seconds);
        if self.own_eyes {
            self.films = Soft::default();
            return own;
        }
        let jumps = self.leap.jumped && self.feet.z > self.jumps_from;
        if self.on.is_some() {
            self.jumps_from = self.feet.z;
        }
        let goal = if jumps { self.jumps_from + HANGS * (self.feet.z - self.jumps_from) } else { self.feet.z };
        self.films.calm(goal, seconds)
    }

    /// The last view, or straight out of his eyes when there was none yet.
    pub fn seen(&self) -> Camera {
        self.view.unwrap_or_else(|| camera(self.eye(), self.yaw, self.pitch, 0.0))
    }

    /// His neck and his legs take the jolt out of a stair, and nod a little with every step.
    #[allow(clippy::wrong_self_convention)]
    fn from_his_eyes(&mut self, soft: f32, seconds: f32) -> Camera {
        (self.boom, self.too_near) = (None, false);
        let pi = std::f32::consts::PI;
        // It grows with his pace, and dies out within the last step.
        self.swing = near(self.swing, (self.pace() / self.gait.speed).min(1.9), seconds, 6.0);
        let phase = (self.paces - 0.05).rem_euclid(1.0) as f32;
        // Lowest just after a foot lands, highest over the leg that stands, and always a little over to that leg.
        let up = -NODS * (4.0 * pi * phase).cos() * self.swing;
        let aside = -SWAYS * (2.0 * pi * phase).sin() * self.swing.min(1.2);
        self.breath += f64::from(seconds);
        let breath = self.breath as f32;
        let (calm, rove) = ((breath * 1.7).sin(), (breath * 0.61).sin() + 0.6 * (breath * 1.13 + 2.0).sin());
        if seconds > 0.0 {
            let turning = around(self.yaw - self.looked) / seconds;
            self.looked = self.yaw;
            self.leans = near(self.leans, (turning.to_degrees() * 0.006).clamp(-0.9, 0.9), seconds, 7.0);
        }
        // Standing, his weight goes slowly from one leg to the other. Nobody stands like a tripod.
        let target = if self.pace() > 0.35 { 0.0 } else { self.goal_drop };
        self.drop = near(self.drop, target, seconds, self.drop_rate);
        let still = 1.0 - self.swing.min(1.0);
        let right = ahead(self.yaw - pi / 2.0);
        let eye = self.eye() + Vec3::Z * (soft - self.feet.z + up + 0.003 * calm) + right * (aside + still * 0.007 * rove);
        // His eyes hold on to what is ahead of him, so most of the nod is taken out of the picture again.
        let pitch = self.pitch - (up / 3.5).atan() * 0.8 + ((0.05 + 0.14 * still) * calm).to_radians();
        let yaw = self.yaw + (aside / 3.5).atan() * 0.8 - ((0.04 + 0.2 * still) * rove).to_radians();
        // He keeps his head nearly upright when what he sits in leans.
        let rolls = self.seat.map_or(0.0, |it| 0.45 * it.rolls * (self.yaw - self.body).cos());
        camera(eye, yaw, pitch, (-self.leans + 16.0 * aside).to_radians() - rolls)
    }

    /// Somebody who films him from behind comes after him, and does not hang on a pole.
    #[allow(clippy::wrong_self_convention)]
    fn from_behind(&mut self, solids: &Solids, others: &[Vec3], soft: f32, seconds: f32) -> Camera {
        (self.swing, self.leans, self.looked) = (0.0, 0.0, self.yaw);
        let hurry = ((self.speed.xy().length() - self.gait.speed) / (self.gait.run_speed - self.gait.speed)).clamp(0.0, 1.0);
        let boom = self.boom();
        let sinks = if self.seat.is_some() { 0.0 } else { 0.75 * (self.tall() - EYES) };
        let goal = self.feet.with_z(soft + boom.z + sinks - self.drop);
        let first = self.boom.is_none();
        let (at, yaw, pitch) = match self.boom {
            None => (goal, self.yaw, self.pitch),
            Some((at, yaw, pitch)) => {
                let come = at + (goal - at) * (1.0 - (-7.0 * seconds).exp());
                // The mouse is the camera, so that has to follow it at once.
                let turn = 1.0 - (-34.0 * seconds).exp();
                // When he comes towards it, it makes way sooner, or his feet leave the picture.
                let (late, back) = ((come - goal).clamp_length_max(0.55), ahead(self.yaw));
                let late = late - back * (late.dot(back) - GIVES_WAY).max(0.0);
                (goal + late, yaw + around(self.yaw - yaw) * turn, pitch + (self.pitch - pitch) * turn)
            }
        };
        self.boom = Some((at, yaw, pitch));
        let made = camera(at, yaw, pitch, 0.0);
        // Its way begins inside him, where nothing else can be, and not where it hangs behind.
        let from = goal;
        let back = |turn: f32| Quat::from_rotation_z(turn) * (made.turn * (Vec3::Y * (boom.y - DRAWS * hurry)));
        // What he sits in never stands in its way.
        let own = self.seat.and_then(|it| it.piece);
        // How much of a way is free.
        let open = |from: Vec3, hangs: Vec3| {
            let far = hangs.length();
            if far < 1e-3 {
                return 1.0;
            }
            let way = hangs / far;
            let (across, over) = (way.cross(Vec3::Z).normalize_or(Vec3::X), way.cross(way.cross(Vec3::Z)).normalize_or(Vec3::Z));
            [Vec3::ZERO, across, -across, over, -over]
                .iter()
                .filter_map(|it| solids.ray(from, from + way * (far + PROBE) + *it * PROBE, &|it| Some(it) == own))
                .map(|it| ((it.share * (far + PROBE) - PROBE) / far).max(0.0))
                .fold(1.0, f32::min)
        };
        // First aside, over his shoulder, and from there back. With a wall right behind him it looks past him, and not at his neck.
        let beside_him = |shoulder: f32| {
            let way = at - from + made.turn * (Vec3::X * boom.x * shoulder);
            from + way * open(from, way)
        };
        // Whoever looks up has it behind him near the ground, and never in it.
        let behind = |start: Vec3, turn: f32| {
            let way = back(turn);
            way.with_z(way.z.max(self.feet.z + LOWEST - start.z))
        };
        let side = if self.left_shoulder { -1.0 } else { 1.0 };
        let [own, others_side] = [side, -side].map(|it| {
            let start = beside_him(it);
            open(start, behind(start, 0.0))
        });
        self.other = if self.other { own < others_side - 0.05 && own < 0.95 } else { own < others_side - NARROW };
        let side = if self.other { -side } else { side };
        self.shoulder = if first { side } else { near(self.shoulder, side, seconds, CHANGES) };
        let start = beside_him(self.shoulder);
        let whole = behind(start, 0.0);
        let wall = open(start, whole);
        // A wall that is about to come in between brings it nearer before that, so it never has to jump.
        let soon = WHISKERS.iter().map(|(turn, much)| 1.0 - (1.0 - open(start, behind(start, *turn))) * much).fold(wall, f32::min);
        let far = whole.length();
        let people = others.iter().map(|it| beside(start, whole, *it)).fold(1.0, f32::min).max((NEAREST / far).min(1.0));
        let goal = soon.min(people);
        self.out = if first { goal } else { self.out + (goal - self.out) * (1.0 - (-seconds * if goal < self.out { COMES } else { LEAVES }).exp()) };
        // Softly, but never into anything.
        self.out = self.out.min(wall);
        let eye = start + whole * self.out;
        self.too_near = eye.distance(from) < INSIDE;
        Camera { eye, ..made }
    }

    /// How much of somebody who stands there is gone, from 0 to 1, because the camera behind him comes too near to her.
    pub fn looks_through(&self, her: Vec3) -> f32 {
        let Some(view) = self.view.filter(|_| !self.own_eyes) else { return 0.0 };
        let near = 1.0 - ((view.eye.xy().distance(her.xy()) - PERSON) / (FADES - PERSON)).clamp(0.0, 1.0);
        if (-0.2..PEOPLE).contains(&(view.eye.z - her.z)) { near } else { 0.0 }
    }
}

/// How much of the way `whole` from him to the camera is free of somebody who stands there. It gets less softly while she comes nearer
/// from aside.
fn beside(from: Vec3, whole: Vec3, her: Vec3) -> f32 {
    let room = PERSON + SOON;
    let (flat, off) = (whole.xy(), (her - from).xy());
    let far = flat.length();
    // Whoever he touches himself, or who is behind the camera, is not in between.
    let along = if far > 0.05 { off.dot(flat) / far } else { return 1.0 };
    let aside = off.perp_dot(flat).abs() / far;
    if aside >= room || along < PERSON * 0.6 || along - far > room {
        return 1.0;
    }
    let reach = (room * room - aside * aside).sqrt();
    let share = ((along - reach) / far).clamp(0.0, 1.0);
    let high = from.z + whole.z * share - her.z;
    if (-0.2..PEOPLE).contains(&high) { share } else { 1.0 }
}

fn camera(eye: Vec3, yaw: f32, pitch: f32, roll: f32) -> Camera {
    Camera { eye, turn: Quat::from_euler(EulerRot::ZXY, yaw, pitch, roll), width: WIDE, lens: None }
}

/// The nearest spot where somebody does not stand in a chair or a wall.
pub fn free(solids: &Solids, feet: Vec3) -> Vec3 {
    // Rough stone comes up beside the point under his middle, so he goes as high as his whole body needs.
    let fits = |at: Vec3| solids.floor(at, 0.4, 0.6, STANDS).map(|floor| at.with_z(floor.high)).filter(|at| solids.push(*at, &BODY, &|_| false).is_none());
    if let Some(here) = fits(feet) {
        return here;
    }
    for ring in 1..=15 {
        for turn in 0..16 {
            let at = feet + (Vec2::from_angle(std::f32::consts::TAU * turn as f32 / 16.0) * 0.08 * ring as f32).extend(0.0);
            // On the same floor, and not through a wall.
            let eyes = Vec3::Z * 1.5;
            if let Some(there) = fits(at).filter(|it| (it.z - feet.z).abs() < 0.3 && solids.clear(feet + eyes, *it + eyes, &|_| false)) {
                return there;
            }
        }
    }
    feet
}

/// Whether somebody can walk from one spot on the floor to the other in a straight line: about as high, and nothing in between.
pub fn open(solids: &Solids, from: Vec3, to: Vec3) -> bool {
    let knee = Vec3::Z * 0.45;
    let aside = (to - from).cross(Vec3::Z).normalize_or(Vec3::X) * 0.28;
    (from.z - to.z).abs() <= 0.3
        && [Vec3::ZERO, aside, -aside].iter().all(|it| solids.clear(from + knee + *it, to + knee + *it, &|_| false))
        // And a floor all the way.
        && [0.25, 0.5, 0.75].iter().all(|share| solids.floor(from.lerp(to, *share), 0.45, 0.45, 0.0).is_some())
}

/// The height of the floor under this point, or the height that was given when there is none.
pub fn floor(solids: &Solids, at: Vec3, up: f32, down: f32) -> f32 {
    solids.floor(at, up, down, 0.0).map_or(at.z, |it| it.high)
}

/// Metres between two stones that still count as one ground.
const SEAM: f32 = 0.012;

/// The height of the ground at a point beside somebody, followed step by step from where he stands. So a stair goes up, a table
/// beside him is no floor. Infinitely high behind a wall and infinitely low where there is nothing, because nobody puts a foot there.
pub fn ground(solids: &Solids, feet: Vec3, to: Vec2) -> f32 {
    let far = to - feet.xy();
    let parts = (far.length() / 0.2).ceil().max(1.0);
    let mut here = feet;
    let mut stands = true;
    for part in 1..=parts as usize {
        let next = feet.xy() + far * part as f32 / parts;
        // Higher than a step, so the riser of a stair is no wall.
        let knee = Vec3::Z * (STEP + 0.04);
        // Closer than this his own body keeps every wall away.
        if part as f32 * far.length() > parts * BODY[0].2 && !solids.clear(here + knee, next.extend(here.z) + knee, &|_| false) {
            return f32::INFINITY;
        }
        let at = next.extend(here.z);
        let floor = solids.floor(at, 0.3, 0.45, 0.0).or_else(|| solids.floor(at, 0.3, 0.45, SEAM));
        // A gap that he steps over is no end of the way.
        stands = floor.is_some();
        here = at.with_z(floor.map_or(here.z, |it| it.high));
    }
    if stands { here.z } else { f32::NEG_INFINITY }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Affine3A;
    use heaven_anim::{LEFT, Posed, RIGHT, mannequin, own::Own, walk::Moves};
    use heaven_scene::solid::Shape;

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// A floor, eight treads ahead of him from a metre and a half on, the landing behind them and a plate that moves.
    fn place() -> (Solids, usize) {
        let mut boxes = vec![(vec3(0.0, 0.0, -0.1), vec3(20.0, 20.0, 0.2))];
        boxes.extend((1..=8).map(|it| (vec3(0.0, 1.35 + 0.3 * it as f32, 0.085 * it as f32), vec3(2.0, 0.3, 0.17 * it as f32))));
        boxes.push((vec3(0.0, 5.9, 0.68), vec3(2.0, 4.0, 1.36)));
        boxes.push((vec3(-5.0, 0.0, 0.05), vec3(2.0, 2.0, 0.1)));
        let sizes: Vec<Vec3> = boxes.iter().map(|it| it.1).collect();
        let mut solids = Solids::new(Arc::new(move |name: &str| Some(Shape::block(Vec3::ZERO, sizes[name.parse::<usize>().ok()?]))));
        let last = boxes.len() - 1;
        let mut plate = 0;
        for (index, (at, size)) in boxes.into_iter().enumerate() {
            plate = solids.stand(&index.to_string(), Affine3A::from_translation(at), (-size / 2.0, size / 2.0), index == last);
        }
        solids.ready();
        solids.fetch(Vec3::ZERO, 30.0);
        (solids, plate)
    }

    fn walker(at: Vec3) -> Walker {
        #[derive(serde::Deserialize)]
        struct File {
            body: leap::Numbers,
        }
        let leap = serde_json::from_str::<File>(include_str!("../tests/leaps.json")).unwrap().body;
        let mut made = Walker::new(Gait { name: "One".into(), speed: 1.4, run_speed: 3.2, own_eyes: true, room: 0.48, leap }, Lies::new(at, 0.0));
        made.on = Some(0);
        made
    }

    struct Seen {
        eye: Camera,
        feet: Vec3,
        steps: bool,
        posed: Option<Posed>,
        stands: [bool; 2],
    }

    /// One picture as a game makes it.
    fn picture(walker: &mut Walker, own: Option<&mut Own>, solids: &Solids, way: Vec2) -> Seen {
        let steps = walker.step(solids, &[], &Steer { way, ..Steer::default() }, DT);
        let eye = walker.view(solids, &[], DT);
        let (mut posed, mut stands) = (None, [false; 2]);
        if let Some(own) = own {
            let to = walker.goes(&eye);
            own.step(&to, &|at| ground(solids, walker.feet, at), 0.0, Some(DT));
            walker.treads(own.beat());
            (posed, stands) = (own.pose().map(|it| own.human().place(it)), own.stands());
        }
        Seen { eye, feet: walker.feet, steps, posed, stands }
    }

    fn body() -> Own {
        Own::new(Arc::new(Moves::plain(mannequin::human())))
    }

    #[test]
    fn a_deep_look_leans_over_the_feet_without_moving_them() {
        let (solids, _) = place();
        let (mut walker, mut own) = (walker(Vec3::ZERO), body());
        walker.leans_over = true;
        let human = mannequin::human();
        let mut frame = picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO);
        let soles = [LEFT, RIGHT].map(|side| human.sole(frame.posed.as_ref().unwrap(), side));
        for pitch in [-0.8, -PITCH, 0.0] {
            walker.pitch = pitch;
            for _ in 0..60 {
                let was = frame.eye.eye;
                frame = picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO);
                assert!(frame.eye.eye.distance(was) < 0.02);
                assert!(frame.eye.eye.distance(walker.camera().eye) < 0.015);
                let posed = frame.posed.as_ref().unwrap();
                for side in [LEFT, RIGHT] {
                    for (at, start) in human.sole(posed, side).into_iter().zip(soles[side]) {
                        assert!(at.distance(start) < 0.005, "foot {side} went from {start} to {at}");
                    }
                }
            }
            let forward = (frame.eye.eye - frame.feet).dot(ahead(walker.yaw));
            if pitch == -PITCH {
                assert!((0.14..BODY[2].2 - 0.02).contains(&forward));
                let posed = frame.posed.as_ref().unwrap();
                let trunk = posed.bone(human.chest()).at - human.hips(posed);
                assert!(trunk.dot(ahead(walker.yaw)) > 0.06, "upright torso {trunk}");
            } else {
                assert!(forward.abs() < 0.001);
            }
        }
    }

    #[test]
    fn a_fixed_grip_does_not_follow_the_eyes_even_when_it_begins_mid_bow() {
        let (solids, _) = place();
        let (mut player, mut upright) = (walker(Vec3::ZERO), walker(Vec3::ZERO));
        player.pitch = -PITCH;
        for frame in 0..180 {
            player.leans_over = frame < 60;
            if frame == 120 {
                player.pitch = 0.0;
            }
            let view = picture(&mut player, None, &solids, Vec2::ZERO);
            let still = picture(&mut upright, None, &solids, Vec2::ZERO);
            assert_eq!(view.feet, still.feet);
            assert!(player.carry_eye(&view.eye, true).distance(still.eye.eye) < 1e-5);
            assert_eq!(player.carry_eye(&view.eye, false), view.eye.eye);
            if frame == 60 {
                assert!(view.eye.eye.distance(still.eye.eye) > 0.14);
            } else if frame >= 119 {
                assert!(view.eye.eye.distance(still.eye.eye) < 1e-4);
            }
        }
    }

    #[test]
    fn a_turn_during_a_bow_and_the_return_to_walking_are_continuous() {
        let (solids, _) = place();
        let mut walker = walker(Vec3::ZERO);
        walker.pitch = -PITCH;
        walker.leans_over = true;
        let mut eye = walker.eye();
        for frame in 0..150 {
            if frame == 50 {
                walker.yaw += std::f32::consts::PI;
            }
            if frame == 100 {
                walker.hold_eye(Some(0.6), 0.5);
            }
            walker.step(&solids, &[], &Steer::default(), DT);
            let now = walker.eye();
            assert!(eye.distance(now) < 0.02);
            eye = now;
        }
        assert!(eye.xy().distance(walker.feet.xy()) < 0.001);
    }

    #[test]
    fn a_body_goes_up_a_real_stair_with_him_and_leaves_his_view_alone() {
        let (solids, _) = place();
        let human = mannequin::human();
        let walk = |mut own: Option<Own>| {
            let mut walker = walker(Vec3::ZERO);
            walker.pitch = -0.9;
            let way = |index: usize| if (30..330).contains(&index) { Vec2::Y } else { Vec2::ZERO };
            (0..400).map(|index| picture(&mut walker, own.as_mut(), &solids, way(index))).collect::<Vec<_>>()
        };
        let (with, without) = (walk(Some(body())), walk(None));
        assert!(with.last().unwrap().feet.z > 1.3, "he is up: {}", with.last().unwrap().feet);
        for (index, (a, b)) in with.iter().zip(&without).enumerate() {
            assert_eq!(a.feet, b.feet, "{index}: a body never moves him");
            // He nods with other steps, and by no more than a nod.
            assert!(a.eye.eye.distance(b.eye.eye) < 2.5 * (NODS + SWAYS), "{index}: {} and {}", a.eye.eye, b.eye.eye);
            assert!(a.eye.turn.angle_between(b.eye.turn) < 0.02, "{index}");
        }
        let (mut landed, mut heard, mut treads) = (0, 0, std::collections::BTreeSet::new());
        for (index, pair) in with.windows(2).enumerate() {
            heard += usize::from(pair[1].steps);
            let [was, now] = [&pair[0], &pair[1]].map(|it| it.posed.as_ref().unwrap());
            for side in [LEFT, RIGHT] {
                if !pair[1].stands[side] {
                    continue;
                }
                let sole = human.sole(now, side)[1];
                let high = ground(&solids, pair[1].feet, sole.xy());
                assert!(sole.z > high - 0.01, "{index}: foot {side} is at {} in a tread of {high}", sole.z);
                if pair[0].stands[side] {
                    let ball = |it: &Posed| it.bone(human.ball[side]).at;
                    let slid =
                        human.sole(was, side).iter().zip(human.sole(now, side)).map(|(a, b)| a.distance(b)).fold(ball(was).distance(ball(now)), f32::min);
                    assert!(slid < 0.012, "{index}: foot {side} slides {slid} m");
                } else {
                    landed += 1;
                    treads.insert((sole.z / 0.17).round() as i32);
                }
            }
        }
        assert!(treads.len() >= 7, "his feet were on {treads:?}");
        assert!(landed >= 8 && heard.abs_diff(landed) <= 3, "{heard} steps sound and {landed} feet land");
    }

    #[test]
    fn he_jumps_and_his_feet_leave_the_ground_with_him() {
        let (solids, _) = place();
        let human = mannequin::human();
        let (mut walker, mut own) = (walker(vec3(0.0, -5.0, 0.0)), body());
        (0..20).for_each(|_| drop(picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO)));
        walker.jump();
        let all: Vec<_> = (0..90).map(|_| picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO)).collect();
        let top = all.iter().max_by(|a, b| a.feet.z.total_cmp(&b.feet.z)).unwrap();
        let sole = |it: &Seen| human.sole(it.posed.as_ref().unwrap(), LEFT)[1].z;
        assert!(top.feet.z > 0.4 && sole(top) > top.feet.z - 0.05, "{} over {}", sole(top), top.feet.z);
        assert!(all.last().unwrap().stands == [true; 2] && sole(all.last().unwrap()).abs() < 0.01);
    }

    #[test]
    fn a_plate_that_moves_takes_his_feet_along() {
        let (mut solids, plate) = place();
        let human = mannequin::human();
        let (mut walker, mut own) = (walker(vec3(-5.0, 0.0, 0.1)), body());
        (0..60).for_each(|_| drop(picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO)));
        let first = picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO);
        let home = solids.place(plate);
        for index in 1..=60 {
            let by = Affine3A::from_translation(vec3(0.0, -0.02, 0.005) * index as f32);
            solids.shift(plate, by * home);
            let now = picture(&mut walker, Some(&mut own), &solids, Vec2::ZERO);
            for side in [LEFT, RIGHT] {
                let [was, is] = [&first, &now].map(|it| human.sole(it.posed.as_ref().unwrap(), side)[1]);
                assert!(by.transform_point3(was).distance(is) < 0.012, "{index}: foot {side} is at {is} and not at {}", by.transform_point3(was));
            }
        }
    }

    #[test]
    fn nobody_has_a_body_whose_game_does_not_ask_for_one() {
        let read = |text: &str| serde_json::from_str::<About>(text).unwrap().walk;
        assert!(!read(r#"{"player": "One", "first": "First"}"#).body);
        assert!(!read(r#"{"player": "One", "first": "First", "walk": {"speed": 1.2}}"#).body);
        assert!(read(r#"{"player": "One", "first": "First", "walk": {"body": true}}"#).body);
        let mut walker = walker(Vec3::ZERO);
        walker.treads(None);
        assert!(walker.beat.is_none());
    }
}
