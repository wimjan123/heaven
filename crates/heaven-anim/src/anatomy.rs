//! How far joints go for somebody who is not hurt, one axis at a time. A wrist that bends eighty degrees towards the palm is fine, and one
//! that leans half as far towards the thumb is broken, so one number for a whole joint says too little.
//!
//! Everything is in degrees and measured on the bones themselves, whatever axes they have. The numbers are the ones that doctors use for
//! an ordinary adult.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{AHEAD, Human, LEFT, Limb, Posed, grasp, hold::Finger};

/// A hand against its forearm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wrist {
    /// Towards the palm, and less than nothing towards the back of the hand.
    pub bends: f32,
    /// Towards the thumb, and less than nothing towards the little finger.
    pub leans: f32,
    /// How far the forearm is turned from a thumb that points up at a bent elbow: palm up is more, palm down is less than nothing. Nobody
    /// can say it for a straight arm.
    pub twists: Option<f32>,
}

/// A foot against its shin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ankle {
    /// Toes towards the shin, and less than nothing for toes that point.
    pub bends: f32,
    /// The sole looks at the other foot, and less than nothing when it looks away.
    pub tilts: f32,
}

/// The joints of one finger. Straight is 0, and towards the palm is more.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Digit {
    /// The knuckle, up and down and to a side, and to a side from how it is at rest. The first bone of a thumb goes round in a cone instead,
    /// so there it is how far that is from rest, and nothing to a side.
    pub bends: f32,
    pub leans: f32,
    pub middle: f32,
    pub last: f32,
}

/// From where to where each of them goes. The only place where these numbers stand: whoever solves a pose and whoever measures one read
/// them here.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub wrist_bends: [f32; 2],
    pub wrist_leans: [f32; 2],
    pub wrist_twists: [f32; 2],
    pub ankle_bends: [f32; 2],
    pub ankle_tilts: [f32; 2],
    /// An elbow and a knee. Less than nothing is the wrong way.
    pub elbow_bends: [f32; 2],
    pub knee_bends: [f32; 2],
    /// The knuckle, to a side, the middle and the last joint of a finger, see [`Digit`].
    pub finger: [[f32; 2]; 4],
    /// The same for a thumb.
    pub thumb: [[f32; 2]; 4],
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wrist_bends: [-70.0, 80.0],
            wrist_leans: [-30.0, 20.0],
            wrist_twists: [-85.0, 90.0],
            ankle_bends: [-50.0, 20.0],
            ankle_tilts: [-15.0, 35.0],
            elbow_bends: [-8.0, 155.0],
            knee_bends: [-5.0, 155.0],
            finger: [[-30.0, 90.0], [-25.0, 25.0], [0.0, 115.0], [-5.0, 85.0]],
            thumb: [[0.0, 50.0], [0.0, 0.0], [-15.0, 70.0], [-15.0, 85.0]],
        }
    }
}

impl Limits {
    /// The same person in a boot that gives this many degrees ahead, behind and to each side.
    pub fn in_boots(self, ahead: f32, behind: f32, aside: f32) -> Self {
        // Negative allowances mean zero travel. If the boot and ankle do not overlap,
        // lock at the nearest angle the ankle can reach.
        let within = |[from, to]: [f32; 2], [low, high]: [f32; 2]| {
            if !from.is_finite() || !to.is_finite() || from > to {
                return [0.0; 2];
            }
            [low.min(0.0).clamp(from, to), high.max(0.0).clamp(from, to)]
        };
        Self { ankle_bends: within(self.ankle_bends, [-behind, ahead]), ankle_tilts: within(self.ankle_tilts, [-aside, aside]), ..self }
    }

    /// How many degrees a wrist is beyond them, at worst.
    pub fn beyond_wrist(&self, wrist: &Wrist) -> f32 {
        let twist = wrist.twists.map_or(0.0, |it| beyond(it, self.wrist_twists));
        beyond(wrist.bends, self.wrist_bends).max(beyond(wrist.leans, self.wrist_leans)).max(twist)
    }

    /// The knuckle, to a side, the middle and the last joint.
    pub fn of(&self, finger: Finger) -> [[f32; 2]; 4] {
        if finger == Finger::Thumb { self.thumb } else { self.finger }
    }

    /// How many degrees a finger is beyond them where that is worst, and which joint that is.
    pub fn beyond_finger(&self, finger: Finger, digit: &Digit) -> (f32, &'static str) {
        let names = if finger == Finger::Thumb {
            ["root", "root aside", "middle joint", "last joint"]
        } else {
            ["knuckle", "knuckle aside", "middle joint", "last joint"]
        };
        let angles = [digit.bends, digit.leans, digit.middle, digit.last];
        let all = angles.into_iter().zip(self.of(finger)).map(|(it, range)| beyond(it, range)).zip(names);
        all.fold((0.0, names[0]), |worst, it| if it.0 > worst.0 { it } else { worst })
    }

    pub fn beyond_ankle(&self, ankle: &Ankle) -> f32 {
        beyond(ankle.bends, self.ankle_bends).max(beyond(ankle.tilts, self.ankle_tilts))
    }
}

pub(crate) fn beyond(it: f32, [from, to]: [f32; 2]) -> f32 {
    (from - it).max(it - to).max(0.0)
}

/// Straighter than this, in metres that the shoulder is beside the line of the forearm, an elbow says nothing about a twist.
const STRAIGHT: f32 = 0.03;

pub fn wrist(human: &Human, posed: &Posed, side: usize) -> Wrist {
    let [shoulder, elbow, wrist] = human.arm[side].joints(posed);
    let turned = human.turned(posed, human.arm[side].end);
    let [along, thumb, palm] = grasp::ways(human, side).map(|way| turned * way);
    measure_wrist(side, [shoulder, elbow, wrist], [along, thumb, palm])
}

pub(crate) fn measure_wrist(side: usize, [shoulder, elbow, wrist]: [Vec3; 3], [along, thumb, palm]: [Vec3; 3]) -> Wrist {
    let fore = (wrist - elbow).normalize_or(along);
    let twists = twist(side, [shoulder, elbow, wrist], thumb, STRAIGHT);
    Wrist {
        bends: (-fore.dot(palm)).atan2(fore.dot(along)).to_degrees(),
        leans: (-fore.dot(thumb)).atan2(fore.dot(along).hypot(fore.dot(palm))).to_degrees(),
        twists,
    }
}

/// How far a forearm is turned, unless the arm is so straight that its elbow is less than so many metres out of line.
fn twist(side: usize, [shoulder, elbow, wrist]: [Vec3; 3], thumb: Vec3, least: f32) -> Option<f32> {
    let fore = (wrist - elbow).normalize_or(thumb);
    let up = (shoulder - elbow) - fore * (shoulder - elbow).dot(fore);
    (up.length() > least).then(|| {
        let across = thumb - fore * thumb.dot(fore);
        let turn = up.cross(across).dot(fore).atan2(up.dot(across)).to_degrees();
        if side == LEFT { -turn } else { turn }
    })
}

/// How far the forearm would be turned as soon as an arm that is nearly straight bends where it already bends a little, in degrees.
#[must_use]
pub fn twist_when_bent(human: &Human, posed: &Posed, side: usize) -> Option<f32> {
    let arm = human.arm[side];
    let thumb = human.turned(posed, arm.end) * grasp::ways(human, side)[1];
    twist(side, arm.joints(posed), thumb, 1e-3)
}

pub fn ankle(human: &Human, posed: &Posed, side: usize) -> Ankle {
    let [_, knee, ankle] = human.leg[side].joints(posed);
    let turned = human.turned(posed, human.leg[side].end);
    let ahead = human.still.bone(human.ball[side]).at - human.still.bone(human.leg[side].end).at;
    let ahead = turned * ahead.with_z(0.0).normalize_or(AHEAD);
    let up = turned * Vec3::Z;
    let shin = (knee - ankle).normalize_or(up);
    let inside = ahead.cross(up) * if side == LEFT { 1.0 } else { -1.0 };
    Ankle { bends: shin.dot(ahead).atan2(shin.dot(up)).to_degrees(), tilts: shin.dot(inside).atan2(shin.dot(ahead).hypot(shin.dot(up))).to_degrees() }
}

/// How far `to` is turned from `from` around an axis, in degrees.
fn round(from: Vec3, to: Vec3, axis: Vec3) -> f32 {
    from.cross(to).dot(axis).atan2(from.dot(to)).to_degrees()
}

fn limb(human: &Human, posed: &Posed, limb: Limb, ahead: Vec3) -> f32 {
    let rest = limb.joints(&human.still);
    let [upper, lower] = [rest[1] - rest[0], rest[2] - rest[1]].map(|it| it.normalize_or(Vec3::NEG_Z));
    // Bones at rest say which way it bends, unless they are straight.
    let (bent, straight) = (upper.cross(lower), upper.cross(ahead));
    let axis = if bent.length() > 0.05 && bent.dot(straight) > 0.0 { bent } else { straight }.normalize_or(Vec3::X);
    let [a, b, c] = limb.joints(posed);
    round(b - a, c - b, human.turned(posed, limb.root) * axis)
}

/// Degrees that an elbow is bent. Less than nothing is the wrong way.
pub fn elbow(human: &Human, posed: &Posed, side: usize) -> f32 {
    limb(human, posed, human.arm[side], AHEAD)
}

/// The same for a knee.
pub fn knee(human: &Human, posed: &Posed, side: usize) -> f32 {
    limb(human, posed, human.leg[side], -AHEAD)
}

/// How a finger is bent, or nothing for one that misses bones.
pub fn finger(human: &Human, posed: &Posed, side: usize, finger: Finger) -> Option<Digit> {
    let [.., one, two, three] = human.fingers[side][finger.index()][..] else { return None };
    let still = |bone: u16| human.still.bone(bone).at;
    let [along, thumb, palm] = grasp::ways(human, side);
    let hand = human.turned(posed, human.arm[side].end);
    let rest = [still(two) - still(one), still(three) - still(two)].map(|it| it.normalize_or(along));
    // The last bone goes on as the one before it does at rest.
    let now = [human.turned(posed, one) * rest[0], human.turned(posed, two) * rest[1], human.turned(posed, three) * rest[1]];
    let looks = if finger == Finger::Thumb { grasp::opposes(palm, thumb) } else { palm };
    let axis = rest[0].cross(looks).normalize_or(thumb);
    let (bends, leans) = if finger == Finger::Thumb {
        ((hand * rest[0]).angle_between(now[0]).to_degrees(), 0.0)
    } else {
        let ahead = (rest[0] - looks * rest[0].dot(looks)).normalize_or(along);
        let [ahead, beside, down] = [ahead, looks.cross(ahead), looks].map(|way| now[0].dot(hand * way));
        (down.atan2(ahead).to_degrees(), beside.atan2(ahead.hypot(down)).to_degrees())
    };
    let [middle, last] = [(0, one), (1, two)].map(|(joint, bone)| round(now[joint], now[joint + 1], human.turned(posed, bone) * axis));
    Some(Digit { bends, leans, middle, last })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RIGHT, mannequin};
    use glam::Quat;

    #[test]
    fn a_wrist_says_which_way_it_bends_on_both_sides() {
        for human in [mannequin::human(), mannequin::human_turned(mannequin::odd)] {
            for side in [LEFT, RIGHT] {
                let [along, thumb, palm] = grasp::ways(&human, side);
                let hand = human.arm[side].end;
                let still = wrist(&human, &human.place(&human.skeleton.rest()), side);
                let after = |axis: Vec3, degrees: f32| {
                    let mut pose = human.skeleton.rest();
                    let posed = human.place(&pose);
                    human.stand(&mut pose, &posed, hand, Quat::from_axis_angle(axis.normalize(), degrees.to_radians()) * posed.bone(hand).turn);
                    wrist(&human, &human.place(&pose), side)
                };
                let bent = after(along.cross(palm), 40.0);
                assert!((bent.bends - still.bends - 40.0).abs() < 1.0 && (bent.leans - still.leans).abs() < 3.0, "{side} {still:?} {bent:?}");
                let leans = after(along.cross(thumb), 25.0);
                assert!((leans.leans - still.leans - 25.0).abs() < 1.0 && (leans.bends - still.bends).abs() < 3.0, "{side} {still:?} {leans:?}");
                assert!(Limits::default().beyond_wrist(&bent) == 0.0 && Limits::default().beyond_wrist(&leans) > 0.0);
            }
        }
    }

    #[test]
    fn a_palm_that_turns_up_twists_the_same_way_on_both_sides() {
        let human = mannequin::human();
        for side in [LEFT, RIGHT] {
            let arm = human.arm[side];
            let twist = |degrees: f32| {
                let mut pose = human.skeleton.rest();
                let mut posed = human.place(&pose);
                let x = if side == LEFT { 1.0 } else { -1.0 };
                let to = posed.bone(arm.root).at + Vec3::new(0.02 * x, -0.25, -0.27);
                let still = posed.bone(arm.end).turn;
                arm.reach(&human.skeleton, &mut pose, &mut posed, to, still);
                let [_, elbow, wrist_at] = arm.joints(&posed);
                let fore = (wrist_at - elbow).normalize();
                // A thumb that points up, turned about the forearm until the palm looks up.
                let up = (Vec3::Z - fore * fore.z).normalize();
                let palm = Quat::from_axis_angle(fore, -degrees.to_radians() * x) * fore.cross(up) * x;
                let turn = grasp::turned(&human, side, fore, palm) * human.still.bone(arm.end).turn;
                human.stand(&mut pose, &posed, arm.end, turn);
                pose.place(&human.skeleton, &mut posed);
                (wrist(&human, &posed, side).twists.unwrap(), grasp::palm(&human, &posed, side).1)
            };
            let ((flat, _), (up, looks)) = (twist(0.0), twist(70.0));
            // Her elbow is not quite below her shoulder, so a thumb that points up is a little off.
            assert!(flat.abs() < 20.0 && up - flat > 60.0 && looks.z > 0.8, "{side}: {flat} {up} {looks}");
        }
    }

    #[test]
    fn an_ankle_says_which_way_it_bends_on_both_sides() {
        let human = mannequin::human_turned(mannequin::odd);
        for side in [LEFT, RIGHT] {
            let foot = human.leg[side].end;
            let after = |turn: Quat| {
                let mut pose = human.skeleton.rest();
                let posed = human.place(&pose);
                human.stand(&mut pose, &posed, foot, turn * posed.bone(foot).turn);
                ankle(&human, &human.place(&pose), side)
            };
            let still = after(Quat::IDENTITY);
            assert!(still.bends.abs() < 5.0 && still.tilts.abs() < 5.0, "{still:?}");
            // Turning around X to the left brings toes that look along -Y down.
            assert!((after(Quat::from_rotation_x(0.5)).bends - still.bends + 0.5f32.to_degrees()).abs() < 1.5);
            let inwards = Quat::from_rotation_y(if side == LEFT { 0.3 } else { -0.3 });
            assert!((after(inwards).tilts - still.tilts - 0.3f32.to_degrees()).abs() < 1.5, "{:?}", after(inwards));
            assert!(Limits::default().in_boots(12.0, 6.0, 4.0).beyond_ankle(&after(Quat::from_rotation_x(0.5))) > 15.0);
        }
    }
}
