mod common;

use glam::Vec3;
use heaven_anim::{Touch, measure, whole::Part};
use heaven_clip::{Score, StyleProfile, score::ContactPart};

const STYLES: [StyleProfile; 5] =
    [StyleProfile::neutral(), StyleProfile::hurried(), StyleProfile::tired(), StyleProfile::cautious(), StyleProfile::confident()];
const MASSES: [(f32, f32); 5] = [(2., 2.), (10., 10.), (25., 25.), (2., 25.), (25., 2.)];

fn round_trip(score: Score) {
    let json = serde_json::to_string(&score).unwrap();
    let parsed: Score = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, score);
    let plan = parsed.compile().unwrap();
    assert_eq!(plan.frames.first().unwrap().time, 0.0);
    assert_eq!(plan.frames.last().unwrap().time, score.duration);
}

#[test]
fn benchmarks_round_trip() {
    for (actual, expected) in MASSES {
        round_trip(Score::crate_lift(actual, expected));
    }
    let mut lengths = Vec::new();
    for style in STYLES {
        let score = Score::chair_rise(style);
        lengths.push(score.compile().unwrap().frames.len());
        round_trip(score);
    }
    lengths.sort();
    lengths.dedup();
    assert_eq!(lengths.len(), 5);
}

#[test]
fn only_known_json_fields_and_defaults() {
    let source = serde_json::json!({
        "about":"Look", "duration":1.0,
        "beats":[{"time":0.0, "intent":"Wait", "contacts":[
            {"part":"left_foot","at":[0,0,0],"friction":0.6,"start":0.0,"end":1.0}
        ]}]
    });
    let score: Score = serde_json::from_value(source.clone()).unwrap();
    assert_eq!(score.fps, 60.);
    assert_eq!(score.beats[0].contacts[0].normal, Vec3::Z);
    assert_eq!(score.compile().unwrap().frames.len(), 61);
    for path in ["", "/beats/0", "/beats/0/contacts/0"] {
        let mut bad = source.clone();
        bad.pointer_mut(path).unwrap()["typo"] = true.into();
        assert!(serde_json::from_value::<Score>(bad).is_err());
    }
}

#[test]
fn broken_constraints_are_rejected_before_solving() {
    let invalid = |edit: fn(&mut Score)| {
        let mut score = Score::crate_lift(2., 2.);
        edit(&mut score);
        assert!(score.compile().is_err(), "{score:?}");
    };
    invalid(|s| s.props[0].actual_mass_kg = -1.);
    invalid(|s| s.props[0].expected_mass_kg = Some(-1.));
    invalid(|s| s.props.push(s.props[0].clone()));
    invalid(|s| s.beats[2].carry[0].prop = "missing".into());
    invalid(|s| s.beats[2].carry[0].hands.clear());
    invalid(|s| s.beats[2].carry[0].end = s.duration + 1.);
    invalid(|s| s.beats[0].time = Some(-0.2));
    invalid(|s| s.beats[0].span = Some([0., 0.4]));
    invalid(|s| s.beats[1].span = Some([1.2, 0.3]));
    invalid(|s| s.beats.swap(1, 2));
    invalid(|s| s.fps = f32::INFINITY);
    invalid(|s| s.duration = f32::NAN);
    invalid(|s| s.style.spine_lag = 1.1);
    invalid(|s| s.beats[0].contacts[0].at.x = f32::NAN);
    invalid(|s| s.beats[0].contacts[0].normal = Vec3::ZERO);
    invalid(|s| s.beats[0].contacts[0].friction = -0.5);
    invalid(|s| s.beats[0].targets[0].at.y = f32::INFINITY);
    invalid(|s| s.beats[1].lead = -0.3);
    invalid(|s| s.beats[1].gaze = Some(Vec3::NAN));
    invalid(|s| s.ground[0].at.z = f32::NAN);
    invalid(|s| {
        let mut next = s.beats[0].contacts[0];
        s.beats[0].contacts[0].end = 1.0;
        next.start = 1.01;
        next.at.x += 1.0;
        s.beats[1].contacts.push(next);
    });
}

#[test]
fn gaze_precedes_the_body_and_targets_ease_through_the_beat() {
    let mut score = Score::crate_lift(10., 10.);
    score.beats[1].lead = 0.4;
    let frames = score.compile().unwrap().frames;
    let at = Some(score.props[0].initial_at);
    assert_eq!(frames[35].gaze, None);
    assert_eq!(frames[36].gaze, at);
    assert_eq!(frames[47].head_gaze, None);
    assert_eq!(frames[48].head_gaze, at);
    assert_eq!(frames[59].trunk_gaze, None);
    assert_eq!(frames[60].trunk_gaze, at);
    let hand = |i: usize| frames[i].targets.iter().find(|t| t.part == Part::Hand(0)).unwrap();
    assert!(hand(30).much > 0. && hand(30).much < 1.);
    assert_eq!(hand(60).much, 1.);
    assert_eq!(hand(60).at, hand(78).at);
    assert!(hand(78).at.z < hand(114).at.z && hand(114).at.z < hand(150).at.z);
    assert!((hand(114).much - 1.).abs() < 1e-5);
}

#[test]
fn seat_unloads_and_contact_ramps_are_bounded_by_the_authored_window() {
    let mut score = Score::chair_rise(StyleProfile::neutral());
    let seat = &mut score.beats[0].contacts[2];
    assert_eq!(seat.part, ContactPart::Pelvis);
    assert_eq!(seat.at.z, 0.45);
    seat.start = 0.25;
    seat.end = 0.75;
    let frames = score.compile().unwrap().frames;
    assert_eq!(frames[14].contacts.len(), 2);
    assert_eq!(frames[46].contacts.len(), 2);
    for (i, w) in [(15, 0.), (18, 0.5), (30, 1.), (42, 0.5), (45, 0.)] {
        assert!((frames[i].contacts[2].weight - w).abs() < 1e-5);
        assert!((frames[i].contacts.iter().map(|s| s.share).sum::<f32>() - 1.).abs() < 1e-5);
    }
    assert_eq!(frames.last().unwrap().contacts[0].share, 0.5);
}

#[test]
fn one_two_handed_load_and_one_signed_surprise_at_lift_off() {
    for (actual, expected) in [(2., 25.), (25., 2.), (10., 10.)] {
        let mut score = Score::crate_lift(actual, expected);
        let lift = &mut score.beats[2].carry[0];
        lift.start = 1.305;
        lift.end = 2.5;
        let frames = score.compile().unwrap().frames;
        assert_eq!(frames[78].external_load, Vec3::ZERO);
        assert!(frames[78].expected_load.z < -0.98 * expected * 9.81);
        assert_eq!(frames[79].external_load, Vec3::NEG_Z * (actual * 9.81));
        assert_eq!(frames[79].carry[0].hands.len(), 2);
        assert_eq!(frames[150].external_load, frames[79].external_load);
        assert_eq!(frames[151].external_load, Vec3::ZERO);
        let events: Vec<_> = frames.iter().enumerate().flat_map(|(i, f)| f.carry.iter().filter_map(move |p| p.mismatch.map(|v| (i, v)))).collect();
        if actual == expected {
            assert!(events.is_empty());
        } else {
            assert_eq!(events, vec![(79, Vec3::Z * ((expected - actual) * 9.81))]);
        }
    }
}

#[test]
fn preparation_uses_the_expected_mass_until_lift_off() {
    let light = Score::crate_lift(2., 2.).compile().unwrap();
    let surprise = Score::crate_lift(2., 25.).compile().unwrap();
    let mut heavy = Score::crate_lift(25., 25.);
    heavy.props[0].expected_mass_kg = None;
    let known = heavy.compile().unwrap();
    for i in 0..78 {
        assert_eq!(surprise.frames[i].targets, known.frames[i].targets);
        assert_eq!(surprise.frames[i].expected_load, known.frames[i].expected_load);
        assert_eq!(surprise.frames[i].external_load, Vec3::ZERO);
    }
    assert_ne!(surprise.frames[75].targets, light.frames[75].targets);
    assert_eq!(surprise.frames[78].external_load, light.frames[78].external_load);
    assert_eq!(known.frames[78].carry[0].mismatch, None);
    assert!(surprise.frames[78].carry[0].mismatch.is_some());
}

#[test]
fn seeds_move_the_synthetic_body_with_planted_feet_and_finite_measurements() {
    let human = common::human();
    for score in STYLES.map(Score::chair_rise).into_iter().chain(MASSES.map(|(actual, expected)| Score::crate_lift(actual, expected))) {
        let take = score.seed_take(&human).unwrap();
        assert_eq!(take.poses.len(), score.compile().unwrap().frames.len());
        assert_eq!(take.touches.len(), take.poses.len());
        assert!(take.touches.iter().all(|t| t.has(Touch::HEEL[0]) && t.has(Touch::HEEL[1])));
        assert!(take.curves.values().all(|c| c.len() == take.poses.len() && c.iter().all(|x| x.is_finite())));
        let low = take.poses.iter().map(|p| human.place(p).bone(human.pelvis).at.z).fold(f32::INFINITY, f32::min);
        assert!(human.place(take.poses.last().unwrap()).bone(human.pelvis).at.z > low + 0.25);
        let report = measure(&take, &human);
        assert!([report.slide[0], report.slide[1], report.slid, report.below, report.beyond.0, report.jump.0, report.jump.2].into_iter().all(f32::is_finite));
        assert!(take.poses.iter().flat_map(|p| p.bones()).all(|b| b.at.is_finite() && b.turn.is_normalized() && b.scale.is_finite()));
        assert!(report.slide[1] < 2.0 && report.jump.0 < 5.0, "{report}");
    }
}

#[test]
fn foot_swings_in_a_smooth_arc_between_consecutive_contacts() {
    let human = common::human();
    let score: Score = serde_json::from_value(serde_json::json!({
        "about": "Two-step stride",
        "fps": 30.0,
        "duration": 1.2,
        "beats": [
            {
                "span": [0.0, 1.2],
                "intent": "Step left foot forward smoothly",
                "contacts": [
                    { "part": "right_foot", "at": [-0.11, 0.20, 0.0], "friction": 0.75, "start": 0.0, "end": 1.2 },
                    { "part": "left_foot", "at": [0.11, 0.50, 0.0], "friction": 0.75, "start": 0.0, "end": 0.3 },
                    { "part": "left_foot", "at": [0.11, -0.05, 0.0], "friction": 0.75, "start": 0.9, "end": 1.2 }
                ],
                "targets": [
                    { "part": "hips", "at": [0.0, 0.22, 0.92] }
                ]
            }
        ]
    }))
    .unwrap();
    let take = score.seed_take(&human).unwrap();
    let mid = human.place(&take.poses[18]);
    let sole_mid = human.sole(&mid, 0)[0];
    assert!(sole_mid.z > 0.05, "mid-swing foot should lift in an arc above the ground, got z={}", sole_mid.z);
    assert!(sole_mid.y < 0.40 && sole_mid.y > 0.05, "mid-swing foot should interpolate between contacts, got y={}", sole_mid.y);
    assert!(!take.touches[18].has(Touch::HEEL[0]), "swinging foot must not be flagged planted");
}
