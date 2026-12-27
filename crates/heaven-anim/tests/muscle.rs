//! What muscles make of a motion. Everybody here is made up.

use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    BodyMass, Human, LEFT, MuscleLayer, MuscleProfile, Place, Pose, Posed, RIGHT, Report, Skeleton, Take, Touch, mass::SegmentId, measure_with_mass,
    physicalize,
};

const FPS: f32 = 60.0;
const PROFILES: [(&str, MuscleProfile); 5] = [
    ("neutral", MuscleProfile::neutral()),
    ("heavy and tired", MuscleProfile::heavy_tired()),
    ("light and tense", MuscleProfile::light_tense()),
    ("athletic", MuscleProfile::athletic()),
    ("yielding", MuscleProfile::yielding()),
];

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

fn flat(_: Vec2) -> f32 {
    0.0
}

fn smooth(at: f32) -> f32 {
    let at = at.clamp(0.0, 1.0);
    at * at * (3.0 - 2.0 * at)
}

fn take(human: &Human, fps: f32, seconds: f32, pose: impl Fn(f32) -> Pose) -> Take {
    let frames = (seconds * fps).round() as usize + 1;
    let mut out = Take::new(human.skeleton.clone(), fps, (0..frames).map(|frame| pose(frame as f32 / fps)).collect());
    out.touches = vec![BOTH; frames];
    out
}

/// Degrees that a bone has turned to her left, on the axes of the world.
fn yaw(human: &Human, posed: &Posed, bone: u16) -> f32 {
    heaven_anim::heading(human.turned(posed, bone) * heaven_anim::AHEAD).to_degrees()
}

/// She turns her trunk by so many degrees, a share of it in every bone of her back.
fn twisted(human: &Human, degrees: f32) -> Pose {
    let mut pose = human.skeleton.rest();
    let each = Quat::from_rotation_z(degrees.to_radians() / human.spine.len() as f32);
    let posed = human.place(&pose);
    for bone in &human.spine {
        let turn = posed.bone(*bone).turn;
        pose.bone(*bone).turn *= turn.conjugate() * each * turn;
    }
    pose
}

/// She brings both hands ahead of her.
fn reaches(human: &Human, pose: &mut Pose, degrees: f32) {
    let still = &human.still;
    for arm in human.arm {
        let own = still.bone(arm.root).turn;
        pose.bone(arm.root).turn *= own.conjugate() * Quat::from_rotation_x(-degrees.to_radians()) * own;
    }
}

/// She goes down with her feet where they are.
fn crouches(human: &Human, pose: &mut Pose, by: f32) {
    let ankles = human.leg.map(|leg| *human.still.bone(leg.end));
    human.shift(pose, Vec3::NEG_Z * by);
    let mut posed = human.place(pose);
    for (leg, ankle) in human.leg.iter().zip(ankles) {
        leg.reach(&human.skeleton, pose, &mut posed, ankle.at, ankle.turn);
    }
}

/// How low the lowest point of her body is, soles included.
fn lowest(human: &Human, posed: &Posed) -> f32 {
    let soles = [LEFT, RIGHT].into_iter().flat_map(|side| human.sole(posed, side)).map(|at| at.z);
    posed.bones().iter().skip(1).map(|bone| bone.at.z).chain(soles).fold(f32::MAX, f32::min)
}

fn told(what: &str, report: Report) -> Report {
    println!("{what}: {report}");
    report
}

fn finite(pose: &Pose) -> bool {
    pose.bones().iter().all(|bone| bone.at.is_finite() && bone.turn.is_finite() && (bone.turn.length() - 1.0).abs() < 1e-3)
}

#[test]
fn whoever_stands_goes_on_standing() {
    let human = human();
    let body = BodyMass::standard(&human);
    let still = take(&human, FPS, 5.0, |_| human.skeleton.rest());
    for (name, profile) in PROFILES {
        let out = physicalize(&still, &human, &body, profile);
        assert!(out.poses.iter().all(finite));
        let report = told(name, measure_with_mass(&out, &human, &body));
        let far = |frame: usize, bone: u16| human.place(&out.poses[frame]).bone(bone).at.distance(human.still.bone(bone).at);
        let drift = (0..out.poses.len()).flat_map(|frame| [far(frame, human.pelvis), far(frame, human.head())]).fold(0.0, f32::max);
        let late = human.place(&out.poses[299]).bone(human.head()).at.distance(human.place(&out.poses[240]).bone(human.head()).at);
        println!("  she drifts {:.2} mm, and {:.3} mm in the last second", 1000.0 * drift, 1000.0 * late);
        assert!(drift < 0.005 && late < 2e-4);
        assert!(report.ghost_force[1] < 5.0 && report.ghost_torque < 5.0 && report.zmp_out == 0.0 && report.slide[1] < 1.0 && report.below < 1.0, "{report}");
    }
}

/// Her trunk turns by 45 degrees and her arms come up, all from one picture to the next.
fn snaps(human: &Human) -> Take {
    take(human, FPS, 3.0, |at| {
        if at < 0.5 {
            return human.skeleton.rest();
        }
        let mut pose = twisted(human, 45.0);
        reaches(human, &mut pose, 70.0);
        pose
    })
}

/// The seconds from the last picture before a change until a row of numbers is this far on its way.
fn when(row: &[f32], from: usize, share: f32) -> f32 {
    let (first, last) = (row[from - 1], *row.last().unwrap());
    row[from - 1..].iter().position(|at| (at - first) / (last - first) >= share).unwrap() as f32 / FPS
}

#[test]
fn a_snap_becomes_a_motion_that_a_body_can_make() {
    let human = human();
    let body = BodyMass::standard(&human);
    let snaps = snaps(&human);
    let before = told("a snap", measure_with_mass(&snaps, &human, &body));
    let out = physicalize(&snaps, &human, &body, MuscleProfile::neutral());
    let after = told("with muscles", measure_with_mass(&out, &human, &body));
    println!("largest jolt {:.1} cm before and {:.1} cm after", before.jump.0, after.jump.0);
    assert!(after.jump.0 < 0.5 * before.jump.0, "{} and then {}", before.jump.0, after.jump.0);
    assert!(after.ghost_force[1] < 0.1 * before.ghost_force[1]);
    let posed: Vec<Posed> = out.poses.iter().map(|pose| human.place(pose)).collect();
    let row = |of: &dyn Fn(&Posed) -> f32| posed.iter().map(of).collect::<Vec<f32>>();
    let chest = row(&|it| yaw(&human, it, human.chest()));
    let head = row(&|it| yaw(&human, it, human.head()));
    let hand = row(&|it| it.bone(human.arm[LEFT].end).at.z);
    let halves = [&chest, &head, &hand].map(|row| when(row, 30, 0.5));
    println!("half of the way: chest after {:.3} s, head after {:.3} s, hand after {:.3} s", halves[0], halves[1], halves[2]);
    // In one picture nothing gets there, and what hangs further out comes later.
    assert!(halves[0] > 2.0 / FPS && halves[1] >= halves[0] && halves.iter().all(|at| (0.03..0.6).contains(at)), "{halves:?}");
    let over = |row: &[f32]| (row.iter().fold(f32::MIN, |a, b| a.max(*b)) - row.last().unwrap()) / (row.last().unwrap() - row[0]);
    println!("they swing on by {:.0}, {:.0} and {:.0} percent", 100.0 * over(&chest), 100.0 * over(&head), 100.0 * over(&hand));
    assert!([&chest, &head, &hand].iter().all(|row| (0.01..0.6).contains(&over(row))));
    let ends = [chest.last().unwrap(), head.last().unwrap()];
    assert!(ends.iter().all(|at| (**at - 45.0).abs() < 2.0), "she still does what she was told: {ends:?}");
}

#[test]
fn whoever_is_pushed_gives_way_and_comes_back() {
    let human = human();
    let body = BodyMass::standard(&human);
    let rest = human.skeleton.rest();
    let still = human.still.clone();
    for (name, profile) in PROFILES {
        for push in [Vec3::X * 25.0, Vec3::X * -25.0, Vec3::Y * 40.0, Vec3::X * 90.0] {
            let mut layer = MuscleLayer::new(&human, body.clone(), profile);
            layer.reset(&human, &rest);
            let (way, mut out) = (push.normalize(), Pose::default());
            let (mut row, mut low) = (Vec::new(), f32::MAX);
            for frame in 0..270 {
                if frame == 30 {
                    layer.apply_impulse(SegmentId::Thorax, push);
                }
                layer.step(&human, &rest, BOTH, &flat, 1.0 / FPS, &mut out);
                assert!(finite(&out));
                let posed = human.place(&out);
                low = low.min(lowest(&human, &posed));
                row.push((posed.bone(human.chest()).at - still.bone(human.chest()).at).dot(way));
            }
            let (most, at) = row.iter().copied().zip(0_u16..).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let after = f32::from(at - 30) / FPS;
            let settled = row.iter().rposition(|far| far.abs() > 0.1 * most).unwrap() as f32 / FPS - 0.5;
            println!(
                "{name}, {:.0} Ns to {way}: her chest goes {:.1} cm in {after:.2} s, is within a tenth after {settled:.2} s and {:.1} mm off at the end, {:.1} mm low",
                push.length(),
                100.0 * most,
                1000.0 * row.last().unwrap(),
                1000.0 * low
            );
            assert!(row[29].abs() < 0.003 && row[33] > 0.01, "she goes where she is pushed");
            assert!((0.02..0.9).contains(&most) && after < 0.8);
            assert!(row.last().unwrap().abs() < 0.02 && settled < 3.0, "and she comes back");
            assert!(low > -0.003, "{low} m in the ground");
        }
    }
}

/// How far behind her chest is while she turns, how far it goes beyond the end, both in degrees, and the seconds until it rests.
fn stops(human: &Human, profile: MuscleProfile) -> [f32; 3] {
    const STOP: f32 = 0.9;
    let goal = |at: f32| -30.0 + 60.0 * ((at - 0.5) / (STOP - 0.5)).clamp(0.0, 1.0);
    let turns = take(human, 120.0, 4.0, |at| twisted(human, goal(at)));
    let out = physicalize(&turns, human, &BodyMass::standard(human), profile);
    let row: Vec<f32> = out.poses.iter().map(|pose| yaw(human, &human.place(pose), human.chest())).collect();
    let late = row.iter().enumerate().map(|(frame, at)| goal(frame as f32 / 120.0) - at).fold(0.0, f32::max);
    let over = row.iter().fold(f32::MIN, |a, b| a.max(*b)) - 30.0;
    let rests = row.iter().rposition(|at| (at - 30.0).abs() > 1.0).unwrap() as f32 / 120.0 - STOP;
    [late, over, rests]
}

#[test]
fn everybody_stops_in_her_own_way() {
    let human = human();
    let all = PROFILES.map(|(name, profile)| {
        let [late, over, rests] = stops(&human, profile);
        println!("{name}: {late:.1} degrees late, {over:.1} too far, at rest after {rests:.2} s");
        [late, over, rests]
    });
    let (heavy, light) = (all[1], all[2]);
    assert!((0..3).all(|it| heavy[it] > 1.5 * light[it]), "{heavy:?} and {light:?}");
    assert!(heavy[0] - light[0] > 5.0 && heavy[1] - light[1] > 2.0 && heavy[2] - light[2] > 0.1, "{heavy:?} and {light:?}");
}

/// The furthest that a joint of one pose is from the same one of another, in metres.
fn apart(human: &Human, a: &Pose, b: &Pose) -> f32 {
    let (a, b) = (human.place(a), human.place(b));
    a.bones().iter().zip(b.bones()).map(|(a, b)| a.at.distance(b.at)).fold(0.0, f32::max)
}

#[test]
fn a_second_is_the_same_at_any_rate() {
    let human = human();
    let body = BodyMass::standard(&human);
    let goal = |at: f32| {
        let mut pose = twisted(&human, 35.0 * smooth(at / 0.7));
        reaches(&human, &mut pose, 80.0 * smooth((at - 0.2) / 0.6));
        crouches(&human, &mut pose, 0.12 * smooth(at / 0.8));
        pose
    };
    for (name, profile) in PROFILES {
        let ends = [30.0, 60.0, 120.0].map(|fps| physicalize(&take(&human, fps, 1.0, goal), &human, &body, profile).poses.pop().unwrap());
        let moved = apart(&human, &human.skeleton.rest(), &ends[2]);
        let far = [&ends[0], &ends[1]].map(|end| 1000.0 * apart(&human, end, &ends[2]));
        println!(
            "{name}: a hand goes {:.0} cm, and at 30 and 60 a second a joint ends {:.2} and {:.2} mm from where it does at 120",
            100.0 * moved,
            far[0],
            far[1]
        );
        assert!(moved > 0.4 && far[0] < 10.0 && far[1] < 5.0, "{far:?}");
    }
}

#[test]
fn a_take_keeps_everything_that_no_muscle_moves() {
    let human = human();
    let mut snaps = snaps(&human);
    let finger = human.fingers[LEFT][1][1];
    for (frame, pose) in snaps.poses.iter_mut().enumerate() {
        pose.bone(finger).turn = Quat::from_rotation_x(0.01 * frame as f32);
    }
    snaps.curves.insert("CTRL_expressions_jawOpen".into(), (0..snaps.poses.len()).map(|frame| frame as f32).collect());
    snaps.moved[usize::from(finger)] = false;
    let body = BodyMass::standard(&human);
    let out = physicalize(&snaps, &human, &body, MuscleProfile::neutral());
    assert_eq!((out.fps, out.poses.len()), (snaps.fps, snaps.poses.len()));
    assert_eq!((&out.curves, &out.touches, &out.moved), (&snaps.curves, &snaps.touches, &snaps.moved));
    assert_eq!(out.poses[0], snaps.poses[0], "it begins where the take does");
    for (a, b) in out.poses.iter().zip(&snaps.poses) {
        assert!(human.fingers.iter().flatten().flatten().chain([&human.root]).all(|bone| a.bones()[usize::from(*bone)] == b.bones()[usize::from(*bone)]));
        assert!(a.bones().iter().zip(b.bones()).enumerate().all(|(bone, (a, b))| bone == usize::from(human.pelvis) || a.at == b.at), "bones keep their length");
    }
    let looked = physicalize(&Take { touches: Vec::new(), ..snaps.clone() }, &human, &body, MuscleProfile::neutral());
    assert!(looked.touches.is_empty(), "nobody looked, so it does not say so");
    assert!(apart(&human, looked.poses.last().unwrap(), out.poses.last().unwrap()) < 0.01);
    let one = physicalize(&Take { poses: snaps.poses[..1].to_vec(), ..snaps.clone() }, &human, &body, MuscleProfile::neutral());
    assert_eq!(one.poses, snaps.poses[..1]);
}

#[test]
fn neither_the_bones_nor_the_place_in_the_world_matter() {
    let (plain, twisted) = (human(), human_with(|bone| Quat::from_scaled_axis(Vec3::new(1.3, -0.7, 0.4) * bone as f32)));
    let hands = |human: &Human, at: Place| {
        let mut layer = MuscleLayer::new(human, BodyMass::standard(human), MuscleProfile::neutral());
        let (mut goal, mut out) = (snaps(human).poses[60].clone(), Pose::default());
        *goal.bone(human.root) = human.skeleton.rest().bones()[usize::from(human.root)].within(&at);
        let mut from = human.skeleton.rest();
        *from.bone(human.root) = goal.bones()[usize::from(human.root)];
        layer.reset(human, &from);
        layer.apply_impulse(SegmentId::Head, at.turn * Vec3::X * 5.0);
        (0..40)
            .flat_map(|_| {
                layer.step(human, &goal, BOTH, &|_| at.at.z, 1.0 / FPS, &mut out);
                let posed = human.place(&out);
                [human.arm[LEFT].end, human.arm[RIGHT].end, human.head(), human.leg[LEFT].middle]
                    .map(|bone| at.turn.conjugate() * (posed.bone(bone).at - at.at))
            })
            .collect::<Vec<Vec3>>()
    };
    let far = |a: &[Vec3], b: &[Vec3]| a.iter().zip(b).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
    let here = hands(&plain, Place::HERE);
    let turned = far(&here, &hands(&twisted, Place::HERE));
    let there = far(&here, &hands(&plain, Place::new(Vec3::new(700.0, -900.0, 40.0), Quat::from_rotation_z(2.2))));
    println!("other bones make a difference of {:.3} mm, and another place one of {:.3} mm", 1000.0 * turned, 1000.0 * there);
    assert!(turned < 0.002 && there < 0.005);
}

/// The same row of numbers for everybody who asks, between -1 and 1.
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
fn she_stays_a_body_whatever_the_game_says() {
    let human = human();
    let run = |seed: u32| {
        let mut dice = Dice(seed);
        let mut layer = MuscleLayer::new(&human, BodyMass::standard(&human), MuscleProfile::neutral());
        let (mut out, mut goal) = (Pose::default(), human.skeleton.rest());
        for frame in 0..2000 {
            if frame % 7 == 0 {
                goal = twisted(&human, 80.0 * dice.roll());
                for bone in 1..human.skeleton.len() as u16 {
                    goal.bone(bone).turn *= Quat::from_scaled_axis(Vec3::new(dice.roll(), dice.roll(), dice.roll()) * 0.5);
                }
                goal.bone(human.pelvis).at += Vec3::new(dice.roll(), dice.roll(), dice.roll()) * 0.3;
            }
            let odd = [f32::NAN, f32::INFINITY, -1.0, 0.0, 3.0][frame / 41 % 5];
            if frame % 41 == 0 {
                layer.set_profile(MuscleProfile { stiffness: odd, damping: dice.roll() * 3.0, torque_scale: odd, reaction_rate: odd, ..PROFILES[frame % 5].1 });
                layer.apply_impulse(SegmentId::ALL[frame % 16], Vec3::splat(odd));
            }
            if frame % 53 == 0 {
                layer.apply_impulse(SegmentId::ALL[frame % 16], Vec3::new(dice.roll(), dice.roll(), dice.roll()) * 200.0);
            }
            let mut asks = goal.clone();
            if frame % 67 == 0 {
                asks.bone(human.spine[1]).turn.x = f32::NAN;
            }
            let dt = if frame % 29 == 0 { odd } else { 0.02 * (1.01 + dice.roll()) };
            let ground = |at: Vec2| if frame % 97 == 0 { odd } else { 0.1 * (3.0 * at.x).sin() };
            layer.step(&human, &asks, Touch(frame as u8 & 15), &ground, dt, &mut out);
            if frame % 67 != 0 {
                assert!(finite(&out), "picture {frame}");
                let posed = human.place(&out);
                let hips = posed.bone(human.pelvis).at;
                assert!(hips.distance(human.place(&asks).bone(human.pelvis).at) < 2.0, "picture {frame}: her hips are at {hips}");
                for side in [LEFT, RIGHT] {
                    let bend = human.leg[side].bend(&posed).max(human.arm[side].bend(&posed));
                    assert!(bend < 176.0, "picture {frame}: {bend}");
                }
            }
        }
        out
    };
    let ends = [7, 99, 12345, 3, 4, 5, 6, 1000].map(run);
    assert!(run(7) == ends[0], "the same way gives the same answer");
}

#[test]
fn a_seat_and_a_wall_carry_whoever_leans_on_them() {
    use heaven_anim::seat::{Seat, sit};
    let human = human();
    let seat = |much: f32| Seat {
        hips: Vec3::new(0.0, 0.3, 0.47),
        soles: [Vec3::new(0.15, -0.25, 0.0), Vec3::new(-0.15, -0.25, 0.0)],
        ahead: heaven_anim::AHEAD,
        leans: -0.1,
        much,
        rises: false,
    };
    let mut sits = take(&human, FPS, 5.0, |at| {
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        sit(&human, &mut pose, &mut posed, &seat((at - 0.5) / 1.5));
        pose
    });
    heaven_anim::repair::find_touches(&mut sits, &human);
    for (name, profile) in PROFILES {
        let out = physicalize(&sits, &human, &BodyMass::standard(&human), profile);
        let [there, end, almost] = [&sits.poses[300], &out.poses[300], &out.poses[270]].map(|pose| human.place(pose));
        let far = end.bone(human.pelvis).at.distance(there.bone(human.pelvis).at);
        let still = end.bone(human.head()).at.distance(almost.bone(human.head()).at);
        println!("{name}: her hips are {:.1} cm from where she sits, and her head moves {:.2} mm in half a second", 100.0 * far, 1000.0 * still);
        assert!(far < 0.06 && still < 0.003 && lowest(&human, &end) > -0.002);
    }
}

#[test]
fn a_lift_takes_her_along_and_a_hole_does_not_swallow_her() {
    let human = human();
    let mut layer = MuscleLayer::new(&human, BodyMass::standard(&human), MuscleProfile::neutral());
    let mut out = Pose::default();
    let mut worst = 0.0_f32;
    for frame in 0..240 {
        let high = 1.5 * smooth((frame as f32 / FPS - 0.5) / 2.5);
        let mut goal = human.skeleton.rest();
        goal.bone(human.root).at.z += high;
        layer.step(&human, &goal, BOTH, &|_| high, 1.0 / FPS, &mut out);
        let posed = human.place(&out);
        for side in [LEFT, RIGHT] {
            worst = human.sole(&posed, side).iter().map(|at| (at.z - high).abs()).fold(worst, f32::max);
        }
    }
    println!("her soles are at most {:.1} mm off a floor that goes up", 1000.0 * worst);
    assert!(worst < 0.01);
    // The game says that she stands there, so something carries her that the ground knows nothing of.
    for nothing in [f32::NEG_INFINITY, f32::INFINITY, f32::NAN, -1e30] {
        let goal = human.skeleton.rest();
        layer.reset(&human, &goal);
        (0..120).for_each(|_| layer.step(&human, &goal, BOTH, &|_| nothing, 1.0 / FPS, &mut out));
        assert!(apart(&human, &goal, &out) < 0.005, "over {nothing}: {}", apart(&human, &goal, &out));
    }
}
