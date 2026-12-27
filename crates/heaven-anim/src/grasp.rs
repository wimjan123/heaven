//! Hands: where a palm is and how it stands, and fingers that close around something. [`crate::whole`] brings a hand there. Nobody
//! recorded this, so it works for every body and every counter.

use glam::{Mat3, Quat, Vec3};

use crate::{AHEAD, Human, LEFT, Pose, Posed, RIGHT, clear::HandShape, hold::Finger, walk::smooth};

/// Metres from the last joint of each finger to its end, thumb first, for a hand that is [`HAND`] long. From the same hands, within 2 mm.
const TIPS: [f32; 5] = [0.029, 0.024, 0.024, 0.021, 0.022];
/// Radians that the three joints of a finger bend when it is closed, and those of a thumb.
const BENDS: [f32; 3] = [0.75, 0.95, 0.6];
const THUMB: [f32; 3] = [0.15, 0.4, 0.45];

/// How a hand closes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    /// How far the fingers are closed, from 0 to 1.
    pub grip: f32,
    /// How much further the thumb, index, middle, ring and little finger are.
    pub curl: [f32; 5],
    /// The first finger stays straight, to press something.
    pub points: bool,
}

/// The way the fingers point, the side of the thumb and the way the palm looks, of a hand at rest on the axes of the body. Unlike [`axes`]
/// the second one is on the side of the thumb for both hands, so those of a right hand are the mirror image of those of a left one.
pub fn ways(human: &Human, side: usize) -> [Vec3; 3] {
    let [along, across, palm] = axes(human, side);
    let first = |finger: usize| human.fingers[side][finger].iter().rev().nth(2).map_or(Vec3::ZERO, |it| human.still.bone(*it).at);
    [along, if across.dot(first(1) - first(4)) < 0.0 { -across } else { across }, palm]
}

/// The way the fingers point, a way square to both others and the way the palm looks, of a hand at rest. They make a turn, so the second
/// one is on the side of the thumb of a left hand and on the other side of a right one. [`ways`] always has the side of the thumb.
fn axes(human: &Human, side: usize) -> [Vec3; 3] {
    let at = |bone: u16| human.still.bone(bone).at;
    let first = |finger: usize| human.fingers[side][finger].iter().rev().nth(2).map_or(at(human.arm[side].end), |it| at(*it));
    let along = (first(2) - at(human.arm[side].end)).normalize_or(Vec3::NEG_Z);
    let across = (first(1) - first(4)).normalize_or(AHEAD);
    let palm = along.cross(across).normalize_or(Vec3::NEG_Z);
    // At rest the arms hang a little out, and the palms look down.
    let palm = if palm.z > 0.0 { -palm } else { palm };
    [along, palm.cross(along), palm]
}

fn frame(along: Vec3, palm: Vec3) -> Mat3 {
    let along = along.normalize_or(AHEAD);
    let palm = (palm - along * palm.dot(along)).normalize_or(Vec3::NEG_Z);
    Mat3::from_cols(along, palm.cross(along), palm)
}

/// The middle of the palm, and which way it looks.
pub fn palm(human: &Human, posed: &Posed, side: usize) -> (Vec3, Vec3) {
    let hand = human.arm[side].end;
    let turned = human.turned(posed, hand);
    (posed.bone(hand).at + turned * middle(human, side), turned * axes(human, side)[2])
}

/// How large a hand is against one that is [`HAND`] long, from the wrist to the end of the middle finger. Every size of a hand follows from
/// this, here and in [`crate::clear`].
pub fn size(human: &Human, side: usize) -> f32 {
    let still = |bone: u16| human.still.bone(bone).at;
    match human.fingers[side][Finger::Middle.index()][..] {
        [.., last] => still(last).distance(still(human.arm[side].end)) / (HAND - TIPS[Finger::Middle.index()]),
        _ => 1.0,
    }
}

/// From the last joint of a finger to its end, on the axes of the body at rest. It goes on as the bone before it does.
pub fn end(human: &Human, side: usize, finger: Finger) -> Vec3 {
    let [.., before, last] = human.fingers[side][finger.index()][..] else { return Vec3::ZERO };
    (human.still.bone(last).at - human.still.bone(before).at).normalize_or_zero() * TIPS[finger.index()] * size(human, side)
}

/// Where each finger ends, thumb first.
pub fn tips(human: &Human, posed: &Posed, side: usize) -> [Vec3; 5] {
    Finger::ALL.map(|finger| match human.fingers[side][finger.index()][..] {
        [.., _, last] => posed.bone(last).at + human.turned(posed, last) * end(human, side, finger),
        _ => posed.bone(human.arm[side].end).at,
    })
}

/// The soft part of a finger that touches things.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pad {
    /// On the skin.
    pub at: Vec3,
    /// Out of the finger.
    pub out: Vec3,
    /// From the bone to the skin, in metres.
    pub deep: f32,
}

/// Metres from the bone to the skin of each pad, thumb first, for a hand that is [`HAND`] long from the wrist to the end of its middle finger.
const PADS: [f32; 5] = [0.0095, 0.0075, 0.0078, 0.0073, 0.0063];
const HAND: f32 = 0.182;
/// How far a pad is from the last joint of its finger to the end of it, as a share.
const PAD: f32 = 0.55;
/// Which way the pad of a thumb looks at rest: into the palm and towards the little finger.
const OPPOSES: [f32; 2] = [0.55, -0.83];

/// Which way the pad of a thumb looks at rest, out of the ways of its hand.
pub(crate) fn opposes(palm: Vec3, thumb: Vec3) -> Vec3 {
    palm * OPPOSES[0] + thumb * OPPOSES[1]
}

/// The pulp wraps around the sides of a fingertip. A pair of adjacent fingers pinches with these edges.
/// Estimate which part bears the load from the bank of the knuckle, without needing the object or a target.
/// A small incidental bank leaves the contact in the middle. At 14 degrees it is on the side.
pub(crate) fn bearing(normal: Vec3, way: Vec3, thumb: Vec3, bank: f32) -> Vec3 {
    let edge = (bank.abs() - 0.09) / 0.15;
    let angle = bank.signum() * smooth(edge) * 1.26;
    let side = normal.cross(way).normalize_or(thumb);
    let toward = side * side.dot(thumb).signum();
    normal * angle.cos() - toward * angle.sin()
}

/// Where the pad of a finger is. Two fingertips facing each other use the closest
/// points on their rounded ends. A flat press or side grip uses the body of the pad.
pub fn pad(human: &Human, posed: &Posed, side: usize, finger: Finger) -> Pad {
    let own = flat_pad(human, posed, side, finger);
    if !matches!(finger, Finger::Thumb | Finger::Index | Finger::Middle) || own.deep <= 0.0 {
        return own;
    }
    let cap = |f: Finger, pad: Pad| {
        let bone = *human.fingers[side][f.index()].last()?;
        let end = human.turned(posed, bone) * end(human, side, f);
        let way = end.try_normalize()?;
        Some((posed.bone(bone).at + way * (end.length() - pad.deep), way))
    };
    let Some((at, way)) = cap(finger, own) else { return own };
    let mut best = own;
    let mut nearest = f32::INFINITY;
    for other in [Finger::Thumb, Finger::Index, Finger::Middle] {
        if (finger == Finger::Thumb) == (other == Finger::Thumb) {
            continue;
        }
        let pad = flat_pad(human, posed, side, other);
        let Some((to, along)) = cap(other, pad) else { continue };
        let gap = at.distance(to);
        if gap >= nearest || gap > 2.1 * (own.deep + pad.deep) {
            continue;
        }
        let out = (to - at).normalize_or_zero();
        if out.dot(way) > 0.1 && -out.dot(along) > 0.1 && out.dot(own.out) > 0.7 && -out.dot(pad.out) > 0.7 {
            best = Pad { at: at + own.deep * out, out, deep: own.deep };
            nearest = gap;
        }
    }
    best
}

pub(crate) fn flat_pad(human: &Human, posed: &Posed, side: usize, finger: Finger) -> Pad {
    let index = finger.index();
    let bones = &human.fingers[side][index];
    let [along, thumb, palm] = ways(human, side);
    let wrist = human.arm[side].end;
    let [.., _, last] = bones[..] else {
        return Pad { at: posed.bone(wrist).at, out: human.turned(posed, wrist) * palm, deep: 0.0 };
    };
    let still = |bone: u16| human.still.bone(bone).at;
    let end = end(human, side, finger);
    let way = end.normalize_or(along);
    let looks = if finger == Finger::Thumb { opposes(palm, thumb) } else { palm };
    let turned = human.turned(posed, last);
    let mut normal = (looks - way * looks.dot(way)).normalize_or(palm);
    if finger != Finger::Thumb
        && let [.., first, second, _] = bones[..]
    {
        let axis = palm.cross(still(second) - still(first)).normalize_or(thumb);
        let axis = axis * axis.dot(thumb).signum();
        let knuckle = human.turned(posed, wrist).conjugate() * human.turned(posed, first);
        normal = bearing(normal, way, thumb, (knuckle * axis).dot(palm));
    }
    let out = turned * normal;
    let deep = PADS[index] * size(human, side);
    Pad { at: posed.bone(last).at + turned * end * PAD + out * deep, out, deep }
}

/// From the wrist to the middle of the palm at rest, as deep as something flat gets that lies on the hand: on the mound of the thumb, and so
/// a little off the hollow behind the knuckles. It is the skin of [`HandShape`], so a hand never lies in what it lies on.
pub fn middle(human: &Human, side: usize) -> Vec3 {
    let at = |bone: u16| human.still.bone(bone).at;
    let wrist = at(human.arm[side].end);
    let knuckle = human.fingers[side][2].iter().rev().nth(2).map_or(Vec3::ZERO, |it| at(*it) - wrist);
    let palm = axes(human, side)[2];
    let hand = HandShape::of(human, &human.still, side);
    let deep = hand.palm().iter().flat_map(|it| [it.from, it.to].map(|end| (end - wrist).dot(palm) + it.radius)).fold(0.0, f32::max);
    let out = knuckle * 0.85;
    out + palm * (deep - out.dot(palm))
}

/// From the wrist to what goes to a goal, on the axes of a hand at rest: the palm as it lies on something flat, or the end of the first finger when
/// that points.
pub(crate) fn meets(human: &Human, side: usize, shape: &Shape) -> Vec3 {
    let bones = &human.fingers[side][1];
    if !shape.points || bones.len() < 3 {
        return middle(human, side);
    }
    let still = |bone: u16| human.still.bone(bone).at;
    let [along, _, palm] = axes(human, side);
    let flex = along.cross(palm).normalize_or(Vec3::X);
    let first = bones.len() - 3;
    let mut at = still(bones[first]) - still(human.arm[side].end);
    let mut sum = 0.0;
    for joint in 0..3 {
        sum += BENDS[joint] * closes(shape, 1);
        let bone = match bones.get(first + joint + 1) {
            Some(next) => still(*next) - still(bones[first + joint]),
            None => end(human, side, Finger::Index),
        };
        at += Quat::from_axis_angle(flex, sum) * bone;
    }
    at
}

/// Fingers that hang as loosely or as closed as `grip` says, for a recording whose hands are flat.
pub fn curl(human: &Human, poses: &mut [Pose], grip: f32) {
    let shape = Shape { grip, curl: [0.0, -0.12, 0.0, 0.08, 0.14], points: false };
    for pose in poses {
        let mut posed = human.place(pose);
        for side in [LEFT, RIGHT] {
            close(human, pose, &mut posed, side, &shape, 0.85);
        }
    }
}

/// How far a finger closes, thumb first.
fn closes(shape: &Shape, finger: usize) -> f32 {
    if shape.points { [0.8, 0.05, 0.95, 1.0, 1.0][finger] + shape.curl[finger] } else { shape.grip + shape.curl[finger] }
}

/// How a hand stands that points its fingers and its palm that way, against how it hangs at rest.
pub fn turned(human: &Human, side: usize, fingers: Vec3, palm: Vec3) -> Quat {
    let [along, across, own] = axes(human, side);
    Quat::from_mat3(&(frame(fingers, palm) * Mat3::from_cols(along, across, own).transpose()))
}

/// Closes the fingers of a hand as it stands now.
pub fn close(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, shape: &Shape, much: f32) {
    let much = much.clamp(0.0, 1.0);
    let [along, _, palm] = axes(human, side);
    let turn = human.turned(posed, human.arm[side].end);
    let flex = turn * along.cross(palm);
    for (finger, bones) in human.fingers[side].iter().enumerate() {
        let bends = if finger == 0 { THUMB } else { BENDS };
        let closes = closes(shape, finger);
        // The bones of the palm itself stay as they are.
        let first = bones.len().saturating_sub(3);
        let mut sum = 0.0;
        for (bone, bend) in bones[first..].iter().zip(bends) {
            sum += bend * closes * smooth(much * 1.3);
            let tip = Quat::from_axis_angle(flex.normalize_or(Vec3::X), sum);
            let straight = turn * human.still.bone(*bone).turn;
            let loose = posed.bone(*bone).turn;
            human.stand(pose, posed, *bone, loose.slerp(if loose.dot(tip * straight) < 0.0 { -(tip * straight) } else { tip * straight }, smooth(much)));
            pose.place(&human.skeleton, posed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mannequin;

    #[test]
    fn the_side_of_the_thumb_is_where_the_thumb_is_on_both_hands() {
        let human = mannequin::human();
        let posed = human.place(&human.skeleton.rest());
        for side in [LEFT, RIGHT] {
            let [_, thumb, palm] = ways(&human, side);
            let wrist = human.still.bone(human.arm[side].end).at;
            assert!((human.still.bone(human.fingers[side][0][2]).at - wrist).dot(thumb) > 0.03, "{side}");
            // The pad of a thumb looks at the fingers, or it could not hold anything against them.
            let looks = pad(&human, &posed, side, Finger::Thumb).out;
            assert!(looks.dot(-thumb) > 0.4 && looks.dot(palm) > 0.0, "{side}: {looks}");
        }
    }

    #[test]
    fn a_pad_lies_on_the_palm_side_of_its_finger_and_goes_along_when_that_bends() {
        let human = mannequin::human();
        for side in [LEFT, RIGHT] {
            let mut pose = human.skeleton.rest();
            let mut posed = human.place(&pose);
            let open = pad(&human, &posed, side, Finger::Index);
            let (palm_at, palm) = palm(&human, &posed, side);
            assert!(open.out.dot(palm) > 0.95 && (0.006..0.009).contains(&open.deep), "{open:?}");
            close(&human, &mut pose, &mut posed, side, &Shape { grip: 0.8, ..Shape::default() }, 1.0);
            let shut = pad(&human, &posed, side, Finger::Index);
            assert!(shut.at.distance(palm_at) < 0.7 * open.at.distance(palm_at) && shut.out.dot(palm) < 0.0, "{shut:?}");
        }
    }
}
