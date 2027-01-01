use super::*;

const RUNNER: &str = "/Game/Gear/Meshes/Runner";

/// Snow all around, with a bare road across it at Y 6 to 9, a roof over X 20 and on, and a raft of snow that moves.
fn field(gives: &str) -> (Tracks, Solids) {
    let kinds: Vec<Gives> = serde_json::from_str(gives).unwrap();
    let grounds = Grounds::read(include_str!("../../../../assets/grounds.json")).unwrap();
    let folder = std::env::temp_dir().join("heaven-no-such-place");
    let mut tracks = Tracks::open(&folder, "Hill", &Marks::default(), Sky::default()).unwrap();
    assert!(!tracks.is_soft());
    tracks.kinds = kinds
        .into_iter()
        .map(|gives| {
            let ground = material(&grounds, &gives).unwrap();
            Kind { returns: ground.returns, ground: heaven_asset::Ground { returns: None, ..ground }, gives }
        })
        .collect();
    let pole = Point { at: vec3(0.0, 0.0, -0.02), half: 0.036 };
    tracks.shapes = BTreeMap::from([
        ("Runner".into(), Under::Runner(Runner { from: -0.6, until: 0.7, half: 0.04 })),
        ("Pole".into(), Under::Points(Points { points: vec![pole] })),
    ]);
    let flat = |mesh: &str| {
        let (low, high) = match shape(mesh) {
            "Road" => (vec3(-300.0, 6.0, 0.01), vec3(300.0, 9.0, 0.01)),
            "Roof" => (vec3(20.0, -10.0, 4.0), vec3(40.0, 5.0, 4.0)),
            "Raft" => (vec3(-12.0, -2.0, 0.2), vec3(-8.0, 2.0, 0.2)),
            _ => (vec3(-300.0, -300.0, 0.0), vec3(300.0, 300.0, 0.0)),
        };
        let corner = |x: f32, y: f32| vec3(x, y, low.z);
        Some(vec![[low, corner(high.x, low.y), high], [low, high, corner(low.x, high.y)]])
    };
    let mut solids = Solids::new(Arc::new(flat));
    for name in ["Snow", "Road", "Roof", "Raft"] {
        solids.stand(&format!("/Game/Hill/Meshes/{name}"), Affine3A::IDENTITY, (Vec3::splat(-300.0), Vec3::splat(300.0)), name == "Raft");
    }
    solids.ready();
    solids.fetch(Vec3::ZERO, 50.0);
    (tracks, solids)
}

const POWDER: &str = r#"[{"ground": "powder_snow", "on": ["Snow", "Raft"], "sinks": 0.05, "deepest": 0.12, "runners": 0.03}]"#;

fn at(x: f32, y: f32, z: f32, yaw: f32) -> Affine3A {
    Affine3A::from_rotation_translation(Quat::from_rotation_z(yaw), vec3(x, y, z))
}

fn again(tracks: &Tracks, sky: Sky) -> Tracks {
    let text = serde_json::to_string(&tracks.marks()).unwrap();
    let (mut made, _) = field(POWDER);
    made.sky = sky;
    serde_json::from_str::<Marks>(&text).unwrap().0.into_iter().for_each(|it| made.put(it));
    made
}

/// The squares of the first kind, without the versions of the tiles.
fn lies(tracks: &mut Tracks, eye: Vec3) -> Vec<(IVec2, Arc<[heaven_asset::Dent]>)> {
    tracks.lay(eye, true)[0].dents.iter().map(|it| (it.first, it.dents.clone())).collect()
}

fn high(tracks: &mut Tracks, x: f32, y: f32) -> f32 {
    tracks.lay(vec3(x, y, 1.5), true);
    tracks.high(vec2(x, y))
}

/// Lets one runner go along a way, in pictures of a thirtieth of a second.
fn rides(tracks: &mut Tracks, solids: &Solids, way: impl Iterator<Item = Affine3A>) {
    way.for_each(|it| tracks.glides(solids, [(RUNNER, it)].into_iter(), 1.0 / 30.0));
}

#[test]
fn feet_and_runners_leave_marks_on_ground_exported_as_movable_for_deformation() {
    let (mut tracks, solids) = field(r#"[{"ground":"powder_snow","on":["Raft"],"fixed":true,"sinks":0.05,"deepest":0.12,"runners":0.03}]"#);
    tracks.steps(&solids, &Footfall { at: vec3(-10.0, 0.0, 0.2), yaw: 0.0 });
    assert_eq!(tracks.len(), 1);
    rides(&mut tracks, &solids, [at(-9.0, 0.0, 0.2, 0.0)].into_iter());
    assert_eq!(tracks.len(), 2);
    assert!(high(&mut tracks, -10.0, 0.09) < -0.02);
    assert!(high(&mut tracks, -9.0, 0.0) < -0.01);
}

#[test]
fn a_foot_leaves_its_print_only_where_the_ground_gives_way() {
    let (mut tracks, solids) = field(POWDER);
    for (x, y, z) in [(0.0, 0.0, 0.0), (0.0, 7.5, 0.01), (-10.0, 0.0, 0.2), (0.0, 2.0, 1.0)] {
        tracks.steps(&solids, &Footfall { at: vec3(x, y, z), yaw: 0.0 });
    }
    assert_eq!(tracks.len(), 1, "a road is firm, what moves takes no print along, and a foot in the air leaves none");
    assert!((high(&mut tracks, 0.0, 0.09) + 0.05).abs() < 0.012, "{}", high(&mut tracks, 0.0, 0.09));
    assert_eq!(high(&mut tracks, 0.0, 1.0), 0.0);
    tracks.steps(&solids, &Footfall { at: vec3(0.003, 0.0, 0.0), yaw: 0.0 });
    assert_eq!(tracks.len(), 1, "whoever stands there again leaves nothing new");
    let laid = &tracks.lay(Vec3::ZERO, true)[0];
    assert!((laid.below - UNDER).abs() < 1e-3 && !laid.dents.is_empty());
    assert!(tracks.lay(Vec3::X * 200.0, true)[0].dents.is_empty(), "nobody sees it from there");
}

#[test]
fn a_runner_leaves_one_track_along_its_way_also_through_a_turn() {
    let (mut tracks, solids) = field(POWDER);
    // Straight on with 15 m/s, and then round a corner of 6 m.
    let bend = |it: f32| (it / 40.0 * std::f32::consts::FRAC_PI_2).sin_cos();
    let straight = (0..=20).map(|it| at(0.0, -20.0 + it as f32 * 0.5, 0.0, 0.0));
    let turns = (1..=40).map(|it| (bend(it as f32), it)).map(|((sin, cos), it)| {
        let yaw = it as f32 / 40.0 * std::f32::consts::FRAC_PI_2;
        at(-6.0 + 6.0 * cos, -10.0 + 6.0 * sin, 0.0, yaw)
    });
    rides(&mut tracks, &solids, straight.chain(turns));
    tracks.lay(vec3(0.0, -12.0, 0.0), true);
    for it in 0..=1000 {
        let y = -20.0 + it as f32 * 0.01;
        assert!(tracks.high(vec2(0.0, y)) < -0.02, "a gap at {y}: {}", tracks.high(vec2(0.0, y)));
    }
    for it in 0..=390 {
        let (sin, cos) = bend(it as f32 / 10.0);
        let spot = vec2(-6.0 + 6.0 * cos, -10.0 + 6.0 * sin);
        assert!(tracks.high(spot) < -0.02, "a gap in the turn at {spot}: {}", tracks.high(spot));
    }
    assert!(tracks.high(vec2(0.3, -15.0)).abs() < 0.01, "and nothing beside it");
    assert!(tracks.len() < 120, "{} marks for 20 m", tracks.len());
}

#[test]
fn a_slow_picture_leaves_the_same_track_as_many_fast_ones() {
    let track = |parts: usize| {
        let (mut tracks, solids) = field(POWDER);
        for it in 0..=parts {
            let y = -12.0 + 12.0 * it as f32 / parts as f32;
            tracks.glides(&solids, [(RUNNER, at(1.0, y, 0.0, 0.0))].into_iter(), 1.2 / parts as f32);
        }
        tracks.lay(vec3(1.0, -6.0, 0.0), true);
        (0..=1200).map(|it| tracks.high(vec2(1.0, -12.0 + it as f32 * 0.01))).fold(f32::NEG_INFINITY, f32::max)
    };
    for parts in [3, 36, 1000] {
        assert!(track(parts) < -0.02, "{parts} pictures: {}", track(parts));
    }
}

#[test]
fn whoever_waits_leaves_nothing_more_and_goes_on_from_there() {
    let (mut tracks, solids) = field(POWDER);
    rides(&mut tracks, &solids, (0..=10).map(|it| at(0.0, it as f32 * 0.1, 0.0, 0.0)));
    rides(&mut tracks, &solids, (0..3).map(|_| at(0.0, 1.0, 0.0, 0.0)));
    let count = tracks.len();
    // The clock stands still behind a page, and he stands still after it.
    for seconds in [0.0, 0.0, 1.0 / 30.0, 1.0 / 30.0] {
        (0..50).for_each(|_| tracks.glides(&solids, [(RUNNER, at(0.0, 1.0, 0.0, 0.0))].into_iter(), seconds));
    }
    assert_eq!(tracks.len(), count);
    assert!(high(&mut tracks, 0.0, 1.6) < -0.02, "its tip lies there as well");
    rides(&mut tracks, &solids, (0..=20).map(|it| at(0.0, 1.0 + it as f32 * 0.1, 0.0, 0.0)));
    assert!((10..25).all(|it| high(&mut tracks, 0.0, it as f32 * 0.1) < -0.02));
}

#[test]
fn a_runner_that_lifts_off_or_is_put_elsewhere_leaves_nothing_between() {
    let (mut tracks, solids) = field(POWDER);
    // He leaves the ground at Y -8 and comes down at -4. Then somebody puts him 10 m aside.
    let jump = |y: f32| if (-8.0..-4.0).contains(&y) { 0.5 } else { 0.0 };
    rides(&mut tracks, &solids, (0..=40).map(|it| -12.0 + it as f32 * 0.3).map(|y| at(0.0, y, jump(y), 0.0)));
    rides(&mut tracks, &solids, (0..=5).map(|it| at(10.0, it as f32 * 0.3, 0.0, 0.0)));
    assert!([-10.0, -8.5, -3.0, -1.0].into_iter().all(|y| high(&mut tracks, 0.0, y) < -0.02), "a track before it and after it");
    assert!((-70..-49).all(|it| high(&mut tracks, 0.0, it as f32 * 0.1).abs() < 0.01), "and none below him");
    assert!((15..90).all(|it| high(&mut tracks, it as f32 * 0.1, 0.0).abs() < 0.01), "and none to where he was put");
    assert!(high(&mut tracks, 10.0, 1.0) < -0.02);
    // The same when it is so near that it could have slid there, and somebody says that it did not.
    tracks.lifts();
    rides(&mut tracks, &solids, [at(11.0, 1.5, 0.0, 0.0)].into_iter());
    assert!(high(&mut tracks, 10.5, 1.5).abs() < 0.01 && high(&mut tracks, 11.0, 1.5) < -0.02);
}

#[test]
fn a_track_stops_at_a_firm_road_and_goes_on_behind_it() {
    let (mut tracks, solids) = field(POWDER);
    rides(&mut tracks, &solids, (0..=100).map(|it| at(3.0, it as f32 * 0.15, 0.01, 0.0)));
    assert!(high(&mut tracks, 3.0, 4.0) < -0.02 && high(&mut tracks, 3.0, 12.0) < -0.02);
    assert_eq!(high(&mut tracks, 3.0, 7.5), 0.0, "nothing in the middle of it");
}

#[test]
fn two_runners_and_whatever_is_no_runner_are_told_apart() {
    let (mut tracks, solids) = field(POWDER);
    for it in 0..=30 {
        let y = it as f32 * 0.15;
        let parts = [("/Game/Gear/Meshes/Seat", at(2.0, y, 0.0, 0.0)), (RUNNER, at(-0.3, y, 0.0, 0.0)), (RUNNER, at(0.3, y, 0.0, 0.0))];
        tracks.glides(&solids, parts.into_iter(), 1.0 / 30.0);
    }
    assert!(high(&mut tracks, -0.3, 2.0) < -0.02 && high(&mut tracks, 0.3, 2.0) < -0.02);
    assert!(high(&mut tracks, 0.0, 2.0) > -0.01 && high(&mut tracks, 2.0, 2.0) == 0.0);
}

const POLE: &str = "/Game/Gear/Meshes/Pole";

#[test]
fn a_pole_makes_a_round_hole_where_it_stands_and_none_in_passing() {
    for pictures in [30.0, 60.0, 144.0] {
        let (mut tracks, solids) = field(POWDER);
        let mut goes = |x: f32| tracks.glides(&solids, [(POLE, at(x, 0.0, -0.02, 0.0))].into_iter(), 1.0 / pictures);
        // Two and a half metres a second, however many pictures that is, and then it stands.
        (0..8).for_each(|it| goes(it as f32 * 2.5 / pictures));
        let there = 7.0 * 2.5 / pictures;
        (0..50).for_each(|_| goes(there));
        assert_eq!(tracks.len(), 1, "one hole, at {pictures}");
        assert!((high(&mut tracks, there, 0.0) + 0.04).abs() < 0.01, "as deep as its tip: {}", high(&mut tracks, there, 0.0));
        let around =
            |far: f32| [0, 1, 2, 3, 4, 5, 6, 7].map(|it| tracks.high(vec2(there, 0.0) + Vec2::from_angle(it as f32 * std::f32::consts::FRAC_PI_4) * far));
        let [near, rim] = [around(0.065), around(0.1)];
        let differ = |all: [f32; 8]| all.into_iter().fold(f32::NEG_INFINITY, f32::max) - all.into_iter().fold(f32::INFINITY, f32::min);
        assert!(differ(near) < 0.015 && rim.iter().all(|it| *it > -0.004), "and round: {near:?} {rim:?}");
        let mut kept = again(&tracks, Sky::default());
        assert!(kept.marks() == tracks.marks() && lies(&mut kept, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO), "a kept game has it as well");
    }
}

#[test]
fn a_pole_over_the_ground_leaves_nothing_and_one_that_goes_in_makes_its_hole_deeper() {
    let (mut tracks, solids) = field(POWDER);
    let mut goes = |z: f32| tracks.glides(&solids, [(POLE, at(0.0, 0.0, z, 0.0))].into_iter(), 1.0 / 60.0);
    (0..20).for_each(|_| goes(0.03));
    (0..=20).for_each(|it| goes(0.03 - it as f32 * 0.004));
    (0..20).for_each(|_| goes(-0.05));
    assert!((2..=12).contains(&tracks.len()), "{} marks", tracks.len());
    assert!((high(&mut tracks, 0.0, 0.0) + 0.07).abs() < 0.012, "{}", high(&mut tracks, 0.0, 0.0));
}

#[test]
fn nothing_gives_way_under_a_runner_before_it_is_down() {
    for (runners, over) in [(0.004, 0.051), (0.03, 0.038), (0.05, 0.025)] {
        let gives = format!(r#"[{{"ground": "powder_snow", "on": ["Snow"], "sinks": 0.05, "deepest": 0.12, "runners": {runners}}}]"#);
        let (mut tracks, solids) = field(&gives);
        let at = |x: f32, z: f32| at(x, 0.0, z, 0.0);
        // Somebody lays it down from the side, and holds it a little over the ground for a while.
        rides(&mut tracks, &solids, (0..=10).map(|it| at(0.5 - it as f32 * 0.05, 0.3 - it as f32 * (0.3 - over) / 10.0)));
        rides(&mut tracks, &solids, (0..10).map(|_| at(0.0, over)));
        assert!(tracks.is_empty(), "it is still in the air over {runners}");
        rides(&mut tracks, &solids, (0..=10).map(|it| at(0.0, over * (1.0 - it as f32 / 10.0))));
        assert_eq!(tracks.len(), 1, "{runners}");
        // One that hovers as far over the ground while it glides does not lose its track, and one that lifts does.
        rides(&mut tracks, &solids, (1..=10).map(|it| at(it as f32 * 0.05, over)));
        let glided = tracks.len();
        assert!(glided > 5, "{glided} marks over {runners}");
        rides(&mut tracks, &solids, (11..=20).map(|it| at(it as f32 * 0.05, 0.1)));
        assert!(tracks.len() <= glided + 1, "{runners}");
    }
    // Pressed in deep, it is still in the ground when it is a little higher than where it would rest.
    let (mut tracks, solids) = field(r#"[{"ground": "powder_snow", "on": ["Snow"], "sinks": 0.05, "deepest": 0.12, "runners": 0.05}]"#);
    rides(&mut tracks, &solids, [at(0.0, 0.0, 0.01, 0.0)].into_iter());
    assert_eq!(tracks.len(), 1);
}

#[test]
fn everybody_sees_a_new_track_at_once_and_an_old_one_while_new_ones_come() {
    let (mut tracks, solids) = field(POWDER);
    for it in 0..60 {
        tracks.steps(&solids, &Footfall { at: vec3(12.0, it as f32 * 0.4 - 24.0, 0.0), yaw: 0.0 });
    }
    let mut tracks = again(&tracks, Sky::default());
    tracks.lay(Vec3::X * -100.0, true);
    // Four of them skid with 9 m/s, so each leaves marks in every picture.
    for it in 0..60 {
        let y = it as f32 * 0.3 - 20.0;
        let skids = [-3.0, -2.0, 2.0, 3.0].map(|x| (RUNNER, at(x, y, 0.0, 0.5)));
        tracks.glides(&solids, skids.into_iter(), 1.0 / 30.0);
        tracks.lay(vec3(0.0, y, 1.5), false);
        let behind = vec2(-3.0, y - 1.5);
        assert!(it < 10 || tracks.high(behind) < -0.02, "nothing lies behind them at {y}");
    }
    assert!(tracks.high(vec2(12.0, -3.91)) < -0.02, "the steps of another day are there as well");
}

#[test]
fn a_runner_on_its_edge_cuts_in_on_that_side_also_on_a_slope_and_in_a_kept_game() {
    let (mut tracks, solids) = field(POWDER);
    // It leans to its own right by a quarter, and goes on along Y and then along X.
    let leans = |x: f32, y: f32, yaw: f32| at(x, y, 0.01, yaw) * Affine3A::from_rotation_y(0.25);
    rides(&mut tracks, &solids, (0..=20).map(|it| leans(0.0, it as f32 * 0.2 - 4.0, 0.0)));
    rides(&mut tracks, &solids, (0..=20).map(|it| leans(it as f32 * 0.2 - 12.0, -12.0, -std::f32::consts::FRAC_PI_2)));
    let mut kept = again(&tracks, Sky::default());
    assert_eq!(kept.marks(), tracks.marks());
    for tracks in [&mut tracks, &mut kept] {
        let [right, left] = [0.03, -0.03].map(|x| high(tracks, x, -2.0));
        assert!(right < left - 0.008, "{right} on the right and {left} on the left");
        let [right, left] = [-12.03, -11.97].map(|y| high(tracks, -10.0, y));
        assert!(right < left - 0.008, "{right} on the right and {left} on the left");
    }
    // Whatever lies flat on a slope does not lean.
    let slope = |x: f32| x * 0.2;
    let flat = move |_: &str| {
        let corner = |x: f32, y: f32| vec3(x, y, slope(x));
        Some(vec![[corner(-9.0, -9.0), corner(9.0, -9.0), corner(9.0, 9.0)], [corner(-9.0, -9.0), corner(9.0, 9.0), corner(-9.0, 9.0)]])
    };
    let mut hill = Solids::new(Arc::new(flat));
    hill.stand("/Game/Hill/Meshes/Snow", Affine3A::IDENTITY, (Vec3::splat(-9.0), Vec3::splat(9.0)), false);
    hill.ready();
    let (mut tracks, _) = field(POWDER);
    for (y, lean) in [(-4.0, 0.0), (4.0, 0.15)] {
        rides(&mut tracks, &hill, [at(1.0, y, slope(1.0), 0.0) * Affine3A::from_rotation_y(lean - 0.2_f32.atan())].into_iter());
    }
    assert_eq!(tracks.len(), 2);
    assert!(tracks.marks().0.iter().map(|it| it.lean).zip([0, 150]).all(|(it, right)| (it - right).abs() < 12), "{:?}", tracks.marks());
}

#[test]
fn each_thing_of_a_staging_goes_on_with_its_own_track_whatever_else_comes_or_goes() {
    let (mut tracks, solids) = field(POWDER);
    for it in 0..=60 {
        let y = it as f32 * 0.1;
        let left = ("Left", RUNNER, at(-1.0, y - 8.0, 0.0, 0.0));
        let right = ("Right", RUNNER, at(1.0, y - 8.0, 0.0, 0.0));
        // The first one is gone after a while, and meanwhile he glides somewhere else with the same shape and is put elsewhere.
        tracks.staged(&solids, [left, right].into_iter().skip(usize::from(it > 30)), Some(1.0 / 30.0));
        rides(&mut tracks, &solids, [at(3.0, y - 8.0, 0.0, 0.0)].into_iter());
        if it == 40 {
            tracks.lifts();
        }
    }
    assert!((0..60).all(|it| high(&mut tracks, 1.0, it as f32 * 0.1 - 8.0) < -0.02), "the right one goes on");
    assert!(high(&mut tracks, -1.0, -5.5) < -0.02 && high(&mut tracks, -1.0, -3.0) == 0.0, "the left one stopped");
    assert!((-90..90).all(|it| high(&mut tracks, it as f32 * 0.01, -4.0).abs() < 0.01), "and nothing leads from one to the other");
    // After a cut it is a little further, and nobody sees it go there.
    tracks.staged(&solids, [("Right", RUNNER, at(1.0, 0.5, 0.0, 0.0))].into_iter(), None);
    assert!(high(&mut tracks, 1.0, -0.7).abs() < 0.01 && high(&mut tracks, 1.0, 0.5) < -0.02);
}

#[test]
fn two_grounds_of_one_place_never_take_the_kinds_of_each_other() {
    let (mut tracks, solids) = field(POWDER);
    // The ground that one sees has something else first.
    let flat = |mesh: &str| {
        let z = if mesh.ends_with("Sign") { 5.0 } else { 0.0 };
        Some(vec![[vec3(-50.0, -50.0, z), vec3(50.0, -50.0, z), vec3(0.0, 90.0, z)]])
    };
    let mut drawn = Solids::new(Arc::new(flat));
    for name in ["Sign", "Snow"] {
        drawn.stand(&format!("/Game/Hill/Meshes/{name}"), Affine3A::IDENTITY, (Vec3::splat(-50.0), Vec3::splat(90.0)), false);
    }
    drawn.ready();
    drawn.fetch(Vec3::ZERO, 20.0);
    for it in 0..4 {
        let foot = |x: f32| Footfall { at: vec3(x, it as f32, 0.0), yaw: 0.0 };
        tracks.steps(&solids, &foot(0.0));
        tracks.steps(&drawn, &foot(1.0));
    }
    assert_eq!((tracks.len(), tracks.which.len()), (8, 2));
}

#[test]
fn ground_that_was_kept_lies_as_he_left_it() {
    let (mut tracks, solids) = field(POWDER);
    for it in 0..60 {
        let turn = it as f32 * 0.37;
        tracks.steps(&solids, &Footfall { at: vec3(turn.sin() * 4.0, turn.cos() * 3.0, 0.0), yaw: turn });
        rides(&mut tracks, &solids, [at(it as f32 * 0.2 - 6.0, -3.0, 0.0, -1.57)].into_iter());
        // Somebody looks meanwhile, so each mark goes into ground that lies there already.
        tracks.lay(Vec3::ZERO, it % 7 == 0);
    }
    let mut kept = again(&tracks, Sky::default());
    assert_eq!(kept.marks(), tracks.marks());
    assert!(tracks.len() > 65 && lies(&mut kept, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO));
    // Whoever comes near later sees it piece by piece, and in the end all of it.
    let mut slow = again(&tracks, Sky::default());
    (0..400).for_each(|_| drop(slow.lay(Vec3::ZERO, false)));
    assert!(lies(&mut slow, Vec3::ZERO) == lies(&mut tracks, Vec3::ZERO));
}

#[test]
fn marks_that_make_no_sense_are_left_out() {
    let good = "0 1 100 200 0 1571 0 0 500 0 0";
    let bad = [
        "0 1 1 1 1 1 40 50 50 0 0 900",
        "0 1 1 1 1 1 40 50 50 0 0 1 1",
        "",
        "x",
        "0 1 2",
        "0 1 1 1 1 1 0 0 -5 0 0",
        "0 1 1 1 1 1 9000 40 50 0 0",
        "300 1 1 1 1 1 0 0 50 0 0",
        "0 1 999999999999 1 1 1 0 0 50 0 0",
    ];
    let marks = Marks::from(bad.join(";") + ";" + good);
    assert_eq!((marks.len(), String::from(marks)), (1, good.to_owned()));
    assert_eq!(Marks::from(vec![good; MOST + 50].join(";")).len(), MOST);
}

#[test]
fn a_place_keeps_no_more_than_so_many_marks_and_the_newest_of_them() {
    let (mut tracks, _) = field(POWDER);
    let mark =
        |it: i32| Mark { kind: 0, open: true, at: [it % 200 * 900 - 90_000, it / 200 * 900, 0], yaw: 0, half: [0; 2], lean: 0, deep: 500, lost: 0, since: 0 };
    for it in 0..MOST as i32 * 3 {
        tracks.put(mark(it));
        tracks.crowd();
        assert!(tracks.len() <= MOST);
    }
    let marks = tracks.marks();
    assert!(marks.len() == tracks.len() && marks.len() > MOST - 2 * FEWER);
    assert_eq!(marks.0.last(), Some(&mark(MOST as i32 * 3 - 1)));
    assert_eq!(marks.0[0], mark(MOST as i32 * 3 - marks.len() as i32));
    assert!(String::from(marks).len() < 400_000);
    assert!(tracks.lay(vec3(0.0, 40.0, 0.0), true)[0].dents.len() <= SHOWN);
    assert!(tracks.pressed.len() < 400, "only what is near is worked out");
}

#[test]
fn nothing_fills_by_itself_and_all_of_it_with_snow() {
    let (mut tracks, solids) = field(POWDER);
    tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
    tracks.steps(&solids, &Footfall { at: vec3(30.0, 0.0, 0.0), yaw: 0.0 });
    let (before, roof) = (high(&mut tracks, 0.0, 0.09), high(&mut tracks, 30.0, 0.09));
    let mut sky = Sky::default();
    sky.pass(&Settles::default(), 36_000.0);
    assert_eq!(sky, Sky::default(), "dry");
    sky.second = 36_000.0;
    tracks.weathers(&sky);
    assert_eq!(high(&mut tracks, 0.0, 0.09), before, "ten hours later");
    // Two centimetres of snow in an hour.
    let snows = Settles { snow: 0.02, ..Default::default() };
    let mut was = before;
    for _ in 0..6 {
        (0..60).for_each(|_| {
            sky.pass(&snows, 15.0);
            tracks.weathers(&sky);
        });
        let now = high(&mut tracks, 0.0, 0.09);
        assert!(now > was, "{now} after {was}");
        was = now;
    }
    assert!((was - before - 0.03).abs() < 0.01, "half of it is full: {was}");
    assert_eq!(high(&mut tracks, 30.0, 0.09), roof, "no snow comes under a roof");
    assert!((sky.fresh - 0.03).abs() < 1e-3);
    // Who treads there now goes in deeper, and no deeper than the ground goes.
    tracks.steps(&solids, &Footfall { at: Vec3::X * 2.0, yaw: 0.0 });
    assert!((high(&mut tracks, 2.0, 0.09) + 0.08).abs() < 0.015, "{}", high(&mut tracks, 2.0, 0.09));
    assert!((tracks.deeper(&solids, Vec3::X * 2.0) - 0.03).abs() < 1e-3 && tracks.deeper(&solids, Vec3::X * 30.0) == 0.0);
    (0..200).for_each(|_| sky.pass(&snows, 90.0));
    tracks.weathers(&sky);
    assert_eq!((tracks.len(), high(&mut tracks, 0.0, 0.09)), (1, 0.0), "only the one under the roof is left");
    assert!(tracks.deeper(&solids, Vec3::X * 2.0) <= 0.09 + 1e-6);
}

#[test]
fn a_thaw_takes_the_fresh_snow_and_what_lies_under_a_roof() {
    let (mut tracks, solids) = field(POWDER);
    let mut sky = Sky::default();
    sky.pass(&Settles { snow: 0.02, ..Default::default() }, 3600.0);
    tracks.weathers(&sky);
    tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
    tracks.steps(&solids, &Footfall { at: vec3(30.0, 0.0, 0.0), yaw: 0.0 });
    sky.pass(&Settles { melt: 0.03, ..Default::default() }, 3600.0);
    tracks.weathers(&sky);
    assert_eq!(sky.fresh, 0.0);
    let [open, roof] = [0.0, 30.0].map(|x| high(&mut tracks, x, 0.09));
    assert!((open + 0.04).abs() < 0.012 && (roof + 0.02).abs() < 0.012, "{open} {roof}");
    // Wind fills without anything to sink into.
    sky.pass(&Settles { drift: 0.05, ..Default::default() }, 3600.0);
    tracks.weathers(&sky);
    assert_eq!((sky.fresh, tracks.len()), (0.0, 1));
    // A number that is none changes nothing.
    let before = sky;
    sky.pass(&Settles { snow: f32::NAN, ..Default::default() }, 3600.0);
    sky.pass(&Settles { melt: -1.0, ..Default::default() }, 3600.0);
    assert_eq!(sky, before);
}

#[test]
fn ground_that_comes_back_does_so_by_the_clock_of_the_game() {
    let (mut tracks, solids) = field(r#"[{"ground": "turf", "on": ["Snow"], "sinks": 0.02, "deepest": 0.03}]"#);
    tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
    let before = high(&mut tracks, 0.0, 0.09);
    tracks.weathers(&Sky { second: 40.0, ..Default::default() });
    let half = high(&mut tracks, 0.0, 0.09);
    assert!(before < -0.012 && (half / before - 0.5).abs() < 0.2, "{before} {half}");
    tracks.weathers(&Sky { second: 400.0, ..Default::default() });
    assert!(tracks.is_empty());
}

#[test]
fn what_he_left_lies_in_one_ground_with_what_was_staged() {
    let (mut tracks, solids) = field(POWDER);
    tracks.steps(&solids, &Footfall { at: Vec3::ZERO, yaw: 0.0 });
    let own = tracks.lay(Vec3::ZERO, true).remove(0).dents;
    let (mut others, _) = field(POWDER);
    others.steps(&solids, &Footfall { at: vec3(0.12, 0.0, 0.0), yaw: 0.0 });
    others.steps(&solids, &Footfall { at: vec3(-6.0, 0.0, 0.0), yaw: 0.0 });
    let staged = Dents { cell: CELL, tiles: others.lay(Vec3::ZERO, true).remove(0).dents };
    let mut over = Over::default();
    let both = over.lay(staged.clone(), &own);
    let keys: Vec<_> = both.tiles.iter().map(|it| (it.first.y, it.first.x)).collect();
    assert!(keys.is_sorted() && keys.windows(2).all(|it| it[0] != it[1]), "no tile is there twice: {keys:?}");
    let deep = |dents: &[Tile], at: Vec2| {
        let square = (at / CELL).round().as_ivec2();
        let first = square.div_euclid(IVec2::splat(TILE as i32)) * TILE as i32;
        let tile = dents.iter().find(|it| it.first == first).unwrap();
        tile.dents[((square.y - first.y) * TILE as i32 + square.x - first.x) as usize].high
    };
    for at in [vec2(0.0, 0.09), vec2(0.12, 0.09), vec2(-6.0, 0.09)] {
        assert!(deep(&both.tiles, at) < -0.03, "the print at {at} is there");
    }
    let versions = |dents: &Dents| dents.tiles.iter().map(|it| it.version).collect::<Vec<_>>();
    assert_eq!(versions(&over.lay(staged.clone(), &own)), versions(&both), "nothing goes to the card again");
    assert_eq!(over.lay(staged.clone(), &[]), staged, "and without him it is as it was");
}

#[test]
fn a_block_ends_where_its_tiles_do() {
    for (at, own) in
        [(vec2(0.0, 0.0), ivec2(0, 0)), (vec2(-0.0049, 10.2), ivec2(0, 0)), (vec2(-0.0051, 10.24), ivec2(-1, 1)), (vec2(24.0, -12.0), ivec2(2, -2))]
    {
        assert_eq!(block(at), own, "{at}");
    }
    assert_eq!((off(ivec2(0, 0), vec2(1.0, 1.0)), off(ivec2(1, 0), vec2(9.24, 1.0))), (0.0, 1.0));
}
