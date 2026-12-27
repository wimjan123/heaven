//! All measurements are taken from the realized poses, including the seed comparisons.
mod common;

use std::fmt::Write;

use glam::Vec3;
use heaven_anim::{
    BodyMass, Human, Report, Take, Touch,
    mass::GRAVITY,
    measure_with_mass,
    whole::{self, Part},
};
use heaven_clip::{Score, Solved, StyleProfile, score::ContactPart, solve_score};

fn checked(human: &Human, body: &BodyMass, score: Score) -> Solved {
    let solved = solve_score(&score, human).unwrap();
    let take = &solved.take;
    assert_eq!(take.poses.len(), solved.plan.frames.len());
    assert_eq!(take.touches, solved.seed.touches);
    assert!(take.touches.iter().all(|touch| *touch == Touch(15)));
    assert!(take.curves.values().all(|curve| curve.len() == take.poses.len() && curve.iter().all(|x| x.is_finite())));
    assert!(take.poses.iter().flat_map(|p| p.bones()).all(|b| b.at.is_finite() && b.turn.is_normalized() && b.scale.is_finite()));
    assert_eq!(solved.com_trajectory, centres(take, human, body));
    let before = solved.seed_report;
    let after = solved.solved_report;
    assert_eq!(before, measure_with_mass(&solved.seed, human, body));
    assert_eq!(after, measure_with_mass(take, human, body));
    assert!(after.slide[1] < 0.01 && after.below < 0.01 && after.beyond.0 == 0.0, "{after}");
    assert!(after.ghost_force[1] <= before.ghost_force[1] + 0.01 && after.ghost_torque <= before.ghost_torque, "{after}");
    assert!(after.zmp_out <= before.zmp_out && after.jump.0 < before.jump.0, "{after}");
    solved
}

fn centres(take: &Take, human: &Human, body: &BodyMass) -> Vec<Vec3> {
    take.poses.iter().map(|p| body.com(&human.place(p))).collect()
}

fn row(label: &str, r: Report) -> String {
    format!("{label:<18} {:7.3} {:9.3} {:8.3} {:8.3}", r.ghost_force[1], r.ghost_torque, r.zmp_out, r.jump.0)
}

const HEADER: &str = "case               ghost N  torque Nm   ZMP mm  jolt cm";

#[derive(Clone, Copy)]
struct Lift {
    depth: f32,
    hold: f32,
    rise: f32,
    speed: f32,
}

impl Lift {
    fn measure(c: &[Vec3], lift: usize, fps: f32) -> Self {
        let at = |t: f32| c[lift + (t * fps).round() as usize].z;
        let low = c[..lift].iter().map(|p| p.z).fold(f32::MAX, f32::min);
        let tail = &c[c.len() - (0.3 * fps) as usize..];
        Self {
            depth: 1000. * (c[0].z - low),
            hold: 1000. * tail.iter().map(|p| p.y).sum::<f32>() / tail.len() as f32,
            rise: 1000. * (at(0.20) - at(0.)),
            speed: (at(0.15) - at(0.05)) / 0.10,
        }
    }
}

#[test]
fn weight_bracing_counterbalance_and_signed_recoil() {
    let h = common::human();
    let body = BodyMass::standard(&h);
    let mut table = format!("\n{HEADER}  depth mm  hold Y mm   rise mm   speed m/s\n");
    let lifts = [(2., 2.), (10., 10.), (25., 25.), (2., 25.), (25., 2.)].map(|(actual, expected)| {
        let solved = checked(&h, &body, Score::crate_lift(actual, expected));
        let fps = solved.plan.fps;
        let lift = solved.plan.frames.iter().position(|f| f.external_load.z < 0.).unwrap();
        let seed = centres(&solved.seed, &h, &body);
        for (stage, report, c) in [("seed", solved.seed_report, &seed), ("solved", solved.solved_report, &solved.com_trajectory)] {
            let name = format!("{actual}/{expected} kg {stage}");
            let m = Lift::measure(c, lift, fps);
            writeln!(table, "{}  {:8.3}  {:9.3}  {:8.3}  {:10.3}", row(&name, report), m.depth, m.hold, m.rise, m.speed).unwrap();
        }
        let r = solved.solved_report;
        assert!(r.ghost_torque < 1. && r.zmp_out < 1., "{r}");
        // The report considers only body mass. Independently include the vertical force
        // at the midpoint of the two grips in the pressure moment about the floor.
        let residual = body.inverse_dynamics_residual(&h, &solved.take, GRAVITY);
        // Heel and toe margins of the mass model, relative to the heel anchor.
        let sole = h.sole(&h.still, 0);
        let length = sole[0].y - sole[1].y;
        let support = -1.56 * length..=0.375 * length;
        for (i, frame) in solved.plan.frames.iter().enumerate() {
            let posed = h.place(&solved.take.poses[i]);
            for g in &frame.targets {
                if matches!(g.part, Part::Hand(_)) && g.much >= 1. - 1e-6 {
                    let miss = whole::point(&h, &posed, g.part).distance(g.at);
                    assert!(miss < 0.001, "grip missed by {miss} m at {i}");
                }
            }
            if i >= lift {
                let hands = [0, 1].map(|side| whole::point(&h, &posed, Part::Hand(side)));
                let pressure = residual.frames[i].zmp.unwrap().at;
                let weight = -frame.external_load.z;
                let p = pressure.lerp(hands[0].midpoint(hands[1]), weight / (residual.frames[i].ground.z + weight));
                assert!(support.contains(&p.y) && p.x.abs() < 0.12, "loaded pressure {p} at {i} for {actual}/{expected}");
            }
        }
        let measured = Lift::measure(&solved.com_trajectory, lift, fps);
        (measured, solved.com_trajectory, lift)
    });
    println!("{table}");
    let [(light, a, lift), (medium, _, _), (heavy, b, _), (surprise_light, up, _), (surprise_heavy, down, _)] = lifts;
    assert!(medium.depth > light.depth + 3. && heavy.depth > medium.depth + 10.);
    assert!(medium.hold > light.hold + 10. && heavy.hold > medium.hold + 20.);
    // The approach is governed by the expectation. Compare the same physical masses
    // after release, and check both the reversal and the decay of the error.
    assert!(up[lift - 6].distance(b[lift - 6]) < 0.003 && down[lift - 6].distance(a[lift - 6]) < 0.003);
    assert!(surprise_light.speed > light.speed + 0.20 && up[lift + 12].z > a[lift + 12].z + 0.015);
    assert!(surprise_heavy.speed < 0.0 && down[lift + 6].z < down[lift].z - 0.003 && down[lift + 12].z < b[lift + 12].z - 0.015);
    assert!(up[lift + 36].z < a[lift + 36].z - 0.008 && down[lift + 36].z > b[lift + 36].z + 0.008);
    for (surprise, known) in [(&up, &a), (&down, &b)] {
        assert!(surprise.last().unwrap().distance(*known.last().unwrap()) < 0.004);
    }
}

#[test]
fn the_seat_unloads_before_each_style_stands_on_its_own() {
    let h = common::human();
    let body = BodyMass::standard(&h);
    let mut table = format!("\n{HEADER}  off s  lean deg   off Y mm  standing out mm\n");
    let styles = [
        ("neutral", StyleProfile::neutral()),
        ("hurried", StyleProfile::hurried()),
        ("tired", StyleProfile::tired()),
        ("cautious", StyleProfile::cautious()),
        ("confident", StyleProfile::confident()),
    ];
    let mut motions = Vec::new();
    for (name, style) in styles {
        let solved = checked(&h, &body, Score::chair_rise(style));
        let off = solved.plan.frames.iter().position(|f| !f.contacts.iter().any(|s| s.contact.part == ContactPart::Pelvis && s.weight > 0.)).unwrap();
        let time = solved.plan.frames[off].time;
        for (frame, pose) in solved.plan.frames[..off].iter().zip(&solved.take.poses) {
            if let Some(seat) = frame.contacts.iter().find(|s| s.contact.part == ContactPart::Pelvis && s.weight == 1.) {
                let height = h.place(pose).bone(h.pelvis).at.z;
                assert!((height - seat.contact.at.z - 0.11).abs() < 0.0001);
            }
        }
        for (stage, report, take) in [("seed", solved.seed_report, &solved.seed), ("solved", solved.solved_report, &solved.take)] {
            let posed = h.place(&take.poses[off]);
            let back = posed.bone(h.chest()).at - posed.bone(h.pelvis).at;
            let lean = (-back.y).atan2(back.z).to_degrees();
            let y = body.com(&posed).y;
            let residual = body.inverse_dynamics_residual(&h, take, GRAVITY);
            let standing = 1000. * residual.frames[off..].iter().map(|f| f.zmp.unwrap().outside).fold(0., f32::max);
            writeln!(table, "{}  {time:5.3}  {lean:8.3}  {:9.3}  {standing:15.3}", row(&format!("{name} {stage}"), report), 1000. * y).unwrap();
            if stage == "solved" {
                assert!(standing < 1. && residual.frames[off..].iter().all(|f| f.torque.length() < 1.));
                let c = &solved.com_trajectory;
                assert!(c[off - 1].y < c[0].y - 0.035 && c.last().unwrap().z > c[off].z + 0.27);
                assert!(lean > 20. && lean < 55.);
                motions.push((time, lean, c[off]));
            }
        }
    }
    println!("{table}");
    for (i, (time, lean, c)) in motions.iter().enumerate() {
        for (other, angle, at) in &motions[..i] {
            assert!((time - other).abs() > 0.05 && (lean - angle).abs() > 0.05 && c.distance(*at) > 0.001, "{motions:?}");
        }
    }
}
