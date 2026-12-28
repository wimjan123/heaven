//! Integration tests for 3D multi-prop simulation, kinematic body capsules, stability,
//! soft-ground planting, penetrators, ballistic tosses and decor clearance.

use glam::{Quat, Vec3, vec3};
use heaven_asset::prop::Hull;
use heaven_tumble::{
    About, BodySpec, Capsule, Lay, Material, Penetrator, PlantFault, SoftGround, Solids, Triangle, allowed_soft_depth, check_capsules, check_plant,
    check_stability, measure_decor, simulate, solve_toss,
};

fn quad(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> [Triangle; 2] {
    [[a, b, c], [a, c, d]]
}

/// Floor at z=0 and a tabletop at z=0.8 covering x in [-0.5, 0.5], y in [-0.4, 0.4].
fn room_with_table() -> Solids {
    let mut tris = Vec::new();
    tris.extend(quad(vec3(-4.0, -4.0, 0.0), vec3(4.0, -4.0, 0.0), vec3(4.0, 4.0, 0.0), vec3(-4.0, 4.0, 0.0)));
    tris.extend(quad(vec3(-0.5, -0.4, 0.8), vec3(0.5, -0.4, 0.8), vec3(0.5, 0.4, 0.8), vec3(-0.5, 0.4, 0.8)));
    Solids::from_triangles(tris)
}

fn crate_about(half: Vec3, weight: f32, mat: Material) -> About {
    About::from_hulls(&[(&Hull::Box(half), Lay::default())], weight, mat.feel(), None).unwrap()
}

fn rod_about() -> About {
    // 1.086 m long slender metal rod along Z, point at z=0, grip at z=1.086.
    About::from_hulls(
        &[(&Hull::Round(0.008, 0.543), Lay::new(vec3(0.0, 0.0, 0.543), Quat::IDENTITY))],
        0.25,
        Material::Metal.feel(),
        Some(vec3(0.0, 0.0, 0.56)),
    )
    .unwrap()
}

#[test]
fn multi_surface_3d_room_supports_both_table_and_floor_underneath() {
    let solids = room_with_table();
    let half = vec3(0.1, 0.1, 0.1);
    let specs = [
        BodySpec { about: crate_about(half, 1.5, Material::Wood), from: Lay::new(vec3(0.0, 0.0, 1.05), Quat::IDENTITY), speed: Vec3::ZERO, spin: Vec3::ZERO },
        BodySpec { about: crate_about(half, 1.5, Material::Wood), from: Lay::new(vec3(0.0, 0.0, 0.35), Quat::IDENTITY), speed: Vec3::ZERO, spin: Vec3::ZERO },
    ];
    let res = simulate(&specs, &solids, 1.2, 30.0, &|_| Vec::new()).unwrap();
    let top_end = res.lays[0].last().unwrap();
    let low_end = res.lays[1].last().unwrap();
    assert!((top_end.at.z - 0.9).abs() < 0.015, "tabletop box ended at {:?}", top_end.at);
    assert!((low_end.at.z - 0.1).abs() < 0.015, "under-table box ended at {:?}", low_end.at);
    assert!(res.settled[0] && res.settled[1]);
}

#[test]
fn stacked_props_collide_and_support_each_other() {
    let solids = room_with_table();
    let half = vec3(0.12, 0.12, 0.10);
    let specs = [
        BodySpec {
            about: crate_about(half, 4.0, Material::Plastic),
            from: Lay::new(vec3(1.5, 0.0, 0.101), Quat::IDENTITY),
            speed: Vec3::ZERO,
            spin: Vec3::ZERO,
        },
        BodySpec {
            about: crate_about(half, 2.0, Material::Plastic),
            from: Lay::new(vec3(1.5, 0.0, 0.40), Quat::IDENTITY),
            speed: Vec3::ZERO,
            spin: Vec3::ZERO,
        },
    ];
    let res = simulate(&specs, &solids, 1.2, 30.0, &|_| Vec::new()).unwrap();
    let bottom = res.lays[0].last().unwrap();
    let top = res.lays[1].last().unwrap();
    assert!((bottom.at.z - 0.10).abs() < 0.01, "bottom at {:?}", bottom.at);
    assert!((top.at.z - 0.30).abs() < 0.015, "top should rest on bottom, got {:?}", top.at);
}

#[test]
fn stability_passes_flat_box_and_rejects_upright_rod_on_hard_floor() {
    let solids = room_with_table();
    let flat_box = BodySpec {
        about: crate_about(vec3(0.15, 0.15, 0.05), 1.0, Material::Wood),
        from: Lay::new(vec3(0.0, 0.0, 0.85), Quat::IDENTITY),
        speed: Vec3::ZERO,
        spin: Vec3::ZERO,
    };
    let upright_rod = BodySpec { about: rod_about(), from: Lay::new(vec3(1.5, 0.0, 0.0), Quat::IDENTITY), speed: Vec3::ZERO, spin: Vec3::ZERO };
    let verdicts = check_stability(&[flat_box, upright_rod], &solids, &[], 0.5).unwrap();
    assert!(verdicts[0].stable, "flat box should be stable: {:?}", verdicts[0]);
    assert!(!verdicts[1].stable, "upright rod on hard floor must tip: {:?}", verdicts[1]);
    assert!(verdicts[1].shift_m > 0.015 || verdicts[1].tilt_deg > 2.5, "expected clear tip, got {:?}", verdicts[1]);
}

#[test]
fn soft_ground_planting_checks_depth_axis_length_and_overturning() {
    let rod = rod_about();
    let pen = Penetrator { tip: Vec3::ZERO, axis: Vec3::Z, radius: 0.008, length: 0.25, extra_bite: 0.0 };
    let packed = SoftGround::of("packed_snow", 0.02, 0.035);
    let powder = SoftGround::of("powder_snow", 0.06, 0.16);

    // 8.6 cm deep in 3.5 cm packed snow -> TooDeep.
    let too_deep = check_plant(&rod, &Lay::new(vec3(0.0, 0.0, -0.086), Quat::IDENTITY), &[pen], 0.0, Vec3::Z, &packed);
    assert!(matches!(too_deep, heaven_tumble::PlantVerdict::Unstable { reason: PlantFault::TooDeep, .. }), "{too_deep:?}");

    // 3.0 cm deep in 3.5 cm packed snow -> TooShallow for a 1.08 m rod.
    let too_shallow = check_plant(&rod, &Lay::new(vec3(0.0, 0.0, -0.030), Quat::IDENTITY), &[pen], 0.0, Vec3::Z, &packed);
    assert!(matches!(too_shallow, heaven_tumble::PlantVerdict::Unstable { reason: PlantFault::TooShallow, .. }), "{too_shallow:?}");

    // 13 cm deep in 16 cm powder snow upright -> Stable.
    let stable = check_plant(&rod, &Lay::new(vec3(0.0, 0.0, -0.13), Quat::IDENTITY), &[pen], 0.0, Vec3::Z, &powder);
    assert!(stable.is_stable(), "{stable:?}");

    // 13 cm vertical depth tilted 60 deg needs 26 cm of shaft > 25 cm penetrator length -> TooDeep.
    let over_axis = check_plant(&rod, &Lay::new(vec3(0.0, 0.0, -0.13), Quat::from_rotation_x(60.0_f32.to_radians())), &[pen], 0.0, Vec3::Z, &powder);
    assert!(matches!(over_axis, heaven_tumble::PlantVerdict::Unstable { reason: PlantFault::TooDeep, .. }), "{over_axis:?}");

    // Heavy rod tilted 45 deg at 11 cm depth -> TipsOver.
    let heavy_rod = About::from_hulls(
        &[(&Hull::Round(0.008, 0.543), Lay::new(vec3(0.0, 0.0, 0.543), Quat::IDENTITY))],
        1.4,
        Material::Metal.feel(),
        Some(vec3(0.0, 0.0, 0.65)),
    )
    .unwrap();
    let tips = check_plant(&heavy_rod, &Lay::new(vec3(0.0, 0.0, -0.11), Quat::from_rotation_x(45.0_f32.to_radians())), &[pen], 0.0, Vec3::Z, &powder);
    assert!(matches!(tips, heaven_tumble::PlantVerdict::Unstable { reason: PlantFault::TipsOver, .. }), "{tips:?}");
}

#[test]
fn penetrators_allow_narrow_blades_below_resting_runner() {
    let packed = SoftGround::of("packed_snow", 0.02, 0.035);
    let blade = Penetrator { tip: vec3(0.0, 0.0, -0.05), axis: Vec3::Z, radius: 0.03, length: 0.055, extra_bite: 0.025 };
    assert!(allowed_soft_depth(vec3(0.0, 0.0, -0.048), &[blade], &packed) >= 0.05);
    assert!((allowed_soft_depth(vec3(0.0, 0.5, 0.0), &[blade], &packed) - 0.035).abs() < 1e-5);
}

#[test]
fn kinematic_capsule_reports_world_point_and_moving_capsule_pushes_prop() {
    let solids = room_with_table();
    // Translated and rotated prop so double-transforming the contact point would fail immediately.
    let plank =
        About::from_hulls(&[(&Hull::Box(vec3(0.04, 0.5, 0.02)), Lay::new(vec3(0.0, 0.2, 0.0), Quat::IDENTITY))], 1.8, Material::Wood.feel(), None).unwrap();
    let thigh = Capsule { name: "left thigh".into(), a: vec3(3.0, 2.0, 0.45), b: vec3(3.0, 2.0, 0.90), radius: 0.09 };
    let prop_lay = Lay::new(vec3(3.05, 1.8, 0.65), Quat::from_rotation_z(0.2));

    let hit = check_capsules(&plank, &prop_lay, std::slice::from_ref(&thigh)).unwrap();
    assert!(hit.depth > 0.04 && hit.obstacle == "left thigh", "{hit:?}");
    assert!(hit.point.distance(vec3(3.0, 2.0, 0.65)) < 0.25, "contact point must be in world space, got {:?}", hit.point);

    // Zero-length capsule (sphere) works cleanly too.
    let ball_cap = Capsule { name: "knee".into(), a: vec3(3.0, 2.0, 0.65), b: vec3(3.0, 2.0, 0.65), radius: 0.08 };
    assert!(check_capsules(&plank, &prop_lay, std::slice::from_ref(&ball_cap)).is_some());

    // Clear of the thigh.
    assert!(check_capsules(&plank, &Lay::new(vec3(3.4, 1.8, 0.65), Quat::IDENTITY), std::slice::from_ref(&thigh)).is_none());

    // Moving kinematic capsule sweeps horizontally into a resting crate even when another capsule appears or reorders with same count.
    let crate_spec = BodySpec {
        about: crate_about(vec3(0.08, 0.08, 0.08), 0.5, Material::Plastic),
        from: Lay::new(vec3(1.5, 0.0, 0.081), Quat::IDENTITY),
        speed: Vec3::ZERO,
        spin: Vec3::ZERO,
    };
    let res = simulate(std::slice::from_ref(&crate_spec), &solids, 0.4, 60.0, &|t| {
        let x = 1.2 + 1.2 * t;
        let moving = Capsule { name: "moving_shin".into(), a: vec3(x, -0.2, 0.08), b: vec3(x, 0.2, 0.08), radius: 0.06 };
        let extra = Capsule { name: "far_post".into(), a: vec3(-3.0, -3.0, 0.0), b: vec3(-3.0, -3.0, 1.0), radius: 0.05 };
        if t < 0.1 {
            vec![moving]
        } else if t < 0.25 {
            vec![extra, moving]
        } else {
            vec![moving, extra]
        }
    })
    .unwrap();
    let end_x = res.lays[0].last().unwrap().at.x;
    assert!(end_x > 1.65, "moving capsule should push crate along +X despite reordering, ended at {end_x}");

    // Duplicate capsule names are rejected.
    let dup = simulate(&[crate_spec], &solids, 0.1, 30.0, &|_| {
        let cap = Capsule { name: "dup".into(), a: vec3(0.0, 0.0, 0.0), b: vec3(0.0, 0.0, 1.0), radius: 0.05 };
        vec![cap.clone(), cap]
    });
    assert!(dup.is_err());

    // Non-normalized hull quaternion and negative hull dimensions are rejected cleanly.
    assert!(
        About::from_hulls(&[(&Hull::Box(vec3(0.1, 0.1, 0.1)), Lay::new(Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)))], 1.0, Material::Wood.feel(), None)
            .is_err()
    );
    assert!(About::from_hulls(&[(&Hull::Ball(-1.0), Lay::default())], 1.0, Material::Wood.feel(), None).is_err());
}

#[test]
fn ballistic_toss_reaches_target_and_midair_apex_is_not_settled() {
    let from = vec3(0.2, -0.5, 1.25);
    let to = vec3(1.1, 0.2, 1.15);
    let flight = 0.48;
    let v0 = solve_toss(from, to, flight, 16.0).unwrap();
    let solids = room_with_table();
    let spec =
        BodySpec { about: crate_about(vec3(0.04, 0.03, 0.07), 0.35, Material::Plastic), from: Lay::new(from, Quat::IDENTITY), speed: v0, spin: Vec3::ZERO };
    let res = simulate(&[spec], &solids, flight, 60.0, &|_| Vec::new()).unwrap();
    let end = res.lays[0].last().unwrap().at;
    assert!(end.distance(to) < 0.03, "expected {to:?}, got {end:?}");
    assert!(!res.settled[0], "a body in mid-air must never report settled");

    // Vertical throw stopped exactly at apex (v_z ~ 0) must still report settled == false.
    let apex = BodySpec {
        about: crate_about(vec3(0.05, 0.05, 0.05), 0.3, Material::Plastic),
        from: Lay::new(vec3(2.0, 0.0, 1.0), Quat::IDENTITY),
        speed: vec3(0.0, 0.0, 9.81 * 0.25),
        spin: Vec3::ZERO,
    };
    let apex_res = simulate(&[apex], &solids, 0.25, 60.0, &|_| Vec::new()).unwrap();
    assert!(!apex_res.settled[0], "apex in mid-air must not count as settled");

    // Reject impossible throw speed.
    assert!(solve_toss(vec3(0.0, 0.0, 1.0), vec3(40.0, 0.0, 1.0), 0.5, 18.0).is_err());
}

#[test]
fn measure_decor_respects_margin_and_winding_and_invalid_inputs_error() {
    // Reversed winding (normal pointing -Z) still yields +Z outward normal toward the prop above.
    let reversed = Solids::from_triangles(quad(vec3(-2.0, 2.0, 0.8), vec3(2.0, 2.0, 0.8), vec3(2.0, -2.0, 0.8), vec3(-2.0, -2.0, 0.8)));
    let pts = [
        vec3(-0.1, -0.1, -0.05),
        vec3(0.1, -0.1, -0.05),
        vec3(0.1, 0.1, -0.05),
        vec3(-0.1, 0.1, -0.05),
        vec3(-0.1, -0.1, 0.05),
        vec3(0.1, -0.1, 0.05),
        vec3(0.1, 0.1, 0.05),
        vec3(-0.1, 0.1, 0.05),
    ];
    let about = About::from_points(&pts, 1.0, Material::Metal.feel(), None).unwrap();

    // Exact margin is respected: gap 0.03 is outside 0.015 margin -> None, inside 0.05 margin -> Some.
    let lay_float = Lay::new(vec3(0.0, 0.0, 0.88), Quat::IDENTITY);
    assert!(measure_decor(&about, &lay_float, &reversed, 0.015).is_none());
    let floating = measure_decor(&about, &lay_float, &reversed, 0.05).unwrap();
    assert!((floating.gap - 0.03).abs() < 0.004 && floating.normal.z > 0.9, "{floating:?}");

    let sunken = measure_decor(&about, &Lay::new(vec3(0.0, 0.0, 0.82), Quat::IDENTITY), &reversed, 0.05).unwrap();
    assert!(sunken.penetration > 0.025 && sunken.gap == 0.0 && sunken.normal.z > 0.9, "{sunken:?}");

    // Empty solids and invalid inputs fail cleanly.
    let empty = Solids::from_triangles(std::iter::empty());
    assert!(empty.is_empty() && measure_decor(&about, &lay_float, &empty, 0.2).is_none());
    assert!(About::from_points(&pts, 1.0, [0.5, 1.5, 1.0], None).is_err());
    let bad_spec = BodySpec { about: about.clone(), from: Lay::new(vec3(f32::NAN, 0.0, 0.0), Quat::IDENTITY), speed: Vec3::ZERO, spin: Vec3::ZERO };
    assert!(simulate(&[bad_spec], &reversed, 0.2, 30.0, &|_| Vec::new()).is_err());

    // Fine-grained 1 mm terrain field preserves all valid triangles and answers downward rays.
    let fine = Solids::field(glam::vec2(0.0, 0.0), glam::vec2(0.1005, 0.1005), 0.001, &|_| 0.0);
    assert_eq!(fine.len(), 20_402);
    let hit = fine.ray_hit(vec3(0.05, 0.05, 0.2), vec3(0.05, 0.05, -0.2)).expect("downward ray must hit fine field");
    assert!((hit.0 - 0.5).abs() < 1e-4 && hit.1.z > 0.99);

    // Simulation shorter than the 150 ms settling hold never reports settled.
    let resting = BodySpec {
        about: crate_about(vec3(0.1, 0.1, 0.1), 1.0, Material::Wood),
        from: Lay::new(vec3(0.0, 0.0, 0.901), Quat::IDENTITY),
        speed: Vec3::ZERO,
        spin: Vec3::ZERO,
    };
    let short_res = simulate(&[resting], &reversed, 0.149, 60.0, &|_| Vec::new()).unwrap();
    assert!(!short_res.settled[0], "149 ms simulation must not satisfy 150 ms settling hold");

    // Deterministic repeatability with offset centre of mass.
    let offset = About::from_hulls(&[(&Hull::Box(vec3(0.1, 0.1, 0.1)), Lay::default())], 2.0, Material::Wood.feel(), Some(vec3(0.06, 0.0, 0.0))).unwrap();
    let spec = BodySpec { about: offset, from: Lay::new(vec3(0.0, 0.0, 1.2), Quat::from_rotation_y(0.2)), speed: Vec3::ZERO, spin: Vec3::ZERO };
    let a = simulate(std::slice::from_ref(&spec), &reversed, 0.6, 30.0, &|_| Vec::new()).unwrap();
    let b = simulate(std::slice::from_ref(&spec), &reversed, 0.6, 30.0, &|_| Vec::new()).unwrap();
    assert_eq!(a.lays, b.lays);
}
