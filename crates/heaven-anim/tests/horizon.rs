//! Somebody who walks gets ready for what comes before it is there. No recordings: a body of sticks with rounds made of numbers.

use std::{f32::consts::FRAC_PI_2, sync::Arc};

use glam::{Affine3A, Quat, Vec2, Vec3};
use heaven_anim::{
    Human, LEFT, Place, Pose, RIGHT, Skeleton, Take,
    walk::{Anticipation, Eyes, FutureStep, Horizon, HorizonConfig, Moves, Now, Round, Swing, Walker},
};

const DT: f32 = 1.0 / 60.0;
const PACE: f32 = 1.4;
/// Ahead for somebody who faces 0, and to her left.
const AHEAD: Vec2 = Vec2::NEG_Y;
const LEFTWARD: Vec2 = Vec2::X;

fn flat(_: Vec2) -> f32 {
    0.0
}

fn way(faces: f32) -> Vec2 {
    Vec2::from_angle(faces).rotate(AHEAD)
}

fn now(at: Vec2, speed: Vec2, faces: f32) -> Now {
    Now { at, speed, faces, looks: None }
}

fn finite(it: &Anticipation) -> bool {
    it.lean.is_finite() && it.next_foot_bias.is_finite() && [it.yaw_lead, it.ground_delta, it.braking].iter().all(|it| it.is_finite())
}

/// Straight on for a second over some ground, until she is at `until`.
fn strolled(until: Vec2, ground: &dyn Fn(Vec2) -> f32) -> Horizon {
    let mut horizon = Horizon::default();
    for frame in -60..=0 {
        horizon.update(&now(until + AHEAD * PACE * DT * frame as f32, AHEAD * PACE, 0.0), &[], ground, DT);
    }
    horizon
}

#[test]
fn whoever_goes_evenly_straight_on_has_nothing_ahead_of_her() {
    let mut horizon = strolled(Vec2::ZERO, &flat);
    let known = [0.4, 0.8].map(|dt| FutureStep { dt, at: AHEAD * PACE * dt, speed: AHEAD * PACE, faces: 0.0 });
    let guessed = horizon.anticipation();
    let told = horizon.update(&now(AHEAD * PACE * DT, AHEAD * PACE, 0.0), &known, &flat, DT);
    for it in [guessed, told] {
        assert!(it.braking < 1e-3 && it.yaw_lead.abs() < 1e-3 && it.ground_delta.abs() < 1e-3, "{it:?}");
        assert!(it.lean.length() < 1e-3 && it.next_foot_bias.length() < 1e-3, "{it:?}");
    }
}

#[test]
fn a_speed_that_trembles_a_little_is_no_plan() {
    let mut horizon = Horizon::default();
    let mut at = Vec2::ZERO;
    for frame in 0..600 {
        let trembles = 1.0 + 0.015 * (frame as f32 * 2.3).sin();
        at += AHEAD * PACE * trembles * DT;
        let it = horizon.update(&now(at, AHEAD * PACE * trembles, 0.0), &[], &flat, DT);
        assert!(it.braking < 0.05 && it.lean.length() < 0.02 && it.next_foot_bias.length() < 0.02, "{frame}: {it:?}");
    }
}

#[test]
fn she_leans_and_looks_into_a_known_corner_before_she_turns() {
    for (side, name) in [(1.0, "left"), (-1.0, "right")] {
        let mut horizon = strolled(Vec2::ZERO, &flat);
        // The corner comes in 0.7 seconds, and she has turned at 1.0.
        for frame in 1..=30 {
            let passed = frame as f32 * DT;
            let begins = AHEAD * PACE * 0.7;
            let turned = side * FRAC_PI_2;
            let plan = [
                FutureStep { dt: 0.7 - passed, at: begins, speed: AHEAD * PACE, faces: 0.0 },
                FutureStep { dt: 1.0 - passed, at: begins + (AHEAD + LEFTWARD * side) * 0.2, speed: way(turned) * PACE, faces: turned },
            ];
            horizon.update(&now(AHEAD * PACE * passed, AHEAD * PACE, 0.0), &plan, &flat, DT);
        }
        let it = horizon.anticipation();
        assert!(it.yaw_lead * side > 0.1, "to the {name}: {it:?}");
        assert!(it.lean.dot(LEFTWARD) * side > 0.02, "to the {name}: {it:?}");
        assert!(it.next_foot_bias.dot(LEFTWARD) * side < 0.0, "her foot goes to the outside: {it:?}");
        assert!(it.braking < 0.3, "a corner is no stop: {it:?}");
    }
}

#[test]
fn a_turn_that_begins_goes_on_in_her_mind() {
    let mut horizon = strolled(Vec2::ZERO, &flat);
    let (mut at, mut faces, mut apex) = (Vec2::ZERO, 0.0f32, None);
    // A quarter turn in one second that comes and goes smoothly.
    for frame in 1..=60 {
        faces = FRAC_PI_2 * 0.5 * (1.0 - (std::f32::consts::PI * frame as f32 * DT).cos());
        at += way(faces) * PACE * DT;
        let it = horizon.update(&now(at, way(faces) * PACE, faces), &[], &flat, DT);
        if frame == 20 {
            apex = Some((it, way(faces + FRAC_PI_2)));
        }
    }
    let (it, inward) = apex.unwrap();
    assert!(it.yaw_lead > 0.1 && it.lean.dot(inward) > 0.01, "a sixth of a second before the middle: {it:?}");
    for _ in 0..60 {
        at += way(faces) * PACE * DT;
        horizon.update(&now(at, way(faces) * PACE, faces), &[], &flat, DT);
    }
    let it = horizon.anticipation();
    assert!(it.yaw_lead.abs() < 1e-2 && it.lean.length() < 1e-2, "straight on again: {it:?}");
}

#[test]
fn she_gets_ready_for_a_stop_and_for_turning_back() {
    for (after, name) in [(0.0, "stop"), (-PACE, "reversal")] {
        let mut horizon = strolled(Vec2::ZERO, &flat);
        for frame in 1..=20 {
            let passed = frame as f32 * DT;
            let there = AHEAD * PACE * 0.4;
            let plan = [
                FutureStep { dt: 0.4 - passed, at: there, speed: AHEAD * PACE, faces: 0.0 },
                FutureStep { dt: 0.6 - passed, at: there + AHEAD * 0.1, speed: AHEAD * after, faces: 0.0 },
            ];
            horizon.update(&now(AHEAD * PACE * passed, AHEAD * PACE, 0.0), &plan, &flat, DT);
        }
        let it = horizon.anticipation();
        assert!(it.braking > 0.7, "{name}: {it:?}");
        assert!(it.next_foot_bias.dot(AHEAD) > 0.03, "{name}: {it:?}");
        assert!(it.lean.dot(AHEAD) < 0.0, "{name}: {it:?}");
    }
}

#[test]
fn a_pace_that_falls_is_a_stop_before_she_stands() {
    let mut horizon = strolled(Vec2::ZERO, &flat);
    let (mut at, mut pace) = (Vec2::ZERO, PACE);
    while pace > 0.5 * PACE {
        pace -= 3.0 * DT;
        at += AHEAD * pace * DT;
        horizon.update(&now(at, AHEAD * pace, 0.0), &[], &flat, DT);
    }
    let it = horizon.anticipation();
    assert!(it.braking > 0.5 && it.next_foot_bias.dot(AHEAD) > 0.02, "{it:?}");
    (0..60).for_each(|_| _ = horizon.update(&now(at, Vec2::ZERO, 0.0), &[], &flat, DT));
    assert!(horizon.anticipation().braking < 1e-2, "whoever stands has nothing left to brake");
}

#[test]
fn she_knows_of_a_step_and_a_slope_before_she_is_there() {
    let curb = |at: Vec2| if at.y < -10.0 { 0.25 } else { 0.0 };
    let drop = |at: Vec2| if at.y < -10.0 { -0.25 } else { 0.0 };
    let slope = |at: Vec2| (-10.0 - at.y).max(0.0) * 0.4;
    let near = |far: f32| Vec2::new(0.0, -10.0 + far);
    let rises = |far: f32, ground: &dyn Fn(Vec2) -> f32| strolled(near(far), ground).anticipation().ground_delta;
    assert!(rises(3.0, &curb).abs() < 1e-3, "it is still too far away");
    assert!((0.15..0.26).contains(&rises(0.4, &curb)));
    assert!((-0.26..-0.15).contains(&rises(0.4, &drop)));
    assert!(rises(0.3, &slope) > 0.1);
    assert!(rises(-3.0, &curb).abs() < 1e-3, "on top of it it is flat again");
}

#[test]
fn nobody_gets_ready_to_walk_up_a_wall_or_off_a_cliff() {
    for beyond in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 3.0, -30.0] {
        let ground = |at: Vec2| if at.y < -10.0 { beyond } else { 0.0 };
        let it = strolled(Vec2::new(0.0, -9.6), &ground).anticipation();
        assert!(it.ground_delta == 0.0 && finite(&it), "{beyond}: {it:?}");
    }
}

#[test]
fn no_time_changes_nothing_and_a_cut_forgets_everything() {
    let mut horizon = strolled(Vec2::ZERO, &flat);
    let stop = [FutureStep { dt: 0.3, at: AHEAD * 0.2, speed: Vec2::ZERO, faces: 1.0 }];
    let (mut at, speed) = (Vec2::ZERO, AHEAD * PACE);
    for _ in 0..12 {
        at += speed * DT;
        horizon.update(&now(at, speed, 0.0), &stop, &flat, DT);
    }
    let before = horizon.anticipation();
    assert!(before.braking > 0.5);
    for dt in [0.0, -1.0, f32::NAN] {
        assert_eq!(horizon.update(&now(at, speed, 0.0), &stop, &flat, dt), before);
    }
    let it = horizon.update(&now(Vec2::new(50.0, 80.0), speed, 2.0), &[], &flat, DT);
    assert_eq!(it, Anticipation::default(), "she was put there");
}

#[test]
fn what_carries_her_takes_her_plans_along() {
    let mut horizon = strolled(Vec2::ZERO, &flat);
    let stop = [FutureStep { dt: 0.3, at: AHEAD * 0.2, speed: Vec2::ZERO, faces: 0.0 }];
    (0..12).for_each(|_| _ = horizon.update(&now(Vec2::ZERO, AHEAD * PACE, 0.0), &stop, &flat, DT));
    let before = horizon.anticipation();
    let by = Affine3A::from_rotation_translation(Quat::from_rotation_z(FRAC_PI_2), Vec3::new(30.0, 0.0, 2.0));
    horizon.carry(&by);
    let after = horizon.update(&now(Vec2::new(30.0, 0.0), way(FRAC_PI_2) * PACE, FRAC_PI_2), &[], &flat, 0.0);
    assert!(after.next_foot_bias.distance(Vec2::from_angle(FRAC_PI_2).rotate(before.next_foot_bias)) < 1e-5, "{before:?} and then {after:?}");
    assert_eq!(after.braking, before.braking);
}

/// The same row of numbers for everybody who asks.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

#[test]
fn it_stays_a_number_whatever_the_game_says() {
    let run = || {
        let (mut horizon, mut dice, mut at) = (Horizon::default(), Dice(7), Vec2::ZERO);
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30];
        let mut all = Vec::new();
        for frame in 0..200_000usize {
            let speed = Vec2::new(dice.roll(), dice.roll()) * 7.0;
            let dt = if frame % 97 == 0 { 0.0 } else { (dice.roll() + 1.0) * 0.03 };
            at += speed * dt;
            let strange = odd[frame / 31 % odd.len()];
            let mut it = now(at, speed, dice.roll() * 9.0);
            match frame % 31 {
                0 => it.speed.x = strange,
                1 => it.at.y = strange,
                2 => it.faces = strange,
                3 => at += Vec2::splat(40.0),
                _ => {}
            }
            // Places out of order, on top of each other and nowhere.
            let plan: [FutureStep; 4] = std::array::from_fn(|_| FutureStep {
                dt: dice.roll(),
                at: at + Vec2::new(dice.roll(), dice.roll()),
                speed: Vec2::new(dice.roll(), if frame % 13 == 0 { strange } else { dice.roll() }) * 5.0,
                faces: dice.roll() * 20.0,
            });
            let ground = |at: Vec2| if frame % 11 == 0 { strange } else { (at.x * 3.0).sin() * 0.2 };
            let out = horizon.update(&it, if frame % 2 == 0 { &plan } else { &[] }, &ground, dt);
            assert!(finite(&out), "picture {frame}: {out:?}");
            assert!((0.0..=1.0).contains(&out.braking) && out.lean.length() < 0.5 && out.yaw_lead.abs() < 1.5, "picture {frame}: {out:?}");
            all.push(out);
        }
        all
    };
    assert!(run() == run(), "the same way gives the same answer");
}

/// Only the bones that somebody walks with, about as long as they are.
fn somebody() -> Human {
    let mut names: Vec<String> = Vec::new();
    let (mut parents, mut places) = (Vec::new(), Vec::new());
    let mut bone = |name: &str, parent: Option<&str>, at: [f32; 3]| {
        parents.push(parent.map(|it| names.iter().position(|name| name == it).unwrap() as u16));
        names.push(name.into());
        places.push(Place::new(Vec3::from(at), Quat::IDENTITY));
    };
    bone("root", None, [0.0; 3]);
    bone("pelvis", Some("root"), [0.0, 0.0, 0.92]);
    bone("spine_01", Some("pelvis"), [0.0, 0.0, 0.12]);
    bone("spine_02", Some("spine_01"), [0.0, 0.0, 0.12]);
    bone("neck_01", Some("spine_02"), [0.0, 0.0, 0.3]);
    bone("head", Some("neck_01"), [0.0, 0.0, 0.1]);
    for (side, x) in [("l", 1.0), ("r", -1.0)] {
        let of = |name: &str| format!("{name}_{side}");
        bone(&of("clavicle"), Some("spine_02"), [0.03 * x, 0.0, 0.25]);
        bone(&of("upperarm"), Some(&of("clavicle")), [0.15 * x, 0.0, 0.0]);
        bone(&of("lowerarm"), Some(&of("upperarm")), [0.05 * x, 0.01, -0.27]);
        bone(&of("hand"), Some(&of("lowerarm")), [0.02 * x, -0.02, -0.25]);
        bone(&of("thigh"), Some("pelvis"), [0.09 * x, 0.0, -0.05]);
        bone(&of("calf"), Some(&of("thigh")), [0.0, -0.06, -0.4]);
        bone(&of("foot"), Some(&of("calf")), [0.0, 0.06, -0.4]);
        bone(&of("ball"), Some(&of("foot")), [0.0, -0.14, -0.06]);
    }
    Human::of(&Skeleton::new(names, parents, places).unwrap()).unwrap()
}

fn walker(config: HorizonConfig) -> Walker {
    let human = somebody();
    let rest = human.skeleton.rest();
    let round = |speed: Vec2, seconds: f32, stands: f32| {
        let swing: Vec<Swing> = (0..48)
            .map(|row| row as f32 / 47.0)
            .map(|share| Swing { along: share * share * (3.0 - 2.0 * share), clear: 0.05 * (std::f32::consts::PI * share).sin().max(0.0), ..Swing::default() })
            .collect();
        let rests = [Vec2::new(0.08, -0.1), Vec2::new(-0.08, -0.1)];
        Round { speed, seconds, poses: vec![rest.clone(); 48], stands, roll: [vec![0.0; 48], vec![0.0; 48]], rests, swing: [swing.clone(), swing] }
    };
    let four = |pace: f32, seconds: f32, stands: f32| [AHEAD, LEFTWARD, -AHEAD, -LEFTWARD].map(|way| round(way * pace, seconds, stands));
    let idle = Take::new(human.skeleton.clone(), 30.0, vec![rest.clone(); 31]);
    let mut made = Walker::new(Arc::new(Moves::new(human, idle, four(1.4, 1.1, 0.6), four(3.6, 0.7, 0.35), Eyes::default())));
    made.set_horizon(config);
    made
}

const OFF: HorizonConfig = HorizonConfig { seconds: 0.0, steps: 8, lean: 0.3, yaw: 0.45, step: 0.35, brake: 1.0 };

fn walks(walker: &mut Walker, from: Vec2, frames: usize, ground: &dyn Fn(Vec2) -> f32) -> Vec<Pose> {
    let mut pose = Pose::default();
    (1..=frames)
        .map(|frame| {
            walker.step(&now(from + AHEAD * PACE * DT * frame as f32, AHEAD * PACE, 0.0), ground, DT, &mut pose);
            pose.clone()
        })
        .collect()
}

#[test]
fn looking_ahead_leaves_an_even_walk_as_it_was() {
    let [with, without] = [HorizonConfig::default(), OFF].map(|config| walks(&mut walker(config), Vec2::ZERO, 600, &flat));
    for (frame, (a, b)) in with.iter().zip(&without).enumerate() {
        let far = a.bones().iter().zip(b.bones()).map(|(a, b)| a.at.distance(b.at).max(a.turn.angle_between(b.turn))).fold(0.0, f32::max);
        assert!(far < 2e-3, "picture {frame} differs by {far}");
    }
}

/// Degrees to her left that a bone has turned.
fn turned(walker: &Walker, bone: u16) -> f32 {
    heaven_anim::heading(walker.moves().human.turned(walker.posed(), bone) * heaven_anim::AHEAD).to_degrees()
}

#[test]
fn her_head_and_chest_go_first_into_a_corner_that_the_game_knows_of() {
    let corner = |config: HorizonConfig, told: bool| {
        let mut walker = walker(config);
        walks(&mut walker, Vec2::ZERO, 120, &flat);
        let (from, mut pose) = (AHEAD * PACE * DT * 120.0, Pose::default());
        // She still goes straight on all the time, and turns only after this.
        for frame in 1..=30 {
            let passed = frame as f32 * DT;
            let begins = from + AHEAD * PACE * 0.55;
            let plan = [
                FutureStep { dt: 0.55 - passed, at: begins, speed: AHEAD * PACE, faces: 0.0 },
                FutureStep { dt: 0.85 - passed, at: begins + (AHEAD + LEFTWARD) * 0.2, speed: LEFTWARD * PACE, faces: FRAC_PI_2 },
            ];
            walker.step_with_future(&now(from + AHEAD * PACE * passed, AHEAD * PACE, 0.0), if told { &plan } else { &[] }, &flat, DT, &mut pose);
        }
        let human = &walker.moves().human;
        let head = walker.posed().bone(human.head()).at - walker.posed().bone(human.pelvis).at;
        (turned(&walker, human.head()), turned(&walker, human.chest()), head.truncate().dot(LEFTWARD))
    };
    let (told, blind) = (corner(HorizonConfig::default(), true), corner(HorizonConfig::default(), false));
    assert!(told.0 > blind.0 + 5.0 && told.1 > blind.1 + 5.0, "head and chest: {told:?} against {blind:?}");
    assert!(told.0 > told.1, "her head is ahead of her chest: {told:?}");
    assert!(told.2 > blind.2 + 0.005, "she leans into it: {told:?} against {blind:?}");
    assert_eq!(corner(OFF, true), corner(OFF, false), "whoever does not look ahead does not listen either");
}

/// Up a stair, a hard stop, back down in a bow and around. Gives the furthest that her hips and her head go in one picture, and that a
/// foot slides which stands.
fn wanders(config: HorizonConfig, brisk: bool, ground: &dyn Fn(Vec2) -> f32) -> [f32; 3] {
    let mut walker = walker(config);
    walker.brisk = brisk;
    let (mut at, mut speed, mut faces, mut pose) = (Vec2::ZERO, Vec2::ZERO, 0.0f32, Pose::default());
    let mut last: Option<([Vec3; 4], [bool; 2])> = None;
    let mut most = [0.0f32; 3];
    for frame in 0..900 {
        let (pace, to) = match frame {
            0..500 => (PACE, 0.0),
            500..560 => (0.0, 0.0),
            560..760 => (PACE, 3.0),
            _ => (PACE * 0.8, 1.2),
        };
        faces += (to - faces).clamp(-3.0 * DT, 3.0 * DT);
        speed += (way(faces) * pace - speed).clamp_length_max(6.0 * DT);
        at += speed * DT;
        walker.step(&now(at, speed, faces), ground, DT, &mut pose);
        assert!(finite(&walker.anticipation()) && walker.posed().bones().iter().all(|it| it.at.is_finite() && it.turn.is_finite()), "picture {frame}");
        let human = &walker.moves().human;
        let bones = [human.pelvis, human.head(), human.ball[LEFT], human.ball[RIGHT]].map(|bone| walker.posed().bone(bone).at);
        let stands = walker.stands();
        if let Some((before, stood)) = last {
            most[0] = most[0].max(bones[0].distance(before[0]));
            most[1] = most[1].max(bones[1].distance(before[1]));
            for side in [LEFT, RIGHT].into_iter().filter(|side| stands[*side] && stood[*side]) {
                most[2] = most[2].max((bones[2 + side] - before[2 + side]).truncate().length());
            }
        }
        last = Some((bones, stands));
    }
    most
}

#[test]
fn looking_ahead_makes_nobody_jump_or_slide() {
    let stairs = |at: Vec2| ((-6.0 - at.y) / 0.3 + 1.0).floor().clamp(0.0, 10.0) * 0.15;
    for (name, ground) in [("flat", &flat as &dyn Fn(Vec2) -> f32), ("stairs", &stairs)] {
        for brisk in [false, true] {
            // Across a stair her hips already go fast without it, so that is what counts and not a number of metres.
            let [with, without] = [HorizonConfig::default(), OFF].map(|config| wanders(config, brisk, ground));
            assert!((0..2).all(|it| with[it] < without[it] + 0.01), "{name}, brisk {brisk}: {with:?} against {without:?}");
            assert!(with[2] < 0.03, "{name}, brisk {brisk}: a foot that stands slides {:.3} m", with[2]);
        }
    }
}

#[test]
fn her_knees_give_before_a_stop_and_before_a_curb() {
    let hips = |config: HorizonConfig, future: &[FutureStep], ground: &dyn Fn(Vec2) -> f32| {
        let mut walker = walker(config);
        let at = |frame: usize| AHEAD * PACE * DT * frame as f32;
        let mut pose = Pose::default();
        // The curb is 0.4 metres further on.
        for frame in 0..=120 {
            let known = if frame > 100 { future } else { &[] };
            walker.step_with_future(&now(at(frame), AHEAD * PACE, 0.0), known, ground, DT, &mut pose);
        }
        walker.posed().bone(walker.moves().human.pelvis).at.z
    };
    let curb = |at: Vec2| if at.y < -PACE * 2.0 - 0.4 { 0.15 } else { 0.0 };
    let stop = [FutureStep { dt: 0.3, at: AHEAD * PACE * 2.3, speed: Vec2::ZERO, faces: 0.0 }];
    let even = hips(HorizonConfig::default(), &[], &flat);
    assert!(hips(HorizonConfig::default(), &stop, &flat) < even - 0.005, "before a stop");
    assert!(hips(HorizonConfig::default(), &[], &curb) < hips(OFF, &[], &curb) - 0.005, "before a curb");
}

#[test]
fn a_cut_in_the_middle_of_a_walk_keeps_how_far_she_looks() {
    let mut walker = walker(HorizonConfig { yaw: 0.0, ..HorizonConfig::default() });
    walks(&mut walker, Vec2::ZERO, 60, &flat);
    walks(&mut walker, Vec2::new(90.0, 5.0), 1, &flat);
    assert_eq!(walker.anticipation(), Anticipation::default());
    let turns = [FutureStep { dt: 0.4, at: Vec2::new(90.0, 4.5), speed: LEFTWARD * PACE, faces: FRAC_PI_2 }];
    let mut pose = Pose::default();
    for _ in 0..20 {
        walker.step_with_future(&now(Vec2::new(90.0, 5.0), AHEAD * PACE, 0.0), &turns, &flat, DT, &mut pose);
    }
    let it = walker.anticipation();
    assert!(it.yaw_lead == 0.0 && it.lean.dot(LEFTWARD) > 0.02, "{it:?}");
}

#[test]
fn feet_that_somebody_takes_over_stay_where_they_are_wherever_that_is() {
    for from in [Vec2::ZERO, Vec2::new(12.0, -7.0)] {
        let mut walker = walker(HorizonConfig::default());
        let human = walker.moves().human.clone();
        let mut pose = human.skeleton.rest();
        *pose.bone(human.root) = Place::new(from.extend(0.0), Quat::from_rotation_z(0.2));
        let before = human.place(&pose);
        // A little beside them, as whoever comes out of a scene.
        let here = now(from + Vec2::new(0.03, 0.03), Vec2::ZERO, 0.3);
        walker.take_over(&pose, &here, &flat);
        let mut out = Pose::default();
        walker.step(&here, &flat, DT, &mut out);
        for side in [0, 1] {
            let far = human.sole(walker.posed(), side)[1].distance(human.sole(&before, side)[1]);
            assert!(far < 0.01, "foot {side} went {far} m at {from}");
        }
    }
}
