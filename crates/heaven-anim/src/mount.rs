//! Somebody whom something else carries, such as a vehicle. That says where her feet, her hands and her hips are, and her body follows.

use glam::{Mat3, Quat, Vec3};

use crate::{
    AHEAD, Human, LEFT, Limb, Place, Pose, Posed, RIGHT,
    grasp::{self, Shape},
};

/// From the joint of her head to between her eyes, on the axes of the body at rest.
pub const EYES: Vec3 = Vec3::new(0.0, -0.098, 0.082);
/// A limb never goes straighter than this part of its length.
const STRAIGHT: f32 = 0.995;
/// Radians that a shoulder comes along for something that is too far away.
const SHRUGS: f32 = 0.45;

/// A hand around a grip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fist {
    /// The middle of the grip where the hand is.
    pub at: Vec3,
    /// Along the grip, to the side where her thumb is.
    pub thumb: Vec3,
    /// Which way her palm looks.
    pub palm: Vec3,
    /// Half as thick as the grip, in metres.
    pub thick: f32,
    /// Finger closure, independent of the wrist target. Use [`Fist::CLOSED`] for a firm grip.
    pub shape: Shape,
}

impl Fist {
    /// The original mounted grip, with the thumb and index finger a little looser than the others.
    pub const CLOSED: Shape = Shape { grip: 0.97, curl: [-0.16, -0.12, 0.0, 0.05, 0.04], points: false };
}

/// Where a vehicle has somebody, on the axes of the world. A turn is how far that part stands from a body at rest, which faces [`AHEAD`].
/// What there are two of has the left one first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mount {
    /// The middle between both hip joints.
    pub hips: Place,
    pub chest: Quat,
    /// None leaves her head as she had it, so she goes on looking where she looked.
    pub head: Option<Quat>,
    /// When this is there, her whole trunk moves until her eyes are here.
    pub eyes: Option<Vec3>,
    /// Under each heel, on the sole of what she wears.
    pub soles: [Place; 2],
    /// Which way her knees and elbows point.
    pub knees: [Vec3; 2],
    pub elbows: [Vec3; 2],
    pub fists: [Option<Fist>; 2],
    /// From 0, where she does what she did, to 1.
    pub much: f32,
}

/// A turn that brings `from` to `to`, each a way and something beside it.
fn turns(from: [Vec3; 2], to: [Vec3; 2]) -> Quat {
    let frame = |[way, side]: [Vec3; 2]| {
        let side = (side - way * side.dot(way)).normalize_or(way.any_orthonormal_vector());
        Mat3::from_cols(way, side, way.cross(side))
    };
    Quat::from_mat3(&(frame(to) * frame(from).transpose())).normalize()
}

/// Brings the end of a limb to `goal` with its middle towards `side`. Returns by how much it is too short.
fn bend(human: &Human, pose: &mut Pose, posed: &mut Posed, limb: Limb, goal: Vec3, side: Vec3, turn: Quat) -> f32 {
    let still = [limb.root, limb.middle, limb.end].map(|bone| *human.still.bone(bone));
    let own = still[0].turn * limb.pole;
    let [root, middle, _] = limb.joints(posed);
    let (upper, lower) = (root.distance(middle), limb.length(posed) - root.distance(middle));
    let way = (goal - root).normalize_or(Vec3::NEG_Z);
    let asked = goal.distance(root);
    let far = asked.clamp((upper - lower).abs() + 1e-3, (upper + lower) * STRAIGHT);
    let side = (side - way * side.dot(way)).normalize_or(way.any_orthonormal_vector());
    let along = (upper * upper - lower * lower + far * far) / (2.0 * far);
    let joint = way * along + side * (upper * upper - along * along).max(0.0).sqrt();
    // Both bones turn about the same hinge, so neither of them is wrung.
    let hinge = way.cross(side);
    let rows = [(limb.root, still[1].at - still[0].at, joint), (limb.middle, still[2].at - still[1].at, way * far - joint)];
    for (bone, was, now) in rows {
        let (was, now) = (was.normalize(), now.normalize_or(way));
        let turn = turns([was, own], [now, hinge.cross(now)]) * human.still.bone(bone).turn;
        human.stand(pose, posed, bone, turn);
        pose.place(&human.skeleton, posed);
    }
    human.stand(pose, posed, limb.end, turn);
    pose.place(&human.skeleton, posed);
    (asked - far).max(0.0)
}

/// Brings her shoulder towards what her arm is too short for.
fn shrug(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, goal: Vec3) {
    let (arm, collar) = (human.arm[side], human.clavicle[side]);
    let long = arm.length(posed);
    let [root, _, _] = arm.joints(posed);
    let bone = root - posed.bone(collar).at;
    let short = goal.distance(root) - long * STRAIGHT;
    let axis = bone.cross(goal - root);
    if short <= 0.0 || axis.length_squared() < 1e-8 {
        return;
    }
    // Only the share of its way across the bone brings it nearer.
    let across = axis.length() / (bone.length() * goal.distance(root));
    let turn = Quat::from_axis_angle(axis.normalize(), (short / (bone.length() * across.max(0.3))).min(SHRUGS));
    human.stand(pose, posed, collar, turn * posed.bone(collar).turn);
    pose.place(&human.skeleton, posed);
}

/// Where her wrist is and how her hand is turned for a grip.
fn wrist(human: &Human, side: usize, fist: &Fist) -> Place {
    let palm = (fist.palm - fist.thumb * fist.palm.dot(fist.thumb)).normalize_or(Vec3::NEG_Z);
    let along = if side == LEFT { fist.thumb.cross(palm) } else { palm.cross(fist.thumb) };
    let turn = grasp::turned(human, side, along, palm);
    let [ahead, _, own] = grasp::ways(human, side);
    let middle = grasp::middle(human, side);
    // A grip lies where the fingers begin, and not in the middle of the palm.
    let lies = middle + own * fist.thick + ahead * 0.1 * middle.dot(ahead);
    Place::new(fist.at - turn * lies, turn * human.still.bone(human.arm[side].end).turn)
}

/// Puts her there. `posed` is `pose` before and after, and `lift` is how many metres her shoes hold her soles off what she stands on.
/// Returns by how much each leg and each arm is too short, the left one first.
pub fn mount(human: &Human, pose: &mut Pose, posed: &mut Posed, to: &Mount, lift: f32) -> [f32; 4] {
    if to.much <= 0.0 {
        return [0.0; 4];
    }
    let skeleton = human.skeleton.clone();
    let was = (pose.clone(), human.leg.map(|leg| *posed.bone(leg.end)));
    let head = to.head.unwrap_or_else(|| human.turned(posed, human.head()));
    *pose = skeleton.rest();
    let still = |bone: u16| human.still.bone(bone).turn;
    let feet = (to.soles[LEFT].at + to.soles[RIGHT].at) / 2.0;
    let heading = crate::heading(to.hips.turn * AHEAD);
    *pose.bone(human.root) = Place { at: feet, turn: Quat::from_rotation_z(heading) * still(human.root), ..*pose.bone(human.root) };
    pose.place(&skeleton, posed);

    human.stand(pose, posed, human.pelvis, to.hips.turn * still(human.pelvis));
    pose.place(&skeleton, posed);
    for (row, from, until) in [(&human.spine, to.hips.turn, to.chest), (&human.neck, to.chest, head)] {
        for (index, bone) in row.iter().enumerate() {
            let turn = from.slerp(until, (index + 1) as f32 / row.len() as f32);
            human.stand(pose, posed, *bone, turn * still(*bone));
            pose.place(&skeleton, posed);
        }
    }
    let by = match to.eyes {
        Some(eyes) => eyes - (posed.bone(human.head()).at + head * EYES),
        None => to.hips.at - human.hips(posed),
    };
    human.shift(pose, by);
    pose.place(&skeleton, posed);

    let ankles = [LEFT, RIGHT].map(|side| {
        let bone = human.leg[side].end;
        let sole = to.soles[side];
        Place::new(sole.at + sole.turn * Vec3::Z * (human.still.bone(bone).at.z + lift), sole.turn * still(bone))
    });
    let mut short = [0.0; 4];
    for side in [LEFT, RIGHT] {
        short[side] = bend(human, pose, posed, human.leg[side], ankles[side].at, to.knees[side], ankles[side].turn);
        if let Some(fist) = &to.fists[side] {
            let wrist = wrist(human, side, fist);
            shrug(human, pose, posed, side, wrist.at);
            short[2 + side] = bend(human, pose, posed, human.arm[side], wrist.at, to.elbows[side], wrist.turn);
            grasp::close(human, pose, posed, side, &fist.shape, 1.0);
        }
    }
    if to.much < 1.0 {
        // On her way there both feet stay on what they stand on.
        let mut between = was.0;
        between.blend(pose, to.much);
        *pose = between;
        pose.place(&skeleton, posed);
        for side in [LEFT, RIGHT] {
            let goal = was.1[side].blend(&ankles[side], to.much);
            human.leg[side].reach(&skeleton, pose, posed, goal.at, goal.turn);
        }
    }
    short
}

/// How a hand is round something that somebody lifts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Holds {
    /// The wrist, on the axes of the world. Its turn is how far the hand stands from that of a body at rest, which faces [`AHEAD`].
    pub wrist: Place,
    /// From an open hand to a fist, and how much further the index, middle, ring and little finger and the thumb are.
    pub grip: f32,
    pub curl: [f32; 5],
    /// From 0, where the arm hangs, to 1.
    pub much: f32,
}

/// How far the index, middle, ring and little finger go along with a grip, the degrees of a closed joint, and the share of each joint.
const SHARES: [f32; 4] = [0.82, 0.98, 1.08, 1.16];
const FINGER: f32 = 78.0;
const JOINTS: [f32; 3] = [0.85, 1.12, 0.9];
const TIP: f32 = 38.0;

/// Somebody who stands on `feet` and looks from `eyes`, with both arms down. `feet.turn` is where her body faces, against one at rest.
pub fn standing(human: &Human, feet: Place, eyes: Vec3, looks: Quat) -> Mount {
    let aside = |side: usize| Vec3::X * if side == LEFT { 1.0 } else { -1.0 };
    Mount {
        hips: Place::new(feet.at + Vec3::Z * human.hips(&human.still).z, feet.turn),
        chest: feet.turn,
        head: Some(looks),
        eyes: Some(eyes),
        soles: [LEFT, RIGHT].map(|side| Place::new(feet.at + feet.turn * aside(side) * 0.1, feet.turn)),
        knees: [feet.turn * AHEAD; 2],
        elbows: [LEFT, RIGHT].map(|side| feet.turn * (aside(side) * 0.45 - AHEAD * 0.3 - Vec3::Z)),
        fists: [None; 2],
        much: 1.0,
    }
}

/// Lets an arm hang beside her.
fn hang(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, chest: Quat) {
    let arm = human.arm[side];
    let [root, _, end] = arm.joints(&human.still);
    let rest = (end - root).normalize_or(Vec3::NEG_Z);
    let down = (Vec3::NEG_Z + rest.with_z(0.0) * 0.18 + AHEAD * 0.12).normalize();
    let turn = chest * Quat::from_rotation_arc(rest, down);
    let long = arm.length(posed) * 0.985;
    let goal = arm.joints(posed)[0] + turn * rest * long;
    bend(human, pose, posed, arm, goal, chest * -AHEAD, turn * human.still.bone(arm.end).turn);
}

/// Brings her hands to what she lifts, over how she is already. An arm without anything hangs down when `hangs` says so.
pub fn hold(human: &Human, pose: &mut Pose, posed: &mut Posed, hands: &[Option<Holds>; 2], chest: Quat, hangs: bool) {
    for side in [LEFT, RIGHT] {
        if hangs {
            hang(human, pose, posed, side, chest);
        }
        let Some(hand) = hands[side].as_ref().filter(|it| it.much > 0.0) else { continue };
        let before = pose.clone();
        let arm = human.arm[side];
        let turn = hand.wrist.turn;
        let elbow = chest * (Vec3::X * if side == LEFT { 0.5 } else { -0.5 } - AHEAD * 0.2 - Vec3::Z);
        shrug(human, pose, posed, side, hand.wrist.at);
        bend(human, pose, posed, arm, hand.wrist.at, elbow, turn * human.still.bone(arm.end).turn);
        fold(human, pose, posed, side, hand);
        if hand.much < 1.0 {
            let mut between = before;
            between.blend(pose, hand.much);
            *pose = between;
            pose.place(&human.skeleton, posed);
        }
    }
}

/// Bends each joint of a hand about its own axis, as the staging does.
fn fold(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, hand: &Holds) {
    let [_, _, palm] = grasp::ways(human, side);
    let still = |bone: u16| human.still.bone(bone);
    let own = human.turned(posed, human.arm[side].end);
    for (finger, bones) in human.fingers[side].iter().enumerate() {
        let joints = &bones[bones.len().saturating_sub(3)..];
        let thumb = finger == 0;
        // The thumb comes first in a body and last in a grip.
        let closed = hand.grip * if thumb { 1.0 } else { SHARES[finger - 1] } + hand.curl[if thumb { 4 } else { finger - 1 }];
        let bend = closed.clamp(0.0, if thumb { 1.8 } else { 1.1 }) * if thumb { TIP } else { FINGER };
        let mut turn = own;
        for (index, bone) in joints.iter().enumerate() {
            let along = match joints.get(index + 1) {
                Some(next) => still(*next).at - still(*bone).at,
                None => still(*bone).at - still(joints[index.max(1) - 1]).at,
            };
            let share = if !thumb { JOINTS[index] } else { f32::from(u8::from(index < 2)) };
            turn *= Quat::from_axis_angle(along.cross(palm).normalize_or(Vec3::X), (bend * share).to_radians());
            human.stand(pose, posed, *bone, turn * still(*bone).turn);
            pose.place(&human.skeleton, posed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mannequin;

    #[test]
    fn a_hand_goes_to_what_she_lifts_and_the_other_arm_hangs() {
        let human = mannequin::human();
        let turn = Quat::from_rotation_z(0.7);
        let tall = human.still.bone(human.head()).at.z + EYES.z;
        let eyes = Vec3::new(2.0, 1.0, tall + 0.4);
        let feet = Place::new(Vec3::new(2.0, 1.0, 0.4), turn);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        mount(&human, &mut pose, &mut posed, &standing(&human, feet, eyes, turn), 0.0);
        let ahead = turn * AHEAD;
        let at = eyes + ahead * 0.35 - Vec3::Z * 0.1;
        let wrist = Place::new(at, turn);
        let hands = [None, Some(Holds { wrist, grip: 0.4, curl: [0.0; 5], much: 1.0 })];
        hold(&human, &mut pose, &mut posed, &hands, turn, true);
        assert!(posed.bone(human.arm[RIGHT].end).at.distance(at) < 0.02, "{} and not {at}", posed.bone(human.arm[RIGHT].end).at);
        assert!(human.turned(&posed, human.arm[RIGHT].end).angle_between(turn) < 0.02);
        let [shoulder, _, hand] = human.arm[LEFT].joints(&posed);
        assert!(shoulder.z - hand.z > 0.8 * human.arm[LEFT].length(&posed), "the other one hangs down");
        assert!(human.sole(&posed, LEFT)[0].z - 0.4 < 0.02, "she stands on the floor");
        let tip = |human: &Human, posed: &Posed| posed.bone(*human.fingers[RIGHT][2].last().unwrap()).at.distance(at);
        let closed = tip(&human, &posed);
        hold(&human, &mut pose, &mut posed, &[None, Some(Holds { wrist, grip: 0.0, curl: [0.0; 5], much: 1.0 })], turn, true);
        assert!(closed < tip(&human, &posed) - 0.005, "a grip brings the fingers nearer to the wrist");
    }

    fn rides(human: &Human) -> Mount {
        let tall = human.hips(&human.still).z;
        let turn = Quat::from_rotation_z(0.8);
        let side = |side: usize| if side == LEFT { 1.0 } else { -1.0 };
        let both = [LEFT, RIGHT];
        Mount {
            hips: Place::new(turn * Vec3::new(0.0, 0.1, tall - 0.12), turn * Quat::from_rotation_x(0.2)),
            chest: turn * Quat::from_rotation_x(0.5),
            head: Some(turn),
            eyes: None,
            soles: both.map(|it| Place::new(turn * Vec3::new(0.13 * side(it), 0.0, 0.0), turn)),
            knees: [turn * AHEAD; 2],
            elbows: both.map(|it| turn * Vec3::new(side(it), 0.6, -0.5)),
            fists: both.map(|it| {
                Some(Fist {
                    at: turn * Vec3::new(0.3 * side(it), -0.35, tall + 0.05),
                    thumb: Vec3::Z,
                    palm: turn * Vec3::X * -side(it),
                    thick: 0.016,
                    shape: Fist::CLOSED,
                })
            }),
            much: 1.0,
        }
    }

    #[test]
    fn feet_and_hands_are_where_the_vehicle_has_them() {
        let human = mannequin::human();
        let to = rides(&human);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let short = mount(&human, &mut pose, &mut posed, &to, 0.0);
        assert!(short.iter().all(|it| *it < 1e-3), "{short:?}");
        for side in [LEFT, RIGHT] {
            assert!(human.sole(&posed, side)[0].distance(to.soles[side].at) < 1e-3);
            // The grip lies in the hand, and the knee before the line from hip to ankle.
            let fist = to.fists[side].unwrap();
            let (palm, looks) = grasp::palm(&human, &posed, side);
            assert!((fist.at - palm).length() < 0.035 && looks.dot(fist.palm) > 0.99, "{palm} {looks}");
            let [hip, knee, ankle] = human.leg[side].joints(&posed);
            assert!((knee - (hip + ankle) / 2.0).dot(to.knees[side]) > 0.05);
            let thumb = human.turned(&posed, human.arm[side].end) * grasp::ways(&human, side)[1];
            assert!(thumb.dot(fist.thumb) > 0.99, "{thumb}");
        }
        assert!(human.hips(&posed).distance(to.hips.at) < 1e-3);
    }

    #[test]
    fn opening_one_finger_keeps_the_arm_and_other_fingers_in_place() {
        let human = mannequin::human();
        let mut to = rides(&human);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        mount(&human, &mut pose, &mut posed, &to, 0.0);
        let closed = posed.clone();
        let fist = to.fists[LEFT].as_mut().unwrap();
        fist.shape.curl[1] = -fist.shape.grip;
        mount(&human, &mut pose, &mut posed, &to, 0.0);
        for side in [LEFT, RIGHT] {
            assert_eq!(human.arm[side].joints(&posed), human.arm[side].joints(&closed));
            let before = grasp::tips(&human, &closed, side);
            for (finger, tip) in grasp::tips(&human, &posed, side).into_iter().enumerate() {
                let change = tip.distance(before[finger]);
                if side == LEFT && finger == 1 {
                    let wrist = posed.bone(human.arm[side].end).at;
                    assert!(tip.distance(wrist) > before[finger].distance(wrist) + 0.01);
                } else {
                    assert!(change < 1e-5);
                }
            }
        }
    }

    #[test]
    fn a_shoulder_comes_along_for_a_grip_that_is_too_far() {
        let human = mannequin::human();
        let reaches = |ahead: f32| {
            let mut to = rides(&human);
            let way = to.hips.turn * AHEAD;
            to.fists[RIGHT].as_mut().unwrap().at += way * ahead;
            let mut pose = human.skeleton.rest();
            let mut posed = human.place(&pose);
            let short = mount(&human, &mut pose, &mut posed, &to, 0.0)[2 + RIGHT];
            (short, human.turned(&posed, human.clavicle[RIGHT]).angle_between(human.turned(&posed, human.clavicle[LEFT])))
        };
        let far = (0..60).map(|it| it as f32 * 0.01).take_while(|it| reaches(*it).1 < 1e-3).count() as f32 * 0.01;
        assert!((0.02..0.5).contains(&far), "{far}");
        assert!(reaches(far + 0.02).0 < 2e-3, "{:?} at {far}", reaches(far + 0.02));
        assert!(reaches(far + 0.5).1 < SHRUGS + 0.01, "it stays on her");
    }

    #[test]
    fn the_eyes_are_where_the_camera_is() {
        let human = mannequin::human();
        let eyes = Vec3::new(0.1, -0.2, 1.5);
        let to = Mount { eyes: Some(eyes), ..rides(&human) };
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        mount(&human, &mut pose, &mut posed, &to, 0.0);
        assert!((posed.bone(human.head()).at + to.head.unwrap() * EYES).distance(eyes) < 1e-3);
    }

    #[test]
    fn nobody_moves_before_it_has_her_and_feet_stay_down_halfway() {
        let human = mannequin::human();
        let first = human.skeleton.rest();
        let (mut pose, mut posed) = (first.clone(), human.place(&first));
        mount(&human, &mut pose, &mut posed, &Mount { much: 0.0, ..rides(&human) }, 0.0);
        assert_eq!(pose, first);
        let to = Mount { much: 0.5, ..rides(&human) };
        mount(&human, &mut pose, &mut posed, &to, 0.0);
        assert!([LEFT, RIGHT].iter().all(|side| human.sole(&posed, *side)[0].z.abs() < 0.02));
    }
}
