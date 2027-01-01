use glam::{Vec3, vec3};

use super::*;

/// A seat of 50 by 50 cm with its middle at zero.
fn seat() -> Cover {
    let flat = [vec3(-0.25, -0.25, 0.0), vec3(0.25, -0.25, 0.0), vec3(0.25, 0.25, 0.0), vec3(-0.25, 0.25, 0.0)];
    Cover::new(&[[flat[0], flat[1], flat[2]], [flat[0], flat[2], flat[3]]], 0.08).unwrap()
}

fn gives() -> Gives {
    serde_json::from_str(r#"{"up": [0, 0, 1], "deepest": 0.08}"#).unwrap()
}

fn at(cover: &Cover, deep: &[f32], x: f32, y: f32) -> f32 {
    let cell = (Vec2::new(x, y) / CELL).round().as_ivec2() - cover.first;
    deep[cell.y as usize * cover.size[0] + cell.x as usize]
}

#[test]
fn a_cover_goes_as_deep_as_the_body_and_slopes_up_around_it() {
    let cover = seat();
    let ball = Pill::new(vec3(0.0, -0.03, 0.05), vec3(0.0, 0.03, 0.05), 0.09);
    let deep = cover.pressed(&[ball]).unwrap();
    assert!((at(&cover, &deep, 0.0, 0.0) - 0.04).abs() < 1e-3, "{}", at(&cover, &deep, 0.0, 0.0));
    let slope: Vec<f32> = (0..26).map(|it| at(&cover, &deep, it as f32 * 0.01, 0.0)).collect();
    assert!(slope.windows(2).all(|it| it[1] <= it[0] + 1e-5), "it only comes up: {slope:?}");
    assert!(slope[11] > 0.004 && slope[25] < LEAST, "the skin goes along beside the body, and the seam holds it: {slope:?}");
    assert!(slope.windows(2).all(|it| it[0] - it[1] < 0.012), "no step: {slope:?}");
    assert!(cover.pressed(&[Pill::new(Vec3::Z * 0.3, Vec3::Z * 0.3, 0.1)]).is_none(), "nobody touches it");
}

#[test]
fn what_is_under_a_chair_or_behind_its_back_is_no_weight_on_it() {
    let box_of = |high: f32| [vec3(-0.25, -0.25, high), vec3(0.25, -0.25, high), vec3(0.25, 0.25, high), vec3(-0.25, 0.25, high)];
    let (top, under) = (box_of(0.0), box_of(-0.12));
    let triangles = [[top[0], top[1], top[2]], [top[0], top[2], top[3]], [under[0], under[2], under[1]], [under[0], under[3], under[2]]];
    let cover = Cover::new(&triangles, 0.08).unwrap();
    let shin = Pill::new(vec3(0.0, 0.0, -0.45), vec3(0.0, 0.1, -0.2), 0.05);
    assert!(cover.pressed(&[shin]).is_none(), "feet that she pulls in under her chair");
    // The legs of a chair that is one mesh reach the floor, and a pad is thinner than what lies on it.
    let mut whole = triangles.to_vec();
    whole.extend([0, 1].map(|it| [0, 1, 2].map(|corner| triangles[2 + it][corner] - Vec3::Z * 0.33)));
    assert!(Cover::new(&whole, 0.08).unwrap().pressed(&[shin]).is_none(), "feet that she pulls in between its legs");
    let thigh = Pill::new(vec3(0.0, -0.1, -0.03), vec3(0.0, 0.1, -0.03), 0.07);
    let deep = seat().pressed(&[thigh]).unwrap();
    assert!((at(&seat(), &deep, 0.0, 0.0) - 0.08).abs() < 1e-3, "it gives way as far as it can: {}", at(&seat(), &deep, 0.0, 0.0));
    let deep = cover.pressed(&[Pill::new(vec3(0.0, 0.0, 0.03), vec3(0.0, 0.0, 0.03), 0.06)]).unwrap();
    assert!((at(&cover, &deep, 0.0, 0.0) - 0.03).abs() < 1e-3);
    // A round limb leaves a round hollow, without corners.
    let (beside, corner) = (at(&cover, &deep, 0.06, 0.0), at(&cover, &deep, 0.06, 0.06));
    assert!(corner < beside, "{corner} in the corner and {beside} beside it");
}

#[test]
fn a_cushion_that_is_mirrored_or_stretched_looks_the_way_its_side_does() {
    for (up, scale) in [(Vec3::Y, vec3(1.0, -1.0, 1.0)), (vec3(0.0, -0.9, 0.4), vec3(1.0, 1.0, -2.0)), (vec3(0.3, 0.2, 1.0), vec3(3.0, 1.0, 0.5))] {
        // Two ways along the side, which are still along it once it is stretched.
        let (along, aside) = up.normalize().any_orthonormal_pair();
        let side = (along * scale).cross(aside * scale).normalize() * scale.element_product().signum() * along.cross(aside).dot(up).signum();
        assert!((lies(up, scale) * side).distance(Vec3::Z) < 1e-5, "{up} at {scale}: {}", lies(up, scale) * side);
    }
}

fn beat(from: u32, until: u32, before: i64, runs_on: bool) -> Beat {
    let row = serde_json::json!({"id": "", "kind": "Line", "in": from, "out": until, "speak": from, "hush": from, "loop": -1, "runsOn": runs_on, "ends": false, "before": before});
    serde_json::from_value(row).unwrap()
}

#[test]
fn a_beat_goes_on_where_the_story_comes_from() {
    // The second one comes right after the first, the third after the first as well, and the fourth runs on after that.
    let beats = [beat(0, 10, -1, false), beat(10, 20, 0, false), beat(20, 30, 0, true), beat(30, 40, 2, false)];
    let bridge: Bridge = serde_json::from_value(serde_json::json!({"from": 1, "to": 3, "in": 40, "out": 45})).unwrap();
    let known = before(&beats, &[bridge], 46);
    assert_eq!([0, 5, 10, 20, 30, 40].map(|it| known[it]), [None, Some(4), Some(9), Some(9), Some(29), Some(19)]);
    // A scene without beats is one strip.
    assert_eq!(before(&[], &[], 3), [None, Some(0), Some(1)]);
}

#[test]
fn every_frame_is_worked_out_after_the_one_that_it_comes_after() {
    let mut later = before(&[beat(0, 10, 1, false), beat(10, 20, -1, false)], &[], 20);
    assert_eq!(later[0], Some(19), "a beat that stands before the one it follows on");
    let mut ring = before(&[beat(0, 10, 1, false), beat(10, 20, 0, false)], &[], 20);
    for known in [&mut later, &mut ring] {
        let order = order(known);
        let when = |frame: usize| order.iter().position(|it| *it == frame).unwrap();
        assert_eq!(order.len(), 20);
        assert!((0..20).all(|it| known[it].is_none_or(|before| when(before) < when(it))), "{order:?}");
    }
    assert_eq!(ring.iter().filter(|it| it.is_none()).count(), 1, "a ring begins somewhere");
}

/// A cushion of the seat above, of which the hollow in the middle is so deep at each frame.
fn cushion(deep: &[f32]) -> Cushion {
    let cover = seat();
    let mut made = Cushion {
        thing: 0,
        lies: Quat::IDENTITY,
        first: cover.first,
        size: cover.size,
        below: 0.02,
        hollows: Vec::new(),
        frames: vec![None; deep.len()],
        lay: None,
        shown: None,
    };
    for (frame, deep) in deep.iter().enumerate() {
        let held = (*deep > 0.0).then(|| vec![*deep; cover.high.len()]);
        made.next(frame, None, held, &gives(), 1.0 / 30.0);
    }
    made
}

#[test]
fn between_two_frames_it_lies_between_both_and_before_a_cut_it_waits() {
    let mut made = cushion(&[0.02, 0.04, 0.0, 0.06]);
    let mut deep = |at: f64| made.dents(at, &[false, true, false, true]).map_or(0.0, |it| -it.tiles[0].dents.iter().map(|it| it.high).fold(0.0, f32::min));
    for (at, want) in [(0.0, 0.02), (0.5, 0.03), (1.0, 0.04), (1.5, 0.04), (2.0, 0.0), (2.5, 0.03), (3.0, 0.06), (9.0, 0.06)] {
        assert!((deep(at) - want).abs() < 2e-4, "{} at {at}, and not {want}", deep(at));
    }
    assert!(cushion(&[]).dents(0.0, &[]).is_none());
    // Frame 123 of a strip begins a hair before itself as a second, and has nothing of the one before the cut.
    let second = 123.0 / 30.0 * 30.0;
    assert!(second < 123.0);
    let mut long = [0.0; 124];
    long[122] = 0.04;
    let mut follows = [true; 124];
    follows[123] = false;
    assert!(cushion(&long).dents(second, &follows).is_none(), "the hollow of the beat before");
    // As good as on the next frame, where nobody lies in it any more.
    assert!(cushion(&[0.04, 0.0]).dents(0.999, &[false, true]).is_none());
}

#[test]
fn somebody_who_sits_still_costs_one_hollow_and_leaves_one_when_she_goes() {
    let cover = seat();
    let mut made = cushion(&[0.0; 40]);
    let mut before = None;
    for frame in 0..40 {
        let held = (frame < 20).then(|| vec![0.05; cover.high.len()]);
        made.next(frame, before, held, &gives(), 1.0 / 30.0);
        before = Some(frame);
    }
    assert!((1..20).all(|it| made.frames[it] == made.frames[0]), "she sits still");
    let left = |frame: usize| f32::from(made.hollows[made.frames[frame].unwrap() as usize][0]) / FINE;
    assert!(left(20) < 0.05 && left(39) < left(20) && left(39) > 0.008, "{} and then {}", left(20), left(39));
}

#[test]
fn what_fills_up_slower_than_one_sees_still_comes_all_the_way_up() {
    let cover = seat();
    let mut made = cushion(&[0.0; 1200]);
    for frame in 0..1200 {
        made.next(frame, frame.checked_sub(1), (frame == 0).then(|| vec![0.05; cover.high.len()]), &gives(), 1.0 / 30.0);
    }
    let left = |second: usize| made.frames[second * 30].map_or(0.0, |it| f32::from(made.hollows[it as usize][0]) / FINE);
    // Half of what stays is gone in each four seconds, whatever makes another picture.
    for (from, to) in [(2, 6), (6, 10), (10, 14)] {
        assert!((left(to) / left(from) - 0.5).abs() < 0.03, "{} at {from} s and {} at {to} s", left(from), left(to));
    }
    assert_eq!(left(39), 0.0);
    assert!(made.hollows.len() < 200, "{} hollows", made.hollows.len());
    // A beat that goes on from another place in the strip begins with what lay there.
    let after = left(2);
    made.next(5, Some(60), None, &gives(), 1.0 / 30.0);
    assert!((f32::from(made.hollows[made.frames[5].unwrap() as usize][0]) / FINE - after).abs() < 2e-4);
}

#[test]
fn numbers_that_mean_nothing_are_refused() {
    for wrong in [r#"{"up": [0, 0, 0], "deepest": 0.08}"#, r#"{"up": [0, 0, 1], "deepest": -0.1}"#, r#"{"up": [0, 0, 1], "deepest": 0.1, "keeps": -1}"#] {
        assert!(serde_json::from_str::<Gives>(wrong).unwrap().check().is_err(), "{wrong}");
    }
    assert!(gives().check().is_ok());
}

#[test]
fn a_hollow_comes_up_at_once_for_the_most_part_and_then_slowly() {
    let gives = gives();
    let after = |seconds: f32| (0..(seconds * 30.0) as usize).fold(0.05, |deep, _| rises(deep, &gives, 1.0 / 30.0));
    assert!(after(0.5) < 0.016 && after(0.5) > 0.009, "{}", after(0.5));
    assert!((after(4.5) / after(0.5) - 0.5).abs() < 0.12, "{} {}", after(0.5), after(4.5));
    assert!(after(40.0) < LEAST);
}

#[test]
fn squares_lie_where_the_cushion_has_them() {
    let made = tiles(IVec2::new(-3, 60), [8, 8], |cell| cell as f32 * 0.001);
    assert_eq!(made.tiles.iter().map(|it| it.first).collect::<Vec<_>>(), [IVec2::new(-64, 0), IVec2::ZERO, IVec2::new(-64, 64), IVec2::new(0, 64)]);
    let high = |at: IVec2| {
        let side = IVec2::splat(TILE as i32);
        let tile = made.tiles.iter().find(|it| it.first == at.div_euclid(side) * side).unwrap();
        let own = at - tile.first;
        tile.dents[own.y as usize * TILE + own.x as usize].high
    };
    for (at, want) in [(IVec2::new(-1, 61), -0.010), (IVec2::new(4, 67), -0.063), (IVec2::new(5, 67), 0.0)] {
        assert!((high(at) - want).abs() < 1e-6, "{at}: {}", high(at));
    }
}

#[test]
fn cushions_cache_roundtrip_is_exact() {
    let path = std::env::temp_dir().join(format!("heaven-cushions-cache-{}.bin", std::process::id()));
    let item = cushion(&[0.02, 0.04, 0.0, 0.06]);
    let orig = Cushions { all: vec![item], follows: vec![false, true, false, true], fps: 30.0 };
    save_cushions_cache(&path, &orig).unwrap();
    let mut loaded = load_cushions_cache(&path, 30.0).unwrap();
    assert_eq!(loaded.follows, orig.follows);
    assert_eq!(loaded.all.len(), 1);
    assert_eq!(loaded.all[0].hollows, orig.all[0].hollows);
    assert_eq!(loaded.all[0].frames, orig.all[0].frames);
    assert_eq!(loaded.all[0].first, orig.all[0].first);
    assert_eq!(loaded.all[0].size, orig.all[0].size);
    assert!(loaded.all[0].dents(0.5, &loaded.follows).is_some());

    // Reject absurd allocation counts.
    let mut corrupt = Vec::from(*CUSHIONS_CACHE_MAGIC);
    corrupt.extend_from_slice(&0u32.to_le_bytes()); // n_follows = 0
    corrupt.extend_from_slice(&u32::MAX.to_le_bytes()); // absurd n_all
    std::fs::write(&path, &corrupt).unwrap();
    assert!(load_cushions_cache(&path, 30.0).is_none());

    // Reject out-of-range hollow indices, mismatched frame counts, and wrong hollow cell lengths.
    let mut bad_idx = cushion(&[0.02, 0.04, 0.0, 0.06]);
    bad_idx.frames[0] = Some(99);
    save_cushions_cache(&path, &Cushions { all: vec![bad_idx], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
    assert!(load_cushions_cache(&path, 30.0).is_none());

    let bad_frames = cushion(&[0.02, 0.04]);
    save_cushions_cache(&path, &Cushions { all: vec![bad_frames], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
    assert!(load_cushions_cache(&path, 30.0).is_none());

    let mut bad_cells = cushion(&[0.02, 0.04, 0.0, 0.06]);
    bad_cells.hollows[0] = vec![0, 1, 2].into_boxed_slice();
    save_cushions_cache(&path, &Cushions { all: vec![bad_cells], follows: vec![false, true, false, true], fps: 30.0 }).unwrap();
    assert!(load_cushions_cache(&path, 30.0).is_none());

    let _ = std::fs::remove_file(&path);
}
