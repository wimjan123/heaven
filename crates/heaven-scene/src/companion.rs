//! Somebody who leads a player and heeds him, on top of what the staging has her do: she looks back at him, and goes a little aside when he
//! stands in her way. Her feet only leave the way that they were staged on while they are in the air, so nobody slides.

use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use heaven_anim::{AHEAD, Human, Pose, Posed, heading, mount::EYES};

/// What the game asks of her in a picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reacts {
    /// Her name in the cast.
    pub who: String,
    /// Whom she looks at: the point between his eyes, on the axes of the map that is on.
    pub looks: Option<Vec3>,
    /// Metres that she goes to her left of the way that she was staged on.
    pub aside: f32,
    /// She stands and waits, so all that moves is her breath.
    pub waits: bool,
}

/// What of her is free, and how far her strip went on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frees {
    /// Neither of her hands is at anything or holds anything, so her shoulders may turn.
    pub shoulders: bool,
    /// The left and the right foot are in the air.
    pub lifts: [bool; 2],
    /// Seconds of the strip since the last picture. None while she waits.
    pub went: f32,
}

/// Radians that her neck and her shoulders turn at most, and how far up or down she looks.
const NECK: f32 = 1.15;
const SHOULDERS: f32 = 0.45;
const NODS: f32 = 0.45;
/// Someone this far behind her can come over either shoulder, so she keeps the one that she took.
const BEHIND: f32 = 2.4;
/// How fast her look comes and goes, and radians in a second that it moves at most.
const COMES: f32 = 5.0;
const TURNS: f32 = 3.0;
/// How soon a foot in the air is over its new place, and how soon the body follows both.
const STEPS: f32 = 9.0;
const FOLLOWS: f32 = 6.0;
/// A foot this far from where her body has it stands wider than she was staged.
const WIDE: f32 = 0.05;
/// Metres a second that a foot comes back which is never lifted any more.
const DRAGS: f32 = 0.2;
/// Radians and seconds of a breath.
const BREATH: f32 = 0.012;
const BREATHES: f32 = 3.8;

/// How far she is with it.
#[derive(Clone, Debug, Default)]
pub struct Reaction {
    pub who: String,
    much: f32,
    /// To her left and up, from where her chest faces.
    turned: Vec2,
    at: Vec3,
    /// Where her feet and her body are beside their way, over the ground.
    feet: [Vec2; 2],
    body: Vec2,
    calm: f32,
    clock: f32,
}

fn near(share: f32, seconds: f32) -> f32 {
    1.0 - (-share * seconds).exp()
}

/// An angle between half a turn to the right and half a turn to the left.
fn around(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

impl Reaction {
    pub fn of(who: String) -> Self {
        Self { who, ..Self::default() }
    }

    /// Nothing of it is left, so she is as she was staged.
    pub fn is_over(&self) -> bool {
        self.much < 1e-3 && self.calm < 1e-3 && self.body.length() < 1e-4 && self.feet.iter().all(|it| it.length() < 1e-4)
    }

    /// Lets time pass and lays it over her pose. `posed` is `pose` before and after, on the axes of the map. Gives how far her body went
    /// beside its way, for what she carries.
    pub fn lay(&mut self, human: &Human, pose: &mut Pose, posed: &mut Posed, asks: &Reacts, frees: &Frees, seconds: f32) -> Vec3 {
        self.clock += seconds;
        self.calm += (f32::from(u8::from(asks.waits)) - self.calm) * near(COMES, seconds);
        let by = self.steps(human, posed, asks.aside, frees, seconds);
        let mut down = 0.0;
        if by != Vec2::ZERO || self.feet.iter().any(|it| *it != Vec2::ZERO) {
            let feet = human.leg.map(|leg| *posed.bone(leg.end));
            pose.bone(human.root).at += by.extend(0.0);
            pose.place(&human.skeleton, posed);
            // Her hips come down as far as a leg that stands wider needs.
            let short = |side: usize| {
                let (leg, off) = (human.leg[side], self.feet[side] - by);
                let (hip, foot) = (posed.bone(leg.root).at, feet[side].at + self.feet[side].extend(0.0));
                let high = (leg.longest(posed).powi(2) - (foot - hip).xy().length_squared()).max(0.0).sqrt();
                (hip.z - foot.z - high).max(0.0) * (off.length() / WIDE).min(1.0)
            };
            down = short(0).max(short(1));
            pose.bone(human.root).at.z -= down;
            pose.place(&human.skeleton, posed);
            for (side, foot) in feet.into_iter().enumerate() {
                human.leg[side].reach(&human.skeleton, pose, posed, foot.at + self.feet[side].extend(0.0), foot.turn);
            }
        }
        self.looks(human, pose, posed, asks.looks, frees.shoulders, seconds);
        by.extend(-down)
    }

    fn steps(&mut self, human: &Human, posed: &Posed, aside: f32, frees: &Frees, seconds: f32) -> Vec2 {
        let ahead = (human.turned(posed, human.pelvis) * AHEAD).xy().normalize_or_zero();
        let goal = ahead.perp() * aside;
        for (foot, lifts) in self.feet.iter_mut().zip(frees.lifts) {
            if lifts {
                *foot = foot.lerp(goal, near(STEPS, frees.went));
            } else if aside == 0.0 && frees.went > 0.0 {
                *foot = foot.move_towards(Vec2::ZERO, DRAGS * frees.went);
            }
            if aside == 0.0 && foot.length() < 2e-3 {
                *foot = Vec2::ZERO;
            }
        }
        let middle = (self.feet[0] + self.feet[1]) / 2.0;
        self.body = self.body.lerp(middle, near(FOLLOWS, seconds));
        if middle == Vec2::ZERO && self.body.length() < 2e-3 {
            self.body = Vec2::ZERO;
        }
        self.body
    }

    fn looks(&mut self, human: &Human, pose: &mut Pose, posed: &mut Posed, looks: Option<Vec3>, shoulders: bool, seconds: f32) {
        let head = human.head();
        let chest = heading(human.turned(posed, human.chest()) * AHEAD);
        self.at = looks.unwrap_or(self.at);
        self.much += (f32::from(u8::from(looks.is_some())) - self.much) * near(COMES, seconds);
        if self.much < 1e-3 && self.calm < 1e-3 {
            return;
        }
        let free = f32::from(u8::from(shoulders));
        let far = NECK + SHOULDERS * free;
        let way = self.at - (posed.bone(head).at + human.turned(posed, head) * EYES);
        let to = if way.xy().length() > 0.05 {
            let aside = around(heading(way) - chest);
            let aside = if aside.abs() > BEHIND && self.turned.x != 0.0 { aside.abs().copysign(self.turned.x) } else { aside };
            Vec2::new(aside.clamp(-far, far), way.z.atan2(way.xy().length()).clamp(-NODS, NODS))
        } else {
            self.turned
        };
        self.turned = self.turned.move_towards(to, TURNS * seconds);
        // Her shoulders come along only for what her neck does not reach well.
        let trunk = (self.turned.x.abs() - NECK * 0.6).clamp(0.0, SHOULDERS).copysign(self.turned.x) * self.much * free;
        let breath = BREATH * self.calm * free * (self.clock * std::f32::consts::TAU / BREATHES).sin();
        let half = human.spine.len() / 2;
        turn(human, pose, posed, &human.spine[half..], trunk, breath);
        let is = human.turned(posed, head) * AHEAD;
        let aside = around(chest + self.turned.x - heading(is)) * self.much;
        let up = (self.turned.y - is.z.clamp(-1.0, 1.0).asin()) * self.much;
        turn(human, pose, posed, &human.neck, aside, up);
    }
}

/// Turns a row of bones to her left and up, each one a little further than the one that it stands on.
fn turn(human: &Human, pose: &mut Pose, posed: &mut Posed, row: &[u16], aside: f32, up: f32) {
    if row.is_empty() || aside == 0.0 && up == 0.0 {
        return;
    }
    let step = 1.0 / row.len() as f32;
    for bone in row {
        let ahead = (human.turned(posed, *bone) * AHEAD).with_z(0.0).normalize_or(AHEAD);
        let by = Quat::from_rotation_z(aside * step) * Quat::from_axis_angle(ahead.cross(Vec3::Z).normalize_or(Vec3::X), up * step);
        human.stand(pose, posed, *bone, by * posed.bone(*bone).turn);
        pose.place(&human.skeleton, posed);
    }
}

#[cfg(test)]
mod tests {
    use heaven_anim::{LEFT, RIGHT, mannequin};

    use super::*;

    const STEP: f32 = 1.0 / 30.0;

    /// She stands at rest for so many seconds, and gives how she stands at the end.
    fn after(reaction: &mut Reaction, asks: &Reacts, frees: &Frees, seconds: f32) -> (Human, Posed) {
        let human = mannequin::human();
        let mut out = human.place(&human.skeleton.rest());
        for _ in 0..(seconds / STEP) as usize {
            let mut pose = human.skeleton.rest();
            out = human.place(&pose);
            reaction.lay(&human, &mut pose, &mut out, asks, frees, STEP);
        }
        (human, out)
    }

    fn faces(human: &Human, posed: &Posed, bone: u16) -> f32 {
        heading(human.turned(posed, bone) * AHEAD)
    }

    #[test]
    fn she_looks_at_him_and_her_feet_and_busy_hands_stay() {
        let at = |x: f32, y: f32| Reacts { looks: Some(Vec3::new(x, y, 1.6)), ..Default::default() };
        let still = mannequin::human();
        let still = still.place(&still.skeleton.rest());
        // Beside her on her left, which is +X for somebody who faces -Y.
        let (human, posed) = after(&mut Reaction::default(), &at(3.0, 0.0), &Frees::default(), 3.0);
        assert!((faces(&human, &posed, human.head()) - NECK).abs() < 0.05, "{}", faces(&human, &posed, human.head()));
        for bone in [human.leg[LEFT].end, human.leg[RIGHT].end, human.arm[LEFT].end, human.arm[RIGHT].end] {
            assert!(posed.bone(bone).at.distance(still.bone(bone).at) < 1e-4, "only her neck turns while her hands hold something");
        }
        // With free hands her shoulders help, and she comes further round.
        let mut reaction = Reaction::default();
        let frees = Frees { shoulders: true, ..Default::default() };
        let (human, posed) = after(&mut reaction, &at(0.3, 4.0), &frees, 3.0);
        assert!(faces(&human, &posed, human.head()) > NECK + 0.2 && faces(&human, &posed, human.chest()) > 0.2);
        let (human, posed) = after(&mut reaction, &at(-0.3, 4.0), &frees, 1.0);
        assert!(faces(&human, &posed, human.head()) > NECK, "she does not swing round to the other shoulder");
        let (human, posed) = after(&mut reaction, &Reacts::default(), &frees, 3.0);
        assert!(reaction.is_over() && faces(&human, &posed, human.head()).abs() < 0.01, "and then she goes on as she was staged");
    }

    #[test]
    fn a_foot_only_goes_aside_in_the_air() {
        let asks = Reacts { aside: 0.4, ..Default::default() };
        let mut reaction = Reaction::default();
        let stands = Frees { went: STEP, ..Default::default() };
        let (human, before) = after(&mut reaction, &asks, &stands, 1.0);
        let foot = |human: &Human, posed: &Posed, side: usize| posed.bone(human.leg[side].end).at;
        assert_eq!(reaction.feet, [Vec2::ZERO; 2]);
        let (_, one) = after(&mut reaction, &asks, &Frees { lifts: [true, false], ..stands }, 0.7);
        let went = foot(&human, &one, LEFT) - foot(&human, &before, LEFT);
        assert!((went.x - 0.4).abs() < 0.02 && went.y.abs() < 0.01, "her left is +X, and she went {went}");
        assert!(foot(&human, &one, RIGHT).distance(foot(&human, &before, RIGHT)) < 2e-3, "the other one stands");
        after(&mut reaction, &asks, &Frees { lifts: [false, true], ..stands }, 0.7);
        after(&mut reaction, &Reacts::default(), &Frees { lifts: [true; 2], ..stands }, 2.0);
        assert!(reaction.is_over(), "she comes back to her way: {reaction:?}");
    }
}
