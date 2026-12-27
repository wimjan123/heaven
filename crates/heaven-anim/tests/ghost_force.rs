//! Which motion a body can make by itself, and which one needs a ghost that carries it. Everybody here is made up.

use glam::{Quat, Vec3};
use heaven_anim::{
    BodyMass, Human, LEFT, Place, Pose, RIGHT, Report, Skeleton, Take, Touch,
    mass::{GRAVITY, Residual, SegmentId},
    measure, measure_with_mass,
};

const G: f32 = 9.81;
const FPS: f32 = 60.0;
/// How far the toes and the heel reach from the ankle, for a ball that is 13 cm ahead of it.
const TOES: f32 = 0.13 * 1.56;

/// Somebody in the shape of a MetaHuman, in metres. Her left is at X and she looks along minus Y. `turn` says how each bone stands on
/// the axes of the body at rest, which differs between skeletons and may change nothing.
fn human_with(turn: impl Fn(usize) -> Quat) -> Human {
    let mut rows: Vec<(String, Option<usize>, Vec3)> = Vec::new();
    let mut add = |name: String, parent: &str, at: [f32; 3]| {
        let parent = rows.iter().position(|row| row.0 == parent);
        let at = Vec3::from_array(at) + parent.map_or(Vec3::ZERO, |parent| rows[parent].2);
        rows.push((name, parent, at));
    };
    add("root".into(), "", [0.0; 3]);
    add("pelvis".into(), "root", [0.0, 0.0, 0.95]);
    for index in 1..6 {
        add(format!("spine_0{index}"), &if index > 1 { format!("spine_0{}", index - 1) } else { "pelvis".into() }, [0.0, 0.0, 0.1]);
    }
    add("neck_01".into(), "spine_05", [0.0, 0.0, 0.08]);
    add("neck_02".into(), "neck_01", [0.0, 0.0, 0.05]);
    add("head".into(), "neck_02", [0.0, 0.0, 0.05]);
    for (s, x) in [("l", 1.0), ("r", -1.0)] {
        add(format!("clavicle_{s}"), "spine_05", [0.03 * x, 0.0, 0.03]);
        add(format!("upperarm_{s}"), &format!("clavicle_{s}"), [0.14 * x, 0.0, 0.0]);
        add(format!("lowerarm_{s}"), &format!("upperarm_{s}"), [0.0, 0.01, -0.27]);
        add(format!("hand_{s}"), &format!("lowerarm_{s}"), [0.0, -0.01, -0.25]);
        for (index, finger) in heaven_anim::FINGERS.iter().enumerate() {
            add(format!("{finger}_01_{s}"), &format!("hand_{s}"), [0.0, 0.01 * index as f32 - 0.03, -0.08]);
            add(format!("{finger}_02_{s}"), &format!("{finger}_01_{s}"), [0.0, 0.0, -0.04]);
            add(format!("{finger}_03_{s}"), &format!("{finger}_02_{s}"), [0.0, 0.0, -0.03]);
        }
        add(format!("thigh_{s}"), "pelvis", [0.09 * x, 0.0, -0.05]);
        add(format!("calf_{s}"), &format!("thigh_{s}"), [0.0, -0.01, -0.42]);
        add(format!("foot_{s}"), &format!("calf_{s}"), [0.0, 0.01, -0.40]);
        add(format!("ball_{s}"), &format!("foot_{s}"), [0.0, -0.13, -0.07]);
    }
    let world: Vec<Place> = rows.iter().enumerate().map(|(bone, row)| Place::new(row.2, turn(bone))).collect();
    let rest = rows.iter().zip(&world).map(|(row, place)| row.1.map_or(*place, |parent| place.against(&world[parent]))).collect();
    let parents = rows.iter().map(|row| row.1.map(|parent| parent as u16)).collect();
    Human::of(&Skeleton::new(rows.into_iter().map(|row| row.0).collect(), parents, rest).unwrap()).unwrap()
}

fn human() -> Human {
    human_with(|_| Quat::IDENTITY)
}

const BOTH: Touch = Touch(0b1111);

fn take(human: &Human, fps: f32, frames: usize, touch: Touch, pose: impl Fn(f32) -> Pose) -> Take {
    let mut out = Take::new(human.skeleton.clone(), fps, (0..frames).map(|frame| pose(frame as f32 / fps)).collect());
    out.touches = vec![touch; frames];
    out
}

/// The whole body, turned about a point and then moved.
fn moved(human: &Human, pose: &Pose, about: Vec3, turn: Quat, by: Vec3) -> Pose {
    let mut out = pose.clone();
    let root = out.bone(human.root);
    *root = Place::new(about + by + turn * (root.at - about), turn * root.turn);
    out
}

fn lifted(human: &Human, by: Vec3) -> Pose {
    moved(human, &human.skeleton.rest(), Vec3::ZERO, Quat::IDENTITY, by)
}

/// Stiff as a plank ahead over ankles that stay, with flat feet.
fn leaning(human: &Human, degrees: f32) -> Pose {
    let ankle = human.still.bone(human.leg[LEFT].end).at.with_x(0.0);
    let mut pose = moved(human, &human.skeleton.rest(), ankle, Quat::from_rotation_x(degrees.to_radians()), Vec3::ZERO);
    let posed = human.place(&pose);
    for side in [LEFT, RIGHT] {
        let foot = human.leg[side].end;
        human.stand(&mut pose, &posed, foot, human.still.bone(foot).turn);
    }
    pose
}

fn frames(human: &Human, take: &Take) -> Vec<Residual> {
    BodyMass::standard(human).inverse_dynamics_residual(human, take, GRAVITY).frames
}

fn told(what: &str, report: Report) -> Report {
    println!(
        "{what}: ghost force {:.3} N in the middle and {:.3} N at worst, torque {:.3} Nm, {:.2} mm out",
        report.ghost_force[0], report.ghost_force[1], report.ghost_torque, report.zmp_out
    );
    report
}

#[test]
fn a_body_weighs_what_it_should_and_the_same_on_both_sides() {
    let human = human();
    for total in [45.0, 70.0, 120.0] {
        let body = BodyMass::of(&human, total);
        assert!((body.segments().iter().map(|it| it.mass).sum::<f32>() - total).abs() < 1e-4);
        assert_eq!(body.total(), total);
        for (segment, id) in body.segments().iter().zip(SegmentId::ALL) {
            let [x, y, z] = segment.inertia_local.to_array();
            assert_eq!(segment.id, id);
            assert!(segment.mass > 0.0 && segment.length > 0.05 && segment.radius > 0.01, "{segment:?}");
            assert!(x > 0.0 && y > 0.0 && z > 0.0 && x + y > z && y + z > x && z + x > y, "nothing real turns like this: {segment:?}");
        }
        for of in [SegmentId::UpperArm, SegmentId::Forearm, SegmentId::Hand, SegmentId::Thigh, SegmentId::Shank, SegmentId::Foot] {
            let [left, right] = [LEFT, RIGHT].map(|side| body.segment(of(side)));
            let mirrored = right.com(&human.still) * Vec3::new(-1.0, 1.0, 1.0);
            assert_eq!((left.mass, human.mirror[usize::from(left.bone)]), (right.mass, right.bone));
            assert!(left.com(&human.still).distance(mirrored) < 1e-5 && left.inertia_local.distance(right.inertia_local) < 1e-6);
        }
    }
}

#[test]
fn an_ordinary_body_has_an_ordinary_middle() {
    let human = human();
    let body = BodyMass::standard(&human);
    let tall = 1.53 / 0.86;
    let com = body.com(&human.still);
    println!("{tall:.3} m and {:.1} kg, with the middle at {:.3} of the stature", body.total(), com.z / tall);
    assert!((65.0..76.0).contains(&body.total()));
    // People who stand have it at 0.55 to 0.58 of their stature.
    assert!((0.54..0.59).contains(&(com.z / tall)) && com.x.abs() < 1e-5, "{com}");
    let bones: Vec<u16> = [SegmentId::Pelvis, SegmentId::Abdomen, SegmentId::Thorax, SegmentId::Head].map(|id| body.segment(id).bone).into();
    assert!(bones.windows(2).all(|pair| pair[0] < pair[1]), "each part of the trunk goes with a bone of its own: {bones:?}");
}

#[test]
fn how_the_bones_of_a_skeleton_stand_changes_nothing() {
    let (plain, twisted) = (human(), human_with(|bone| Quat::from_scaled_axis(Vec3::new(1.3, -0.7, 0.4) * bone as f32)));
    let bodies = [&plain, &twisted].map(BodyMass::standard);
    for (a, b) in bodies[0].segments().iter().zip(bodies[1].segments()) {
        assert!((a.mass - b.mass).abs() < 1e-4 && a.inertia_local.distance(b.inertia_local) < 1e-5, "{a:?} {b:?}");
        assert!(a.com(&plain.still).distance(b.com(&twisted.still)) < 1e-5);
    }
    let [a, b] = [&plain, &twisted].map(|human| measure(&take(human, FPS, 31, BOTH, |_| leaning(human, 20.0)), human));
    assert!((a.zmp_out - b.zmp_out).abs() < 0.1 && (a.ghost_torque - b.ghost_torque).abs() < 0.1, "{a} {b}");
}

#[test]
fn somebody_who_stands_needs_no_ghost() {
    let human = human();
    let still = take(&human, FPS, 61, BOTH, |_| human.skeleton.rest());
    let report = told("quiet stand", measure(&still, &human));
    assert!(report.ghost_force[1] < 0.5 && report.ghost_torque < 0.5 && report.zmp_out == 0.0, "{report}");
    let body = BodyMass::standard(&human);
    for frame in frames(&human, &still) {
        let zmp = frame.zmp.unwrap();
        assert!((frame.ground.z - body.total() * G).abs() < 0.5);
        assert!(zmp.at.distance(body.com(&human.still).with_z(0.0)) < 1e-3 && zmp.outside < -0.03, "{zmp:?}");
    }
    let looked = Take { touches: Vec::new(), ..still.clone() };
    assert_eq!(frames(&human, &looked), frames(&human, &still), "it finds out by itself what stands");
    let sways = take(&human, FPS, 121, BOTH, |at| leaning(&human, 1.0 + (3.0 * at).sin()));
    let report = told("sway", measure(&sways, &human));
    assert!(report.ghost_force[1] < 0.5 && report.ghost_torque < 0.5 && report.zmp_out == 0.0, "{report}");
}

#[test]
fn a_jump_needs_no_ghost_at_any_rate() {
    let human = human();
    let arc = |at: f32| Vec3::new(0.0, -1.5 * at, 0.02 + 3.0 * at - 0.5 * G * at * at);
    for fps in [30.0, 60.0, 120.0] {
        let jump = take(&human, fps, (0.6 * fps) as usize, Touch::NONE, |at| lifted(&human, arc(at)));
        let report = told(&format!("jump at {fps}"), measure(&jump, &human));
        assert!(report.ghost_force[1] < 5.0 && report.ghost_torque < 1.0 && report.zmp_out == 0.0, "{report}");
        assert!(frames(&human, &jump).iter().all(|frame| frame.ground == Vec3::ZERO && frame.zmp.is_none()));
    }
}

/// The left and right halves are the same, so she can turn about X for as long as she flies.
#[test]
fn a_somersault_keeps_its_spin_and_moving_arms_keep_the_arc() {
    let human = human();
    let body = BodyMass::standard(&human);
    let middle = body.com(&human.still);
    let arc = |at: f32| Vec3::Z * (0.5 + 3.0 * at - 0.5 * G * at * at);
    let rest = human.skeleton.rest();
    let turns = take(&human, FPS, 36, Touch::NONE, |at| moved(&human, &rest, middle, Quat::from_rotation_x(8.0 * at), arc(at)));
    let report = told("somersault", measure(&turns, &human));
    assert!(report.ghost_force[1] < 5.0 && report.ghost_torque < 3.0, "{report}");
    let throws = take(&human, FPS, 36, Touch::NONE, |at| {
        let mut pose = rest.clone();
        for arm in human.arm {
            pose.bone(arm.root).turn = Quat::from_rotation_x(-4.0 * at);
        }
        let goes = arc(at) + middle - body.com(&human.place(&pose));
        moved(&human, &pose, Vec3::ZERO, Quat::IDENTITY, goes)
    });
    let hips = |frame: usize| human.place(&throws.poses[frame]).bone(human.pelvis).at - arc(frame as f32 / FPS);
    assert!(hips(35).distance(hips(0)) > 0.02, "her hips leave the arc, and only her middle stays on it");
    let report = told("arms in the air", measure(&throws, &human));
    assert!(report.ghost_force[1] < 5.0, "{report}");
}

#[test]
fn a_ghost_carries_whoever_hangs_in_the_air() {
    let human = human();
    let weight = BodyMass::standard(&human).total() * G;
    let hangs = take(&human, FPS, 61, Touch::NONE, |_| lifted(&human, Vec3::Z * 0.4));
    let glides = take(&human, FPS, 61, Touch::NONE, |at| lifted(&human, Vec3::new(2.0 * at, 0.0, 0.4 + at)));
    for (what, take) in [("hover", &hangs), ("glide", &glides), ("hover that nobody looked at", &Take { touches: Vec::new(), ..hangs.clone() })] {
        let report = told(what, measure(take, &human));
        assert!((report.ghost_force[0] - weight).abs() < 5.0 && (report.ghost_force[1] - weight).abs() < 5.0, "{report}, and she weighs {weight} N");
        assert!((640.0..750.0).contains(&report.ghost_force[1]));
        assert!(frames(&human, take).iter().all(|frame| (frame.share - 1.0).abs() < 0.01 && frame.zmp.is_none()));
    }
    // Pulled up at her hips, somebody who leans ahead would tip over further. The ghost has to hold her back.
    let leans = moved(&human, &human.skeleton.rest(), Vec3::ZERO, Quat::from_rotation_x(0.6), Vec3::Z * 0.4);
    let posed = human.place(&leans);
    let ahead = posed.bone(human.pelvis).at.y - BodyMass::standard(&human).com(&posed).y;
    let torque = frames(&human, &take(&human, FPS, 31, Touch::NONE, |_| leans.clone()))[15].torque;
    assert!(ahead > 0.02 && (torque - Vec3::NEG_X * ahead * weight).length() < 0.5, "{torque}, with her middle {ahead} m ahead of her hips");
    // In one picture she is somewhere else.
    let jumps = take(&human, FPS, 61, BOTH, |at| lifted(&human, Vec3::X * if at > 0.5 { 0.5 } else { 0.0 }));
    let report = told("teleport", measure(&jumps, &human));
    assert!(report.ghost_force[0] < 0.5 && report.ghost_force[1] > 10.0 * weight && (report.ghost_at - 0.5).abs() < 0.05, "{report}");
}

#[test]
fn whoever_leans_beyond_the_toes_falls_over() {
    let human = human();
    let body = BodyMass::standard(&human);
    let within = told("lean of 5 degrees", measure(&take(&human, FPS, 31, BOTH, |_| leaning(&human, 5.0)), &human));
    assert!(within.zmp_out == 0.0 && within.ghost_torque < 0.5, "{within}");
    let far = told("lean of 20 degrees", measure(&take(&human, FPS, 31, BOTH, |_| leaning(&human, 20.0)), &human));
    let out = -body.com(&human.place(&leaning(&human, 20.0))).y - TOES;
    assert!(out > 0.05 && (far.zmp_out - 1000.0 * out).abs() < 1.0, "{far}, and her middle is {out} m beyond her toes");
    assert!((far.ghost_torque - body.total() * G * out).abs() < 1.0 && far.ghost_force[1] < 0.5, "{far}");
    // On one foot her middle has to be above that foot.
    let one = Touch::HEEL[LEFT].with(Touch::BALL[LEFT]);
    let aside = told("one foot", measure(&take(&human, FPS, 31, one, |_| human.skeleton.rest()), &human));
    assert!((40.0..80.0).contains(&aside.zmp_out) && aside.ghost_force[1] < 0.5, "{aside}");
}

/// A plank that tips over a line on the ground speeds up as its weight says. The ground then presses exactly on that line, and only
/// if force, torque and their signs agree.
#[test]
fn a_plank_that_tips_over_its_toes_falls_by_itself() {
    let human = human();
    let body = BodyMass::standard(&human);
    let rest = human.skeleton.rest();
    let pivot = Vec3::new(0.0, -TOES, 0.0);
    let arm = body.com(&human.still) - pivot;
    let little = human.place(&moved(&human, &rest, pivot, Quat::from_rotation_x(0.01), Vec3::ZERO));
    let own = body.momentum_between(&human.still, &little, 1.0).angular.x / 0.01;
    let speeds_up = |angle: f32| {
        let now = Quat::from_rotation_x(angle) * arm;
        -body.total() * G * now.y / (own + body.total() * arm.length_squared())
    };
    let (mut angle, mut speed, mut angles) = (0.25_f32, 0.0_f32, Vec::new());
    for step in 0..50 * 100 {
        if step % 100 == 0 {
            angles.push(angle);
        }
        speed += speeds_up(angle) / (100.0 * FPS);
        angle += speed / (100.0 * FPS);
    }
    assert!(angles[49] - angles[0] > 0.15, "{angles:?}");
    // Whichever way she faces.
    for faces in [0.0, 1.0, 2.5, -1.6].map(Quat::from_rotation_z) {
        let falls = take(&human, FPS, angles.len(), Touch::BALL[LEFT].with(Touch::BALL[RIGHT]), |at| {
            let tips = moved(&human, &rest, pivot, Quat::from_rotation_x(angles[(at * FPS).round() as usize]), Vec3::ZERO);
            moved(&human, &tips, Vec3::ZERO, faces, Vec3::ZERO)
        });
        let report = told("falling plank", measure(&falls, &human));
        assert!(report.ghost_force[1] < 5.0 && report.ghost_torque < 5.0 && report.zmp_out < 5.0, "{report}");
        for frame in frames(&human, &falls) {
            let at = faces.conjugate() * frame.zmp.unwrap().at;
            assert!((at.y - pivot.y).abs() < 0.005 && at.x.abs() < 0.005, "{frame:?}");
        }
    }
}

#[test]
fn the_ground_holds_nobody_who_speeds_up_faster_than_shoes_grip() {
    let human = human();
    let mass = BodyMass::standard(&human).total();
    let speeds_up = |much: f32| take(&human, FPS, 31, BOTH, |at| lifted(&human, Vec3::X * 0.5 * much * G * at * at));
    let slow = frames(&human, &speeds_up(0.5));
    assert!(slow.iter().all(|frame| frame.force.length() < 5.0), "{:?}", slow[9]);
    // The nearest point of a cone whose side goes 0.7 out for 1 up.
    let asks = mass * G * (1.5 - 0.7) / (1.0_f32 + 0.7 * 0.7).sqrt();
    for frame in frames(&human, &speeds_up(1.5)) {
        assert!((frame.force.length() - asks).abs() < 5.0, "{frame:?} and not {asks}");
        assert!((frame.ground.truncate().length() - 0.7 * frame.ground.z).abs() < 0.1);
    }
}

#[test]
fn soles_turn_somebody_as_far_as_they_grip() {
    let human = human();
    let (rest, middle) = (human.skeleton.rest(), BodyMass::standard(&human).com(&human.still));
    let spins = |much: f32, touch: Touch| {
        let turns = take(&human, FPS, 31, touch, |at| moved(&human, &rest, middle, Quat::from_rotation_z(0.5 * much * at * at), Vec3::ZERO));
        frames(&human, &turns)[1].torque
    };
    let [stands, flies] = [BOTH, Touch::NONE].map(|touch| spins(5.0, touch));
    assert!(stands.length() < 0.5, "{stands}");
    // By hand from the shares of de Leva: this narrow body turns about its length with 0.87 kg m2.
    assert!((flies.z / 5.0 - 0.87).abs() < 0.03, "{flies}");
    let [stands, flies] = [BOTH, Touch::NONE].map(|touch| spins(200.0, touch).z);
    assert!(stands > 50.0 && stands < flies - 50.0, "shoes give {} Nm of {flies}", flies - stands);
}

#[test]
fn a_report_says_it_for_any_weight_and_any_length() {
    let human = human();
    let hangs = take(&human, FPS, 31, Touch::NONE, |_| lifted(&human, Vec3::Z * 0.4));
    assert_eq!(measure(&hangs, &human), measure_with_mass(&hangs, &human, &BodyMass::standard(&human)));
    let heavy = measure_with_mass(&hangs, &human, &BodyMass::of(&human, 100.0));
    assert!((heavy.ghost_force[1] - 100.0 * G).abs() < 5.0);
    assert!(heavy.to_string().contains("ghost force 981 N"), "{heavy}");
    for count in 1..4 {
        let short = Take { poses: hangs.poses[..count].to_vec(), touches: vec![Touch::NONE; count], ..hangs.clone() };
        let report = measure(&short, &human);
        assert!((report.ghost_force[1] / (BodyMass::standard(&human).total() * G) - 1.0).abs() < 0.01, "{count} pictures: {report}");
    }
    let poses: Vec<_> = (0..5).map(|frame| human.place(&lifted(&human, Vec3::X * 0.1 * frame as f32))).collect();
    let body = BodyMass::standard(&human);
    for momentum in body.momentum(&human, &poses, 0.1) {
        assert!((momentum.linear - Vec3::X * body.total()).length() < 0.01 && momentum.angular.length() < 0.01, "{momentum:?}");
    }
}

#[test]
fn sliding_window_residual_handles_empty_short_and_high_fps_takes() {
    let human = human();
    let body = BodyMass::standard(&human);
    let empty = Take::new(human.skeleton.clone(), 60.0, Vec::new());
    let empty_report = body.inverse_dynamics_residual(&human, &empty, Vec3::new(0.0, 0.0, -G));
    assert!(empty_report.frames.is_empty());

    for fps in [30.0_f32, 60.0, 120.0] {
        let count = (fps * 1.0) as usize + 1;
        let jump = take(&human, fps, count, Touch::NONE, |at| lifted(&human, Vec3::Z * (0.2 + 2.0 * at - 0.5 * G * at * at)));
        let res = body.inverse_dynamics_residual(&human, &jump, Vec3::new(0.0, 0.0, -G));
        let measured = measure_with_mass(&jump, &human, &body);
        assert_eq!(res.frames.len(), count);
        let peak_res = res.frames.iter().map(|f| f.force.length()).fold(0.0_f32, f32::max);
        assert!((peak_res - measured.ghost_force[1]).abs() < 1e-4, "fps {fps}: sliding={peak_res}, measure={}", measured.ghost_force[1]);
        assert!(peak_res < 0.5, "ballistic jump at {fps} fps must have near-zero ghost force, got {peak_res}");
    }
}
