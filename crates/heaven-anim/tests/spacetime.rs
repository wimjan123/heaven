//! Exercise the mechanics without a score, authored targets or a recorded performance.

use glam::{Quat, Vec3};
use heaven_anim::{
    BodyMass, Human, LEFT, Place, Skeleton, Take, Touch,
    mass::GRAVITY,
    measure_with_mass,
    spacetime::{ExternalLoad, FrameConstraint, SolveProfile, SpacetimePlan, SpacetimeResult, Support, solve},
};

fn human() -> Human {
    let (mut names, mut parents, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    let mut bone = |name: &str, parent: &str, at: [f32; 3]| {
        parents.push(names.iter().position(|n| n == parent).map(|p| p as u16));
        names.push(name.to_owned());
        rest.push(Place::new(at.into(), Quat::IDENTITY));
    };
    bone("root", "", [0.0; 3]);
    bone("pelvis", "root", [0., 0., 0.95]);
    bone("spine_01", "pelvis", [0., 0., 0.2]);
    bone("spine_02", "spine_01", [0., 0., 0.28]);
    bone("neck_01", "spine_02", [0., 0., 0.08]);
    bone("head", "neck_01", [0., 0., 0.1]);
    for (side, sign) in [("l", 1.), ("r", -1.)] {
        let name = |part: &str| format!("{part}_{side}");
        bone(&name("clavicle"), "spine_02", [0.03 * sign, 0., 0.02]);
        bone(&name("upperarm"), &name("clavicle"), [0.14 * sign, 0., 0.]);
        bone(&name("lowerarm"), &name("upperarm"), [0., 0.01, -0.27]);
        bone(&name("hand"), &name("lowerarm"), [0., -0.01, -0.25]);
        bone(&name("thigh"), "pelvis", [0.10 * sign, 0., -0.05]);
        bone(&name("calf"), &name("thigh"), [0., -0.02, -0.42]);
        bone(&name("foot"), &name("calf"), [0., 0.02, -0.4]);
        bone(&name("ball"), &name("foot"), [0., -0.13, -0.08]);
    }
    Human::of(&Skeleton::new(names, parents, rest).unwrap()).unwrap()
}

fn contact(at: Vec3) -> Support {
    Support { at, normal: Vec3::Z, friction: 0.7, weight: 1.0 }
}

fn standing() -> FrameConstraint {
    let supports = [-0.1, 0.1].into_iter().flat_map(|x| [0.0, -0.13].map(|y| contact(Vec3::new(x, y, 0.0)))).collect();
    FrameConstraint { touches: Touch(15), supports, ..Default::default() }
}

fn run(human: &Human, fps: f32, frames: Vec<FrameConstraint>) -> SpacetimeResult {
    let plan = SpacetimePlan { fps, gravity: GRAVITY, profile: SolveProfile::default(), frames };
    let seed = Take::new(human.skeleton.clone(), fps, vec![human.skeleton.rest(); plan.frames.len()]);
    let body = BodyMass::of(human, 75.);
    let result = solve(&plan, &seed, human, &body);
    assert!((1..=plan.profile.iterations).contains(&result.iterations_run));
    assert_eq!(result.com_trajectory.len(), plan.frames.len());
    assert_eq!(result.zmp_trajectory.len(), plan.frames.len());
    for (pose, c) in result.take.poses.iter().zip(&result.com_trajectory) {
        assert!(body.com(&human.place(pose)).distance(*c) < 1e-6);
    }
    result
}

#[test]
fn weight_moves_before_a_foot_or_a_seat_lets_go() {
    let h = human();
    let mut frames = vec![standing(); 121];
    for frame in &mut frames[60..] {
        frame.supports.retain(|p| p.at.x > 0.);
        frame.touches = Touch::HEEL[LEFT].with(Touch::BALL[LEFT]);
    }
    let one = run(&h, 60., frames);
    let x = |i: usize| one.com_trajectory[i].x;
    assert!(x(54) > x(0) + 0.018 && x(110) > x(54) + 0.025);
    assert_eq!(one.take.touches[60], Touch::HEEL[LEFT].with(Touch::BALL[LEFT]));

    let mut frames = vec![standing(); 121];
    for frame in &mut frames[..60] {
        frame.supports.push(Support { weight: 8., ..contact(Vec3::new(0., 0.24, 0.45)) });
    }
    let rise = run(&h, 60., frames);
    let y = |i: usize| rise.com_trajectory[i].y;
    assert!(y(54) < y(0) - 0.02 && y(110) < y(54) - 0.03);
    assert!(rise.take.touches.iter().all(|t| *t == Touch(15)));
}

#[test]
fn an_unsupported_hover_becomes_a_ballistic_arc() {
    let h = human();
    for fps in [30., 60., 120.] {
        let n = (fps * 0.5) as usize;
        let result = run(&h, fps, vec![FrameConstraint::default(); n + 1]);
        let c = &result.com_trajectory;
        let dt = 1. / fps;
        for (i, p) in c.iter().enumerate() {
            let time = i as f32 * dt;
            let at = c[0].lerp(c[n], time / 0.5) + 0.5 * GRAVITY * time * (time - 0.5);
            assert!(p.distance(at) < 0.0001, "{fps} Hz, frame {i}, {p} vs {at}");
        }
        let report = measure_with_mass(&result.take, &h, &BodyMass::of(&h, 75.));
        assert!(report.ghost_force[1] < 1.0 && report.ghost_torque < 1.0, "{report}");
        assert!(result.take.touches.iter().all(|t| *t == Touch::NONE));
        assert!(result.zmp_trajectory.iter().all(|p| *p == Vec3::ZERO));
    }
}

#[test]
fn a_load_in_front_moves_the_body_back_and_the_pressure_stays_on_the_feet() {
    let h = human();
    let carry = |mass| {
        let mut frame = standing();
        frame.load = Some(ExternalLoad { point: Vec3::new(0., -0.3, 1.), actual_force: GRAVITY * mass, ..Default::default() });
        run(&h, 60., vec![frame; 91])
    };
    let light = carry(2.0);
    let heavy = carry(25.0);
    let c = heavy.com_trajectory[45];
    let p = heavy.zmp_trajectory[45];
    assert!(c.y > light.com_trajectory[45].y + 0.035);
    assert!((-0.13..=0.0).contains(&p.y));
    let combined = (75.0 * c.y - 0.3 * 25.0) / 100.0;
    assert!((p.y - combined).abs() < 0.002, "{p} vs {combined}");
    assert!(measure_with_mass(&heavy.take, &h, &BodyMass::of(&h, 75.)).slide[1] < 0.01);
}

#[test]
fn flight_between_contacts() {
    let h = human();
    let mut frames = vec![standing(); 120];
    frames[41..65].fill(FrameConstraint::default());
    let result = run(&h, 60., frames);
    let r = measure_with_mass(&result.take, &h, &BodyMass::of(&h, 75.));
    assert!(r.below < 0.01 && r.ghost_force[1] < 1. && r.ghost_torque < 1. && r.zmp_out < 1., "{r}");
    for i in 41..65 {
        let c = &result.com_trajectory;
        let a = (c[i + 1] - 2. * c[i] + c[i - 1]) * 60.0_f32.powi(2);
        assert!(a.distance(GRAVITY) < 0.01, "frame {i} acceleration {a}");
        assert_eq!(result.take.touches[i], Touch::NONE);
        assert!(h.sole(&h.place(&result.take.poses[i]), LEFT)[0].z > 0.0);
    }
}

#[test]
fn the_same_seed_braces_for_the_expected_force() {
    let h = human();
    let brace = |kg| {
        let mut frames = vec![standing(); 121];
        for frame in &mut frames[30..60] {
            frame.load = Some(ExternalLoad { expected_force: GRAVITY * kg, ..Default::default() });
        }
        run(&h, 60., frames)
    };
    let light = brace(2.);
    let heavy = brace(25.);
    assert!(heavy.com_trajectory[50].z < light.com_trajectory[50].z - 0.02);
    assert!(heavy.com_trajectory[120].distance(light.com_trajectory[120]) < 0.002);
}
