//! Somebody who sits down, sits and gets up again. What her body does by itself goes on: she breathes and shifts as she did when she stood.
//! Only her hips go to the seat, with her back over them, and her feet to where they rest.

use glam::{Quat, Vec3};

use crate::{Human, LEFT, Pose, Posed, RIGHT, walk::smooth};

/// Radians that a trunk comes ahead halfway, because nobody sits down with her weight behind her feet, and a little more to get up.
const BOWS: [f32; 2] = [0.62, 0.72];
/// Metres that a foot comes up when it goes to its place, and from which part of the way until which one each of them goes.
const LIFTS: f32 = 0.07;
const STEPS: [[f32; 2]; 2] = [[0.3, 0.75], [0.5, 0.98]];
/// How much of the lean of the hips the back takes over, and the head gives back.
const BACK: f32 = 0.55;

#[derive(Clone, Copy, Debug)]
pub struct Seat {
    /// The middle between both hip joints on the seat, and where each sole rests on the floor, the left one first.
    pub hips: Vec3,
    pub soles: [Vec3; 2],
    /// Which way she faces there, level.
    pub ahead: Vec3,
    /// Radians that her back leans ahead there. Less than 0 is against a back.
    pub leans: f32,
    /// How far she is on her way down, from 0 to 1, and whether she gets up.
    pub much: f32,
    pub rises: bool,
}

/// Brings a pose that stands down to a seat. `posed` is `pose` before and after.
pub fn sit(human: &Human, pose: &mut Pose, posed: &mut Posed, seat: &Seat) {
    if seat.much <= 0.0 {
        return;
    }
    let skeleton = human.skeleton.clone();
    let much = smooth(seat.much);
    let side = seat.ahead.cross(Vec3::Z).normalize_or(Vec3::X);
    let ankles = human.leg.map(|leg| *posed.bone(leg.end));
    let floors = [LEFT, RIGHT].map(|side| human.sole(posed, side)[0]);
    let bows = BOWS[usize::from(seat.rises)] * (std::f32::consts::PI * smooth(seat.much)).sin().max(0.0).powf(1.3);
    // Back first and then down, and up from over her feet.
    let from = human.hips(posed);
    let flat = from.lerp(seat.hips, smooth(seat.much * 1.12));
    let to = flat.with_z(from.z + (seat.hips.z - from.z) * smooth((seat.much - 0.06) / 0.9));
    let lean = |radians: f32| Quat::from_axis_angle(side, -radians);
    // Hips on a seat roll back, and the waist takes that up again.
    let tips = seat.leans * much + bows;
    let hips = lean(tips * (1.0 - BACK) - 0.16 * much);
    let head = posed.bone(human.head()).turn;
    let turn = hips * posed.bone(human.pelvis).turn;
    human.stand(pose, posed, human.pelvis, turn);
    pose.place(&skeleton, posed);
    human.shift(pose, to - human.hips(posed));
    pose.place(&skeleton, posed);
    let count = human.spine.len().max(1) as f32;
    for bone in &human.spine {
        let turn = lean((tips * BACK + 0.16 * much) / count) * Quat::IDENTITY;
        // Each of them carries the ones above it along.
        let turn = turn * posed.bone(*bone).turn;
        human.stand(pose, posed, *bone, turn);
        pose.place(&skeleton, posed);
    }
    // She goes on looking where she looked, as far as a neck does that.
    let off = head * posed.bone(human.head()).turn.conjugate();
    let off = if off.w < 0.0 { -off } else { off };
    let necks = human.neck.len().max(1) as f32;
    for bone in &human.neck {
        let turn = Quat::IDENTITY.slerp(off, 1.0 / necks) * posed.bone(*bone).turn;
        human.stand(pose, posed, *bone, turn);
        pose.place(&skeleton, posed);
    }
    for foot in [LEFT, RIGHT] {
        let [first, last] = STEPS[foot];
        let gone = smooth((seat.much - first) / (last - first));
        let up = Vec3::Z * LIFTS * (std::f32::consts::PI * gone).sin();
        let goal = ankles[foot].at + (seat.soles[foot] - floors[foot]) * gone + up;
        let leg = human.leg[foot];
        let longest = leg.longest(posed);
        leg.reach_within(&skeleton, pose, posed, goal, ankles[foot].turn, longest, 0.004);
    }
}

/// Radians that somebody leans who steps over an edge, and metres that she goes through her knees.
const REACHES: f32 = 0.24;
const DIPS: f32 = 0.075;

/// Somebody who steps over an edge: she leans to where she goes and goes through her knees a little, with both feet where they are. `much` is
/// from 0 to 1.
pub fn balance(human: &Human, pose: &mut Pose, posed: &mut Posed, to: Vec3, much: f32) {
    if much <= 0.0 {
        return;
    }
    let skeleton = human.skeleton.clone();
    let axis = to.with_z(0.0).cross(Vec3::Z).normalize_or(Vec3::X);
    let ankles = human.leg.map(|leg| *posed.bone(leg.end));
    let head = posed.bone(human.head()).turn;
    let count = human.spine.len().max(1) as f32;
    let lean = Quat::from_axis_angle(axis, -REACHES * much / (count + 1.0));
    human.stand(pose, posed, human.pelvis, lean * posed.bone(human.pelvis).turn);
    human.shift(pose, Vec3::NEG_Z * DIPS * much);
    pose.place(&skeleton, posed);
    for bone in &human.spine {
        let turn = lean * posed.bone(*bone).turn;
        human.stand(pose, posed, *bone, turn);
        pose.place(&skeleton, posed);
    }
    // Her eyes stay where they were.
    let off = head * posed.bone(human.head()).turn.conjugate();
    let off = if off.w < 0.0 { -off } else { off };
    for bone in &human.neck {
        let turn = Quat::IDENTITY.slerp(off, 0.7 / human.neck.len().max(1) as f32) * posed.bone(*bone).turn;
        human.stand(pose, posed, *bone, turn);
        pose.place(&skeleton, posed);
    }
    for (leg, ankle) in human.leg.iter().zip(ankles) {
        let longest = leg.longest(posed);
        leg.reach_within(&skeleton, pose, posed, ankle.at, ankle.turn, longest, 0.004);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AHEAD, Place, Skeleton};

    /// Only the bones that a human has, about as long as they are.
    fn somebody() -> Human {
        let mut names: Vec<String> = Vec::new();
        let (mut parents, mut places) = (Vec::new(), Vec::new());
        let mut bone = |name: &str, parent: Option<&str>, at: [f32; 3]| {
            let parent = parent.map(|it| names.iter().position(|name| name == it).unwrap() as u16);
            names.push(name.into());
            parents.push(parent);
            places.push(Place::new(Vec3::from(at), Quat::IDENTITY));
        };
        bone("root", None, [0.0; 3]);
        bone("pelvis", Some("root"), [0.0, 0.0, 0.95]);
        for (index, name) in ["spine_01", "spine_02", "spine_03"].iter().enumerate() {
            bone(name, Some(["pelvis", "spine_01", "spine_02"][index]), [0.0, 0.0, 0.12]);
        }
        bone("neck_01", Some("spine_03"), [0.0, 0.0, 0.2]);
        bone("head", Some("neck_01"), [0.0, 0.0, 0.1]);
        for (side, x) in [("l", 1.0), ("r", -1.0)] {
            let of = |name: &str| format!("{name}_{side}");
            bone(&of("clavicle"), Some("spine_03"), [0.03 * x, 0.0, 0.15]);
            bone(&of("upperarm"), Some(&of("clavicle")), [0.15 * x, 0.0, 0.0]);
            bone(&of("lowerarm"), Some(&of("upperarm")), [0.05 * x, 0.01, -0.27]);
            bone(&of("hand"), Some(&of("lowerarm")), [0.02 * x, -0.02, -0.25]);
            bone(&of("thigh"), Some("pelvis"), [0.09 * x, 0.0, -0.05]);
            bone(&of("calf"), Some(&of("thigh")), [0.0, -0.01, -0.41]);
            bone(&of("foot"), Some(&of("calf")), [0.0, 0.01, -0.41]);
            bone(&of("ball"), Some(&of("foot")), [0.0, -0.14, -0.06]);
        }
        Human::of(&Skeleton::new(names, parents, places).unwrap()).unwrap()
    }

    #[test]
    fn whoever_steps_over_an_edge_leans_and_keeps_her_feet() {
        let human = somebody();
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let (feet, chest) = ([LEFT, RIGHT].map(|side| human.sole(&posed, side)[0]), posed.bone(human.chest()).at);
        balance(&human, &mut pose, &mut posed, AHEAD, 1.0);
        let now = posed.bone(human.chest()).at;
        assert!((now - chest).dot(AHEAD) > 0.03 && now.z < chest.z - 0.05, "{chest} and then {now}");
        assert!((0..2).all(|side| human.sole(&posed, side)[0].distance(feet[side]) < 0.01));
    }

    #[test]
    fn she_sits_down_without_a_jump_and_her_feet_come_to_rest() {
        let human = somebody();
        let seat = |much: f32| Seat {
            hips: Vec3::new(0.0, 0.3, 0.47),
            soles: [Vec3::new(0.15, -0.25, 0.0), Vec3::new(-0.15, -0.25, 0.0)],
            ahead: AHEAD,
            leans: -0.1,
            much,
            rises: false,
        };
        let mut last: Option<Vec<Vec3>> = None;
        for step in 0..=60 {
            let mut pose = human.skeleton.rest();
            let mut posed = human.place(&pose);
            sit(&human, &mut pose, &mut posed, &seat(step as f32 / 60.0));
            let now: Vec<Vec3> = (0..human.skeleton.names().len() as u16).map(|it| posed.bone(it).at).collect();
            assert!(now.iter().all(|it| it.is_finite()));
            if let Some(last) = &last {
                let far = now.iter().zip(last).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
                assert!(far < 0.06, "a bone jumps {far:.3} m at step {step}");
            }
            if step == 60 {
                assert!(human.hips(&posed).distance(seat(1.0).hips) < 1e-3);
                for side in [LEFT, RIGHT] {
                    assert!(human.sole(&posed, side)[0].distance(seat(1.0).soles[side]) < 0.01, "{}", human.sole(&posed, side)[0]);
                    assert!((60.0..125.0).contains(&human.leg[side].bend(&posed)), "a knee bends {:.0} degrees", human.leg[side].bend(&posed));
                }
            }
            last = Some(now);
        }
    }
}
