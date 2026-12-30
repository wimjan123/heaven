//! Somebody in front of a camera, put on somebody else while it happens. A camera only finds points, so what counts is which way each bone
//! goes: proportions stay those of the body that it is put on. What the camera does not see stays as it was staged.

use glam::{Mat3, Quat, Vec2, Vec3};

mod fingers;

pub use fingers::{Fingers, HAND_POINTS};

use crate::{
    AHEAD, Human, LEFT, Limb, Pose, Posed, RIGHT, Shell, heading,
    repair::shoes,
    shell::{PALM, Rests, SHARES, Spot, TIP, along, ends, knuckles},
};

/// What MediaPipe Pose and those like it find.
pub const POINTS: usize = 33;
const NOSE: usize = 0;
const EAR: usize = 7;
const SHOULDER: usize = 11;
const ELBOW: usize = 13;
const WRIST: usize = 15;
const PINKY: usize = 17;
const INDEX: usize = 19;
const HIP: usize = 23;
const KNEE: usize = 25;
const ANKLE: usize = 27;
const HEEL: usize = 29;
const TOE: usize = 31;
/// How sure a camera has to be of a point.
const SURE: f32 = 0.5;
/// Radians that a hand and a foot turn at most against the bone that carries them. The points of both are the least steady ones.
const HAND: f32 = 1.2;
const FOOT: f32 = 0.9;
/// Metres from the joints of a hand to its skin, and a little for what somebody has on who performs.
const SKIN: f32 = 0.025;
/// Half of how thick a thigh is, in metres.
const THIGH: f32 = 0.075;
/// Radians that a hand turns at most to lie on somebody else.
const LIES: f32 = 0.9;
/// How far the tip of a nose is below the ears of somebody who looks straight ahead, for each metre that it is ahead of them.
const DROPS: f32 = 0.25;
/// Radians that a hand turns at most of which the camera sees every finger.
const WHOLE: f32 = 1.9;

/// The points of a body, on axes in which whoever looks into the camera looks along [`AHEAD`]. Metres, from anywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watched {
    pub points: [Vec3; POINTS],
    /// From 0 to 1.
    pub sure: [f32; POINTS],
    /// Her fingers, left and right. Without them a hand keeps those that it was staged with.
    pub hands: [Option<Fingers>; 2],
    /// Where the middle of the hips is against where it was at first, in lengths of the legs, so that long and short ones take equal steps.
    pub at: Option<Vec3>,
    /// How far the lower foot is off the ground, in lengths of the legs. One camera does not know, and then it is on it.
    pub off: Option<f32>,
    /// How sure it is that each foot stands flat on the ground. Nothing says so while one camera looks.
    pub stands: [f32; 2],
}

/// A turn that brings X along the first way and Y as near as it can to the second one.
fn frame(first: Vec3, second: Vec3) -> Option<Quat> {
    let x = first.try_normalize()?;
    let y = (second - x * second.dot(x)).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y))))
}

/// The turn that brings two ways of the body at rest to where they are now.
fn from_rest(now: [Vec3; 2], rest: [Vec3; 2]) -> Option<Quat> {
    Some(frame(now[0], now[1])? * frame(rest[0], rest[1])?.conjugate())
}

/// No further from the first turn than so many radians.
fn within(from: Quat, to: Quat, most: f32) -> Quat {
    let angle = from.angle_between(to);
    if angle > most { from.slerp(to, most / angle) } else { to }
}

impl Watched {
    /// Out of what the camera has: metres to its right, down and away from it.
    pub fn seen(world: &[[f32; 3]], sure: impl Fn(usize) -> f32) -> Option<Self> {
        let points: &[[f32; 3]; POINTS] = world.try_into().ok()?;
        let points = points.map(|[right, down, away]| Vec3::new(right, away, -down));
        points.iter().all(|it| it.is_finite()).then(|| Self {
            points,
            sure: std::array::from_fn(sure),
            hands: [None; 2],
            at: None,
            off: None,
            stands: [0.0; 2],
        })
    }

    fn sees(&self, point: usize) -> bool {
        self.sure[point] >= SURE && self.sure[point + 1] >= SURE
    }

    fn middle(&self, point: usize) -> Vec3 {
        (self.points[point] + self.points[point + 1]) / 2.0
    }

    /// From her right to her left.
    fn across(&self, point: usize) -> Vec3 {
        self.points[point] - self.points[point + 1]
    }

    fn up(&self) -> Vec3 {
        if self.sees(HIP) { self.middle(SHOULDER) - self.middle(HIP) } else { Vec3::Z }
    }

    /// Whether there is anybody to follow.
    pub fn is_there(&self) -> bool {
        self.sees(SHOULDER)
    }

    /// Both thighs and shins, on average.
    pub fn leg(&self) -> f32 {
        [HIP, KNEE].iter().flat_map(|it| [0, 1].map(|side| self.points[it + side].distance(self.points[it + 2 + side]))).sum::<f32>() / 2.0
    }

    /// The middle of a foot, from the middle of the hips.
    pub fn foot(&self, side: usize) -> Vec3 {
        (self.points[ANKLE + side] + self.points[HEEL + side] + self.points[TOE + side]) / 3.0 - self.middle(HIP)
    }

    /// How high the hips are above the ground, in lengths of the legs, when somebody knows.
    pub(crate) fn high(&self) -> Option<f32> {
        let low = self.points[HEEL..=TOE + 1].iter().map(|it| it.z).fold(f32::INFINITY, f32::min);
        self.has_legs().then_some(self.off? + (self.middle(HIP).z - low) / self.leg().max(0.1))
    }

    pub fn has_legs(&self) -> bool {
        [HIP, KNEE, ANKLE].iter().all(|it| self.sees(*it))
    }

    /// How the trunk is turned against somebody who stands upright and looks into the camera.
    pub fn stance(&self) -> Option<Quat> {
        self.is_there().then(|| frame(self.up(), self.across(SHOULDER)))?.zip(frame(Vec3::Z, Vec3::X)).map(|(now, rest)| now * rest.conjugate())
    }

    /// The same from a camera that stands otherwise.
    pub fn turned(&self, by: Quat) -> Self {
        Self { points: self.points.map(|it| by * it), hands: self.hands.map(|it| it.map(|it| it.turned(by))), at: self.at.map(|it| by * it), ..*self }
    }

    /// Part of the way to another one.
    pub fn blend(&self, to: &Self, share: f32) -> Self {
        Self {
            points: std::array::from_fn(|it| self.points[it].lerp(to.points[it], share)),
            sure: std::array::from_fn(|it| self.sure[it] + (to.sure[it] - self.sure[it]) * share),
            hands: std::array::from_fn(|side| match (&self.hands[side], &to.hands[side]) {
                (Some(from), Some(to)) => Some(from.blend(to, share)),
                (from, to) => from.or(*to),
            }),
            at: self.at.zip(to.at).map(|(from, to)| from.lerp(to, share)).or(self.at).or(to.at),
            stands: std::array::from_fn(|it| self.stands[it] + (to.stands[it] - self.stands[it]) * share),
            off: self.off.zip(to.off).map(|(from, to)| from + (to - from) * share).or(self.off).or(to.off),
        }
    }

    /// How the head is turned, by where the nose is between the ears.
    fn looks(&self) -> Option<Quat> {
        if !self.sees(EAR) || self.sure[NOSE] < SURE {
            return None;
        }
        frame(self.across(EAR), self.points[NOSE] - self.middle(EAR)).zip(frame(Vec3::X, AHEAD - Vec3::Z * DROPS)).map(|(now, rest)| now * rest.conjugate())
    }

    /// Brings a staged pose into this one. `head` is how the head is turned against somebody who looks straight ahead, when anybody knows.
    pub fn lay(&self, human: &Human, pose: &mut Pose, head: Option<Quat>) {
        self.lay_on(human, pose, head, &Shell::default());
    }

    /// The same on somebody of whom it is known how large she is, so that a hand on a hip, a belly or a cheek lies on hers.
    pub fn lay_on(&self, human: &Human, pose: &mut Pose, head: Option<Quat>, shell: &Shell) {
        self.lay_as(human, pose, head, shell, shell.is_empty());
    }

    /// `near` keeps hands near the trunk and the face where they are for somebody of about the same size. Otherwise her arms go as his do,
    /// wherever that brings her hands, but for what `shell` says.
    pub(crate) fn lay_as(&self, human: &Human, pose: &mut Pose, head: Option<Quat>, shell: &Shell, near: bool) {
        if !self.is_there() {
            return;
        }
        let mut posed = human.place(pose);
        let still = &human.still;
        let legs = self.has_legs();
        // Somebody who stands before the camera stands here as well, facing the way she did. When only the upper part is in the picture she
        // goes on sitting or lying as she was, and moves from there.
        let stands = if legs { Quat::from_rotation_z(heading(human.turned(&posed, human.pelvis) * AHEAD)) } else { human.turned(&posed, human.chest()) };
        let shoulders = human.arm.map(|it| still.bone(it.root).at);
        let hips = human.leg.map(|it| still.bone(it.root).at);
        let rest_up = (shoulders[LEFT] + shoulders[RIGHT] - hips[LEFT] - hips[RIGHT]) / 2.0;
        let Some(chest) = from_rest([self.up(), self.across(SHOULDER)], [rest_up, shoulders[LEFT] - shoulders[RIGHT]]) else { return };
        let chest = stands * chest;
        let ground = lowest(human, &posed);
        let mut pelvis = human.turned(&posed, human.pelvis);
        if legs && let Some(turn) = from_rest([self.across(HIP), self.up()], [hips[LEFT] - hips[RIGHT], rest_up]) {
            pelvis = stands * turn;
            set(human, pose, &mut posed, human.pelvis, pelvis);
        }
        for (index, bone) in human.spine.iter().enumerate() {
            set(human, pose, &mut posed, *bone, pelvis.slerp(chest, (index + 1) as f32 / human.spine.len() as f32));
        }
        let looks = head.or_else(|| self.looks()).map_or(chest, |it| stands * it);
        for (index, bone) in human.neck.iter().enumerate() {
            set(human, pose, &mut posed, *bone, chest.slerp(looks, (index + 1) as f32 / human.neck.len() as f32));
        }
        for side in [LEFT, RIGHT] {
            let at = |point: usize| stands * self.points[point + side];
            if self.sees_side(&[SHOULDER, ELBOW, WRIST], side) {
                set(human, pose, &mut posed, human.clavicle[side], chest);
                let lower = follow(human, pose, &mut posed, &human.arm[side], [at(SHOULDER), at(ELBOW), at(WRIST)], chest, AHEAD);
                let [index, pinky] = [1, 4].map(|finger| human.fingers[side][finger].iter().rev().nth(2).map(|it| still.bone(*it).at));
                let wrist = still.bone(human.arm[side].end).at;
                let hand = index.zip(pinky).filter(|_| self.sees_side(&[INDEX, PINKY], side)).and_then(|(index, pinky)| {
                    let now = [(at(INDEX) + at(PINKY)) / 2.0 - at(WRIST), at(INDEX) - at(PINKY)];
                    from_rest(now, [(index + pinky) / 2.0 - wrist, index - pinky])
                });
                let hand = hand.map_or(lower, |it| within(lower, it, HAND));
                let fingers = self.hands[side].map(|it| it.turned(stands));
                // The hand itself says better how it is turned, for as long as the camera sees it.
                let whole = fingers.and_then(|it| Some((within(lower, it.hand(human, side)?, WHOLE), it.sure.clamp(0.0, 1.0))));
                set(human, pose, &mut posed, human.arm[side].end, whole.map_or(hand, |(whole, sure)| hand.slerp(whole, sure)));
                if near {
                    self.touch(human, pose, &mut posed, side, stands);
                }
                if let Some(fingers) = fingers {
                    fingers.lay(human, pose, &mut posed, side);
                }
            }
            if legs {
                let lower = follow(human, pose, &mut posed, &human.leg[side], [at(HIP), at(KNEE), at(ANKLE)], pelvis, -AHEAD);
                let [heel, ball] = human.sole(still, side);
                let foot = self.sees_side(&[HEEL, TOE], side).then(|| from_rest([at(TOE) - at(HEEL), at(KNEE) - at(ANKLE)], [ball - heel, Vec3::Z])).flatten();
                set(human, pose, &mut posed, human.leg[side].end, foot.map_or(lower, |it| within(lower, it, FOOT)));
            }
        }
        if !shell.is_empty() {
            self.hands_on(human, pose, &mut posed, shell);
        }
        // She walks from where she was staged. When nobody knows how high she is, one foot is on the ground.
        let off = self.off.unwrap_or(0.0) * human.leg_length();
        let went = Quat::from_rotation_z(heading(stands * AHEAD)) * self.at.unwrap_or_default() * human.leg_length();
        human.shift(pose, Vec3::new(went.x, went.y, if legs { ground + off - lowest(human, &posed) } else { 0.0 }));
    }

    /// The middle of the knuckles.
    fn palm(&self, side: usize) -> Vec3 {
        (self.points[INDEX + side] + self.points[PINKY + side]) / 2.0
    }

    /// The middle of the tips of the three longest fingers, where the arm says that the hand is.
    fn tips(&self, side: usize) -> Option<(Vec3, f32)> {
        let hand = self.hands[side]?;
        let tips = (hand.points[8] + hand.points[12] + hand.points[16]) / 3.0;
        Some((self.points[WRIST + side] + tips - hand.points[0], hand.sure.clamp(0.0, 1.0)))
    }

    /// How each hand is against whoever performs.
    pub fn rests(&self) -> [Rests; 2] {
        [LEFT, RIGHT].map(|side| {
            if !self.sees_side(&[WRIST, INDEX, PINKY], side) || !self.sees(SHOULDER) || !self.sees(HIP) {
                return Rests::default();
            }
            let [elbow, wrist] = [ELBOW, WRIST].map(|it| self.points[it + side]);
            // Every part of an arm has a way of its own, because it can go past the side of a knee with the hand below it.
            let thighs = SHARES.map(|share| {
                [LEFT, RIGHT].map(|leg| {
                    let [from, to] = [HIP, KNEE].map(|it| self.points[it + leg]);
                    let turn = along(from, to, self.across(HIP)).filter(|_| self.sees(KNEE))?;
                    let local = turn.conjugate() * (elbow.lerp(wrist, share) - from);
                    // Beyond the knee it is ahead of it as much as beside it.
                    let way = local.with_x(local.x - local.x.clamp(0.0, from.distance(to)));
                    Some((way.try_normalize()?, (way.length() - THIGH - SKIN).max(0.0)))
                })
            });
            Rests { palm: self.spot(self.palm(side), SKIN), tips: self.tips(side).map(|(at, sure)| (self.spot(at, SKIN / 2.0), sure)), thighs }
        })
    }

    /// Where a point that is `skin` under the skin of a hand is on whoever performs. It goes for somebody whose size nobody knows, as wide and
    /// deep as most are for their shoulders and ears.
    fn spot(&self, at: Vec3, skin: f32) -> Spot {
        let mut out = Spot::default();
        let (wide, high) = (self.across(SHOULDER).length(), self.up().length());
        if let Some(turn) = frame(self.across(SHOULDER), self.up()).filter(|_| wide.min(high) > 0.05) {
            // X to the left, Y up and Z ahead.
            let local = turn.conjugate() * (at - self.middle(HIP));
            let round = Vec2::new(local.x / (wide * 0.42), local.z / (wide * if local.z > 0.0 { 0.38 } else { 0.33 }));
            let far = round.length();
            if far > 1e-3 {
                let off = Vec2::new(local.x, local.z).length() * (1.0 - 1.0 / far) - skin;
                out.trunk = Some((local.y / high, round / far, off.max(0.0)));
            }
        }
        let ears = self.across(EAR).length();
        if let Some(turn) = self.looks().filter(|_| ears > 0.05) {
            let local = turn.conjugate() * (at - self.middle(EAR)) - Vec3::new(0.0, 0.0, ears * 0.25);
            let round = local / (Vec3::new(0.55, 0.7, 0.85) * ears);
            let far = round.length();
            if far > 1e-3 {
                out.head = Some((local.normalize_or(Vec3::Z), (local.length() * (1.0 - 1.0 / far) - skin).max(0.0)));
            }
        }
        out
    }

    /// How much both hands belong to each other, from 0 to 1.
    pub fn together(&self) -> f32 {
        if !self.sees(INDEX) || !self.sees(PINKY) {
            return 0.0;
        }
        1.0 - ((self.palm(LEFT).distance(self.palm(RIGHT)) - 0.1) / 0.15).clamp(0.0, 1.0)
    }

    /// Lays each palm where it was on whoever performs, and two hands that touch each other together.
    fn hands_on(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, shell: &Shell) {
        let palm = |posed: &Posed, side: usize| knuckles(human, posed, side);
        let move_to = |pose: &mut Pose, posed: &mut Posed, side: usize, by: Vec3| {
            let hand = *posed.bone(human.arm[side].end);
            human.arm[side].reach(&human.skeleton, pose, posed, hand.at + by, hand.turn);
        };
        for (side, rests) in self.rests().into_iter().enumerate() {
            let from = palm(posed, side);
            let hand = shell.find(human, posed, &rests.palm, PALM, from);
            let reach = rests.tips.and_then(|(spot, sure)| Some((shell.find(human, posed, &spot, TIP, ends(human, posed, side))?, spot, sure)));
            let Some((at, much)) = hand else { continue };
            let Some(((to, lies), spot, sure)) = reach else {
                move_to(pose, posed, side, (at - from) * much);
                continue;
            };
            // Fingers that lay on whoever performs lie on her, whose head or belly is rounder or flatter there.
            let (was, now) = (ends(human, posed, side) - from, to - at);
            let open = ((was.length() - 0.04) / 0.04).clamp(0.0, 1.0);
            if let Some((was, now)) = was.try_normalize().zip(now.try_normalize()) {
                let turn = within(Quat::IDENTITY, Quat::from_rotation_arc(was, now), LIES);
                let turn = Quat::IDENTITY.slerp(turn, much.min(lies) * sure * open);
                let hand = human.turned(posed, human.arm[side].end);
                set(human, pose, posed, human.arm[side].end, turn * hand);
            }
            // What touches counts: the palm of a hand that lies flat, and the fingers of one that only reaches her with those.
            let near = |spot: &Spot| (-spot.off() / 0.03).exp();
            let (one, other) = (near(&rests.palm) * (1.0 - sure / 2.0) + 1e-3, near(&spot) * sure / 2.0);
            let by = ((at - palm(posed, side)) * much * one + (to - ends(human, posed, side)) * lies * other) / (one + other);
            move_to(pose, posed, side, by);
        }
        let near = self.together();
        if near == 0.0 {
            return;
        }
        let theirs = frame(self.across(SHOULDER), self.up());
        let hers = frame(posed.bone(human.arm[LEFT].root).at - posed.bone(human.arm[RIGHT].root).at, human.turned(posed, human.chest()) * Vec3::Z);
        let apart = self.palm(LEFT) - self.palm(RIGHT);
        if let Some((theirs, hers)) = theirs.zip(hers) {
            let wanted = hers * theirs.conjugate() * apart;
            let by = (wanted - (palm(posed, LEFT) - palm(posed, RIGHT))) * near / 2.0;
            move_to(pose, posed, LEFT, by);
            move_to(pose, posed, RIGHT, -by);
        }
    }

    /// Near the trunk and the face it counts where a hand is and not which way the arm goes: folded hands stay folded on somebody with longer
    /// arms, and a hand on a hip lies on hers.
    fn touch(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, stands: Quat) {
        let at = |point: usize| stands * self.points[point];
        let middle = |point: usize| (at(point) + at(point + 1)) / 2.0;
        if !self.sees(HIP) {
            return;
        }
        let axes = |left: Vec3, right: Vec3, low: Vec3| frame(left - right, (left + right) / 2.0 - low);
        let theirs = axes(at(SHOULDER), at(SHOULDER + 1), middle(HIP));
        let [left, right] = human.arm.map(|it| posed.bone(it.root).at);
        let hers = axes(left, right, human.hips(posed));
        let Some((theirs, hers)) = theirs.zip(hers) else { return };
        // X goes across, Y up and Z out of her back or her chest.
        let local = theirs.conjugate() * (at(WRIST + side) - middle(SHOULDER));
        let (wide, own_wide) = (at(SHOULDER).distance(at(SHOULDER + 1)), left.distance(right));
        let (high, own_high) = (middle(SHOULDER).distance(middle(HIP)), ((left + right) / 2.0).distance(human.hips(posed)));
        if wide.min(high) < 0.05 {
            return;
        }
        let far = Vec2::new(local.x, local.z).length() / wide;
        let much = 1.0 - ((far - 0.75) / 0.6).clamp(0.0, 1.0);
        let much = much * much * (3.0 - 2.0 * much);
        if much == 0.0 {
            return;
        }
        let scale = Vec3::new(own_wide / wide, own_high / high, own_high / high);
        let goal = (left + right) / 2.0 + hers * (local * scale);
        let limb = human.arm[side];
        let hand = *posed.bone(limb.end);
        limb.reach(&human.skeleton, pose, posed, hand.at.lerp(goal, much), hand.turn);
    }

    /// Puts her on the ground in her shoes, whose soles are `lift` under her own. `ground` is how high it is below a point. A foot that
    /// stands lies flat on it, and nothing of the other one is in it.
    pub fn tread(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, lift: f32, ground: &dyn Fn(Vec3) -> f32) {
        if !self.has_legs() {
            return;
        }
        pose.place(&human.skeleton, posed);
        for side in [LEFT, RIGHT] {
            let bone = human.leg[side].end;
            let turn = human.turned(posed, bone);
            let flat = Quat::from_rotation_z(heading(turn * AHEAD));
            set(human, pose, posed, bone, turn.slerp(flat, self.stands[side].clamp(0.0, 1.0)));
        }
        // How far the lowest point of each shoe is over the ground below that foot.
        let over = |posed: &Posed| {
            let shoes = shoes(posed, human, lift);
            [LEFT, RIGHT].map(|side| {
                let middle = shoes[side].iter().sum::<Vec3>() / shoes[side].len() as f32;
                shoes[side].iter().map(|it| it.z).fold(f32::INFINITY, f32::min) - ground(middle)
            })
        };
        let high = over(posed);
        let up = self.off.unwrap_or(0.0) * human.leg_length() - high[LEFT].min(high[RIGHT]);
        human.shift(pose, Vec3::Z * up);
        pose.place(&human.skeleton, posed);
        let high = over(posed);
        let goals = [LEFT, RIGHT].map(|side| {
            let down = if high[side] < 0.0 { high[side] } else { high[side] * self.stands[side].clamp(0.0, 1.0) };
            let foot = *posed.bone(human.leg[side].end);
            (foot.at - Vec3::Z * down, foot.turn)
        });
        // Her hips come down with a foot that stands and is out of reach.
        for _ in 0..3 {
            let mut short = 0.0_f32;
            for (side, (at, turn)) in goals.into_iter().enumerate() {
                if posed.bone(human.leg[side].end).at.distance(at) > 1e-4 {
                    short = short.max(human.leg[side].reach(&human.skeleton, pose, posed, at, turn));
                }
            }
            if short < 1e-3 {
                break;
            }
            human.shift(pose, Vec3::NEG_Z * short * 1.3);
            pose.place(&human.skeleton, posed);
        }
    }

    fn sees_side(&self, points: &[usize], side: usize) -> bool {
        points.iter().all(|it| self.sure[it + side] >= SURE)
    }
}

/// How low the lower foot is.
fn lowest(human: &Human, posed: &Posed) -> f32 {
    [LEFT, RIGHT].iter().flat_map(|side| human.sole(posed, *side)).map(|it| it.z).fold(f32::INFINITY, f32::min)
}

/// Turns a bone so far from its rest, and everything on it along.
fn set(human: &Human, pose: &mut Pose, posed: &mut Posed, bone: u16, turn: Quat) {
    human.stand(pose, posed, bone, turn * human.still.bone(bone).turn);
    pose.place(&human.skeleton, posed);
}

/// Lets both bones of an arm or a leg go the way that these three points go, and gives how far the second one is turned from its rest.
/// `carries` is the turn of what it hangs on, and `folds` the way in which the lower bone goes at rest when it bends.
fn follow(human: &Human, pose: &mut Pose, posed: &mut Posed, limb: &Limb, at: [Vec3; 3], carries: Quat, folds: Vec3) -> Quat {
    let [a, b, c] = limb.joints(&human.still);
    let rest = [(b - a).normalize_or(Vec3::NEG_Z), (c - b).normalize_or(Vec3::NEG_Z)];
    let hinge = rest[0].cross(folds);
    let ways = [(at[1] - at[0]).normalize_or(carries * rest[0]), (at[2] - at[1]).normalize_or(carries * rest[1])];
    // A straight arm does not say how it is turned about itself, so then it hangs as it would from its shoulder.
    let hangs = Quat::from_rotation_arc((carries * rest[0]).normalize(), ways[0]) * carries * hinge;
    let own = ways[0].cross(ways[1]).normalize_or(hangs);
    let share = ((ways[0].angle_between(ways[1]) - 0.15) / 0.3).clamp(0.0, 1.0);
    // A knee that bends backwards is a mistake of the camera.
    let share = if limb.hinge && own.dot(hangs) < 0.0 { 0.0 } else { share * share * (3.0 - 2.0 * share) };
    // Around the bone and not straight across, because an arm that bends the other way would turn over at once.
    let hangs = hangs.normalize_or(own);
    let axis = Quat::from_axis_angle(ways[0], hangs.cross(own).dot(ways[0]).atan2(hangs.dot(own)) * share) * hangs;
    let mut out = carries;
    for (bone, (way, rest)) in [limb.root, limb.middle].into_iter().zip(ways.into_iter().zip(rest)) {
        out = from_rest([way, axis], [rest, hinge]).unwrap_or(out);
        set(human, pose, posed, bone, out);
    }
    out
}

/// What a perfect camera would see of a pose, with all fingers.
#[cfg(test)]
pub(crate) fn perfect(human: &Human, pose: &Pose) -> Watched {
    let posed = human.place(pose);
    Watched { hands: [LEFT, RIGHT].map(|side| Some(fingers::tests::watch(human, &posed, side))), ..tests::watch(human, pose) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mannequin;

    /// What a perfect camera would see of a pose.
    pub(crate) fn watch(human: &Human, pose: &Pose) -> Watched {
        let posed = human.place(pose);
        let mut points = [Vec3::ZERO; POINTS];
        for side in [LEFT, RIGHT] {
            for (first, limb) in [(SHOULDER, human.arm[side]), (HIP, human.leg[side])] {
                for (index, at) in limb.joints(&posed).into_iter().enumerate() {
                    points[first + 2 * index + side] = at;
                }
            }
            for (point, finger) in [(INDEX, 1), (PINKY, 4)] {
                points[point + side] = posed.bone(*human.fingers[side][finger].iter().rev().nth(2).unwrap()).at;
            }
            let [heel, ball] = human.sole(&posed, side);
            (points[HEEL + side], points[TOE + side]) = (heel, ball);
        }
        let head = |at: Vec3| posed.bone(human.head()).at + human.turned(&posed, human.head()) * at;
        (points[EAR], points[EAR + 1], points[NOSE]) = (head(Vec3::X * 0.07), head(Vec3::X * -0.07), head((AHEAD - Vec3::Z * DROPS) * 0.11));
        // To the axes of a camera and back again.
        let world = points.map(|it| [it.x, -it.z, it.y]);
        Watched::seen(&world, |_| 1.0).unwrap()
    }

    fn moved(human: &Human, turns: &[(u16, Quat)]) -> Pose {
        let mut pose = human.skeleton.rest();
        for (bone, turn) in turns {
            let mut posed = human.place(&pose);
            let now = human.turned(&posed, *bone);
            set(human, &mut pose, &mut posed, *bone, *turn * now);
        }
        pose
    }

    /// The largest angle in degrees between the same bones of two poses, by the way that they go.
    fn apart(human: &Human, a: &Pose, b: &Pose, turn: Quat) -> f32 {
        let (a, b) = (human.place(a), human.place(b));
        let limbs = human.arm.iter().chain(&human.leg);
        let ways = limbs.flat_map(|it| [(it.root, it.middle), (it.middle, it.end)]).chain([(human.pelvis, human.chest())]);
        ways.map(|(from, to)| {
            let way = |it: &Posed| it.bone(to).at - it.bone(from).at;
            (turn * way(&a)).angle_between(way(&b)).to_degrees()
        })
        .fold(0.0, f32::max)
    }

    #[test]
    fn she_does_what_the_camera_sees_whichever_way_she_faces() {
        for human in [mannequin::human(), mannequin::human_turned(|it| Quat::from_rotation_y(it as f32 * 0.7))] {
            let (x, y, z) = (Quat::from_rotation_x, Quat::from_rotation_y, Quat::from_rotation_z);
            let does = [
                vec![],
                // An arm up and one bent, then a step with a bent knee, and then turned aside and leaning.
                vec![(human.arm[LEFT].root, y(-1.6)), (human.arm[RIGHT].root, x(-0.9)), (human.arm[RIGHT].middle, x(-1.3))],
                vec![(human.leg[LEFT].root, x(-0.9)), (human.leg[LEFT].middle, x(1.1)), (human.arm[LEFT].middle, x(-0.8))],
                vec![(human.pelvis, z(0.7) * x(0.2)), (human.spine[2], z(0.3)), (human.leg[RIGHT].root, y(0.4))],
            ];
            for (index, turns) in does.iter().enumerate() {
                let wanted = moved(&human, turns);
                for yaw in [0.0, 2.1] {
                    let mut pose = human.skeleton.rest();
                    let root = pose.bone(human.root);
                    (root.turn, root.at) = (Quat::from_rotation_z(yaw) * root.turn, Vec3::new(3.0, -2.0, 0.6));
                    watch(&human, &wanted).lay(&human, &mut pose, None);
                    let off = apart(&human, &wanted, &pose, Quat::from_rotation_z(yaw));
                    assert!(off < 3.0, "pose {index} at {yaw}: {off} degrees");
                    let low = lowest(&human, &human.place(&pose));
                    assert!((low - 0.6).abs() < 0.01, "pose {index}: a foot at {low} and the ground at 0.6");
                }
            }
        }
    }

    #[test]
    fn she_walks_from_where_she_was_staged_the_way_that_she_faces() {
        let human = mannequin::human();
        for yaw in [0.0, 2.1] {
            let mut staged = human.skeleton.rest();
            let root = staged.bone(human.root);
            (root.turn, root.at) = (Quat::from_rotation_z(yaw) * root.turn, Vec3::new(3.0, -2.0, 0.6));
            let mut watched = watch(&human, &human.skeleton.rest());
            // A step ahead and a little up, which no camera knows for sure.
            watched.at = Some(AHEAD * 0.5 + Vec3::Z * 0.2);
            let mut pose = staged.clone();
            watched.lay(&human, &mut pose, None);
            let went = human.hips(&human.place(&pose)) - human.hips(&human.place(&staged));
            assert!(went.distance(Quat::from_rotation_z(yaw) * AHEAD * 0.5 * human.leg_length()) < 0.01, "at {yaw}: {went}");
        }
        assert!((watch(&human, &human.skeleton.rest()).leg() - human.leg_length()).abs() < 1e-3);
    }

    #[test]
    fn folded_hands_stay_folded_on_somebody_with_longer_arms() {
        let human = mannequin::human();
        // Hands before the belly, a little apart.
        let mut folded = human.skeleton.rest();
        let mut posed = human.place(&folded);
        let belly = human.still.bone(human.spine[1]).at + AHEAD * 0.25;
        for (side, x) in [(LEFT, 0.06), (RIGHT, -0.06)] {
            let turn = posed.bone(human.arm[side].end).turn;
            human.arm[side].reach(&human.skeleton, &mut folded, &mut posed, belly + Vec3::X * x, turn);
        }
        let mut watched = watch(&human, &folded);
        // The same by somebody with lower arms that are a quarter shorter, who holds his elbows nearer for it.
        for side in [LEFT, RIGHT] {
            let [elbow, wrist] = [ELBOW, WRIST].map(|it| watched.points[it + side]);
            let shorter = (elbow - wrist) * 0.25;
            watched.points[ELBOW + side] -= shorter;
        }
        for yaw in [0.0, 2.1] {
            let mut pose = human.skeleton.rest();
            let root = pose.bone(human.root);
            root.turn = Quat::from_rotation_z(yaw) * root.turn;
            watched.lay(&human, &mut pose, None);
            let posed = human.place(&pose);
            let [left, right] = human.arm.map(|it| posed.bone(it.end).at);
            let apart = Quat::from_rotation_z(-yaw) * (left - right);
            assert!(apart.distance(Vec3::X * 0.12) < 0.02, "at {yaw}: {apart}");
        }
    }

    #[test]
    fn no_shoe_is_in_the_ground_and_one_that_stands_is_flat_on_it() {
        let human = mannequin::human();
        // Uphill, in shoes with a sole of 3 cm.
        let ground = |at: Vec3| 0.4 + at.x * 0.3;
        let (x, lift) = (Quat::from_rotation_x, 0.03);
        for (stands, off) in [([1.0, 0.0], Some(0.0)), ([1.0, 1.0], Some(0.0)), ([0.0, 0.0], None), ([0.0, 0.0], Some(0.2))] {
            // One foot forward and up, and both with the toes down.
            let wanted = moved(
                &human,
                &[(human.leg[RIGHT].root, x(-0.7)), (human.leg[RIGHT].middle, x(0.9)), (human.leg[LEFT].end, x(0.25)), (human.leg[RIGHT].end, x(0.4))],
            );
            let watched = Watched { stands, off, ..watch(&human, &wanted) };
            let mut pose = human.skeleton.rest();
            watched.lay(&human, &mut pose, None);
            let mut posed = human.place(&pose);
            watched.tread(&human, &mut pose, &mut posed, lift, &ground);
            let shoes = shoes(&posed, &human, lift);
            let over = shoes.map(|shoe| {
                let below = ground(shoe.iter().sum::<Vec3>() / 8.0);
                shoe.map(|it| it.z - below)
            });
            let low = over.map(|it| it.into_iter().fold(f32::INFINITY, f32::min));
            let jumps = off.unwrap_or(0.0) * human.leg_length();
            assert!((low[LEFT].min(low[RIGHT]) - jumps).abs() < 0.004, "{stands:?}: {low:?}");
            for side in [LEFT, RIGHT] {
                assert!(stands[side] == 0.0 || over[side].iter().all(|it| it.abs() < 0.012), "side {side} of {stands:?}: {:?}", over[side]);
            }
        }
    }

    #[test]
    fn an_arm_that_bends_never_turns_over_at_once() {
        let human = mannequin::human();
        let root = human.arm[LEFT].root;
        // Forwards, aside and nearly straight backwards, from stretched until the hand is at the shoulder.
        for aside in [0.0, 1.2, 3.0] {
            let mut last: Option<Quat> = None;
            for degrees in 0..=170 {
                let mut watched = watch(&human, &human.skeleton.rest());
                let [shoulder, elbow, wrist] = [SHOULDER, ELBOW, WRIST].map(|it| watched.points[it + LEFT]);
                let upper = (elbow - shoulder).normalize();
                let folds = Quat::from_axis_angle(upper, aside) * upper.cross(AHEAD).normalize();
                let lower = Quat::from_axis_angle(folds, (degrees as f32).to_radians()) * upper;
                watched.points[WRIST + LEFT] = elbow + lower * elbow.distance(wrist);
                let mut pose = human.skeleton.rest();
                watched.lay(&human, &mut pose, None);
                let posed = human.place(&pose);
                let went = posed.bone(human.arm[LEFT].end).at - posed.bone(human.arm[LEFT].middle).at;
                assert!(went.angle_between(lower) < 0.03, "{degrees} degrees to {aside}: the lower arm goes elsewhere");
                let turn = human.turned(&posed, root);
                let step = last.replace(turn).map_or(0.0, |it| it.angle_between(turn).to_degrees());
                assert!(step < 20.0, "{degrees} degrees to {aside}: turned {step} degrees at once");
                assert!(degrees < 90 || step < 2.0, "{degrees} degrees to {aside}: an arm that folds further stays as it is turned, not {step}");
            }
        }
    }

    #[test]
    fn what_is_not_in_the_picture_stays_as_it_was_staged() {
        let human = mannequin::human();
        let sits = moved(&human, &[(human.leg[LEFT].root, Quat::from_rotation_x(-1.5)), (human.leg[RIGHT].root, Quat::from_rotation_x(-1.5))]);
        let mut watched = watch(&human, &moved(&human, &[(human.arm[LEFT].root, Quat::from_rotation_y(-1.6))]));
        for point in KNEE..POINTS {
            watched.sure[point] = 0.1;
        }
        let mut pose = sits.clone();
        watched.lay(&human, &mut pose, None);
        let (before, after) = (human.place(&sits), human.place(&pose));
        for limb in human.leg {
            assert!(limb.joints(&before).iter().zip(limb.joints(&after)).all(|(a, b)| a.distance(b) < 1e-4));
        }
        assert!(after.bone(human.arm[LEFT].end).at.z > after.bone(human.head()).at.z, "her hand is up");
        // Nobody in the picture changes nothing at all.
        watched.sure = [0.0; POINTS];
        let mut pose = sits.clone();
        watched.lay(&human, &mut pose, Some(Quat::from_rotation_z(1.0)));
        assert_eq!(pose, sits);
    }

    #[test]
    fn a_camera_that_stands_askew_is_put_straight() {
        let human = mannequin::human();
        let wanted = moved(&human, &[(human.arm[LEFT].root, Quat::from_rotation_y(-1.2))]);
        let askew = Quat::from_rotation_z(0.6) * Quat::from_rotation_x(0.3);
        let rest = watch(&human, &human.skeleton.rest()).turned(askew).stance().unwrap();
        let mut pose = human.skeleton.rest();
        watch(&human, &wanted).turned(askew).turned(rest.conjugate()).lay(&human, &mut pose, None);
        assert!(apart(&human, &wanted, &pose, Quat::IDENTITY) < 4.0);
    }

    #[test]
    fn the_head_looks_where_the_phone_says() {
        let human = mannequin::human();
        let mut pose = human.skeleton.rest();
        let head = Quat::from_rotation_z(0.5);
        watch(&human, &moved(&human, &[(human.pelvis, Quat::from_rotation_z(0.3))])).lay(&human, &mut pose, Some(head));
        assert!(human.turned(&human.place(&pose), human.head()).angle_between(head) < 0.01, "and not twice the turn of her trunk");
        // Without a phone her nose and her ears say it.
        let mut pose = human.skeleton.rest();
        let nods = head * Quat::from_rotation_x(0.3);
        watch(&human, &moved(&human, &[(human.head(), nods)])).lay(&human, &mut pose, None);
        assert!(human.turned(&human.place(&pose), human.head()).angle_between(nods) < 0.02);
    }

    #[test]
    fn who_jumps_is_off_the_ground_when_somebody_knows() {
        let human = mannequin::human();
        let mut watched = watch(&human, &human.skeleton.rest());
        let low = |pose: &Pose| lowest(&human, &human.place(pose));
        for (off, high) in [(None, 0.0), (Some(0.3), 0.3 * human.leg_length())] {
            let mut pose = human.skeleton.rest();
            watched.off = off;
            watched.lay(&human, &mut pose, None);
            assert!((low(&pose) - low(&human.skeleton.rest()) - high).abs() < 1e-3);
        }
    }
}
