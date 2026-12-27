//! Somebody without a face or a name, for tests, benchmarks and a first look at a scene. She stands in the shape of a MetaHuman, has hands
//! with real proportions, and needs no file.

use glam::{Quat, Vec3};

use crate::{FINGERS, Human, Place, Skeleton};

/// Metres from the wrist to each knuckle along the hand, towards the thumb and out of the palm, and then the length of each bone.
const HAND: [([f32; 3], [f32; 2]); 5] = [
    ([0.024, 0.021, 0.010], [0.043, 0.031]),
    ([0.086, 0.024, 0.000], [0.040, 0.024]),
    ([0.088, 0.002, 0.000], [0.044, 0.027]),
    ([0.083, -0.018, 0.000], [0.040, 0.025]),
    ([0.076, -0.036, 0.000], [0.031, 0.018]),
];
/// Which way a thumb goes at rest: along the hand, aside and out of the palm.
const THUMB: [f32; 3] = [0.74, 0.55, 0.39];

/// Metres from the ground to the top of her head.
pub const TALL: f32 = 1.68;

/// [`TALL`], with her arms a little out and her palms down.
pub fn human() -> Human {
    human_turned(|_| Quat::IDENTITY)
}

/// Somebody else: so many metres tall, with hands that are this many times as large as they would be for that.
pub fn sized(tall: f32, hands: f32) -> Human {
    build(tall / TALL, hands, |_| Quat::IDENTITY)
}

/// The same body with other axes in every bone. Nothing about a pose may depend on those, so tests try both.
pub fn human_turned(turn: impl Fn(usize) -> Quat) -> Human {
    build(1.0, 1.0, turn)
}

fn build(scale: f32, hands: f32, turn: impl Fn(usize) -> Quat) -> Human {
    let mut rows: Vec<(String, Option<usize>, Vec3)> = Vec::new();
    // Places in the space of the body.
    let mut add = |name: String, parent: &str, at: Vec3| {
        let parent = rows.iter().position(|row| row.0 == parent);
        rows.push((name, parent, at));
    };
    add("root".into(), "", Vec3::ZERO);
    add("pelvis".into(), "root", Vec3::new(0.0, 0.0, 0.94));
    for index in 1..6 {
        let on = if index > 1 { format!("spine_0{}", index - 1) } else { "pelvis".into() };
        add(format!("spine_0{index}"), &on, Vec3::new(0.0, [0.005, 0.012, 0.016, 0.01, 0.0][index - 1], 0.94 + 0.082 * index as f32));
    }
    add("neck_01".into(), "spine_05", Vec3::new(0.0, 0.012, 1.42));
    add("neck_02".into(), "neck_01", Vec3::new(0.0, 0.004, 1.465));
    add("head".into(), "neck_02", Vec3::new(0.0, -0.004, 1.51));
    for (s, x) in [("l", 1.0f32), ("r", -1.0f32)] {
        add(format!("clavicle_{s}"), "spine_05", Vec3::new(0.022 * x, -0.012, 1.375));
        let shoulder = Vec3::new(0.165 * x, 0.008, 1.372);
        let way = Vec3::new(0.7 * x, 0.0, -0.714).normalize();
        let elbow = shoulder + way * 0.272;
        // An elbow at rest is a little bent, so it knows which way it goes.
        let wrist = elbow + (way + Vec3::NEG_Y * 0.09).normalize() * 0.247;
        add(format!("upperarm_{s}"), &format!("clavicle_{s}"), shoulder);
        add(format!("lowerarm_{s}"), &format!("upperarm_{s}"), elbow);
        add(format!("hand_{s}"), &format!("lowerarm_{s}"), wrist);
        let along = (wrist - elbow).normalize();
        let thumb = (Vec3::NEG_Y - along * along.dot(Vec3::NEG_Y)).normalize();
        let palm = along.cross(thumb) * x;
        let on = |[a, b, c]: [f32; 3]| (along * a + thumb * b + palm * c) * hands;
        for (finger, (knuckle, bones)) in FINGERS.iter().zip(HAND) {
            let first = wrist + on(knuckle);
            let goes = if *finger == "thumb" {
                on(THUMB).normalize() * hands
            } else {
                add(format!("{finger}_metacarpal_{s}"), &format!("hand_{s}"), wrist + on([0.024, knuckle[1] * 0.6, 0.0]));
                along * hands
            };
            let parent = if *finger == "thumb" { format!("hand_{s}") } else { format!("{finger}_metacarpal_{s}") };
            add(format!("{finger}_01_{s}"), &parent, first);
            add(format!("{finger}_02_{s}"), &format!("{finger}_01_{s}"), first + goes * bones[0]);
            add(format!("{finger}_03_{s}"), &format!("{finger}_02_{s}"), first + goes * (bones[0] + bones[1]));
        }
        add(format!("thigh_{s}"), "pelvis", Vec3::new(0.092 * x, 0.004, 0.895));
        add(format!("calf_{s}"), &format!("thigh_{s}"), Vec3::new(0.098 * x, -0.004, 0.485));
        add(format!("foot_{s}"), &format!("calf_{s}"), Vec3::new(0.102 * x, 0.012, 0.082));
        add(format!("ball_{s}"), &format!("foot_{s}"), Vec3::new(0.106 * x, -0.118, 0.016));
    }
    let world: Vec<Place> = rows.iter().enumerate().map(|(bone, row)| Place::new(row.2 * scale, turn(bone))).collect();
    let rest = rows.iter().zip(&world).map(|(row, place)| row.1.map_or(*place, |parent| place.against(&world[parent]))).collect();
    let parents = rows.iter().map(|row| row.1.map(|parent| parent as u16)).collect();
    let skeleton = Skeleton::new(rows.into_iter().map(|row| row.0).collect(), parents, rest).expect("parents come first");
    Human::of(&skeleton).expect("she has every bone")
}

/// Axes for [`human_turned`] that point anywhere.
pub fn odd(bone: usize) -> Quat {
    Quat::from_scaled_axis(Vec3::new((bone as f32 * 1.7).sin(), (bone as f32 * 0.9).cos(), (bone as f32 * 2.3).sin()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LEFT, RIGHT, grasp};

    #[test]
    fn a_small_body_is_the_same_one_smaller_and_its_hands_are_as_large_as_somebody_says() {
        let (one, small) = (human(), sized(1.51, 1.1));
        let long = |it: &Human| {
            let at = |bone: u16| it.still.bone(bone).at;
            let finger = &it.fingers[LEFT][2];
            (at(it.head()).z, at(finger[finger.len() - 1]).distance(at(it.arm[LEFT].end)))
        };
        let ((high, hand), (low, other)) = (long(&one), long(&small));
        let scale = 1.51 / TALL;
        assert!((low / high - scale).abs() < 1e-4 && (other / hand - scale * 1.1).abs() < 1e-4);
    }

    #[test]
    fn both_palms_look_down_and_in_whatever_axes_her_bones_have() {
        for human in [human(), human_turned(odd)] {
            let posed = human.place(&human.skeleton.rest());
            for (side, x) in [(LEFT, 1.0), (RIGHT, -1.0)] {
                let (at, way) = grasp::palm(&human, &posed, side);
                assert!(at.x * x > 0.4 && way.z < -0.6 && way.x * x < 0.0, "{side}: {at} {way}");
                assert_eq!(human.fingers[side].iter().map(Vec::len).collect::<Vec<_>>(), [3, 4, 4, 4, 4]);
            }
        }
    }
}
