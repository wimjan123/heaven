//! The body of somebody through whose eyes one looks while he walks. The game has him, and so does the picture: his eyes stay where the
//! camera is, and his body comes along below them. [`Walker`] plans his steps, so a foot that stands stays where it is.
//!
//! No number of this ever goes back into the camera.

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec2, Vec3};

use crate::{
    Place, Pose, Posed,
    human::{AHEAD, Human, LEFT, RIGHT, heading},
    mount::EYES,
    walk::{Air, Melt, Moves, Now, Spring, Walker, around, smooth},
};

/// Radians that a neck goes down and up. The rest of a look his eyes do.
const NODS: [f32; 2] = [0.95, 0.6];
/// And to a side, against his chest.
const TURNS: f32 = 1.25;
/// A head that nods goes ahead of his trunk, so that one makes room below the camera: his hips when he stands, and only his back from so many
/// metres a second on, because in a full stride his legs reach no further.
const STRIDES: f32 = 1.0;
/// Radians that his chest stays behind his look at most.
const LAGS: f32 = 1.2;
/// Radians that his trunk leans ahead when his eyes are this many metres lower than he stands.
const FOLDS: (f32, f32) = (0.62, 0.6);
/// How fast that goes from the one to the other, a second.
const CHANGES: f32 = 11.0;
/// How fast his hips come up again after a leg was too short, a second, and how far they go down for one at most, in metres.
const RISES: f32 = 14.0;
const DIPS: f32 = 0.35;
/// How fast they go down for that, in metres a second. A leg that is torn away sooner lets its foot hang for a moment.
const FALLS: f32 = 1.2;
/// From this many metres over the ground on a foot counts for that, more and more until it is down.
const SOON: f32 = 0.05;
/// With his eyes lower than this part of how high they are when he stands, he lies or sits, and nothing here knows how.
const LOWEST: f32 = 0.5;
/// Seconds in which his legs come off the ground, and in which they find it again.
const HANGS: f32 = 0.22;
const LANDS: f32 = 0.25;
/// Metres that his feet are drawn up in the air, and radians that they point down.
const TUCKS: f32 = 0.11;
const POINTS: f32 = 0.45;
/// Further than this from where he was seen last, in metres, nobody saw how he got there.
const NEAR: f32 = 0.6;

/// Where a game has him in one picture.
#[derive(Clone, Copy, Debug)]
pub struct Goes {
    /// What he stands on, below his eyes. In the air it is where his soles would be.
    pub feet: Vec3,
    /// Over the ground, in metres a second.
    pub speed: Vec2,
    /// Which way he looks, in radians to the left of [`AHEAD`].
    pub faces: f32,
    /// Where the camera is, and how his head is turned for it, against a body at rest that faces [`AHEAD`].
    pub eyes: Vec3,
    pub looks: Quat,
    /// He crouches.
    pub low: bool,
    /// What he does off the ground.
    pub air: Air,
    /// How what he stands on took him along since the last picture.
    pub rode: Option<Affine3A>,
}

impl Goes {
    /// Forward travel of the eyes for a full bend in metres, within the
    /// clearance of the head even at the widest sway of a step.
    pub const LEAN: f32 = 0.165;
    /// Radians the chest tips forward when the eyes are this far ahead.
    pub const BEND: f32 = 0.46;

    /// A sideways sway or a closer look at an object at eye height is not a bow.
    fn bow(&self) -> f32 {
        let reach = (self.eyes - self.feet).dot(Quat::from_rotation_z(self.faces) * AHEAD);
        let down = -(self.looks * AHEAD).z;
        (reach / Self::LEAN).clamp(0.0, 1.0) * smooth((down - 0.65) / 0.25)
    }
}

/// The steps of somebody who walks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// The part of a pair of steps that is on. The left foot lands at 0 and the right one at a half.
    pub phase: f32,
    /// Pairs a second.
    pub rate: f32,
    /// He has only just set off.
    pub begins: bool,
}

/// Who had his body in a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Has {
    /// He walks himself.
    Feet,
    /// He walks himself, and the staging has his hands.
    Hands,
    /// The staging has all of him.
    Staging,
    /// Something carries him.
    Ride,
}

/// His legs in the air, for somebody without recordings of that.
#[derive(Clone, Copy, Debug)]
struct Hangs {
    /// His ankles when he left the ground, on the axes of his root.
    ankles: [Place; 2],
    /// How far his hips had turned against where he looked.
    off: f32,
    age: f32,
}

pub struct Own {
    moves: Arc<Moves>,
    walker: Walker,
    melt: Melt,
    /// How far his eyes are ahead of his hips when he stands and looks ahead, how high they are over his hips, and over his soles.
    ahead: f32,
    over: f32,
    tall: f32,
    /// He walks by himself, so his feet are where the last picture had them.
    walks: bool,
    beat: Option<Beat>,
    hangs: Option<Hangs>,
    sinks: Spring<f32>,
    /// How much of a nod his back makes room for, and not his hips.
    bows: Spring<f32>,
    /// How far his back has followed a downward look.
    bend: f32,
    pose: Pose,
    posed: Posed,
    /// Who had him in the last picture, and how he was seen in it.
    had: Option<Has>,
    shown: Option<Pose>,
}

/// The same body with its root on the ground below its hips, as whoever walks has it. A staging may have its root anywhere.
fn rooted(human: &Human, pose: &Pose) -> Pose {
    let posed = human.place(pose);
    let (hips, own) = (posed.bone(human.pelvis), posed.bone(human.root).at.z);
    let faces = heading(human.turned(&posed, human.pelvis) * AHEAD);
    let mut out = pose.clone();
    let root = Place {
        at: human.hips(&posed).with_z(own),
        turn: Quat::from_rotation_z(faces) * human.still.bone(human.root).turn,
        ..pose.bones()[usize::from(human.root)]
    };
    *out.bone(human.root) = root;
    *out.bone(human.pelvis) = hips.against(&root);
    out
}

/// How a head is turned that looks this way, as far as a neck goes. `level` keeps it from nodding.
fn head(looks: Quat, chest: f32, level: bool) -> Quat {
    let ahead = looks * AHEAD;
    // Straight up or down there is no way over the ground, and then the top of his head says it.
    let flat = if ahead.truncate().length() > 0.05 { ahead } else { looks * Vec3::Z * -ahead.z.signum() };
    let aside = around(heading(flat.with_z(0.0)) - chest).clamp(-TURNS, TURNS);
    let up = if level { 0.0 } else { ahead.z.clamp(-1.0, 1.0).asin().clamp(-NODS[0], NODS[1]) };
    Quat::from_rotation_z(chest + aside) * Quat::from_rotation_x(-up)
}

/// Turns the neck from the chest to that. Gives where it brings his eyes.
fn nods(human: &Human, pose: &mut Pose, posed: &mut Posed, head: Quat) -> Vec3 {
    let chest = human.turned(posed, human.chest());
    for (index, bone) in human.neck.iter().enumerate() {
        let turn = chest.slerp(head, (index + 1) as f32 / human.neck.len() as f32);
        human.stand(pose, posed, *bone, turn * human.still.bone(*bone).turn);
        pose.place(&human.skeleton, posed);
    }
    posed.bone(human.head()).at + head * EYES
}

impl Own {
    pub fn new(moves: Arc<Moves>) -> Self {
        let human = &moves.human;
        let (hips, eyes) = (human.hips(&human.still), human.still.bone(human.head()).at + EYES);
        let mut walker = Walker::new(moves.clone());
        walker.brisk = true;
        Self {
            ahead: hips.y - eyes.y,
            over: eyes.z - hips.z,
            tall: eyes.z,
            pose: human.skeleton.rest(),
            posed: human.still.clone(),
            walker,
            melt: Melt::default(),
            walks: false,
            beat: None,
            hangs: None,
            sinks: Spring::default(),
            bows: Spring::default(),
            bend: 0.0,
            had: None,
            shown: None,
            moves,
        }
    }

    pub fn human(&self) -> &Human {
        &self.moves.human
    }

    /// How he walks in this moment, before his hands do anything. None while something else has him.
    pub fn pose(&self) -> Option<&Pose> {
        self.walks.then_some(&self.pose)
    }

    /// How his steps go, while he walks. A game that counts them goes by this, so that one hears a foot when it lands.
    pub fn beat(&self) -> Option<Beat> {
        self.beat
    }

    /// Who had him in the last picture that somebody saw.
    pub fn had(&self) -> Option<Has> {
        self.had
    }

    /// Whether each foot stands.
    pub fn stands(&self) -> [bool; 2] {
        if self.hangs.is_some() { [false; 2] } else { self.walker.stands() }
    }

    /// Where the heel and ball of this foot are after the legs have reached the ground.
    pub fn sole(&self, side: usize) -> [Vec3; 2] {
        self.human().sole(&self.posed, side)
    }

    /// Nobody sees how he got from the last picture to the next one.
    pub fn cut(&mut self) {
        (self.walks, self.had, self.shown, self.hangs) = (false, None, None, None);
        self.melt = Melt::default();
    }

    /// Something else has him now, and he goes on from there.
    pub fn rests(&mut self) {
        (self.walks, self.hangs, self.beat) = (false, None, None);
    }

    /// Whether his body is one that somebody on his feet has.
    fn is_up(&self, to: &Goes, lift: f32) -> bool {
        to.eyes.is_finite() && to.feet.is_finite() && to.eyes.z - to.feet.z > LOWEST * (self.tall + lift)
    }

    /// One picture on. `ground` gives the height of what he stands on, and `lift` is how many metres his shoes hold his soles off that.
    /// `seconds` is none after a cut.
    pub fn step(&mut self, to: &Goes, ground: &dyn Fn(Vec2) -> f32, lift: f32, seconds: Option<f32>) {
        if seconds.is_none() {
            self.cut();
        }
        if !self.is_up(to, lift) {
            return self.rests();
        }
        let dt = seconds.filter(|it| it.is_finite()).unwrap_or(0.0).max(0.0);
        let moves = self.moves.clone();
        let human = &moves.human;
        if self.walks {
            // Before that it took somebody else along, who has him where he is by now.
            to.rode.iter().for_each(|by| self.carry(by));
            self.whirls(to);
        }
        // His neck goes ahead of his hips, so those stay a little behind the camera.
        let at = to.feet.truncate() - (Quat::from_rotation_z(to.faces) * AHEAD).truncate() * self.ahead;
        let now = Now { at, speed: to.speed, faces: to.faces, looks: None };
        let ground = |at: Vec2| ground(at) + lift;
        self.walker.crouches = to.low;
        self.walker.air = Air { high: to.air.high + lift, ..to.air };
        if let Some(haul) = &mut self.walker.air.hauls {
            haul.edge.z += lift;
            haul.from.z += lift;
            haul.to.z += lift;
        }
        if !self.walks {
            let near = self.shown.as_ref().filter(|it| it.bones()[usize::from(human.root)].at.truncate().distance(at) < NEAR);
            match near {
                Some(pose) => self.walker.take_over(pose, &now, &ground),
                None => self.walker.stand(&now, &ground),
            }
            (self.walks, self.sinks, self.bows) = (true, Spring::default(), Spring::default());
            self.bend = to.bow();
        }
        let was = self.walker.phase();
        let hangs = moves.leaps.is_none() && (to.air.flies.is_some() || to.air.hauls.is_some());
        let soles = if hangs {
            self.hangs_on(to, at, lift, dt)
        } else {
            if self.hangs.take().is_some() {
                self.walker.take_over(&self.pose, &now, &ground);
                self.melt.begin(LANDS);
            }
            let mut pose = std::mem::take(&mut self.pose);
            self.walker.step(&now, &ground, dt, &mut pose);
            self.pose = pose;
            let posed = self.walker.posed();
            let mut soles = self.walker.ankles();
            // A foot in the air points no further than an ankle goes.
            let flies = |side: &usize| !self.walker.stands()[*side];
            [LEFT, RIGHT].into_iter().filter(flies).for_each(|side| soles[side].turn = posed.bone(human.leg[side].end).turn);
            soles
        };
        let round = |phase: f32| was.map_or(0.0, |was| (phase - was).rem_euclid(1.0) / dt.max(1e-4));
        self.beat = self.walker.phase().filter(|_| !hangs).map(|phase| Beat { phase, rate: round(phase), begins: was.is_none() });
        self.fit(to, soles, &ground, dt);
    }

    fn carry(&mut self, by: &Affine3A) {
        let human = &self.moves.human;
        self.walker.carry(by);
        self.melt.carry(human.root, by);
        let (_, turn, _) = by.to_scale_rotation_translation();
        for pose in std::iter::once(&mut self.pose).chain(&mut self.shown) {
            let root = pose.bone(human.root);
            (root.at, root.turn) = (by.transform_point3(root.at), (turn * root.turn).normalize());
        }
    }

    /// Nobody turns as fast as a mouse. What his back cannot take takes him along with his feet.
    fn whirls(&mut self, to: &Goes) {
        let human = &self.moves.human;
        let lags = around(to.faces - heading(human.turned(self.walker.posed(), human.chest()) * AHEAD));
        let much = lags - lags.clamp(-LAGS, LAGS);
        if much != 0.0 {
            let at = to.feet;
            self.carry(&(Affine3A::from_translation(at) * Affine3A::from_rotation_z(much) * Affine3A::from_translation(-at)));
        }
    }

    /// His body in the air goes on as it was, and his legs hang below it.
    fn hangs_on(&mut self, to: &Goes, at: Vec2, lift: f32, dt: f32) -> [Place; 2] {
        let moves = self.moves.clone();
        let human = &moves.human;
        let root = *self.walker.posed().bone(human.root);
        let own = heading(root.turn * human.still.bone(human.root).turn.conjugate() * AHEAD);
        let hangs = self.hangs.get_or_insert_with(|| Hangs {
            ankles: [LEFT, RIGHT].map(|side| self.walker.posed().bone(human.leg[side].end).against(&root)),
            off: around(own - to.faces),
            age: 0.0,
        });
        hangs.age += dt;
        let share = smooth(hangs.age / HANGS);
        let turn = Quat::from_rotation_z(to.faces + hangs.off * (1.0 - share)) * human.still.bone(human.root).turn;
        let root = Place { at: at.extend(to.feet.z + lift), turn, ..root };
        self.pose.clone_from(self.walker.pose());
        *self.pose.bone(human.root) = root;
        // Shortly before he lands his feet are under him again.
        let much = to.air.lands.map_or(1.0, |left| smooth(left / HANGS));
        let still = human.still.bone(human.root);
        [LEFT, RIGHT].map(|side| {
            let rest = human.still.bone(human.leg[side].end).against(still);
            let own = &hangs.ankles[side];
            let up = Vec3::Z * TUCKS * much;
            let point = Quat::from_rotation_x(POINTS * much);
            let back = still.turn.conjugate();
            Place { at: own.at.lerp(rest.at + back * up, share), turn: own.turn.slerp(back * point * still.turn * rest.turn, share), ..*own }.within(&root)
        })
    }

    /// Brings the body that walks under the eyes that the game has, with its feet where they are.
    fn fit(&mut self, to: &Goes, soles: [Place; 2], ground: &dyn Fn(Vec2) -> f32, dt: f32) {
        let moves = self.moves.clone();
        let human = &moves.human;
        let (mut pose, mut posed) = (std::mem::take(&mut self.pose), std::mem::take(&mut self.posed));
        pose.place(&human.skeleton, &mut posed);
        // Somebody whose eyes are low bends his back as well as his knees.
        let low = human.hips(&posed).z + self.over - to.eyes.z;
        // Even when he turns round in one picture, straighten at the pace of the eyes (one metre a second).
        let limit = dt / Goes::LEAN;
        self.bend += (to.bow() - self.bend).clamp(-limit, limit);
        let bow = self.bend;
        let folds = (FOLDS.0 * smooth(low / FOLDS.1)).max(Goes::BEND * bow);
        if folds > 1e-4 {
            let left = Quat::from_rotation_z(to.faces) * Vec3::X;
            let each = Quat::from_axis_angle(left, 0.5 * folds);
            human.stand(&mut pose, &posed, human.pelvis, each * posed.bone(human.pelvis).turn);
            pose.place(&human.skeleton, &mut posed);
            let each = Quat::from_axis_angle(left, 0.5 * folds / human.spine.len().max(1) as f32);
            for bone in &human.spine {
                human.stand(&mut pose, &posed, *bone, each * posed.bone(*bone).turn);
                pose.place(&human.skeleton, &mut posed);
            }
            // The arms hang from the shoulders and keep swinging as the back bends.
            let hang = Quat::from_axis_angle(left, -folds * bow);
            for arm in &human.arm {
                human.stand(&mut pose, &posed, arm.root, hang * posed.bone(arm.root).turn);
            }
        }
        let chest = heading(human.turned(&posed, human.chest()) * AHEAD);
        // In a stride the spine takes up the nod to keep the hips within reach of the planted foot.
        // At a deep bow leave part of the nod in the shoulders so the collar stays below the eyes.
        let level = nods(human, &mut pose, &mut posed, head(to.looks, chest, true));
        let eyes = nods(human, &mut pose, &mut posed, head(to.looks, chest, false));
        let stride = self.bows.go(smooth(to.speed.length() / STRIDES), CHANGES, dt);
        let bows = (eyes - level).with_z(0.0) * stride * (1.0 - 0.4 * bow);
        let long = posed.bone(human.head()).at.z - posed.bone(human.pelvis).at.z;
        let eyes = if bows.length() > 1e-4 && long > 0.1 {
            // The upper bones carry less of it, and together they bring his head back by all of that.
            let each = Quat::from_scaled_axis(bows.cross(Vec3::Z) * (2.0 / long / human.spine.len().max(1) as f32));
            for bone in &human.spine {
                human.stand(&mut pose, &posed, *bone, each * posed.bone(*bone).turn);
                pose.place(&human.skeleton, &mut posed);
            }
            nods(human, &mut pose, &mut posed, head(to.looks, chest, false))
        } else {
            eyes
        };
        // Standing, let the view follow the nod without also bending the knees.
        // In a stride leave the legs their full reach, especially on stairs.
        let height = to.eyes.z - level.lerp(eyes, bow * (1.0 - 0.5 * stride)).z;
        let by = (to.eyes - eyes).with_z(if self.hangs.is_some() { height } else { height.min(0.0) });
        human.shift(&mut pose, by);
        pose.place(&human.skeleton, &mut posed);
        // A foot that stands stays there. Before a leg tears it off the hips come down, and nobody sees that his head does as well.
        let need = |side: usize| {
            let way = posed.bone(human.leg[side].root).at - soles[side].at;
            let long = human.leg[side].longest(&posed);
            let need = way.z - (long * long - way.truncate().length_squared()).max(0.0).sqrt();
            if need <= 0.0 {
                return 0.0;
            }
            // Where the heel and the ball of that foot are when the ankle is there.
            let own = soles[side].turn * human.still.bone(human.leg[side].end).turn.conjugate();
            let still = human.still.bone(human.leg[side].end).at;
            let clear = [still, human.still.bone(human.ball[side]).at].map(|it| {
                let at = soles[side].at + own * (it.with_z(0.0) - still);
                at.z - ground(at.truncate())
            });
            let clear = Some(clear[0].min(clear[1])).filter(|it| it.is_finite()).unwrap_or(0.0);
            need.min(DIPS) * smooth(1.0 - clear / SOON)
        };
        let need = if self.hangs.is_some() { 0.0 } else { need(LEFT).max(need(RIGHT)) };
        let before = self.sinks.at.max(0.0);
        let sinks = self.sinks.go(need, RISES, dt).max(need).min(before + FALLS * dt);
        self.sinks.at = sinks;
        human.shift(&mut pose, Vec3::NEG_Z * sinks);
        pose.place(&human.skeleton, &mut posed);
        for side in [LEFT, RIGHT] {
            human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, soles[side].at, soles[side].turn);
        }
        (self.pose, self.posed) = (pose, posed);
    }

    /// Puts the legs of somebody who walks under a body that the staging has, whose hands and head stay where they are. A body that sits
    /// keeps its own.
    pub fn steps_under(&self, pose: &mut Pose) {
        let human = &self.moves.human;
        if !self.walks {
            return;
        }
        let mut posed = human.place(pose);
        let ankles = [LEFT, RIGHT].map(|side| *self.posed.bone(human.leg[side].end));
        let high = human.hips(&posed).z - (ankles[LEFT].at.z + ankles[RIGHT].at.z) / 2.0;
        if high < 0.7 * human.leg_length() {
            return;
        }
        for side in [LEFT, RIGHT] {
            human.leg[side].reach(&human.skeleton, pose, &mut posed, ankles[side].at, ankles[side].turn);
            pose.bone(human.ball[side]).turn = self.pose.bones()[usize::from(human.ball[side])].turn;
        }
    }

    /// Every picture in which somebody sees him goes through here, whoever `has` him. When that changes, what was seen melts into what comes
    /// within `melts` seconds. True when that made another pose of this one.
    pub fn shows(&mut self, has: Has, pose: &mut Pose, melts: f32, seconds: Option<f32>) -> bool {
        let Some(dt) = seconds else {
            self.cut();
            (self.had, self.shown) = (Some(has), Some(rooted(&self.moves.human, pose)));
            self.melt.pass(&self.moves.human, 0.0, &mut rooted(&self.moves.human, pose));
            return false;
        };
        let human = &self.moves.human;
        if self.had.replace(has).is_some_and(|it| it != has) {
            self.melt.begin(melts.max(0.0));
        }
        let mut seen = rooted(human, pose);
        let melts = self.melt.melts();
        self.melt.pass_with(human, dt, &mut seen, glide);
        // The last of it is gone, or it was too far away.
        let melts = melts && self.melt.melts();
        if melts {
            pose.clone_from(&seen);
        }
        self.shown = Some(seen);
        melts
    }
}

/// Give a long reach most of the transition. Ease in and out over the first and last quarter.
fn glide(share: f32) -> f32 {
    let ramp = 0.25;
    let t = share.min(1.0 - share);
    let way = if t < ramp { t * t / (2.0 * ramp) } else { t - ramp / 2.0 };
    let way = way / (1.0 - ramp);
    if share < 0.5 { way } else { 1.0 - way }
}

#[cfg(test)]
mod tests;
