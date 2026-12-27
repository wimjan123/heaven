//! Things that go from a box to a hand to a mouth and to the ground, while everybody moves.

use std::{f32::consts::TAU, sync::Arc};

use glam::{Quat, Vec3};
use heaven_anim::{
    LEFT, Place, RIGHT,
    prop::{Mark, Parent, PropPose, Props, Slide, Stage, Tracker, thrown},
};
use heaven_asset::prop::{Anchor, Prop, Slot};

/// A box with a slot that goes up at an angle, and a lid.
const BOX: &str = r#"{"weight": 0.1, "solids": [{"hull": {"box": [0.03, 0.01, 0.04]}}],
    "slots": {"rods": {"at": [0.01, -0.004, 0.04], "out": [0.36, -0.48, 0.8], "deep": 0.07, "size": [0.009, 0.009]}},
    "joints": {"lid": {"way": "turns", "at": [0, 0.01, 0.04], "axis": [1, 0, 0], "range": [0, 2], "heavy": 0.00001}}}"#;
const ROD: &str = r#"{"weight": 0.001, "solids": [{"hull": {"round": [0.004, 0.04]}}],
    "anchors": {"tail": {"at": [0, 0, -0.04], "along": [0, 0, 1], "out": [1, 0, 0]}}}"#;
const DOOR: &str = r#"{"weight": 20, "solids": [{"hull": {"box": [0.45, 0.02, 1.0]}}],
    "anchors": {"grip": {"at": [0.3, -0.06, 0.0], "along": [1, 0, 0], "out": [0, -1, 0], "part": "handle"}},
    "joints": {
        "handle": {"way": "turns", "at": [0.4, -0.02, 0], "axis": [0, -1, 0], "range": [0, 0.8], "heavy": 0.001, "on": "leaf"},
        "leaf": {"way": "turns", "at": [-0.45, 0, 0], "axis": [0, 0, 1], "range": [-1.8, 0], "heavy": 5}
    }}"#;

/// Two people whose hands and heads never stand still.
struct Moving(f32);

impl Stage for Moving {
    fn hand(&self, _: usize, side: usize) -> Place {
        let (t, way) = (self.0, if side == LEFT { 1.0 } else { -1.0 });
        let at = Vec3::new(0.15 * way + 0.1 * (3.1 * t).sin(), -0.35 + 0.07 * (4.3 * t + way).cos(), 1.2 + 0.09 * (2.3 * t).sin());
        Place::new(at, Quat::from_rotation_z(0.8 * (2.7 * t + way).sin()) * Quat::from_rotation_x(way * 0.6 + 0.7 * (3.9 * t).cos()))
    }

    fn mark(&self, _: usize, _: Mark) -> Place {
        let t = self.0;
        Place::new(
            Vec3::new(0.02 * (2.0 * t).sin(), 0.05 * t.cos(), 1.5),
            Quat::from_rotation_z((1.3 * t).sin()) * Quat::from_rotation_y(0.3 * (3.0 * t).sin()),
        )
    }
}

/// Radians between two turns. The one of glam is no good for small ones.
fn apart(one: Quat, other: Quat) -> f32 {
    2.0 * (one.conjugate() * other).xyz().length().atan2((one.conjugate() * other).w.abs())
}

/// Metres between a point and a line.
fn beside(point: Vec3, at: Vec3, along: Vec3) -> f32 {
    (point - at).reject_from_normalized(along).length()
}

fn rod_in_box() -> (Prop, Prop, Slot, Anchor) {
    let [case, rod] = [BOX, ROD].map(|it| Prop::read(it).unwrap());
    let slot = case.at_slot(case.slot("rods").unwrap()).clone();
    let tail = rod.at_anchor(rod.anchor("tail").unwrap()).clone();
    (case, rod, slot, tail)
}

/// Where the box is in the left hand, and the rod in the right one.
fn grips() -> [Place; 2] {
    [Place::new(Vec3::new(0.01, -0.03, -0.08), Quat::from_rotation_y(0.4)), Place::new(Vec3::new(0.0, -0.02, -0.12), Quat::from_rotation_x(1.1))]
}

/// Where a hand that pulls the rod out wants it: up along the slot, and more and more to its own turn and beside the line.
fn wish(slide: &Slide, carrier: &Place, second: f32) -> Place {
    let line = slide.sunk(0.06 - 0.3 * second, carrier);
    let off = Vec3::new(0.02 * (9.0 * second).sin(), 0.01 + 0.05 * second, 0.0);
    Place::new(line.at + line.turn * off, line.turn * Quat::from_rotation_x(0.3 + 0.8 * second))
}

/// The scene: a box in the left hand, whose rod is pulled out, taken by the right hand, put in a mouth, and dropped.
fn scene(fps: usize) -> (Props, [usize; 3], (Vec3, Vec3)) {
    let (case, rod, slot, tail) = rod_in_box();
    let [in_left, _] = grips();
    let second = |frame: usize| frame as f32 / fps as f32;
    let box_at = |frame: usize| in_left.within(&Moving(second(frame)).hand(0, LEFT));
    let slide = Slide::new(&slot, &tail).eased(0.3 / fps as f32, 0.03);
    let rate = fps as f32;
    let mut case_track = Tracker::new(rate, Parent::Hand(0, LEFT), in_left);
    let mut track = Tracker::new(rate, Parent::Prop(0, None), slide.sunk(0.06, &Place::HERE));
    let changes = [fps * 2 / 5, fps * 6 / 5, fps * 2];
    let frames = fps * 5 / 2;
    for frame in 1..=changes[0] {
        track.stay(slide.allow(&wish(&slide, &box_at(frame), second(frame)), &box_at(frame)).against(&box_at(frame)));
    }
    let hand = |frame: usize| Moving(second(frame)).hand(0, RIGHT);
    let mouth = |frame: usize| Moving(second(frame)).mark(1, Mark::Mouth);
    track.pass(Parent::Hand(0, RIGHT), &box_at(changes[0]), &hand(changes[0]));
    for _ in changes[0]..changes[1] {
        track.stay(track.local());
    }
    track.pass(Parent::Mark(1, Mark::Mouth), &hand(changes[1]), &mouth(changes[1]));
    for _ in changes[1]..changes[2] {
        track.stay(track.local());
    }
    let before: Vec<Place> = (0..changes[2]).map(mouth).collect();
    let (speed, spin) = track.let_go(&mouth(changes[2]), &before);
    let from = track.local();
    for frame in changes[2] + 1..=frames {
        let time = second(frame - changes[2]);
        track.stay(Place::new(from.at + speed * time - Vec3::Z * 4.905 * time * time, Quat::from_scaled_axis(spin * time) * from.turn));
    }
    for frame in 1..=frames {
        case_track.stay(in_left).joints(vec![second(frame) * 0.5]);
    }
    let track = track.done().unwrap();
    assert_eq!((track.frames(), track.spans().len()), (frames + 1, 4));
    (Props::new(vec![(Arc::new(case), case_track.done().unwrap()), (Arc::new(rod), track)]).unwrap(), changes, (speed, spin))
}

#[test]
fn a_thing_that_changes_hands_never_jumps() {
    for fps in [24, 30, 60] {
        let (props, changes, _) = scene(fps);
        let pose = |second: f32| props.pose(1, second, &Moving(second)).place;
        let (mut far, mut turned) = (0f32, 0f32);
        for eighth in 1..props.track(1).frames() * 8 {
            let second = eighth as f32 / (8 * fps) as f32;
            let mut steps = vec![second];
            for _ in 0..3 {
                steps.insert(0, steps[0].next_down());
                steps.push(steps[steps.len() - 1].next_up());
            }
            for pair in steps.windows(2) {
                let [one, other] = [pose(pair[0]), pose(pair[1])];
                far = far.max(one.at.distance(other.at));
                turned = turned.max(apart(one.turn, other.turn));
            }
        }
        assert!(far < 1e-5 && turned < 1e-4, "{far} m and {turned} rad");
        let parents = changes.map(|it| [it as f32 - 0.5, it as f32 + 0.5].map(|it| props.track(1).parent(it / fps as f32)));
        let [case, hand, mouth] = [Parent::Prop(0, None), Parent::Hand(0, RIGHT), Parent::Mark(1, Mark::Mouth)];
        assert_eq!(parents, [[case, hand], [hand, mouth], [mouth, Parent::World]]);
    }
}

#[test]
fn what_is_let_go_flies_on_as_it_went() {
    let (props, changes, (speed, spin)) = scene(60);
    let second = changes[2] as f32 / 60.0;
    let hangs = props.track(1).local(second - 0.01);
    let at = |second: f32| hangs.within(&Moving(second).mark(1, Mark::Mouth));
    let (one, other) = (at(second - 0.005), at(second + 0.005));
    let real = (other.at - one.at) / 0.01;
    assert!(speed.distance(real) < 0.01 * real.length() && real.length() > 0.05, "{speed} {real}");
    let turned = apart(one.turn, other.turn) / 0.01;
    assert!((spin.length() - turned).abs() < 0.01 * turned, "{spin} {turned}");
}

#[test]
fn a_rod_stays_on_the_line_of_its_slot_until_its_tail_is_out() {
    let (_, _, slot, tail) = rod_in_box();
    let slide = Slide::new(&slot, &tail);
    let (mut aside, mut tilted, mut inside) = (0f32, 0f32, 0);
    for step in 0..2000 {
        let second = step as f32 / 5000.0;
        let carrier = grips()[0].within(&Moving(second).hand(0, LEFT));
        let thing = slide.allow(&wish(&slide, &carrier, second), &carrier);
        let deep = slide.deep(&thing, &carrier);
        assert!((deep - (0.06 - 0.3 * second)).abs() < 1e-5 || deep < 0.0, "{deep}");
        if deep > 0.0 {
            inside += 1;
            let [mouth, out] = [carrier.point(slot.at), carrier.turn * slot.out];
            aside = aside.max(beside(thing.point(tail.at), mouth, out)).max(beside(thing.point(-tail.at), mouth, out));
            let long = thing.turn * Vec3::Z;
            tilted = tilted.max(long.cross(out).length());
        }
    }
    assert!(inside > 900 && aside < 1e-5 && tilted.to_degrees() < 0.01);
}

#[test]
fn a_track_of_a_rod_stays_on_the_line_between_frames_as_well() {
    let (_, _, slot, tail) = rod_in_box();
    for fps in [30, 60] {
        let (props, ..) = scene(fps);
        for step in 0..=fps * 8 / 5 {
            let second = step as f32 / (8 * fps) as f32;
            let [case, rod] = [0, 1].map(|it| props.pose(it, second, &Moving(second)).place);
            if Slide::new(&slot, &tail).deep(&rod, &case) > 0.0 {
                let [mouth, out] = [case.point(slot.at), case.turn * slot.out];
                let aside = beside(rod.point(tail.at), mouth, out).max(beside(rod.point(-tail.at), mouth, out));
                assert!(aside < 1e-5, "{aside} m at {second} s");
            }
        }
    }
}

#[test]
fn a_rod_comes_free_without_a_corner_in_its_way() {
    let (_, _, slot, tail) = rod_in_box();
    let slide = Slide::new(&slot, &tail).eased(0.0, 0.03);
    let carrier = Place::HERE;
    // The most that its speed changes in one step, in metres and radians a second.
    let most = |steps: usize| {
        let place = |step: usize| {
            let second = 0.4 * step as f32 / steps as f32;
            slide.allow(&wish(&slide, &carrier, second), &carrier)
        };
        let rate = steps as f32 / 0.4;
        let pace = |step: usize| {
            let [one, other] = [place(step), place(step + 1)];
            ((other.at - one.at) * rate, (one.turn.conjugate() * other.turn).xyz() * 2.0 * rate)
        };
        (1..steps - 1)
            .map(|step| (pace(step - 1), pace(step)))
            .fold([0f32; 2], |most, (one, other)| [most[0].max(one.0.distance(other.0)), most[1].max(one.1.distance(other.1))])
    };
    let ([far, turned], [far_half, turned_half]) = (most(100), most(200));
    // What an ease over 0.03 m does at 0.3 m a second to a wish 0.04 m aside and 0.7 rad off, whose own speed is 0.2 m and 0.8 rad a second.
    let ease = |off: f32, pace: f32| 5.774 * off * 100.0 + 2.0 * 1.875 * pace * 10.0;
    assert!(far < 0.004 * (ease(0.04, 0.2) + 2.0) && turned < 0.004 * ease(0.7, 0.8), "{far} {turned}");
    // A corner would stay as big in half of the time.
    assert!(far_half < 0.6 * far && turned_half < 0.6 * turned);
}

#[test]
fn a_slot_has_a_bottom_and_leaves_what_is_far_out_alone() {
    let (_, _, slot, tail) = rod_in_box();
    let carrier = grips()[0];
    let slide = Slide::new(&slot, &tail);
    let pushed = slide.allow(&slide.sunk(0.2, &carrier), &carrier);
    assert!((slide.deep(&pushed, &carrier) - slot.deep).abs() < 1e-6);
    let free = Place::new(carrier.at + carrier.turn * slot.out * 0.4, Quat::from_rotation_z(2.0));
    assert_eq!(slide.allow(&free, &carrier), free);
}

#[test]
fn something_let_go_out_of_a_swinging_hand_keeps_its_speed_and_spin() {
    // An arm of 0.7 m that swings 6 rad/s at most, with a wrist that turns on another axis.
    let thing = |second: f64| {
        let swing = Place::new(Vec3::new(0.2, 0.0, 1.4), Quat::from_rotation_x((1.0 * (6.0 * second).sin()) as f32));
        let wrist = Place::new(Vec3::Z * -0.7, Quat::from_rotation_z((0.5 * (5.0 * second).cos()) as f32));
        Place::new(Vec3::new(0.03, -0.1, -0.05), Quat::from_rotation_y(0.4)).within(&wrist).within(&swing)
    };
    for fps in [30, 60, 120] {
        let mut worst = [0f32; 2];
        for start in 0..40 {
            let second = 1.0 + f64::from(start) * 0.03;
            let [one, other] = [-0.002, 0.002].map(|it| thing(second + it));
            let real = (other.at - one.at) / 0.004;
            let round = (other.turn * one.turn.conjugate()).xyz() * 2.0 / 0.004;
            let places: Vec<Place> = (0..8).rev().map(|ago| thing(second - f64::from(ago) / f64::from(fps))).collect();
            let (speed, spin) = thrown(&places, fps as f32);
            if real.length() > 2.0 {
                worst = [worst[0].max(speed.distance(real) / real.length()), worst[1].max(spin.distance(round) / round.length())];
            }
        }
        assert!(worst[0] > 0.0 && worst.iter().all(|it| *it < 0.01), "{fps}: {worst:?}");
    }
    // Many rounds a second, and too few places.
    let spins = |count: usize| -> Vec<Place> { (0..count).map(|it| Place::new(Vec3::Y * it as f32, Quat::from_rotation_z(2.9 * it as f32))).collect() };
    let (speed, spin) = thrown(&spins(6), 30.0);
    assert!(speed.distance(Vec3::Y * 30.0) < 1e-3 && spin.distance(Vec3::Z * 87.0) < 1e-2, "{speed} {spin}");
    assert_eq!((thrown(&spins(1), 30.0), thrown(&[], 30.0)), ((Vec3::ZERO, Vec3::ZERO), (Vec3::ZERO, Vec3::ZERO)));
}

#[test]
fn a_handle_goes_with_the_leaf_of_its_door() {
    let door = Prop::read(DOOR).unwrap();
    let [leaf, handle] = ["leaf", "handle"].map(|it| door.joint(it).unwrap());
    let grip = door.anchor("grip").unwrap();
    let place = Place::new(Vec3::new(2.0, 1.0, 1.0), Quat::from_rotation_z(0.6));
    let mut pose = PropPose { place, joints: door.rests(), ..PropPose::default() };
    (pose.joints[leaf.index()], pose.joints[handle.index()]) = (-1.5, 0.7);
    // By hand: 0.1 m back from the pin of the handle that is down by 0.7 rad, on a leaf that is open by 1.5 rad.
    let (down, open) = (Vec3::new(-0.1 * 0.7f32.cos(), -0.04, -0.1 * 0.7f32.sin()), 0.6 - 1.5f32);
    let on_door = Vec3::new(0.85, -0.02, 0.0) + down;
    let turned = Vec3::new(on_door.x * open.cos() - on_door.y * open.sin(), on_door.x * open.sin() + on_door.y * open.cos(), on_door.z);
    let expected = place.point(Vec3::new(-0.45, 0.0, 0.0)) + turned;
    assert!(pose.site(&door, grip).place.at.distance(expected) < 1e-5, "{} {expected}", pose.site(&door, grip).place.at);
}

#[test]
fn rows_of_joints_fill_the_frames_around_them() {
    let mut track = Tracker::new(30.0, Parent::World, Place::HERE);
    for frame in 1..=6 {
        track.stay(Place::HERE);
        if frame == 2 || frame == 4 {
            track.joints(vec![frame as f32]).joints(vec![frame as f32 / 10.0]);
        }
    }
    let props = Props::new(vec![(Arc::new(Prop::read(BOX).unwrap()), track.done().unwrap())]).unwrap();
    let at = |frame: f32| props.pose(0, frame / 30.0, &Moving(0.0)).joints[0];
    for (frame, much) in [(0.0, 0.2), (2.0, 0.2), (3.0, 0.2), (3.5, 0.3), (4.0, 0.4), (6.0, 0.4)] {
        assert!((at(frame) - much).abs() < 1e-5, "{frame}: {}", at(frame));
    }
    let mut uneven = Tracker::new(30.0, Parent::World, Place::HERE);
    uneven.joints(vec![0.0]).stay(Place::HERE).joints(vec![0.0, TAU]);
    assert!(uneven.done().is_err());
}

#[test]
fn a_parent_for_no_time_leaves_no_span() {
    let stage = Moving(0.0);
    let hand = stage.hand(0, LEFT);
    let mut track = Tracker::new(30.0, Parent::World, Place::HERE);
    track.pass(Parent::Hand(0, LEFT), &Place::HERE, &hand).pass(Parent::Hand(0, RIGHT), &hand, &stage.hand(0, RIGHT));
    let track = track.done().unwrap();
    assert_eq!((track.spans().len(), track.parent(0.0)), (1, Parent::Hand(0, RIGHT)));
    assert!(track.local(0.0).within(&stage.hand(0, RIGHT)).at.length() < 1e-6);
}

#[test]
fn what_changed_hands_just_before_it_is_let_go_keeps_its_own_speed() {
    // A thing that goes 1.3 m/s, or stands still, out of a box at x = 2 into a hand at x = 0. Both of those have ways of their own.
    let case = |frame: usize| Place::new(Vec3::new(2.0, 0.01 * frame as f32, 1.0), Quat::from_rotation_z(0.02 * frame as f32));
    let hand = |frame: usize| Place::new(Vec3::new(0.0, 0.0, 1.0 + 0.02 * frame as f32), Quat::from_rotation_x(0.03 * frame as f32));
    for real in [Vec3::ZERO, Vec3::new(0.5, -1.2, 0.0)] {
        let thing = |frame: usize| Place::new(Vec3::new(0.5, 0.0, 1.0) + real * frame as f32 / 60.0, Quat::from_rotation_y(0.4));
        for after in 1..8 {
            let mut track = Tracker::new(60.0, Parent::Prop(0, None), thing(0).against(&case(0)));
            for frame in 1..=10 {
                track.stay(thing(frame).against(&case(frame)));
            }
            track.pass(Parent::Hand(0, RIGHT), &case(10), &hand(10));
            for frame in 11..=10 + after {
                track.stay(thing(frame).against(&hand(frame)));
            }
            let before: Vec<Place> = (0..10 + after).map(hand).collect();
            let (speed, spin) = track.let_go(&hand(10 + after), &before);
            assert!(speed.distance(real) < 2e-3 && spin.length() < 1e-2, "{after} frames after: {speed} instead of {real}, and {spin}");
        }
    }
}

#[test]
fn a_thing_on_a_part_that_its_carrier_does_not_have_is_refused() {
    let [case, rod] = [BOX, ROD].map(|it| Arc::new(Prop::read(it).unwrap()));
    let lid = case.joint("lid").unwrap();
    let on = |parent| Tracker::new(30.0, parent, Place::HERE).done().unwrap();
    let props = |other: &Arc<Prop>| Props::new(vec![(rod.clone(), on(Parent::Prop(1, Some(lid)))), (other.clone(), on(Parent::World))]);
    assert!(props(&case).is_ok());
    let error = props(&rod).unwrap_err().to_string();
    assert!(error.contains("prop 0") && error.contains("prop 1"), "{error}");
}

#[test]
fn a_tracker_that_saw_who_had_a_thing_knows_its_speed_through_every_change() {
    // Everybody has ways of their own, and the thing goes round and round.
    let who = |hand: usize, frame: usize| {
        let t = frame as f32 / 60.0;
        Place::new(Vec3::new(hand as f32, (3.0 * t).sin(), 1.0), Quat::from_scaled_axis(Vec3::new(0.3, 2.0 * t, hand as f32 * t)))
    };
    let thing = |frame: usize| {
        let t = frame as f32 / 60.0;
        Place::new(Vec3::new((4.0 * t).cos(), (4.0 * t).sin(), 1.0 + t), Quat::from_rotation_x(5.0 * t))
    };
    let world: Vec<Place> = (0..=20).map(thing).collect();
    let (speed, spin) = thrown(&world, 60.0);
    assert!(speed.length() > 4.0 && (spin.length() - 5.0).abs() < 0.05);
    for changes in [vec![], vec![20], vec![19], vec![17, 19], vec![18, 19, 20], vec![20, 20], vec![9, 18]] {
        let mut track = Tracker::new(60.0, Parent::Hand(0, LEFT), thing(0).against(&who(0, 0)));
        let mut has = 0;
        for frame in 0..=20 {
            if frame > 0 {
                track.stay(thing(frame).against(&who(has, frame)));
            }
            for _ in changes.iter().filter(|it| **it == frame) {
                let before: Vec<Place> = (0..frame).map(|it| who(has, it)).collect();
                track.saw(&before).pass(Parent::Hand(has + 1, LEFT), &who(has, frame), &who(has + 1, frame));
                has += 1;
            }
        }
        let before: Vec<Place> = (0..20).map(|it| who(has, it)).collect();
        let (own, round) = track.let_go(&who(has, 20), &before);
        assert!(own.distance(speed) < 1e-2 && round.distance(spin) < 1e-2, "{changes:?}: {own} and {round} instead of {speed} and {spin}");
        assert_eq!(track.parent(), Parent::World);
    }
}
