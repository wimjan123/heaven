//! What one fall on its own has to do, with numbers: a box, a stiff board and a limp thing.

use glam::{Quat, Vec2, Vec3, vec3};
use heaven_asset::{Contact, Prop};
use heaven_tumble::{About, Assist, Drop, Fall, Lay, Rest, Solids, TooFar, fall};

fn hill(at: Vec2) -> f32 {
    0.05 * (2.0 * at.x).sin() * (1.7 * at.y).cos() + 0.004 * (31.0 * at.x).sin() * (27.0 * at.y).sin()
}

fn floor() -> Solids {
    Solids::field(Vec2::splat(-6.0), Vec2::splat(6.0), 0.25, &|_| 0.0)
}

fn crate_box() -> Prop {
    Prop::read(r#"{"weight": 4.0, "feel": [0.5, 0.1, 1.0], "solids": [{"hull": {"box": [0.15, 0.2, 0.1]}}]}"#).unwrap()
}

/// 1.7 m long along Y. Ahead is minus Y.
fn board() -> Prop {
    Prop::read(r#"{"weight": 2.5, "feel": [0.3, 0.05, 1.0], "solids": [{"hull": {"box": [0.05, 0.85, 0.01]}}]}"#).unwrap()
}

/// A flat sack with five fingers. It opens behind, and its fingers are ahead.
fn sack() -> Prop {
    let mut pieces = vec![
        r#"{"name": "cuff", "at": [0, 0.05, 0], "hull": {"box": [0.045, 0.04, 0.012]}, "middle": [0, 0.04, 0], "share": 0.25, "stiff": 0, "damp": 0, "bends": 1}"#
            .to_string(),
        r#"{"name": "palm", "on": "cuff", "at": [0, 0, 0], "hull": {"box": [0.045, 0.045, 0.012]}, "middle": [0, -0.045, 0], "share": 0.35, "stiff": 0.015, "damp": 0.0005, "bends": 1.2}"#
            .to_string(),
    ];
    for (index, x) in [-0.036, -0.018, 0.0, 0.018, 0.036].into_iter().enumerate() {
        pieces.push(format!(
            r#"{{"name": "finger{index}", "on": "palm", "at": [{x}, -0.09, 0], "hull": {{"box": [0.008, 0.035, 0.007]}}, "middle": [{x}, -0.125, 0], "share": 0.08, "stiff": 0.0015, "damp": 0.00004, "bends": 1.4}}"#
        ));
    }
    let text = format!(
        r#"{{"weight": 0.12, "feel": [0.7, 0.0, 2.0], "middle": [0, -0.04, 0], "solids": [{{"hull": {{"box": [0.045, 0.1, 0.012]}}, "at": [0, -0.04, 0]}}], "pieces": [{}]}}"#,
        pieces.join(",")
    );
    Prop::read(&text).unwrap()
}

fn dropped(prop: &Prop, from: Lay, speed: Vec3, spin: Vec3) -> Drop<'_> {
    Drop { prop, joints: &[], from, speed, spin, pieces: None, second: 2.0, source: 7 }
}

/// Its rear is behind and lower than its front.
fn board_drop(prop: &Prop) -> Drop<'_> {
    dropped(prop, Lay::new(vec3(0.0, 0.0, 0.5), Quat::from_rotation_z(0.2) * Quat::from_rotation_x(-0.14)), vec3(0.4, -2.0, 0.0), Vec3::ZERO)
}

fn sack_drop(prop: &Prop) -> Drop<'_> {
    dropped(prop, Lay::new(vec3(0.1, 0.0, 0.8), Quat::from_rotation_x(-1.0) * Quat::from_rotation_y(0.15)), vec3(0.2, -0.4, 0.0), vec3(1.0, 0.0, 0.5))
}

fn box_drop(prop: &Prop) -> Drop<'_> {
    dropped(prop, Lay::new(vec3(0.0, 0.0, 0.6), Quat::from_rotation_x(0.4) * Quat::from_rotation_y(0.25)), vec3(0.5, 0.8, 0.5), vec3(1.0, 2.0, 0.5))
}

/// How deep the lowest corner of a board is in a flat floor.
fn deep(half: Vec3, lay: &Lay) -> f32 {
    let corners =
        (0..8).map(|it| lay.point(half * vec3(if it & 1 > 0 { 1.0 } else { -1.0 }, if it & 2 > 0 { 1.0 } else { -1.0 }, if it & 4 > 0 { 1.0 } else { -1.0 })));
    -corners.map(|it| it.z).fold(f32::INFINITY, f32::min)
}

/// What all contacts gave to the ground against what the thing lost and its weight, as a share.
fn unbalanced(it: &Fall, weight: f32, speed: Vec3) -> f32 {
    let given: Vec3 = it.contacts.iter().map(|it| it.impulse).sum();
    // It ends without speed. Its weight goes down, and so does what it gives to the ground.
    let lost = weight * speed + Vec3::NEG_Z * weight * 9.81 * (it.rests - 2.0);
    (given - lost).length() / lost.length()
}

fn sane(it: &Fall) {
    assert!(it.contacts.iter().all(|it| it.is_sane() && it.source == 7 && it.seconds <= 1.0 / 60.0 + 1e-6 && it.presses() > 0.0));
    assert!(it.contacts.windows(2).all(|it| it[0].from <= it[1].from) && it.contacts.iter().all(|own| own.until() <= it.rests + 1e-4));
}

#[test]
fn the_same_drop_ends_the_same_to_the_last_bit_at_any_number_of_frames() {
    let solids = floor();
    for (prop, make) in [(board(), board_drop as fn(&Prop) -> Drop), (sack(), sack_drop), (crate_box(), box_drop)] {
        let drop = make(&prop);
        let first = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
        assert_eq!(fall(&drop, &solids, &Rest::Free, 60.0).unwrap(), first);
        assert_eq!(fall(&drop, &floor(), &Rest::Free, 60.0).unwrap(), first);
        for fps in [30.0, 120.0, 24.0] {
            let other = fall(&drop, &solids, &Rest::Free, fps).unwrap();
            assert!(other.lays.last() == first.lays.last() && other.pieces.last() == first.pieces.last(), "{fps}");
            assert!(other.rests == first.rests && other.contacts == first.contacts, "{fps}");
            assert_eq!(other.lays.len(), ((first.rests - 2.0) * fps - 1e-3).ceil() as usize + 1);
        }
        sane(&first);
    }
}

#[test]
fn a_board_lands_on_its_rear_rocks_onto_its_front_and_slides_on() {
    let (prop, solids) = (board(), floor());
    let it = fall(&board_drop(&prop), &solids, &Rest::Free, 60.0).unwrap();
    let ahead = |contact: &Contact| {
        let frame = ((contact.from - 2.0) * 60.0).round() as usize;
        let lay = it.lays[frame.min(it.lays.len() - 1)];
        (lay.turn.inverse() * (contact.at - lay.at)).y
    };
    let first = it.contacts[0];
    let front = it.contacts.iter().find(|it| ahead(it) - it.print.half.y < -0.6).unwrap();
    assert!(ahead(&first) > 0.7 && first.print.half.max_element() < 0.06, "{first:?}");
    assert!((0.02..0.15).contains(&(front.from - first.from)), "{}", front.from - first.from);
    let at = |second: f32| it.lays[((second - 2.0) * 60.0) as usize].at;
    let slides = it.lays[it.lays.len() - 1].at.distance(at(front.from));
    assert!(slides > 0.03);
    // In the end all of it lies on the ground.
    let last = it.contacts[it.contacts.len() - 1];
    assert!((last.print.half - Vec2::new(0.05, 0.85)).abs().max_element() < 0.01 && last.at.z.abs() < 0.001, "{last:?}");
}

/// Somewhere beside where a fall ends by itself.
fn beside(end: &Lay, by: Vec3, degrees: f32) -> Lay {
    Lay::new(end.at + by, (Quat::from_rotation_z(degrees.to_radians()) * end.turn).normalize())
}

const BUDGET: Assist = Assist { metres: 0.05, degrees: 5.0, speed: 0.3, spin: 0.4 };

#[test]
fn a_board_ends_exactly_where_it_should_and_never_in_the_ground() {
    let (prop, solids) = (board(), floor());
    let drop = board_drop(&prop);
    let free = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
    for (by, degrees) in [(vec3(0.036, -0.048, 0.0), 4.0), (vec3(-0.06, 0.0, 0.0), -4.0), (vec3(0.0, 0.06, 0.0), 4.0), (vec3(0.02, -0.0566, 0.0), -4.0)] {
        let goal = beside(&free.lays[free.lays.len() - 1], by, degrees);
        let it = fall(&drop, &solids, &Rest::At { lay: goal, budget: BUDGET }, 240.0).unwrap();
        assert_eq!(it.lays.last(), Some(&goal));
        assert_eq!(it.lays[0], drop.from);
        let deepest = it.lays.iter().map(|it| deep(vec3(0.05, 0.85, 0.01), it)).fold(0.0, f32::max);
        assert!(deepest < 0.001, "{deepest}");
        // It gives what it lost, but for what its start was changed.
        let off = unbalanced(&it, 2.5, drop.speed) * 2.5 * 9.81 * (it.rests - 2.0);
        assert!(off < 2.5 * it.assist.speed * 1.05 + 0.6, "{off}");
        assert!(it.assist.metres <= 0.05 && it.assist.degrees <= 5.0 && it.assist.speed <= 0.3 && it.assist.spin <= 0.4, "{}", it.assist);
        sane(&it);
    }
}

#[test]
fn something_limp_lands_piece_by_piece_and_bends() {
    let (prop, solids) = (sack(), floor());
    let it = fall(&sack_drop(&prop), &solids, &Rest::Free, 240.0).unwrap();
    let halves = prop.pieces().iter().map(|it| (it.hull.half(), it.middle)).collect::<Vec<_>>();
    let lands = |piece: usize| {
        let (half, middle) = halves[piece];
        it.pieces.iter().position(|row| deep(half, &Lay::new(row[piece].point(middle), row[piece].turn)) > -0.002).unwrap()
    };
    let lands: Vec<usize> = (0..7).map(lands).collect();
    let mut known = lands.clone();
    known.sort_unstable();
    known.dedup();
    assert!(known.len() >= 4 && known[known.len() - 1] - known[0] >= 5, "{lands:?}");
    for (index, piece) in prop.pieces().iter().enumerate().skip(1) {
        let on = if index == 1 { 0 } else { 1 };
        let most = it.pieces.iter().map(|row| row[on].turn.angle_between(row[index].turn)).fold(0.0, f32::max);
        assert!(most.to_degrees() > 15.0 && most < piece.bends + 0.09, "{} bends {}", piece.name, most.to_degrees());
        let torn = it.pieces.iter().map(|row| row[on].point(piece.at).distance(row[index].point(piece.at))).fold(0.0, f32::max);
        assert!(torn < 0.002, "{torn}");
    }
    assert!(it.rests - 2.0 < 1.0, "{}", it.rests - 2.0);
    let goal = beside(&it.lays[it.lays.len() - 1], vec3(0.03, -0.04, 0.0), 4.0);
    let led = fall(&sack_drop(&prop), &solids, &Rest::At { lay: goal, budget: BUDGET }, 60.0).unwrap();
    assert_eq!(led.lays.last(), Some(&goal));
}

#[test]
fn what_presses_on_the_ground_is_what_the_thing_lost_and_its_weight() {
    let solids = floor();
    for (name, prop, make) in [("box", crate_box(), box_drop as fn(&Prop) -> Drop), ("board", board(), board_drop), ("limp", sack(), sack_drop)] {
        let drop = make(&prop);
        let it = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
        let off = unbalanced(&it, prop.weight(), drop.speed);
        assert!(off < 0.05, "{name}: {off}");
    }
}

#[test]
fn a_budget_that_is_too_small_says_how_much_it_takes() {
    let (prop, solids) = (board(), floor());
    let drop = board_drop(&prop);
    let free = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
    let goal = beside(&free.lays[free.lays.len() - 1], vec3(0.036, -0.048, 0.0), 4.0);
    let budget = Assist { metres: 0.01, degrees: 1.0, speed: 0.0, spin: 0.0 };
    let error = fall(&drop, &solids, &Rest::At { lay: goal, budget }, 60.0).unwrap_err();
    let TooFar { needs, .. } = *error.downcast_ref::<TooFar>().unwrap();
    assert!((needs.metres - 0.06).abs() < 0.002 && (needs.degrees - 4.0).abs() < 0.1, "{needs}");
    assert!(error.to_string().contains("0.0100 m") && error.to_string().contains(&format!("{:.4} m", needs.metres)));
}

/// By its own grip of 0.5 and the 0.6 of all ground, of which the middle counts.
#[test]
fn a_slab_slides_as_far_as_its_grip_says() {
    let solids = floor();
    let prop = Prop::read(r#"{"weight": 1.0, "feel": [0.5, 0.0, 1.0], "solids": [{"hull": {"box": [0.2, 0.2, 0.005]}}]}"#).unwrap();
    for (high, speed) in [(0.0, 1.5), (0.0, 3.0), (0.1, 2.0), (0.2, 3.0)] {
        let drop = dropped(&prop, Lay::new(vec3(-2.0, 0.0, 0.005 + high), Quat::IDENTITY), vec3(speed, 0.0, 0.0), Vec3::ZERO);
        let it = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
        // What stops its fall also takes some of its speed.
        let hits = (2.0 * 9.81 * high).sqrt();
        let left = speed - 0.55 * hits;
        let there = speed * hits / 9.81 + left * left / (2.0 * 0.55 * 9.81);
        let went = it.lays[it.lays.len() - 1].at.x + 2.0;
        assert!((went - there).abs() < 0.05 * there, "from {high} m with {speed} m/s it goes {went} m, and should {there}");
    }
}

#[test]
fn anything_comes_to_rest_on_uneven_ground_and_its_contacts_lie_on_that() {
    let solids = Solids::field(Vec2::splat(-6.0), Vec2::splat(6.0), 0.05, &hill);
    let simple = |hull: &str, weight: f32| Prop::read(&format!(r#"{{"weight": {weight}, "solids": [{{"hull": {hull}}}]}}"#)).unwrap();
    let all = [
        ("board", board()),
        ("limp", sack()),
        ("card", simple(r#"{"box": [0.045, 0.03, 0.001]}"#, 0.01)),
        ("rod", simple(r#"{"pill": [0.004, 0.04]}"#, 0.01)),
        ("can", simple(r#"{"round": [0.033, 0.06]}"#, 0.35)),
        ("ball", simple(r#"{"ball": 0.05}"#, 0.4)),
        ("wedge", simple(r#"{"tight": [[-0.1, -0.1, -0.05], [0.1, -0.1, -0.05], [0.0, 0.1, -0.05], [0.0, 0.0, 0.1]]}"#, 0.5)),
    ];
    for (name, prop) in &all {
        for it in 0..4 {
            let one = |by: f32| (it as f32 * by + by).sin();
            let from = Lay::new(vec3(one(1.3), one(2.1), 1.0), Quat::from_scaled_axis(vec3(one(3.7), one(0.7), one(5.1)) * 1.5));
            let drop = dropped(prop, from, vec3(one(2.9), one(4.3), one(1.9)), vec3(one(7.7), one(6.1), one(8.3)) * 4.0);
            let it = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
            assert!(unbalanced(&it, prop.weight(), drop.speed) < 0.05, "{name}");
            sane(&it);
            for contact in &it.contacts {
                let off = contact.at.z - hill(contact.at.truncate());
                assert!(off.abs() < 0.006, "{name}: {off} over the ground");
            }
        }
    }
}

/// The deepest that the underside of a board is in the hills, looked at every centimetre.
fn deep_in_hills(lay: &Lay) -> f32 {
    let along = (0..=170).flat_map(|y| [-0.05, 0.0, 0.05].into_iter().flat_map(move |x| [-0.01, 0.01].map(|z| vec3(x, y as f32 * 0.01 - 0.85, z))));
    along.map(|it| lay.point(it)).map(|it| hill(it.truncate()) - it.z).fold(0.0, f32::max)
}

#[test]
fn a_board_that_has_to_end_somewhere_on_hills_keeps_out_of_them() {
    let solids = Solids::field(Vec2::splat(-3.0), Vec2::splat(3.0), 0.02, &hill);
    let prop = board();
    let drop = board_drop(&prop);
    // Somewhere it can really lie: where it ends after another drop.
    let other = Drop { speed: drop.speed + vec3(0.12, -0.1, 0.0), ..drop };
    let goal = fall(&other, &solids, &Rest::Free, 60.0).unwrap().lays.pop().unwrap();
    let budget = Assist { metres: 0.06, degrees: 6.0, speed: 0.4, spin: 0.5 };
    let it = fall(&drop, &solids, &Rest::At { lay: goal, budget }, 240.0).unwrap();
    let most = |it: &Fall| it.lays.iter().map(deep_in_hills).fold(0.0, f32::max);
    assert_eq!(it.lays.last(), Some(&goal));
    assert!(most(&it) < 0.001, "{}", most(&it));
}

#[test]
fn a_fall_that_is_led_moves_as_smoothly_as_one_that_is_free() {
    let (prop, solids) = (board(), floor());
    let drop = board_drop(&prop);
    let free = fall(&drop, &solids, &Rest::Free, 240.0).unwrap();
    // Without any other speed, so all of it has to be spread.
    let budget = Assist { metres: 0.07, degrees: 5.0, speed: 0.0, spin: 0.0 };
    let goal = beside(&free.lays[free.lays.len() - 1], vec3(0.036, -0.048, 0.0), 4.0);
    let it = fall(&drop, &solids, &Rest::At { lay: goal, budget }, 240.0).unwrap();
    assert!((it.assist.metres - 0.06).abs() < 0.001 && it.assist.speed == 0.0, "{}", it.assist);
    // Its speed changes no more from one frame to the next, but for a little.
    let jerk = |it: &Fall, look: usize| {
        let at = |look: usize| it.lays[look].at;
        (at(look + 1) - 2.0 * at(look) + at(look - 1)).length() * 240.0
    };
    for look in 1..free.lays.len().min(it.lays.len()) - 1 {
        assert!(jerk(&it, look) < jerk(&free, look) * 1.3 + 0.05, "{look}: {} and {}", jerk(&it, look), jerk(&free, look));
    }
    // What it gives to the ground is still what the solver said.
    assert!(unbalanced(&it, 2.5, drop.speed) < 0.05);
}

#[test]
fn a_joint_ends_where_it_may_bend_no_further() {
    let piece = |name: &str, on: &str, at: f32| {
        format!(
            r#"{{"name": "{name}", {on} "at": [0, {at}, 0], "hull": {{"pill": [0.01, 0.0]}}, "middle": [0, {}, 0], "share": 0.25, "stiff": 0.0005, "damp": 0.00001, "bends": 0.3}}"#,
            at + 0.03
        )
    };
    let pieces = [piece("a", "", 0.0), piece("b", r#""on": "a","#, 0.06), piece("c", r#""on": "b","#, 0.12), piece("d", r#""on": "c","#, 0.18)].join(",");
    let chain =
        Prop::read(&format!(r#"{{"weight": 0.1, "solids": [{{"hull": {{"box": [0.01, 0.12, 0.01]}}, "at": [0, 0.12, 0]}}], "pieces": [{pieces}]}}"#)).unwrap();
    let from = Lay::new(vec3(0.0, 0.0, 0.8), Quat::from_rotation_x(1.2));
    // Given piece by piece, and already bent a little.
    let bent = |index: usize| {
        let on = vec3(0.0, 0.06 * index as f32, 0.0);
        let turn = Quat::from_rotation_x(0.1);
        Lay::new(on - turn * on, turn)
    };
    let mut lays = vec![from];
    for index in 1..4 {
        lays.push(bent(index).within(&lays[index - 1]));
    }
    let drop = Drop { pieces: Some(&lays), ..dropped(&chain, from, Vec3::ZERO, Vec3::ZERO) };
    let it = fall(&drop, &floor(), &Rest::Free, 240.0).unwrap();
    assert_eq!(it.pieces[0], lays);
    let most = it.pieces.iter().flat_map(|row| row.windows(2).map(|it| it[0].turn.angle_between(it[1].turn))).fold(0.0, f32::max);
    assert!((0.29..0.36).contains(&most), "{most}");
    assert!(fall(&Drop { pieces: Some(&lays[1..]), ..drop }, &floor(), &Rest::Free, 60.0).is_err());
}

const STOOL: &str = r#"{
    "weight": 3.0, "middle": [0, 0, 0.35], "feel": [0.5, 0.0, 1.0],
    "solids": [
        {"hull": {"box": [0.2, 0.2, 0.02]}, "at": [0, 0, 0.42]},
        {"hull": {"round": [0.015, 0.2]}, "at": [0.17, 0.17, 0.2]},
        {"hull": {"round": [0.015, 0.2]}, "at": [-0.17, 0.17, 0.2]},
        {"hull": {"round": [0.015, 0.2]}, "at": [0.17, -0.17, 0.2]},
        {"hull": {"round": [0.015, 0.2]}, "at": [-0.17, -0.17, 0.2]},
        {"hull": {"box": [0.2, 0.005, 0.1]}, "at": [0, 0.2, 0.54], "part": "back"}
    ],
    "joints": {"back": {"way": "turns", "at": [0, 0.2, 0.44], "axis": [1, 0, 0], "range": [0, 1.6], "heavy": 0.01}}
}"#;

#[test]
fn a_thing_with_parts_is_one_shape_and_stands_on_each_leg() {
    let stool = Prop::read(STOOL).unwrap();
    let (up, down) = (About::posed(&stool, &stool.rests()).unwrap(), About::posed(&stool, &[1.57]).unwrap());
    assert!((up.middle.z + up.half.z - 0.64).abs() < 1e-3 && up.heart == vec3(0.0, 0.0, 0.35) && up.weight == 3.0);
    // Its back lies on it, or beside it.
    assert!((down.middle.z + down.half.z - 0.445).abs() < 2e-3 && down.half.y < 0.25, "{:?} {:?}", down.middle, down.half);
    assert!(About::posed(&stool, &[]).is_err());
    let drop = Drop { joints: &[0.0], ..dropped(&stool, Lay::new(vec3(0.0, 0.0, 0.05), Quat::from_rotation_z(0.3)), Vec3::ZERO, Vec3::ZERO) };
    let it = fall(&drop, &floor(), &Rest::Free, 60.0).unwrap();
    assert!(it.lays[it.lays.len() - 1].at.length() < 0.005 && unbalanced(&it, 3.0, Vec3::ZERO) < 0.05);
    let first: Vec<&Contact> = it.contacts.iter().filter(|own| own.from == it.contacts[0].from).collect();
    assert_eq!(first.len(), 4, "{first:?}");
    assert!(first.iter().all(|it| it.print.oval && (it.print.half - 0.015).abs().max_element() < 1e-3 && (it.at.length() - 0.24).abs() < 0.002), "{first:?}");
}

#[test]
fn what_cannot_fall_says_why() {
    let prop = crate_box();
    let drop = box_drop(&prop);
    let nowhere = Solids::field(Vec2::splat(50.0), Vec2::splat(51.0), 0.5, &|_| 0.0);
    assert!(fall(&drop, &nowhere, &Rest::Free, 60.0).unwrap_err().to_string().contains("no ground"));
    assert!(fall(&drop, &floor(), &Rest::Free, 0.0).is_err());
    assert!(fall(&Drop { speed: Vec3::NAN, ..drop }, &floor(), &Rest::Free, 60.0).is_err());
    assert!(fall(&Drop { joints: &[1.0], ..drop }, &floor(), &Rest::Free, 60.0).is_err());
}

#[test]
fn a_blow_says_how_fast_it_came_and_what_lies_there_does_not() {
    let sheet = r#"{"weight": 1.0, "feel": [0.6, 0.0, 1.0], "solids": [{"hull": {"box": [0.1, 0.1, 0.05]}}]}"#;
    let prop = Prop::read(sheet).unwrap();
    let floor = Solids::field(Vec2::splat(-2.0), Vec2::splat(2.0), 0.5, &|_| 0.0);
    let drop = Drop {
        prop: &prop,
        joints: &[],
        from: Lay::new(Vec3::Z * 0.55, Quat::IDENTITY),
        speed: Vec3::X * 4.0,
        spin: Vec3::ZERO,
        pieces: None,
        second: 1.0,
        source: 3,
    };
    let made = fall(&drop, &floor, &Rest::Free, 60.0).unwrap();
    // Half a metre down. The blow itself takes up to 0.6 times that of its speed ahead, and with the rest it slides on.
    let fast = (2.0f32 * 9.81 * 0.5).sqrt();
    assert!((made.contacts[0].comes.unwrap() - fast).abs() < 0.15, "{:?}", made.contacts[0]);
    let told: Vec<_> = made.contacts.iter().map(|it| (it.from, it.seconds, it.comes, it.impulse.z, it.is_sane())).collect();
    assert!(made.contacts.iter().all(|it| it.is_sane()) && made.contacts.len() > 5 && made.contacts[1..].iter().all(|it| it.comes == Some(0.0)), "{told:?}");
}

#[test]
fn a_hull_of_any_size_is_a_shape_with_all_of_its_height() {
    let turn = Quat::from_scaled_axis(vec3(0.7, -1.1, 0.4));
    // A corner, a pyramid that is nearly flat, and a sheet.
    let corner = vec![vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0)];
    let flat = vec![vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(1.0, 1.0, 0.0), vec3(0.5, 0.5, 0.01)];
    let sheet: Vec<Vec3> = (0..8).map(|it| vec3((it & 1) as f32, (it >> 1 & 1) as f32 * 0.6, (it >> 2) as f32 * 0.002)).collect();
    for (name, shape, turns) in [("corner", &corner, true), ("flat", &flat, true), ("sheet", &sheet, true), ("flat", &flat, false), ("sheet", &sheet, false)] {
        for size in [0.0012, 0.01, 0.1, 3.0] {
            let points: Vec<Vec3> = shape.iter().map(|it| if turns { turn * *it } else { *it } * size).collect();
            let text: Vec<String> = points.iter().map(|it| format!("{:?}", it.to_array())).collect();
            let prop = Prop::read(&format!(r#"{{"weight": 0.001, "solids": [{{"hull": {{"tight": [{}]}}}}]}}"#, text.join(","))).unwrap();
            let about = About::posed(&prop, &[]).unwrap_or_else(|error| panic!("{name} of {size} m: {error}"));
            let (low, high) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(*it), high.max(*it)));
            assert!(
                (about.half * 2.0 - (high - low)).abs().max_element() < 1e-3 * size,
                "{name} of {size} m is {} and should be {}",
                about.half * 2.0,
                high - low
            );
        }
    }
}

#[test]
fn a_budget_that_cannot_be_is_refused() {
    let (prop, solids) = (crate_box(), floor());
    let drop = box_drop(&prop);
    let lay = fall(&drop, &solids, &Rest::Free, 60.0).unwrap().lays.pop().unwrap();
    for odd in [-0.1, f32::NAN, f32::NEG_INFINITY] {
        for budget in [Assist { metres: odd, ..BUDGET }, Assist { degrees: odd, ..BUDGET }, Assist { speed: odd, ..BUDGET }, Assist { spin: odd, ..BUDGET }] {
            let error = fall(&drop, &solids, &Rest::At { lay: beside(&lay, vec3(0.02, 0.01, 0.0), 2.0), budget }, 60.0).unwrap_err();
            assert!(error.downcast_ref::<TooFar>().is_none() && error.to_string().contains("budget"), "{error}");
        }
    }
}

#[test]
fn a_led_fall_on_hills_presses_on_the_ground_where_it_goes_now() {
    let high = |at: Vec2| 0.12 * (3.0 * at.x).sin() * (2.6 * at.y).cos();
    let up = |at: Vec2| vec3(-0.36 * (3.0 * at.x).cos() * (2.6 * at.y).cos(), 0.312 * (3.0 * at.x).sin() * (2.6 * at.y).sin(), 1.0).normalize();
    let solids = Solids::field(Vec2::splat(-3.0), Vec2::splat(3.0), 0.02, &high);
    let prop = Prop::read(r#"{"weight": 1.0, "feel": [0.8, 0.05, 1.0], "solids": [{"hull": {"box": [0.06, 0.08, 0.03]}}]}"#).unwrap();
    // Degrees between what the contacts say is out of the ground and what is, weighed by how hard they press.
    let off = |it: &Fall| {
        let each = it.contacts.iter().map(|own| (own.normal.angle_between(up(own.at.truncate())).to_degrees(), own.impulse.length()));
        let (sum, all) = each.fold((0.0, 0.0), |sum, it| (sum.0 + it.0 * it.1, sum.1 + it.1));
        sum / all
    };
    let mut led = 0;
    for case in 0..5 {
        let one = |by: f32| (case as f32 * by + by).sin();
        let from = Lay::new(vec3(one(1.3), one(2.1), 0.7), Quat::from_scaled_axis(vec3(one(3.7), one(0.7), one(5.1)) * 0.4));
        let drop = dropped(&prop, from, vec3(one(2.9), one(4.3), 0.0) * 0.4, Vec3::ZERO);
        let free = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
        // Where it lies after another drop, up to 0.2 m further. Its speed stays, so all of that is spread over its way.
        let other = Drop { from: Lay::new(from.at + vec3(one(1.7), one(3.1), 0.0) * 0.15, from.turn), ..drop };
        let lay = fall(&other, &solids, &Rest::Free, 60.0).unwrap().lays.pop().unwrap();
        let budget = Assist { metres: 0.5, degrees: 60.0, speed: 0.0, spin: 0.0 };
        let it = fall(&drop, &solids, &Rest::At { lay, budget }, 60.0).unwrap();
        assert!(off(&it) < off(&free) + 0.5, "{case}: {} and {}", off(&it), off(&free));
        // The middle of its weight goes no other way around, so what it gives to the ground does not turn with it.
        assert!(unbalanced(&it, 1.0, drop.speed) < 0.02, "{case}");
        sane(&it);
        led += usize::from(it.assist.degrees > 6.0);
    }
    assert!(led >= 3);
}

#[test]
fn a_floor_stays_flat_under_something_that_ends_tilted() {
    let (prop, solids) = (crate_box(), floor());
    let drop = box_drop(&prop);
    let mut lay = fall(&drop, &solids, &Rest::Free, 60.0).unwrap().lays.pop().unwrap();
    lay.turn = (Quat::from_rotation_x(0.2) * lay.turn).normalize();
    let budget = Assist { metres: 0.5, degrees: 15.0, speed: 0.0, spin: 0.0 };
    let it = fall(&drop, &solids, &Rest::At { lay, budget }, 60.0).unwrap();
    // The solver itself is up to a degree off when a corner hits.
    let most = it.contacts.iter().map(|it| it.normal.angle_between(Vec3::Z).to_degrees()).fold(0.0, f32::max);
    assert!(it.assist.degrees > 10.0 && most < 1.5, "{}, and {most} degrees", it.assist);
}

#[test]
fn the_far_edge_of_a_board_strikes_even_while_the_first_edge_still_presses() {
    let board = Prop::read(r#"{"weight":2.6,"feel":[0.5,0.0,2.0],"solids":[{"hull":{"box":[0.045,0.85,0.007]}}]}"#).unwrap();
    let solids = Solids::field(Vec2::splat(-3.0), Vec2::splat(3.0), 0.5, &|_| 0.0);
    for angle in [0.6f32, 0.0] {
        let lay = Lay::new(vec3(0.0, 0.0, if angle == 0.0 { 0.72 } else { 0.85 * angle.sin() + 0.02 }), Quat::from_rotation_x(angle));
        let drop = Drop { second: 0.0, ..dropped(&board, lay, Vec3::ZERO, Vec3::ZERO) };
        let reference = fall(&drop, &solids, &Rest::Free, 60.0).unwrap();
        let front = vec3(0.0, 0.85, -0.007);
        let speed = reference.lays.windows(2).map(|pair| (pair[0].point(front).z - pair[1].point(front).z) * 60.0).fold(0.0, f32::max);
        let slam = reference.contacts.iter().filter(|c| c.at.y + c.print.half.y > 0.8).max_by(|a, b| a.comes.unwrap().total_cmp(&b.comes.unwrap())).unwrap();
        // The speed of the whole striking region is an impulse-weighted average. Only the tip moves at full speed.
        assert!(slam.presses() > 1.0 && (0.6 * speed..1.1 * speed).contains(&slam.comes.unwrap()));
        if angle > 0.0 {
            assert!(reference.contacts.iter().any(|c| c.from < slam.from && c.until() >= slam.from - 1e-5 && c.at.y < -0.5 && c.comes == Some(0.0)));
        }
        for fps in [30.0, 60.0, 90.0, 120.0, 240.0] {
            let other = fall(&drop, &solids, &Rest::Free, fps).unwrap();
            assert_eq!(other.contacts, reference.contacts);
        }
    }
}
