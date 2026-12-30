use std::{collections::BTreeMap, sync::Arc};

use glam::{Quat, Vec3};
use heaven_anim::{
    Human, LEFT, Place, Pose, Posed, RIGHT, Take,
    anatomy::{self, Limits},
    bed::Bed,
    clear::{self, BodyShape, HandShape, Pill},
    grasp,
    handling::{Grasped, HandlingLimits, HandlingReport, METRICS, Scene, Sheathed, World, measure_handling, measure_in},
    hold::{Ask, Finger, Fingers, Grip, HandPlan, Hold, Pivot, hold},
    mannequin,
    mass::GRAVITY,
    prop::{Mark, Marks, Parent, PropPose, PropTrack, Props, Span},
    whole::{Goal, Part, meet},
};
use heaven_asset::{
    contact::{Contact, Print},
    ground::Grounds,
    prop::{Hull, Prop},
};

fn both_humans() -> [Human; 2] {
    [mannequin::human(), mannequin::human_turned(mannequin::odd)]
}

fn within_5pct(actual: f32, expected: f32, label: &str) {
    let tol = (expected.abs() * 0.05).max(1e-3);
    assert!((actual - expected).abs() <= tol, "{label}: expected {expected} +- {tol}, got {actual}");
}

/// Builds a small stiff box prop of half-extents `[hx, hy, hz]` with an anchor on its `+Z` face (`out = +Z`, `at = [0, 0, hz]`, `wide = 2*hz`).
fn make_box_prop(hx: f32, hy: f32, hz: f32) -> Arc<Prop> {
    let json = format!(
        r#"{{
            "weight": 0.2,
            "solids": [{{"hull": {{"box": [{hx}, {hy}, {hz}]}}}}],
            "anchors": {{
                "grip": {{"at": [0, 0, {hz}], "along": [1, 0, 0], "out": [0, 0, 1], "wide": {wide}, "long": {long}}}
            }}
        }}"#,
        wide = 2.0 * hz,
        long = 2.0 * hx,
    );
    Arc::new(Prop::read(&json).unwrap())
}

/// Builds a prop whose anchor sits on a part without its own solid, exercising the anchor `wide` fallback.
fn make_fallback_anchor_prop(wide: f32, round: bool) -> Arc<Prop> {
    let json = format!(
        r#"{{
            "weight": 0.1,
            "solids": [{{"hull": {{"box": [0.02, 0.02, 0.02]}}, "at": [0, 0, -0.1]}}],
            "anchors": {{
                "grip": {{"at": [0, 0, 0], "along": [1, 0, 0], "out": [0, 0, 1], "wide": {wide}, "long": 0.04, "round": {round}, "part": "knob"}}
            }},
            "joints": {{
                "knob": {{"way": "turns", "at": [0, 0, 0], "axis": [0, 0, 1], "heavy": 0.0001}}
            }}
        }}"#
    );
    Arc::new(Prop::read(&json).unwrap())
}

/// Computes the world `Place` of a box prop `[hx, hy, hz]` so its `+Z` face lies flush on `pad.at`
/// with its outward face normal aligned with `-pad.out` (the pad presses straight into the `+Z` face).
fn place_box_on_pad(pad: &grasp::Pad, hz: f32) -> Place {
    let z = -pad.out.normalize();
    let ref_v = if z.x.abs() < 0.8 { Vec3::X } else { Vec3::Y };
    let x = (ref_v - z * ref_v.dot(z)).normalize();
    let y = z.cross(x).normalize();
    let turn = Quat::from_mat3(&glam::Mat3::from_cols(x, y, z)).normalize();
    let center = pad.at + pad.out * hz;
    Place::new(center, turn)
}

fn static_take(human: &Human, pose: Pose, frames: usize, fps: f32) -> Take {
    Take::new(human.skeleton.clone(), fps, vec![pose; frames])
}

/// The numbers of one person with some things.
fn measured(human: &Human, take: &Take, props: &Props, grasps: &[Grasped]) -> HandlingReport {
    measure_handling(&Scene { people: &[(human, take, Marks::default())], props, grasps, sheathed: &[], limits: &[Limits::default()] })
}

fn make_still_props(prop: Arc<Prop>, parent: Parent, local: Place, frames: usize, fps: f32) -> Props {
    let span = Span { parent, first: 0, places: vec![local; frames] };
    let track = PropTrack::new(fps, vec![span], vec![], vec![]).unwrap();
    Props::new(vec![(prop, track)]).unwrap()
}

fn brute_sdf_point(p: Vec3, hull: &Hull) -> f32 {
    match hull {
        Hull::Ball(r) => p.length() - *r,
        Hull::Pill(r, h) => {
            let q = Vec3::new(0.0, 0.0, p.z.clamp(-*h, *h));
            p.distance(q) - *r
        }
        Hull::Box(half) => {
            let q = p.abs() - *half;
            q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
        }
        Hull::Round(r, h) => {
            let d = glam::Vec2::new(p.x.hypot(p.y) - *r, p.z.abs() - *h);
            d.max(glam::Vec2::ZERO).length() + d.max_element().min(0.0)
        }
        Hull::Tight(_) => unreachable!("tested via box corners and MTD property"),
    }
}

fn det_vec3(seed: u32, scale: f32) -> Vec3 {
    let f = |k: u32| -> f32 {
        let x = seed.wrapping_mul(747796405).wrapping_add(k.wrapping_mul(2891336453));
        let h = ((x >> ((x >> 28).wrapping_add(4))) ^ x).wrapping_mul(277803737);
        let u = ((h ^ (h >> 22)) as f32) / (u32::MAX as f32);
        (u * 2.0 - 1.0) * scale
    };
    Vec3::new(f(1), f(2), f(3))
}

fn det_quat(seed: u32) -> Quat {
    let v = det_vec3(seed, std::f32::consts::PI);
    Quat::from_scaled_axis(v).normalize()
}

#[test]
fn clear_between_matches_brute_force_and_mtd_for_all_hulls() {
    let box_half = Vec3::new(0.06, 0.04, 0.05);
    let mut box_corners = Vec::with_capacity(8);
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                box_corners.push(Vec3::new(sx * box_half.x, sy * box_half.y, sz * box_half.z));
            }
        }
    }
    let hulls = [Hull::Ball(0.05), Hull::Pill(0.03, 0.06), Hull::Box(box_half), Hull::Round(0.045, 0.06), Hull::Tight(box_corners.clone())];

    for (hi, hull) in hulls.iter().enumerate() {
        for case in 0..40u32 {
            let seed = (hi as u32) * 1000 + case * 17 + 5;
            let place = Place::new(det_vec3(seed, 0.2), det_quat(seed + 1));
            let spread = if case < 20 { 0.16 } else { 0.06 };
            let p0 = place.at + det_vec3(seed + 2, spread);
            let p1 = if case % 7 == 0 { p0 } else { p0 + det_vec3(seed + 3, 0.09) };
            let r = 0.008 + (case % 5) as f32 * 0.004;
            let pill = Pill::new(p0, p1, r);

            let gap = clear::between(&pill, hull, &place);
            assert!(gap.meters.is_finite(), "hull {hi} case {case}");
            assert!((gap.out.length() - 1.0).abs() < 1e-3, "out not unit: {:?}", gap.out);

            // Brute-force separated check over 200 points along the pill segment.
            let inv = place.turn.conjugate();
            let lp0 = inv * (p0 - place.at);
            let lp1 = inv * (p1 - place.at);
            let cmp_hull = match hull {
                Hull::Tight(_) => &Hull::Box(box_half),
                other => other,
            };

            let mut brute_min = f32::INFINITY;
            for k in 0..=200 {
                let t = k as f32 / 200.0;
                let pt = lp0.lerp(lp1, t);
                brute_min = brute_min.min(brute_sdf_point(pt, cmp_hull));
            }

            if brute_min > 0.0 {
                // Separated or shallow overlap (segment outside hull): exact match with brute force!
                let expected = brute_min - r;
                assert!((gap.meters - expected).abs() < 2e-4, "hull {hi} case {case}: gap={} expected={expected} (brute_min={brute_min})", gap.meters);
            } else {
                // Deep overlap (segment intersects hull): verify exact MTD separation property!
                let push_out = gap.out * (-gap.meters + 2e-4);
                let cleared = Pill::new(p0 + push_out, p1 + push_out, r);
                let after = clear::between(&cleared, hull, &place);
                assert!(after.meters >= -1e-4, "hull {hi} case {case}: pushing by MTD {} did not separate (after={})", -gap.meters, after.meters);

                // Pushing slightly less than MTD must still overlap.
                if -gap.meters > 5e-4 {
                    let push_short = gap.out * (-gap.meters - 4e-4);
                    let still = Pill::new(p0 + push_short, p1 + push_short, r);
                    let after_short = clear::between(&still, hull, &place);
                    assert!(after_short.meters <= 1e-4, "hull {hi} case {case}: pushing less than MTD already separated (after_short={})", after_short.meters);
                }
            }

            // `gap.on` must lie on the surface of the hull.
            let on_local = inv * (gap.on - place.at);
            let on_sdf = brute_sdf_point(on_local, cmp_hull);
            assert!(on_sdf.abs() < 2e-4, "hull {hi} case {case}: on point not on surface (sdf={on_sdf})");
        }
    }

    // Tight(8 corners) must agree with exact Box to well under 0.1 mm across separated & deep-overlap cases.
    let tight_box = Hull::Tight(box_corners);
    let exact_box = Hull::Box(box_half);
    for case in 0..50u32 {
        let seed = 9000 + case * 23;
        let place = Place::new(det_vec3(seed, 0.15), det_quat(seed + 1));
        let spread = if case < 25 { 0.14 } else { 0.04 };
        let p0 = place.at + det_vec3(seed + 2, spread);
        let p1 = p0 + det_vec3(seed + 3, 0.08);
        let pill = Pill::new(p0, p1, 0.01);
        let g_box = clear::between(&pill, &exact_box, &place);
        let g_tight = clear::between(&pill, &tight_box, &place);
        assert!(
            (g_box.meters - g_tight.meters).abs() < 1e-4,
            "case {case}: box={} tight={} diff={} mm",
            g_box.meters,
            g_tight.meters,
            (g_box.meters - g_tight.meters).abs() * 1000.0
        );
    }
}

#[test]
fn clear_pills_matches_brute_force() {
    for case in 0..40u32 {
        let seed = 5000 + case * 31;
        let a = Pill::new(det_vec3(seed, 0.2), det_vec3(seed + 1, 0.2), 0.01);
        let b = Pill::new(det_vec3(seed + 2, 0.2), det_vec3(seed + 3, 0.2), 0.015);
        let got = clear::pills(&a, &b);
        let mut brute = f32::INFINITY;
        for i in 0..=80 {
            let pa = a.from.lerp(a.to, i as f32 / 80.0);
            for j in 0..=80 {
                let pb = b.from.lerp(b.to, j as f32 / 80.0);
                brute = brute.min(pa.distance(pb));
            }
        }
        let expected = brute - (a.radius + b.radius);
        assert!((got - expected).abs() < 5e-4, "case {case}: got={got} brute={expected}");
    }
}

#[test]
fn hand_shape_is_axis_invariant_and_room_respects_excluded_fingers() {
    let [h0, h1] = both_humans();
    let p0 = h0.place(&h0.skeleton.rest());
    let p1 = h1.place(&h1.skeleton.rest());

    for side in [LEFT, RIGHT] {
        let s0 = HandShape::of(&h0, &p0, side);
        let s1 = HandShape::of(&h1, &p1, side);
        assert_eq!(s0.palm().len(), 5);
        assert_eq!(s0.palm().len(), s1.palm().len());
        for (a, b) in s0.palm().iter().zip(s1.palm()) {
            assert!(a.from.distance(b.from) < 1e-5 && a.to.distance(b.to) < 1e-5 && (a.radius - b.radius).abs() < 1e-6);
        }
        for finger in Finger::ALL {
            assert_eq!(s0.finger(finger).len(), 3);
            for (a, b) in s0.finger(finger).iter().zip(s1.finger(finger)) {
                assert!(a.from.distance(b.from) < 1e-5 && a.to.distance(b.to) < 1e-5 && (a.radius - b.radius).abs() < 1e-6);
            }
            // Pad skin point must sit right on the distal phalanx pill surface.
            let pad = grasp::pad(&h0, &p0, side, finger);
            let distal = s0.finger(finger)[2];
            let pt_pill = Pill::new(pad.at, pad.at, 0.0);
            let d = clear::pills(&pt_pill, &distal);
            assert!(d.abs() < 1e-4, "side {side} {finger:?}: pad not on distal pill surface (d={d})");
        }

        // Put a small box right on the index pad: room with Fingers::default() is ~0, excluding Index gives > 0.
        let pad = grasp::pad(&h0, &p0, side, Finger::Index);
        let hz = 0.004;
        let prop = make_box_prop(0.004, 0.004, hz);
        let pose = PropPose { place: place_box_on_pad(&pad, hz), joints: vec![], pieces: vec![] };
        let all_room = clear::room(&s0, &prop, &pose, Fingers::default());
        assert!(all_room.abs() < 2e-4, "side {side}: expected ~0 room, got {all_room}");
        let excl_room = clear::room(&s0, &prop, &pose, Fingers::default().with(Finger::Index));
        assert!(excl_room > 0.005, "side {side}: excluding index should leave room, got {excl_room}");

        // Push 4 mm into the index pad: room must say -4 mm.
        let pushed_pose = PropPose { place: Place::new(pose.place.at - pad.out * 0.004, pose.place.turn), joints: vec![], pieces: vec![] };
        let pushed = clear::room(&s0, &prop, &pushed_pose, Fingers::default());
        within_5pct(-pushed * 1000.0, 4.0, "room overlap");
    }

    // Two hands of the same person at rest are well separated.
    let left = HandShape::of(&h0, &p0, LEFT);
    let right = HandShape::of(&h0, &p0, RIGHT);
    assert!(clear::hands(&left, &right) > 0.5);
}

#[test]
fn pad_gap_off_and_in_on_solid_and_fallback_anchors_both_sides_and_turned() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let posed = human.place(&rest);
        let take = static_take(&human, rest.clone(), 16, 30.0);

        for side in [LEFT, RIGHT] {
            let hand_world = *posed.bone(human.arm[side].end);
            let pad = grasp::pad(&human, &posed, side, Finger::Index);

            // Solid box at the anchor.
            let hz = 0.005;
            let prop = make_box_prop(0.005, 0.005, hz);
            let anchor = prop.anchor("grip").unwrap();
            let good_world = place_box_on_pad(&pad, hz);

            let run = |shift_along_out: f32| {
                let shifted_world = Place::new(good_world.at + pad.out * shift_along_out, good_world.turn);
                let props = make_still_props(prop.clone(), Parent::Hand(0, side), shifted_world.against(&hand_world), 16, 30.0);
                let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.5, rolls: false }];
                measured(&human, &take, &props, &grasps)
            };

            let good = run(0.0);
            assert!(good.pad_off.worst < 0.05 && good.pad_in.worst < 0.05, "side {side}: good {good}");
            // One fingertip touches it well, and still does not carry it.
            let faults = good.faults(&HandlingLimits::default());
            assert!(faults.iter().all(|it| it.metric == "held_by_nothing" && it.what.contains("only pushes")), "side {side}: unexpected faults {faults:?}");

            let off = run(0.003);
            within_5pct(off.pad_off.worst, 3.0, "pad_off 3mm");
            assert!(off.pad_in.worst < 0.05);
            assert!(off.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "pad_off"));

            let inside = run(-0.003);
            within_5pct(inside.pad_in.worst, 3.0, "pad_in 3mm");
            assert!(inside.pad_off.worst < 0.05);
            assert!(inside.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "pad_in"));

            // Fallback anchor without a solid on its part (round and flat).
            for (wide, round) in [(0.008, true), (0.008, false), (0.0, false)] {
                let fb_prop = make_fallback_anchor_prop(wide, round);
                let fb_anchor = fb_prop.anchor("grip").unwrap();
                let fb_good_world = place_box_on_pad(&pad, wide * 0.5);
                let fb_run = |shift: f32| {
                    let w = Place::new(fb_good_world.at + pad.out * shift, fb_good_world.turn);
                    let props = make_still_props(fb_prop.clone(), Parent::Hand(0, side), w.against(&hand_world), 8, 30.0);
                    let grasps = [Grasped { who: 0, side, prop: 0, anchor: fb_anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.2, rolls: false }];
                    measured(&human, &take, &props, &grasps)
                };
                let fb_ok = fb_run(0.0);
                assert!(fb_ok.pad_off.worst < 0.05 && fb_ok.pad_in.worst < 0.05, "fallback wide={wide} round={round}: {fb_ok}");
                let fb_off = fb_run(0.003);
                within_5pct(fb_off.pad_off.worst, 3.0, "fallback pad_off 3mm");
                let fb_in = fb_run(-0.003);
                within_5pct(fb_in.pad_in.worst, 3.0, "fallback pad_in 3mm");
            }
        }
    }
}

#[test]
fn pad_slip_detects_sliding_and_exempts_rolling() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let posed = human.place(&rest);
        let frames = 16usize;
        let fps = 30.0f32;
        let take = static_take(&human, rest.clone(), frames, fps);

        for side in [LEFT, RIGHT] {
            let hand_world = *posed.bone(human.arm[side].end);
            let pad = grasp::pad(&human, &posed, side, Finger::Index);
            let hz = 0.005;
            let prop = make_box_prop(0.02, 0.02, hz);
            let anchor = prop.anchor("grip").unwrap();
            let base_world = place_box_on_pad(&pad, hz);
            let tangent = base_world.turn * Vec3::X;

            let build_scene_report = |slide_m: f32, rolls: bool| {
                let places: Vec<Place> = (0..frames)
                    .map(|f| {
                        let share = f as f32 / (frames - 1) as f32;
                        let world = Place::new(base_world.at + tangent * (slide_m * share), base_world.turn);
                        world.against(&hand_world)
                    })
                    .collect();
                let track = PropTrack::new(fps, vec![Span { parent: Parent::Hand(0, side), first: 0, places }], vec![], vec![]).unwrap();
                let props = Props::new(vec![(prop.clone(), track)]).unwrap();
                let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.5, rolls }];
                measured(&human, &take, &props, &grasps)
            };

            let good = build_scene_report(0.0, false);
            assert!(good.pad_slip.worst < 0.05, "side {side}: good slip {}", good.pad_slip.worst);

            let bad = build_scene_report(0.004, false);
            within_5pct(bad.pad_slip.worst, 4.0, "pad_slip 4mm");
            assert!(bad.pad_off.worst < 0.05 && bad.pad_in.worst < 0.05);
            assert!(bad.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "pad_slip"));

            let rolling = build_scene_report(0.004, true);
            assert_eq!(rolling.pad_slip.worst, 0.0);
        }
    }
}

#[test]
fn pinch_opposed_measures_exact_angle_off_opposition() {
    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            let mut pose = human.skeleton.rest();
            let mut posed = human.place(&pose);
            let thumb_pad = grasp::pad(&human, &posed, side, Finger::Thumb);
            let index_last = *human.fingers[side][1].last().unwrap();

            // Orient the index distal bone so its pad faces directly against the thumb pad.
            let index_pad_now = grasp::pad(&human, &posed, side, Finger::Index);
            let align = Quat::from_rotation_arc(index_pad_now.out, -thumb_pad.out);
            human.stand(&mut pose, &posed, index_last, align * posed.bone(index_last).turn);
            pose.place(&human.skeleton, &mut posed);

            let prop = make_box_prop(0.005, 0.005, 0.004);
            let anchor = prop.anchor("grip").unwrap();
            let hand_world = *posed.bone(human.arm[side].end);
            let props = make_still_props(prop, Parent::Hand(0, side), Place::new(thumb_pad.at, Quat::IDENTITY).against(&hand_world), 5, 30.0);
            let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Pinch(Finger::Thumb, Finger::Index), from: 0.0, until: 0.1, rolls: false }];

            let take_good = static_take(&human, pose.clone(), 5, 30.0);
            let r_good = measured(&human, &take_good, &props, &grasps);
            assert!(r_good.opposed.worst < 0.1, "side {side}: expected ~0 deg opposed, got {}", r_good.opposed.worst);

            // Tilt index distal bone by 25 degrees perpendicular to -thumb_pad.out.
            let mut bad_pose = pose.clone();
            let mut bad_posed = human.place(&bad_pose);
            let axis = thumb_pad.out.any_orthogonal_vector().normalize();
            let tilt = Quat::from_axis_angle(axis, 25.0f32.to_radians());
            human.stand(&mut bad_pose, &bad_posed, index_last, tilt * bad_posed.bone(index_last).turn);
            bad_pose.place(&human.skeleton, &mut bad_posed);
            let take_bad = static_take(&human, bad_pose, 5, 30.0);
            let r_bad = measured(&human, &take_bad, &props, &grasps);
            within_5pct(r_bad.opposed.worst, 25.0, "opposed 25 deg");
        }
    }
}

#[test]
fn through_detects_pad_over_soft_depth_non_holding_finger_hands_and_held_props() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let posed = human.place(&rest);
        let take = static_take(&human, rest.clone(), 6, 30.0);

        for side in [LEFT, RIGHT] {
            let hand_world = *posed.bone(human.arm[side].end);
            let index_pad = grasp::pad(&human, &posed, side, Finger::Index);
            let hz = 0.004;
            let prop = make_box_prop(0.004, 0.004, hz);
            let anchor = prop.anchor("grip").unwrap();
            let base = place_box_on_pad(&index_pad, hz);

            // 1. Holding finger pressed 1.0 mm inside (within 1.5 mm soft pad allowance) -> through == 0.
            let soft_world = Place::new(base.at - index_pad.out * 0.001, base.turn);
            let props_soft = make_still_props(prop.clone(), Parent::Hand(0, side), soft_world.against(&hand_world), 6, 30.0);
            let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.2, rolls: false }];
            let r_soft = measured(&human, &take, &props_soft, &grasps);
            assert!(r_soft.through.worst < 0.05, "side {side}: soft pad press should give ~0 through, got {}", r_soft.through.worst);

            // 2. Holding finger pressed 4.5 mm inside -> 4.5 - 1.5 = 3.0 mm through!
            let deep_world = Place::new(base.at - index_pad.out * 0.0045, base.turn);
            let props_deep = make_still_props(prop.clone(), Parent::Hand(0, side), deep_world.against(&hand_world), 6, 30.0);
            let r_deep = measured(&human, &take, &props_deep, &grasps);
            within_5pct(r_deep.through.worst, 3.0, "holding finger through 4.5 - 1.5 = 3mm");

            // 3. Non-holding finger (middle) overlapped by 3.5 mm (0 mm allowance) -> 3.5 mm through!
            let mid_pad = grasp::pad(&human, &posed, side, Finger::Middle);
            let mid_base = place_box_on_pad(&mid_pad, hz);
            let mid_in = Place::new(mid_base.at - mid_pad.out * 0.0035, mid_base.turn);
            let props_mid = make_still_props(prop.clone(), Parent::World, mid_in, 6, 30.0);
            let r_mid = measured(&human, &take, &props_mid, &[]);
            within_5pct(r_mid.through.worst, 3.5, "non-holding finger through 3.5mm");
        }
    }

    // 4. Held prop penetrating another prop by 5.0 mm.
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let take = static_take(&human, rest, 6, 30.0);
    let hand_world = *posed.bone(human.arm[LEFT].end);
    let box_a = make_box_prop(0.02, 0.02, 0.02);
    let box_b = make_box_prop(0.02, 0.02, 0.02);
    let anchor_a = box_a.anchor("grip").unwrap();
    // Put box A far from hand bones so only prop-prop collision triggers, parented to Hand.
    let pos_a = Place::new(Vec3::new(0.0, -0.5, 1.0), Quat::IDENTITY);
    let pos_b = Place::new(Vec3::new(0.035, -0.5, 1.0), Quat::IDENTITY); // half-widths 0.02+0.02=0.04, distance 0.035 -> 5 mm overlap!
    let t_a =
        PropTrack::new(30.0, vec![Span { parent: Parent::Hand(0, LEFT), first: 0, places: vec![pos_a.against(&hand_world); 6] }], vec![], vec![]).unwrap();
    let t_b = PropTrack::new(30.0, vec![Span { parent: Parent::World, first: 0, places: vec![pos_b; 6] }], vec![], vec![]).unwrap();
    let props = Props::new(vec![(box_a, t_a), (box_b, t_b)]).unwrap();
    let grasps = [Grasped { who: 0, side: LEFT, prop: 0, anchor: anchor_a, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.2, rolls: false }];
    let r_pp = measured(&human, &take, &props, &grasps);
    within_5pct(r_pp.through.worst, 5.0, "held prop into other prop 5mm");

    // 5. Two people's hands overlapping by 4.0 mm.
    let mut pose_b = human.skeleton.rest();
    let posed_a = human.place(&human.skeleton.rest());
    let hand_a = HandShape::of(&human, &posed_a, LEFT);
    let hand_b_orig = HandShape::of(&human, &posed_a, RIGHT);
    // Shift person 1's pelvis so person 1's right index distal pill overlaps person 0's left index distal pill by 4 mm.
    let pa = hand_a.finger(Finger::Index)[2];
    let pb = hand_b_orig.finger(Finger::Index)[2];
    let shift = (pa.from - pb.from) + Vec3::X * (pa.radius + pb.radius - 0.004);
    human.shift(&mut pose_b, shift);
    let posed_b = human.place(&pose_b);
    let exact_overlap_mm = -clear::hands(&hand_a, &HandShape::of(&human, &posed_b, RIGHT)) * 1000.0;
    let take_a = static_take(&human, human.skeleton.rest(), 4, 30.0);
    let take_b = static_take(&human, pose_b, 4, 30.0);
    let r_hh = measure_handling(&Scene {
        people: &[(&human, &take_a, Marks::default()), (&human, &take_b, Marks::default())],
        props: &Props::default(),
        grasps: &[],
        sheathed: &[],
        limits: &[Limits::default(), Limits::default()],
    });
    assert!(exact_overlap_mm > 3.5);
    within_5pct(r_hh.through.worst, exact_overlap_mm, "hand into hand overlap");
}

#[test]
fn slot_off_measures_line_offset_wall_penetration_and_tilt_angle() {
    let carrier_json = r#"{
        "weight": 0.5,
        "solids": [{"hull": {"box": [0.03, 0.03, 0.05]}}],
        "slots": {"bore": {"at": [0, 0, 0.05], "out": [0, 0, 1], "deep": 0.08, "size": [0.02, 0.02]}}
    }"#;
    let carrier = Arc::new(Prop::read(carrier_json).unwrap());
    let slot = carrier.slot("bore").unwrap();

    let make_rod = |radius: f32| -> Arc<Prop> {
        let json = format!(
            r#"{{
                "weight": 0.05,
                "solids": [{{"hull": {{"round": [{radius}, 0.04]}}}}],
                "anchors": {{"tail": {{"at": [0, 0, -0.04], "along": [0, 0, 1], "out": [1, 0, 0]}}}}
            }}"#
        );
        Arc::new(Prop::read(&json).unwrap())
    };

    let frames = 16usize;
    let fps = 30.0f32;
    let carrier_place = Place::new(Vec3::new(0.1, -0.3, 0.8), Quat::from_rotation_y(0.3));
    let carrier_track = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: vec![carrier_place; frames] }], vec![], vec![]).unwrap();

    let run_slot = |radius: f32, lateral_m: f32, tilt_deg: f32| {
        let rod = make_rod(radius);
        let tail = rod.anchor("tail").unwrap();
        let places: Vec<Place> = (0..frames)
            .map(|f| {
                // Slide tail smoothly from z = -0.06 up to z = 0.0 (mouth is at carrier local z = +0.05).
                let share = f as f32 / (frames - 1) as f32;
                let z_tail = 0.05 - 0.06 * (1.0 - share);
                let tilt = Quat::from_rotation_y(tilt_deg.to_radians());
                // Place rod so its tail sits at (lateral_m, 0, z_tail) in carrier local space.
                let tail_offset_local = tilt * Vec3::new(0.0, 0.0, -0.04);
                Place::new(Vec3::new(lateral_m, 0.0, z_tail) - tail_offset_local, tilt)
            })
            .collect();
        let rod_track = PropTrack::new(fps, vec![Span { parent: Parent::Prop(0, None), first: 0, places }], vec![], vec![]).unwrap();
        let props = Props::new(vec![(carrier.clone(), carrier_track.clone()), (rod, rod_track)]).unwrap();
        let sheathed = [Sheathed { prop: 1, tail, carrier: 0, slot, until: 0.5 }];
        measure_handling(&Scene { people: &[], props: &props, grasps: &[], sheathed: &sheathed, limits: &[] })
    };

    let good = run_slot(0.004, 0.0, 0.0);
    assert!(good.slot_off_mm.worst < 0.05 && good.slot_off_deg.worst < 0.05, "good slot: {good}");
    assert!(good.faults(&HandlingLimits::default()).is_empty());

    let off_line = run_slot(0.004, 0.003, 0.0);
    within_5pct(off_line.slot_off_mm.worst, 3.0, "slot off line 3mm");
    assert!(off_line.slot_off_deg.worst < 0.05);
    assert!(off_line.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "slot_off_mm"));

    // Oversized rod (radius 13 mm inside 20 mm wide slot -> 3 mm into wall) even with 0 mm line offset!
    let hit_wall = run_slot(0.013, 0.0, 0.0);
    within_5pct(hit_wall.slot_off_mm.worst, 3.0, "slot wall penetration 3mm");

    let tilted = run_slot(0.004, 0.0, 8.0);
    within_5pct(tilted.slot_off_deg.worst, 8.0, "slot tilt 8 deg");
    assert!(tilted.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "slot_off_deg"));
}

#[test]
fn parent_switch_jump_and_flight_jolt_both_sides_and_turned() {
    let fps = 30.0f32;
    let frames = 31usize;
    let switch = 15usize;

    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            // Smoothly translate the person's pelvis so the hand is actually moving during the parent switch!
            let mut poses = Vec::with_capacity(frames);
            for f in 0..frames {
                let mut pose = human.skeleton.rest();
                human.shift(&mut pose, Vec3::new(0.01 * f as f32, 0.0, 0.0));
                poses.push(pose);
            }
            let take = Take::new(human.skeleton.clone(), fps, poses.clone());
            let prop = make_box_prop(0.01, 0.01, 0.01);
            let anchor = prop.anchor("grip").unwrap();

            let run_switch = |jump_m: f32, jump_deg: f32| {
                let local_in_hand = Place::new(Vec3::new(0.0, 0.0, -0.05), Quat::IDENTITY);
                let span_hand = Span { parent: Parent::Hand(0, side), first: 0, places: vec![local_in_hand; switch + 1] };
                // Continue moving at the same hand velocity after switching to World, plus the injected jump.
                let hand_at = |f: usize| *human.place(&poses[f]).bone(human.arm[side].end);
                let base_world = local_in_hand.within(&hand_at(switch));
                let vel = (local_in_hand.within(&hand_at(switch)).at - local_in_hand.within(&hand_at(switch - 1)).at) * fps;
                let world_places: Vec<Place> = (switch..frames)
                    .map(|f| {
                        let dt = (f - switch) as f32 / fps;
                        let at = base_world.at + vel * dt + Vec3::Z * jump_m;
                        let turn = (Quat::from_rotation_z(jump_deg.to_radians()) * base_world.turn).normalize();
                        Place::new(at, turn)
                    })
                    .collect();
                let span_world = Span { parent: Parent::World, first: switch, places: world_places };
                let track = PropTrack::new(fps, vec![span_hand, span_world], vec![], vec![]).unwrap();
                let props = Props::new(vec![(prop.clone(), track)]).unwrap();
                let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: switch as f32 / fps, rolls: false }];
                measured(&human, &take, &props, &grasps)
            };

            let good = run_switch(0.0, 0.0);
            assert!(good.jump_mm.worst < 0.05 && good.jump_deg.worst < 0.05, "side {side}: good jump {good}");

            let bad_pos = run_switch(0.004, 0.0);
            within_5pct(bad_pos.jump_mm.worst, 4.0, "parent jump 4mm");
            assert!(bad_pos.jump_deg.worst < 0.05);
            assert!(bad_pos.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "jump_mm"));

            let bad_rot = run_switch(0.0, 6.0);
            within_5pct(bad_rot.jump_deg.worst, 6.0, "parent jump 6 deg");
            assert!(bad_rot.jump_mm.worst < 0.05);
            assert!(bad_rot.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "jump_deg"));
        }
    }

    // Flight jolt: constant velocity has 0 jolt; 10 mm spike at frame 15 gives 20 mm second difference.
    let prop = make_box_prop(0.01, 0.01, 0.01);
    let smooth_places: Vec<Place> = (0..frames).map(|f| Place::new(Vec3::new(0.02 * f as f32, 0.0, 1.0), Quat::IDENTITY)).collect();
    let mut spiked_places = smooth_places.clone();
    spiked_places[15].at.z += 0.01;
    let t_smooth = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: smooth_places }], vec![], vec![]).unwrap();
    let t_spiked = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: spiked_places }], vec![], vec![]).unwrap();
    let r_smooth =
        measure_handling(&Scene { people: &[], props: &Props::new(vec![(prop.clone(), t_smooth)]).unwrap(), grasps: &[], sheathed: &[], limits: &[] });
    let r_spiked = measure_handling(&Scene { people: &[], props: &Props::new(vec![(prop, t_spiked)]).unwrap(), grasps: &[], sheathed: &[], limits: &[] });
    assert!(r_smooth.flight_jolt.worst < 0.05);
    within_5pct(r_spiked.flight_jolt.worst, 20.0, "flight jolt 20mm");
}

#[test]
fn wrist_and_ankle_limits_and_wrist_step_both_sides_and_turned() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let rest_posed = human.place(&rest);

        // Rest pose is within limits on both sides.
        let take_ok = static_take(&human, rest.clone(), 10, 30.0);
        let r_ok = measure_handling(&Scene {
            people: &[(&human, &take_ok, Marks::default())],
            props: &Props::default(),
            grasps: &[],
            sheathed: &[],
            limits: &[Limits::default()],
        });
        assert_eq!(r_ok.wrist.worst, 0.0);
        assert_eq!(r_ok.ankle.worst, 0.0);
        assert_eq!(r_ok.wrist_step.worst, 0.0);

        for side in [LEFT, RIGHT] {
            // Turn a wrist 30 degrees too far toward the side of the thumb (limit is +20 deg lean).
            let [along, thumb, _palm] = grasp::ways(&human, side);
            let still_w = anatomy::wrist(&human, &rest_posed, side);
            let target_delta = (Limits::default().wrist_leans[1] + 30.0) - still_w.leans;
            let hand = human.arm[side].end;
            let mut bent_pose = rest.clone();
            let axis = along.cross(thumb).normalize();
            human.stand(&mut bent_pose, &rest_posed, hand, Quat::from_axis_angle(axis, target_delta.to_radians()) * rest_posed.bone(hand).turn);

            let take_w = static_take(&human, bent_pose, 6, 30.0);
            let r_w = measure_handling(&Scene {
                people: &[(&human, &take_w, Marks::default())],
                props: &Props::default(),
                grasps: &[],
                sheathed: &[],
                limits: &[Limits::default()],
            });
            within_5pct(r_w.wrist.worst, 30.0, "wrist 30 deg toward thumb");
            assert!(r_w.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "wrist"));

            // Wrist turn step: 24 degrees between frame 3 and frame 4 at 30 Hz.
            let mut snap_pose = rest.clone();
            human.stand(&mut snap_pose, &rest_posed, hand, Quat::from_axis_angle(axis, 24.0f32.to_radians()) * rest_posed.bone(hand).turn);
            let mut poses = vec![rest.clone(); 10];
            for p in &mut poses[4..] {
                *p = snap_pose.clone();
            }
            let take_step = Take::new(human.skeleton.clone(), 30.0, poses);
            let r_step = measure_handling(&Scene {
                people: &[(&human, &take_step, Marks::default())],
                props: &Props::default(),
                grasps: &[],
                sheathed: &[],
                limits: &[Limits::default()],
            });
            within_5pct(r_step.wrist_step.worst, 24.0, "wrist step 24 deg/30Hz");

            // Ankle 15 degrees beyond dorsiflexion limit (+20 deg).
            let foot = human.leg[side].end;
            let still_a = anatomy::ankle(&human, &rest_posed, side);
            let ankle_delta = (Limits::default().ankle_bends[1] + 15.0) - still_a.bends;
            let mut ankle_pose = rest.clone();
            // Rotating around -X lifts toes (positive bends in anatomy::ankle).
            human.stand(&mut ankle_pose, &rest_posed, foot, Quat::from_rotation_x(-ankle_delta.to_radians()) * rest_posed.bone(foot).turn);
            let take_a = static_take(&human, ankle_pose, 6, 30.0);
            let r_a = measure_handling(&Scene {
                people: &[(&human, &take_a, Marks::default())],
                props: &Props::default(),
                grasps: &[],
                sheathed: &[],
                limits: &[Limits::default()],
            });
            within_5pct(r_a.ankle.worst, 15.0, "ankle 15 deg beyond");
            assert!(r_a.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "ankle"));
        }
    }
}

#[test]
fn held_by_nothing_checks_uncovered_hand_and_non_ballistic_world_motion() {
    let fps = 30.0f32;
    let frames = 31usize; // 1.0 s
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let take = static_take(&human, rest, frames, fps);
    let prop = make_box_prop(0.01, 0.01, 0.01);
    let anchor = prop.anchor("grip").unwrap();

    // 1. Hand parented for 1.0 s, grasp covers [0, 1.0] -> 0.0 s.
    let props_hand = make_still_props(prop.clone(), Parent::Hand(0, LEFT), Place::HERE, frames, fps);
    let g_full = [Grasped { who: 0, side: LEFT, prop: 0, anchor, grip: Grip::Pinch(Finger::Thumb, Finger::Index), from: 0.0, until: 1.0, rolls: false }];
    let r_full = measured(&human, &take, &props_hand, &g_full);
    assert_eq!(r_full.held_by_nothing.worst, 0.0);

    // 2. Hand parented for 1.0 s, grasp covers only [0, 0.5] -> 0.5 s held by nothing!
    let g_half = [Grasped { who: 0, side: LEFT, prop: 0, anchor, grip: Grip::Pinch(Finger::Thumb, Finger::Index), from: 0.0, until: 0.5, rolls: false }];
    let r_half = measured(&human, &take, &props_hand, &g_half);
    within_5pct(r_half.held_by_nothing.worst, 0.5, "hand without grasp 0.5s");
    assert!(r_half.faults(&HandlingLimits::default()).iter().any(|f| f.metric == "held_by_nothing"));

    // 3. World parented, lying still -> 0.0 s.
    let props_still = make_still_props(prop.clone(), Parent::World, Place::new(Vec3::Z, Quat::IDENTITY), frames, fps);
    let r_still = measure_handling(&Scene { people: &[], props: &props_still, grasps: &[], sheathed: &[], limits: &[] });
    assert_eq!(r_still.held_by_nothing.worst, 0.0);

    // 4. World parented, ballistic free-fall parabola -> 0.0 s!
    let v0 = Vec3::new(1.2, -0.5, 4.0);
    let p0 = Vec3::new(0.0, 0.0, 1.0);
    let ballistic: Vec<Place> = (0..frames)
        .map(|f| {
            let t = f as f32 / fps;
            Place::new(p0 + v0 * t + 0.5 * GRAVITY * t * t, Quat::IDENTITY)
        })
        .collect();
    let t_ball = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: ballistic }], vec![], vec![]).unwrap();
    let r_ball = measure_handling(&Scene { people: &[], props: &Props::new(vec![(prop.clone(), t_ball)]).unwrap(), grasps: &[], sheathed: &[], limits: &[] });
    assert_eq!(r_ball.held_by_nothing.worst, 0.0, "ballistic flight must not trigger held_by_nothing");

    // 5. World parented, floating horizontally at 0.5 m/s for 0.6 s (frames 0..=18), then resting (frames 19..=30).
    let float_places: Vec<Place> = (0..frames)
        .map(|f| {
            let t = (f.min(18)) as f32 / fps;
            Place::new(Vec3::new(0.5 * t, 0.0, 1.0), Quat::IDENTITY)
        })
        .collect();
    let t_float = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: float_places }], vec![], vec![]).unwrap();
    let r_float = measure_handling(&Scene { people: &[], props: &Props::new(vec![(prop, t_float)]).unwrap(), grasps: &[], sheathed: &[], limits: &[] });
    within_5pct(r_float.held_by_nothing.worst, 0.6, "floating in world 0.6s");
}

#[test]
fn inter_frame_fault_is_caught_even_when_every_integer_frame_is_exact() {
    let fps = 30.0f32;
    let frames = 6usize;
    let human = mannequin::human();
    let rest = human.skeleton.rest();

    // Rotate the shoulder by 26 degrees between frame 2 and frame 3 so the hand moves on a circular arc,
    // while the prop is parented to World and placed EXACTLY on the index pad at every integer frame.
    // Between frame 2 and frame 3, linear chord interpolation deviates from the circular arc by the sagitta (~6+ mm)!
    let mut poses = Vec::with_capacity(frames);
    let mut world_places = Vec::with_capacity(frames);
    let hz = 0.005;
    let prop = make_box_prop(0.005, 0.005, hz);
    let anchor = prop.anchor("grip").unwrap();

    for f in 0..frames {
        let mut pose = rest.clone();
        let angle_deg = if f < 3 { 0.0f32 } else { 36.0f32 };
        let upper = human.arm[LEFT].root;
        let posed0 = human.place(&pose);
        let swing = Quat::from_rotation_x(angle_deg.to_radians());
        human.stand(&mut pose, &posed0, upper, swing * posed0.bone(upper).turn);
        let posed = human.place(&pose);
        let pad = grasp::pad(&human, &posed, LEFT, Finger::Index);
        world_places.push(place_box_on_pad(&pad, hz));
        poses.push(pose);
    }

    // Verify every single integer frame has ~0 gap!
    for f in 0..frames {
        let take_one = static_take(&human, poses[f].clone(), 1, fps);
        let props_one = make_still_props(prop.clone(), Parent::World, world_places[f], 1, fps);
        let grasps = [Grasped { who: 0, side: LEFT, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.0, rolls: false }];
        let r = measured(&human, &take_one, &props_one, &grasps);
        assert!(r.pad_off.worst < 0.05 && r.pad_in.worst < 0.05, "frame {f} should be exact: {r}");
    }

    // Now measure the full multi-frame scene: sub-frame sampling catches the mid-frame chord deviation!
    let take = Take::new(human.skeleton.clone(), fps, poses);
    let track = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places: world_places }], vec![], vec![]).unwrap();
    let props = Props::new(vec![(prop, track)]).unwrap();
    let grasps = [Grasped { who: 0, side: LEFT, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: (frames - 1) as f32 / fps, rolls: false }];
    let report = measured(&human, &take, &props, &grasps);
    let gap = report.pad_off.worst.max(report.pad_in.worst);
    assert!(gap > 4.0, "expected inter-frame chord fault > 4 mm, got {gap} mm (report: {report})");
    // Worst time must lie strictly between frame 2 (2/30 = 0.0667 s) and frame 3 (3/30 = 0.10 s).
    let worst_at = if report.pad_off.worst >= report.pad_in.worst { report.pad_off.at } else { report.pad_in.at };
    assert!(worst_at > 2.0 / fps + 1e-4 && worst_at < 3.0 / fps - 1e-4, "expected mid-frame timestamp, got {worst_at}");
}

#[test]
fn handling_limits_and_report_serde_and_display_work() {
    let lim = HandlingLimits::default();
    let json = serde_json::to_string(&lim).unwrap();
    let back: HandlingLimits = serde_json::from_str(&json).unwrap();
    assert_eq!(lim, back);
    assert_eq!(lim.pad_gap, 2.0);
    assert_eq!(lim.slip, 1.0);
    assert_eq!(lim.through, 1.0);
    assert_eq!(lim.slot_off_mm, 0.5);
    assert_eq!(lim.slot_off_deg, 1.0);
    assert_eq!(lim.jump_mm, 0.5);
    assert_eq!(lim.jump_deg, 0.5);
    assert_eq!(lim.wrist, 0.0);
    assert_eq!(lim.ankle, 0.0);
    assert_eq!(lim.held_by_nothing, 0.0);

    let report = measure_handling(&Scene { people: &[], props: &Props::default(), grasps: &[], sheathed: &[], limits: &[] });
    let rep_json = serde_json::to_string(&report).unwrap();
    assert!(rep_json.contains("pad_off") && rep_json.contains("held_by_nothing"));
    let text = format!("{report}");
    assert!(text.contains("pad gap:") && text.contains("held by nothing:"));
}

#[test]
fn two_people_with_a_thing_each_are_measured_by_their_own_hands() {
    let fps = 30.0f32;
    let frames = 300usize;
    let h0 = mannequin::human();
    let h1 = mannequin::human();

    let mut poses0 = Vec::with_capacity(frames);
    let mut poses1 = Vec::with_capacity(frames);
    for f in 0..frames {
        let t = f as f32 / fps;
        let mut p0 = h0.skeleton.rest();
        h0.shift(&mut p0, Vec3::new(0.05 * t.sin(), 0.0, 0.0));
        poses0.push(p0);

        let mut p1 = h1.skeleton.rest();
        h1.shift(&mut p1, Vec3::new(1.6, 0.05 * t.cos(), 0.0));
        poses1.push(p1);
    }
    let take0 = Take::new(h0.skeleton.clone(), fps, poses0);
    let take1 = Take::new(h1.skeleton.clone(), fps, poses1);

    let p0_rest = h0.place(&take0.poses[0]);
    let p1_rest = h1.place(&take1.poses[0]);

    let prop0 = make_box_prop(0.015, 0.015, 0.008);
    let prop1 = make_box_prop(0.015, 0.015, 0.008);
    let prop2 = make_box_prop(0.025, 0.025, 0.025);
    let a0 = prop0.anchor("grip").unwrap();
    let a1 = prop1.anchor("grip").unwrap();

    let pad0 = grasp::pad(&h0, &p0_rest, RIGHT, Finger::Index);
    let local0 = place_box_on_pad(&pad0, 0.008).against(p0_rest.bone(h0.arm[RIGHT].end));
    let pad1 = grasp::pad(&h1, &p1_rest, LEFT, Finger::Index);
    let local1 = place_box_on_pad(&pad1, 0.008).against(p1_rest.bone(h1.arm[LEFT].end));

    let t0 = PropTrack::new(fps, vec![Span { parent: Parent::Hand(0, RIGHT), first: 0, places: vec![local0; frames] }], vec![], vec![]).unwrap();
    let t1 = PropTrack::new(fps, vec![Span { parent: Parent::Hand(1, LEFT), first: 0, places: vec![local1; frames] }], vec![], vec![]).unwrap();
    let t2 = PropTrack::new(
        fps,
        vec![Span { parent: Parent::World, first: 0, places: vec![Place::new(Vec3::new(0.6, -0.4, 0.8), Quat::IDENTITY); frames] }],
        vec![],
        vec![],
    )
    .unwrap();
    let props = Props::new(vec![(prop0, t0), (prop1, t1), (prop2, t2)]).unwrap();

    let dur = (frames - 1) as f32 / fps;
    let grasps = [
        Grasped { who: 0, side: RIGHT, prop: 0, anchor: a0, grip: Grip::Tip(Finger::Index), from: 0.0, until: dur, rolls: false },
        Grasped { who: 1, side: LEFT, prop: 1, anchor: a1, grip: Grip::Tip(Finger::Index), from: 0.0, until: dur, rolls: false },
    ];
    let scene = Scene {
        people: &[(&h0, &take0, Marks::default()), (&h1, &take1, Marks::default())],
        props: &props,
        grasps: &grasps,
        sheathed: &[],
        limits: &[Limits::default(), Limits::default()],
    };

    let report = measure_handling(&scene);
    let faults = report.faults(&HandlingLimits::default());
    assert!(faults.iter().all(|it| it.what.contains("only pushes")), "unexpected faults: {faults:?}");
}

#[test]
fn moving_prop_joint_solid_and_anchor_are_tracked_accurately() {
    let chest_json = r#"{
        "weight": 1.0,
        "solids": [
            {"hull": {"box": [0.05, 0.05, 0.04]}},
            {"hull": {"box": [0.05, 0.05, 0.005]}, "at": [0, 0, 0.045], "part": "lid"}
        ],
        "anchors": {
            "lid_top": {"at": [0, 0, 0.05], "along": [1, 0, 0], "out": [0, 0, 1], "wide": 0.01, "long": 0.08, "part": "lid"}
        },
        "joints": {
            "lid": {"way": "turns", "at": [0, 0.05, 0.04], "axis": [1, 0, 0], "range": [0, 1.5], "heavy": 0.001}
        }
    }"#;
    let chest = Arc::new(Prop::read(chest_json).unwrap());
    let lid_anchor = chest.anchor("lid_top").unwrap();

    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let frames = 10usize;
    let fps = 30.0f32;
    let take = static_take(&human, rest, frames, fps);

    // Compute prop world place at each frame so the opening lid's top surface stays flush on the right index pad.
    let pad = grasp::pad(&human, &posed, RIGHT, Finger::Index);
    let mut places = Vec::with_capacity(frames);
    let mut joint_rows = Vec::with_capacity(frames);
    for f in 0..frames {
        let angle = 0.8 * (f as f32 / (frames - 1) as f32);
        let probe = PropPose { place: Place::HERE, joints: vec![angle], pieces: vec![] };
        let site_local = probe.site(&chest, lid_anchor).place;
        // Align site_local.out (+Z) to -pad.out and site_local.at to pad.at.
        let target_site = place_box_on_pad(&pad, 0.0);
        let prop_world = target_site.against(&Place::HERE);
        // Solve: site_local.within(&prop_world) == target_site => prop_world = target_site * inv(site_local).
        let inv_turn = site_local.turn.conjugate();
        let turn = (prop_world.turn * inv_turn).normalize();
        let at = prop_world.at - turn * site_local.at;
        places.push(Place::new(at, turn));
        joint_rows.push(vec![angle]);
    }
    let track = PropTrack::new(fps, vec![Span { parent: Parent::World, first: 0, places }], joint_rows, vec![]).unwrap();
    let props = Props::new(vec![(chest, track)]).unwrap();
    let grasps = [Grasped {
        who: 0,
        side: RIGHT,
        prop: 0,
        anchor: lid_anchor,
        grip: Grip::Tip(Finger::Index),
        from: 0.0,
        until: (frames - 1) as f32 / fps,
        rolls: false,
    }];
    let report = measured(&human, &take, &props, &grasps);
    assert!(report.pad_off.worst < 0.25 && report.pad_in.worst < 0.25, "moving lid should track pad closely: {report}");
    assert!(report.pad_slip.worst < 0.5, "moving lid should not slip on its own part frame: {report}");
}

#[test]
fn limp_prop_pieces_are_used_for_room_and_through() {
    let limp_json = r#"{
        "weight": 0.2,
        "solids": [{"hull": {"box": [0.05, 0.05, 0.05]}}],
        "pieces": [
            {"name": "a", "at": [0, 0, 0], "hull": {"ball": 0.02}, "middle": [0, 0, 0], "share": 0.5, "stiff": 1.0, "damp": 0.1, "bends": 1.0},
            {"name": "b", "on": "a", "at": [0, 0, -0.05], "hull": {"ball": 0.02}, "middle": [0, 0, 0], "share": 0.5, "stiff": 1.0, "damp": 0.1, "bends": 1.0}
        ]
    }"#;
    let limp = Arc::new(Prop::read(limp_json).unwrap());
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let hand = HandShape::of(&human, &posed, LEFT);
    let pad = grasp::pad(&human, &posed, LEFT, Finger::Index);

    // Place piece 0 far away, piece 1 overlapping the index pad by 4 mm.
    let piece0 = Place::new(Vec3::new(0.0, -2.0, 1.0), Quat::IDENTITY);
    let piece1 = Place::new(pad.at + pad.out * (0.02 - 0.004), Quat::IDENTITY);
    let pose = PropPose { place: Place::HERE, joints: vec![], pieces: vec![piece0, piece1] };
    let r = clear::room(&hand, &limp, &pose, Fingers::default());
    within_5pct(-r * 1000.0, 4.0, "limp piece room overlap 4mm");

    let take = static_take(&human, rest, 4, 30.0);
    let track =
        PropTrack::new(30.0, vec![Span { parent: Parent::World, first: 0, places: vec![Place::HERE; 4] }], vec![], vec![vec![piece0, piece1]; 4]).unwrap();
    let props = Props::new(vec![(limp, track)]).unwrap();
    let report = measured(&human, &take, &props, &[]);
    within_5pct(report.through.worst, 4.0, "limp piece through 4mm");
}

/// Three flat pieces in a row along X, each with its middle beside the zero of the whole thing.
fn limp_strip() -> Arc<Prop> {
    let piece = |name: &str, on: &str, x: f32| {
        format!(
            r#"{{"name": "{name}", {on} "at": [{}, 0, 0], "hull": {{"box": [0.03, 0.02, 0.005]}}, "middle": [{x}, 0, 0], "share": 0.333334, "stiff": 0.01, "damp": 0.001, "bends": 1.5}}"#,
            x - 0.03
        )
    };
    let pieces = [piece("a", "", 0.03), piece("b", r#""on": "a","#, 0.09), piece("c", r#""on": "b","#, 0.15)].join(", ");
    let anchors = r#"{"end": {"at": [0.01, 0, 0.005], "along": [0, 1, 0], "out": [0, 0, 1], "wide": 0.01, "long": 0.02}}"#;
    Arc::new(
        Prop::read(&format!(
            r#"{{"weight": 0.1, "solids": [{{"hull": {{"box": [0.09, 0.02, 0.005]}}, "at": [0.09, 0, 0]}}], "anchors": {anchors}, "pieces": [{pieces}]}}"#
        ))
        .unwrap(),
    )
}

#[test]
fn the_pieces_of_a_limp_thing_lie_beside_each_other_on_the_ground_and_not_in_it() {
    let strip = limp_strip();
    let run = |high: f32, tilt: f32| {
        let place = Place::new(Vec3::new(0.3, -0.2, high), Quat::IDENTITY);
        // The last piece hangs down from its hinge at 0.12.
        let hinge = Vec3::X * 0.12;
        let turn = Quat::from_rotation_y(tilt);
        let last = Place::new(hinge - turn * hinge, turn);
        let track = PropTrack::new(
            60.0,
            vec![Span { parent: Parent::World, first: 0, places: vec![place; 31] }],
            vec![],
            vec![vec![Place::HERE, Place::HERE, last]; 31],
        )
        .unwrap();
        let props = Props::new(vec![(strip.clone(), track)]).unwrap();
        let scene = Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] };
        measure_in(&scene, Some(&World { ground: 0.0, under: None, gives: None, contacts: &[] })).0
    };
    let lies = run(0.005, 0.0);
    assert!(lies.through.worst < 0.01 && lies.held_by_nothing.worst == 0.0, "{lies}");
    within_5pct(run(0.002, 0.0).through.worst, 3.0, "all of it 3 mm in the ground");
    // The end of the last piece goes down by its own 6 cm, and not by how far it is from the zero of the whole thing.
    let down = 0.06 * 0.1f32.sin() + 0.005 * 0.1f32.cos() - 0.005;
    within_5pct(run(0.005, 0.1).through.worst, down * 1000.0, "the end of the last piece in the ground");
    within_5pct(run(0.05, 0.0).held_by_nothing.worst, 0.5, "it hangs in the air");
}

#[test]
fn a_limp_thing_in_a_hand_is_as_long_as_all_its_pieces() {
    let strip = limp_strip();
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let take = static_take(&human, rest, 4, 30.0);
    for side in [LEFT, RIGHT] {
        let hand = *posed.bone(human.arm[side].end);
        let pad = grasp::pad(&human, &posed, side, Finger::Index);
        let still = |place: Place, prop: &Arc<Prop>, parent: Parent| {
            let span = Span { parent, first: 0, places: vec![place; 4] };
            let pieces = if prop.is_limp() { vec![vec![Place::HERE; 3]; 4] } else { vec![] };
            (prop.clone(), PropTrack::new(30.0, vec![span], vec![], pieces).unwrap())
        };
        // Its first end lies on a pad and the rest goes away from the hand.
        let out = -pad.out;
        let hand_ahead = grasp::tips(&human, &posed, side)[1] - posed.bone(human.arm[side].end).at;
        let along = (hand_ahead - out * hand_ahead.dot(out)).normalize();
        let turn = Quat::from_mat3(&glam::Mat3::from_cols(along, out.cross(along), out));
        let place = Place::new(pad.at - out * 0.005 - along * 0.01, turn);
        let run = |other: Vec3| {
            let block = make_box_prop(0.01, 0.01, 0.01);
            let props = Props::new(vec![
                still(place.against(&hand), &strip, Parent::Hand(0, side)),
                still(Place::new(place.point(other), turn), &block, Parent::World),
            ])
            .unwrap();
            let anchor = strip.anchor("end").unwrap();
            let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.1, rolls: false }];
            measured(&human, &take, &props, &grasps)
        };
        let free = run(Vec3::X * 0.5);
        assert!(free.pad_off.worst < 0.05 && free.pad_in.worst < 0.05, "side {side}: the pad misses its first piece: {free}");
        // A block at its far end is met there, 2 mm deep, and one just beyond it is not.
        within_5pct(run(Vec3::X * 0.188).through.worst, 2.0, "a block at the far end");
        assert!(run(Vec3::X * 0.191).through.worst < free.through.worst + 0.01, "side {side}");
    }
}

/// A pose that stands still, with one thing that hangs on `parent` in it.
fn still_with(human: &Human, pose: &Pose, prop: Arc<Prop>, parent: Parent, local: Place, grasps: &[Grasped]) -> HandlingReport {
    let take = static_take(human, pose.clone(), 4, 30.0);
    let props = make_still_props(prop, parent, local, 4, 30.0);
    measure_handling(&Scene { people: &[(human, &take, Marks::default())], props: &props, grasps, sheathed: &[], limits: &[Limits::default()] })
}

fn alone(human: &Human, pose: &Pose) -> HandlingReport {
    let take = static_take(human, pose.clone(), 4, 30.0);
    measure_handling(&Scene { people: &[(human, &take, Marks::default())], props: &Props::default(), grasps: &[], sheathed: &[], limits: &[Limits::default()] })
}

fn ball(radius: f32) -> Arc<Prop> {
    Arc::new(Prop::read(&format!(r#"{{"weight": 0.05, "solids": [{{"hull": {{"ball": {radius}}}}}]}}"#)).unwrap())
}

/// Metres from a point to the line between two others.
fn to_segment(at: Vec3, from: Vec3, to: Vec3) -> f32 {
    let along = to - from;
    let share = if along.length_squared() > 0.0 { ((at - from).dot(along) / along.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    at.distance(from + along * share)
}

/// Turns one bone, and everything that hangs on it, around an axis on the axes of the world.
fn bend(human: &Human, pose: &mut Pose, bone: u16, axis: Vec3, degrees: f32) {
    let posed = human.place(pose);
    human.stand(pose, &posed, bone, Quat::from_axis_angle(axis.normalize(), degrees.to_radians()) * posed.bone(bone).turn);
}

#[test]
fn a_held_thing_in_any_part_of_her_own_body_is_found_by_how_deep_it_is() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let posed = human.place(&rest);
        let body = BodyShape::of(&human, &posed, Marks::default());
        let mut parts = std::collections::BTreeSet::new();
        for side in [LEFT, RIGHT] {
            let hand = *posed.bone(human.arm[side].end);
            for (part, pill) in body.pills() {
                if part.name() == "head" {
                    continue;
                }
                let middle = (pill.from + pill.to) * 0.5;
                let along = (pill.to - pill.from).normalize_or(Vec3::Z);
                for turn in 0..4 {
                    let out = Quat::from_axis_angle(along, turn as f32 * 1.57) * along.any_orthonormal_vector();
                    for deep in [0.005, 0.012] {
                        let at = middle + out * (pill.radius + 0.01 - deep);
                        // Pills of one part lie in each other, so the deepest one counts.
                        let depth = |it: &Pill| it.radius + 0.01 - to_segment(at, it.from, it.to);
                        let expected = body.pills().iter().map(|it| depth(&it.1)).fold(0.0, f32::max);
                        let report = still_with(&human, &rest, ball(0.01), Parent::Hand(0, side), Place::new(at, Quat::IDENTITY).against(&hand), &[]);
                        assert!((report.body.worst - expected * 1000.0).abs() < 0.1, "{}: {} is not {expected}", part.name(), report.body.worst);
                        assert!(report.faults(&HandlingLimits::default()).iter().any(|it| it.metric == "body"));
                        parts.insert(report.body.what.clone());
                    }
                }
            }
        }
        for part in ["trunk", "neck", "left thigh", "right shin", "left upper arm", "right forearm", "left foot"] {
            assert!(parts.contains(&format!("prop 0 into person 0 {part}")), "{part} is not in {parts:?}");
        }
        assert_eq!(alone(&human, &rest).body.worst, 0.0, "nobody goes through herself at rest");
    }
}

#[test]
fn a_hand_that_goes_into_her_own_trunk_is_found_and_one_that_touches_it_is_not() {
    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            let x = if side == LEFT { 1.0 } else { -1.0 };
            let at_depth = |y: f32| {
                let mut pose = human.skeleton.rest();
                let mut posed = human.place(&pose);
                let arm = human.arm[side];
                // Fingers across, and the palm at her.
                let turn = grasp::turned(&human, side, Vec3::X * -x, Vec3::Y) * human.still.bone(arm.end).turn;
                arm.reach(&human.skeleton, &mut pose, &mut posed, Vec3::new(0.12 * x, y, 1.18), turn);
                alone(&human, &pose)
            };
            let (mut out, mut inside) = (-0.40f32, -0.02f32);
            assert!(at_depth(out).body.worst == 0.0 && at_depth(inside).body.worst > 20.0);
            for _ in 0..24 {
                let middle = (out + inside) * 0.5;
                if at_depth(middle).body.worst > 0.0 { inside = middle } else { out = middle }
            }
            let deeper = at_depth(out + 0.006);
            assert!(deeper.body.what.contains("into person 0 trunk"), "{}", deeper.body.what);
            // Not everything she meets there stands square to the way of her hand.
            assert!((4.5..=6.1).contains(&deeper.body.worst), "side {side}: 6 mm further is {} mm", deeper.body.worst);
        }
    }
}

#[test]
fn a_hand_and_a_forearm_in_somebody_else_are_found_by_how_deep_they_are() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let mut found = std::collections::BTreeSet::new();
    // The other one stands beside her in many ways, and somebody counts by hand how deep each hand and forearm is in the other body.
    for step in 0..24 {
        let mut pose = rest.clone();
        human.shift(&mut pose, Vec3::new(0.30 + 0.025 * (step % 8) as f32, 0.05 * (step / 8) as f32 - 0.05, 0.06 * (step % 5) as f32));
        let bodies = [&rest, &pose].map(|it| BodyShape::of(&human, &human.place(it), Marks::default()));
        let arms = [&rest, &pose].map(|it| {
            let posed = human.place(it);
            let hands = [LEFT, RIGHT].map(|side| HandShape::of(&human, &posed, side));
            let mut all: Vec<Pill> = hands.iter().flat_map(|it| it.palm().iter().chain(Finger::ALL.into_iter().flat_map(|f| it.finger(f)))).copied().collect();
            all.extend(BodyShape::of(&human, &posed, Marks::default()).pills().iter().filter(|it| it.0.name().ends_with("forearm")).map(|it| it.1));
            all
        });
        let mut deep = 0.0f32;
        for (mine, other) in [(0, 1), (1, 0)] {
            for a in &arms[mine] {
                for (_, b) in bodies[other].pills() {
                    for share in 0..=200 {
                        deep = deep.max(a.radius + b.radius - to_segment(a.from.lerp(a.to, share as f32 / 200.0), b.from, b.to));
                    }
                }
            }
        }
        let (one, two) = (static_take(&human, rest.clone(), 2, 30.0), static_take(&human, pose, 2, 30.0));
        let people = [(&human, &one, Marks::default()), (&human, &two, Marks::default())];
        let limits = [Limits::default(), Limits::default()];
        let report = measure_handling(&Scene { people: &people, props: &Props::default(), grasps: &[], sheathed: &[], limits: &limits });
        assert!((report.body.worst - deep * 1000.0).abs() < 0.3, "{step}: {} is not {}", report.body.worst, deep * 1000.0);
        found.insert(report.body.what.split(" into ").next().unwrap().split(' ').next_back().unwrap().to_owned());
    }
    assert!(found.contains("hand") && found.contains("forearm"), "{found:?}");
}

#[test]
fn lips_may_have_twelve_millimetres_of_a_rod_and_a_cheek_nothing() {
    let rod = Arc::new(Prop::read(r#"{"weight": 0.001, "solids": [{"hull": {"round": [0.004, 0.042]}}]}"#).unwrap());
    // Its end that far behind the lips, that far aside, and turned that much from straight ahead to the side.
    let at_mouth = |human: &Human, deep: f32, aside: f32, degrees: f32| {
        let turn = Quat::from_rotation_z(degrees.to_radians()) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let end = Vec3::new(aside, deep, 0.0);
        let local = Place::new(end + Quat::from_rotation_z(degrees.to_radians()) * Vec3::NEG_Y * 0.042, turn);
        still_with(human, &human.skeleton.rest(), rod.clone(), Parent::Mark(0, Mark::Mouth), local, &[]).body.worst
    };
    for human in both_humans() {
        for deep in [-0.01, 0.0, 0.006, 0.012] {
            assert!(at_mouth(&human, deep, 0.0, 0.0) < 0.05, "{deep}: {}", at_mouth(&human, deep, 0.0, 0.0));
            assert!(at_mouth(&human, deep, 0.0, 30.0) < 2.1, "{deep}: {}", at_mouth(&human, deep, 0.0, 30.0));
        }
        within_5pct(at_mouth(&human, 0.017, 0.0, 0.0), 5.0, "5 mm too deep between her lips");
        within_5pct(at_mouth(&human, 0.032, 0.0, 0.0), 20.0, "20 mm too deep between her lips");
        assert!(at_mouth(&human, 0.03, 0.036, 0.0) > 5.0, "beside her mouth it goes through a cheek");
        assert!(at_mouth(&human, 0.010, 0.0, 100.0) > 5.0, "one that lies across goes through a cheek as well");
    }
}

#[test]
fn a_thing_somebody_wears_or_stands_on_is_no_fault_and_one_that_her_foot_goes_through_is() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let run = |parent: Parent, at: Vec3| still_with(&human, &rest, ball(0.05), parent, Place::new(at, Quat::IDENTITY), &[]).body.worst;
    assert_eq!(run(Parent::Mark(0, Mark::Head), Vec3::new(0.0, 0.0, 0.15)), 0.0);
    assert!(run(Parent::World, human.still.bone(human.ball[LEFT]).at) > 20.0, "a foot goes through something that lies there");
    let board = |high: f32| {
        let at = Place::new(Vec3::Z * (high - 0.01), Quat::IDENTITY);
        still_with(&human, &rest, make_box_prop(0.4, 0.4, 0.01), Parent::World, at, &[]).body.worst
    };
    assert!(board(0.0) < 0.5, "she stands on it: {}", board(0.0));
    assert!((6.0..9.5).contains(&board(0.008)), "she stands 8 mm in it: {}", board(0.008));
    assert!(run(Parent::World, Vec3::new(0.0, 0.0, 1.1)) > 50.0, "a leaf that swings through her is one");
}

#[test]
fn fingers_that_cross_say_how_deep_they_are_in_each_other() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        assert_eq!(alone(&human, &rest).fingers.worst, 0.0);
        for side in [LEFT, RIGHT] {
            let [_, thumb, palm] = grasp::ways(&human, side);
            let bones = &human.fingers[side][Finger::Index.index()];
            let first = bones[bones.len() - 3];
            // The index finger leans over to the middle one.
            let leans = |degrees: f32| {
                let mut pose = rest.clone();
                let toward = palm;
                let sign = if Quat::from_axis_angle(toward, 0.1).mul_vec3(grasp::ways(&human, side)[0]).dot(thumb) < 0.0 { 1.0 } else { -1.0 };
                bend(&human, &mut pose, first, human.turned(&human.place(&rest), human.arm[side].end) * toward, sign * degrees);
                pose
            };
            let brute = |pose: &Pose| {
                let hand = HandShape::of(&human, &human.place(pose), side);
                let mut deep = 0.0f32;
                for a in hand.finger(Finger::Index) {
                    for b in hand.finger(Finger::Middle) {
                        for step in 0..=400 {
                            deep = deep.max(a.radius + b.radius - to_segment(a.from.lerp(a.to, step as f32 / 400.0), b.from, b.to));
                        }
                    }
                }
                deep * 1000.0
            };
            for degrees in [10.0, 14.0, 18.0] {
                let pose = leans(degrees);
                let report = alone(&human, &pose);
                assert!(brute(&pose) > 1.0, "side {side}: they do not touch at {degrees}");
                within_5pct(report.fingers.worst, brute(&pose), "index into middle");
                assert!(report.fingers.what.ends_with("index into middle"), "{}", report.fingers.what);
                assert!(report.faults(&HandlingLimits::default()).iter().any(|it| it.metric == "fingers"));
            }
            // The last two bones of a finger may not go through the palm either.
            let mut fist = rest.clone();
            for (bone, degrees) in bones[bones.len() - 3..].iter().zip([90.0, 115.0, 60.0]) {
                let axis = human.turned(&human.place(&fist), human.arm[side].end) * grasp::ways(&human, side)[0].cross(palm);
                bend(&human, &mut fist, *bone, axis, degrees);
            }
            let into_palm = alone(&human, &fist).fingers;
            assert!(into_palm.worst > 1.0 && into_palm.what.contains("index into palm"), "side {side}: {into_palm:?}");
        }
    }
}

#[test]
fn a_joint_that_goes_ten_degrees_too_far_is_ten_degrees_too_far() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let still = human.place(&rest);
        assert!(alone(&human, &rest).joints.worst < 0.01);
        for side in [LEFT, RIGHT] {
            let [along, thumb, palm] = grasp::ways(&human, side);
            let flex = along.cross(palm);
            for finger in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little] {
                let bones = &human.fingers[side][finger.index()];
                let bones = &bones[bones.len() - 3..];
                for (joint, name, fine, bad) in [
                    (0, "knuckle", [-29.0, 89.0], [-40.0, 100.0]),
                    (1, "middle joint", [0.5, 114.0], [-10.0, 125.0]),
                    (2, "last joint", [-4.0, 84.0], [-15.0, 95.0]),
                ] {
                    for (degrees, expected) in fine.map(|it| (it, 0.0)).into_iter().chain(bad.map(|it| (it, 10.0))) {
                        let mut pose = rest.clone();
                        bend(&human, &mut pose, bones[joint], flex, degrees);
                        let found = alone(&human, &pose).joints;
                        assert!((found.worst - expected).abs() < 0.2, "side {side} {finger:?} {name} at {degrees}: {found:?}");
                        assert!(expected == 0.0 || found.what.ends_with(name), "{found:?}");
                    }
                }
                let mut pose = rest.clone();
                bend(&human, &mut pose, bones[0], along.cross(thumb), 35.0);
                let found = alone(&human, &pose).joints;
                assert!((found.worst - 10.0).abs() < 0.2 && found.what.ends_with("aside"), "side {side} {finger:?}: {found:?}");
            }
            // The last bone of a thumb goes towards its own pad.
            let bones = &human.fingers[side][0];
            let way = (still.bone(bones[2]).at - still.bone(bones[1]).at).normalize();
            for (degrees, expected) in [(80.0, 0.0), (95.0, 10.0), (-25.0, 10.0)] {
                let mut pose = rest.clone();
                bend(&human, &mut pose, bones[2], way.cross(grasp::pad(&human, &still, side, Finger::Thumb).out), degrees);
                let found = alone(&human, &pose).joints;
                assert!((found.worst - expected).abs() < 0.3, "side {side} thumb at {degrees}: {found:?}");
            }
        }
    }
}

#[test]
fn an_elbow_and_a_knee_that_bend_the_wrong_way_are_found() {
    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            for (limb, name, most) in [(human.arm[side], "elbow", 8.0), (human.leg[side], "knee", 5.0)] {
                let [a, b, c] = limb.joints(&human.still);
                let axis = (b - a).cross(c - b).normalize();
                let bent = (b - a).angle_between(c - b).to_degrees();
                for (to, expected) in [(100.0, 0.0), (-most + 1.0, 0.0), (-most - 12.0, 12.0)] {
                    let mut pose = human.skeleton.rest();
                    bend(&human, &mut pose, limb.middle, axis, to - bent);
                    let found = alone(&human, &pose).joints;
                    assert!((found.worst - expected).abs() < 0.2, "side {side} {name} at {to}: {found:?}");
                    assert!(expected == 0.0 || found.what.ends_with(name), "{found:?}");
                }
            }
        }
    }
}

/// One thing by itself in the world, whose places are given frame by frame at 60 a second.
fn by_itself(prop: &Arc<Prop>, places: Vec<Place>, others: Vec<(Arc<Prop>, Place)>, contacts: &[Contact]) -> HandlingReport {
    let frames = places.len();
    let track = |places: Vec<Place>| PropTrack::new(60.0, vec![Span { parent: Parent::World, first: 0, places }], vec![], vec![]).unwrap();
    let mut all = vec![(prop.clone(), track(places))];
    all.extend(others.into_iter().map(|(prop, place)| (prop, track(vec![place; frames]))));
    let props = Props::new(all).unwrap();
    let scene = Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] };
    measure_in(&scene, Some(&World { ground: 0.0, under: None, gives: None, contacts })).0
}

#[test]
fn what_nobody_holds_has_to_lie_slide_on_something_or_fall() {
    let cube = make_box_prop(0.02, 0.02, 0.02);
    let at = |x: f32, z: f32| Place::new(Vec3::new(x, 0.0, z), Quat::IDENTITY);
    let still = |z: f32| vec![at(0.0, z); 61];
    let slides = |z: f32| (0..61).map(|k| at(k as f32 * 0.005, z)).collect::<Vec<_>>();
    let seconds = |places: Vec<Place>| by_itself(&cube, places, vec![], &[]).held_by_nothing.worst;

    assert_eq!(seconds(still(0.02)), 0.0, "it lies");
    assert_eq!(seconds(slides(0.02)), 0.0, "it slides over the ground");
    within_5pct(seconds(still(0.05)), 1.0, "it hangs for a second");
    within_5pct(seconds(slides(0.05)), 1.0, "it slides over nothing for a second");
    // It stops in the air for the second half of its way.
    let half = |k: usize| at(0.0, 0.02 + if k <= 30 { 0.0 } else { 0.1 });
    assert!((0.45..0.56).contains(&seconds((0..61).map(half).collect())));
    // Without a world nobody can say what it lies on.
    let props = make_still_props(cube.clone(), Parent::World, at(0.0, 0.05), 61, 60.0);
    assert_eq!(measure_handling(&Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] }).held_by_nothing.worst, 0.0);

    // On another thing, beside one, and in the ground.
    let on = |x: f32| by_itself(&cube, vec![at(x, 0.06); 61], vec![(cube.clone(), at(0.0, 0.02))], &[]).held_by_nothing.worst;
    assert_eq!(on(0.01), 0.0);
    within_5pct(on(0.05), 1.0, "beside the other one");
    let sunk = by_itself(&cube, still(0.015), vec![], &[]);
    within_5pct(sunk.through.worst, 5.0, "5 mm in the ground");
    assert_eq!(sunk.held_by_nothing.worst, 0.0);
}

#[test]
fn a_fall_that_ends_with_a_blow_is_fine_and_one_that_slows_down_by_itself_is_not() {
    // Its weight is not in its middle, so it turns around another point than its own zero.
    let club = Arc::new(Prop::read(r#"{"weight": 0.2, "middle": [0.03, 0, 0], "solids": [{"hull": {"box": [0.05, 0.02, 0.02]}}]}"#).unwrap());
    let (from, land) = (0.6f32, 0.32f32);
    let falls = |pull: f32| {
        (0..61)
            .map(|k| {
                let t = (k as f32 / 60.0).min(land);
                let turn = Quat::from_rotation_y(std::f32::consts::TAU * t / land);
                Place::new(Vec3::new(0.0, 0.0, from - 0.5 * pull * t * t) - turn * Vec3::X * 0.03, turn)
            })
            .collect::<Vec<_>>()
    };
    let floor = |pull: f32| from - 0.5 * pull * land * land - 0.02;
    let run = |pull: f32| {
        let ground = floor(pull);
        let places: Vec<Place> = falls(pull).into_iter().map(|it| Place::new(it.at - Vec3::Z * ground, it.turn)).collect();
        let blow = Contact {
            from: land,
            seconds: 0.0,
            at: Vec3::ZERO,
            normal: Vec3::Z,
            impulse: Vec3::NEG_Z,
            print: Print { half: glam::Vec2::splat(0.01), yaw: 0.0, oval: false },
            slip: Vec3::ZERO,
            comes: None,
            source: 0,
        };
        by_itself(&club, places, vec![], &[blow]).held_by_nothing.worst
    };
    assert_eq!(run(-GRAVITY.z), 0.0, "it turns while it falls, and lies then");
    assert!(run(0.6 * -GRAVITY.z) > 0.25, "it floats down: {}", run(0.6 * -GRAVITY.z));
}

#[test]
fn the_top_of_a_bounce_is_no_thing_that_hangs() {
    let cube = make_box_prop(0.02, 0.02, 0.02);
    // It falls 20 cm, comes up 5 cm, and falls again.
    let (down, up) = ((0.4f32 / 9.81).sqrt(), (0.1f32 / 9.81).sqrt());
    let high = |t: f32| {
        if t < down {
            0.2 - 4.905 * t * t
        } else if t < down + 2.0 * up {
            0.05 - 4.905 * (t - down - up).powi(2)
        } else {
            0.0
        }
    };
    let blow = |second: f32| Contact {
        from: second,
        seconds: 0.01,
        at: Vec3::ZERO,
        normal: Vec3::Z,
        impulse: Vec3::NEG_Z * 0.3,
        print: Print { half: glam::Vec2::splat(0.02), yaw: 0.0, oval: false },
        slip: Vec3::ZERO,
        comes: Some(1.0),
        source: 0,
    };
    let places = (0..61).map(|k| Place::new(Vec3::Z * (0.02 + high(k as f32 / 60.0)), Quat::IDENTITY)).collect();
    let report = by_itself(&cube, places, vec![], &[blow(down), blow(down + 2.0 * up)]);
    assert_eq!(report.held_by_nothing.worst, 0.0, "{:?}", report.held_by_nothing);
}

#[test]
fn a_palm_says_how_far_it_is_from_what_it_holds() {
    for human in both_humans() {
        let rest = human.skeleton.rest();
        let posed = human.place(&rest);
        for side in [LEFT, RIGHT] {
            let hand = HandShape::of(&human, &posed, side);
            let (at, looks) = grasp::palm(&human, &posed, side);
            // How far down the palm goes, and a slab right under it.
            let low = hand.palm().iter().flat_map(|it| [it.from, it.to].map(|end| end.dot(looks) + it.radius)).fold(f32::MIN, f32::max);
            let slab = make_box_prop(0.2, 0.2, 0.01);
            let off = |room: f32| {
                let z = -looks;
                let x = z.any_orthonormal_vector();
                let turn = Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z));
                let place = Place::new(at + looks * (low + room + 0.01 - at.dot(looks)), turn);
                let grip = Grip::Palm(Fingers::default());
                let grasps = [Grasped { who: 0, side, prop: 0, anchor: slab.anchor("grip").unwrap(), grip, from: 0.0, until: 0.1, rolls: false }];
                still_with(&human, &rest, slab.clone(), Parent::Hand(0, side), place.against(posed.bone(human.arm[side].end)), &grasps)
            };
            assert!(off(0.0).palm_off.worst < 0.05 && off(-0.001).palm_off.worst == 0.0);
            within_5pct(off(0.007).palm_off.worst, 7.0, "7 mm of room under a palm");
            assert!(off(0.007).faults(&HandlingLimits::default()).iter().any(|it| it.metric == "palm_off"));
        }
    }
}

/// Metres from a plane to the lowest skin of a palm, less than nothing when it is in there.
fn over(hand: &HandShape, on: Vec3, out: Vec3) -> f32 {
    hand.palm().iter().flat_map(|it| [it.from, it.to].map(|end| (end - on).dot(out) - it.radius)).fold(f32::MAX, f32::min)
}

#[test]
fn a_palm_lies_on_what_it_holds_and_on_a_counter_and_in_neither() {
    let slab = make_box_prop(0.05, 0.05, 0.01);
    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            let x = if side == LEFT { 1.0 } else { -1.0 };
            // In a hold.
            let place = Place::new(Vec3::new(0.10 * x, -0.36, 1.15), Quat::from_rotation_y(-1.57 * x) * Quat::from_rotation_z(1.57));
            let site = PropPose { place, joints: vec![], pieces: vec![] }.site(&slab, slab.anchor("grip").unwrap());
            let (mut pose, mut posed) = (human.skeleton.rest(), human.place(&human.skeleton.rest()));
            let plan = HandPlan::new(Hold::new(Grip::Palm(Fingers::default()), site), vec![]).unwrap();
            let _ = hold(&human, &mut pose, &mut posed, side, &plan, &Ask::default());
            let room = over(&HandShape::of(&human, &posed, side), site.place.at, site.out());
            assert!(room.abs() < 0.0002, "side {side}: a held slab is {:.2} mm off", room * 1000.0);

            // On a counter.
            let (mut pose, mut posed) = (human.skeleton.rest(), human.place(&human.skeleton.rest()));
            let on = Vec3::new(0.22 * x, -0.36, 1.0);
            let goal = Goal { hand: Some([Vec3::NEG_Y, Vec3::NEG_Z]), ..Goal::new(Part::Hand(side), on) };
            let missed = meet(&human, &mut pose, &mut posed, &[goal]);
            let hand = HandShape::of(&human, &posed, side);
            let room = over(&hand, on, Vec3::Z);
            assert!(missed[0] < 0.002 && room.abs() < 0.003, "side {side}: missed {} and {:.2} mm over the counter", missed[0], room * 1000.0);
        }
    }
}

#[test]
fn a_hand_has_one_length_for_the_end_of_each_finger() {
    for human in both_humans() {
        let posed = human.place(&human.skeleton.rest());
        for side in [LEFT, RIGHT] {
            // The mannequin has the hand that the sizes are written for.
            assert!((grasp::size(&human, side) - 1.0).abs() < 0.02, "{}", grasp::size(&human, side));
            let hand = HandShape::of(&human, &posed, side);
            for (finger, tip) in Finger::ALL.into_iter().zip(grasp::tips(&human, &posed, side)) {
                let last = hand.finger(finger)[2];
                let end = last.to + (last.to - last.from).normalize() * last.radius;
                assert!(end.distance(tip) < 1e-5, "{finger:?} ends at two places");
                assert!((0.020..0.031).contains(&last.from.distance(tip)), "{finger:?}: {}", last.from.distance(tip));
            }
        }
    }
}

#[test]
fn two_pads_that_press_beside_each_other_are_apart_even_when_they_are_square_to_it() {
    for human in both_humans() {
        for side in [LEFT, RIGHT] {
            // Both fingers stay as they are and the hand of a second pose takes the thumb away sideways, square to how it presses.
            let rest = human.skeleton.rest();
            let pads = |posed: &Posed| [Finger::Thumb, Finger::Index].map(|it| grasp::pad(&human, posed, side, it));
            let bones = &human.fingers[side][0];
            let apart = |pose: &Pose| {
                let take = static_take(&human, pose.clone(), 4, 30.0);
                let thing = make_box_prop(0.005, 0.005, 0.005);
                let props = make_still_props(thing.clone(), Parent::Hand(0, side), Place::HERE, 4, 30.0);
                let grip = Grip::Pinch(Finger::Thumb, Finger::Index);
                let grasps = [Grasped { who: 0, side, prop: 0, anchor: thing.anchor("grip").unwrap(), grip, from: 0.0, until: 0.1, rolls: false }];
                let people = [(&human, &take, Marks::default())];
                measure_handling(&Scene { people: &people, props: &props, grasps: &grasps, sheathed: &[], limits: &[Limits::default()] }).apart.worst
            };
            let shifted = |goes: Vec3| {
                let mut pose = rest.clone();
                let parent = human.skeleton.parent(bones[0]).unwrap();
                let by = human.place(&pose).bone(parent).turn.conjugate() * goes;
                pose.bone(bones[0]).at += by;
                pose
            };
            // First right opposite each other along the way they press, and then 3 and 8 mm aside.
            let [one, other] = pads(&human.place(&rest));
            let press = (one.out - other.out).normalize();
            let opposite = other.at - one.at - press * (other.at - one.at).dot(press);
            let aside = press.any_orthonormal_vector();
            assert!(apart(&shifted(opposite)) < 0.05, "side {side}: {}", apart(&shifted(opposite)));
            for much in [0.003, 0.008] {
                within_5pct(apart(&shifted(opposite + aside * much)), much * 1000.0, "pads beside each other");
            }
            // One that is only further away is not beside.
            assert!(apart(&shifted(opposite - press * 0.02)) < 0.05);
        }
    }
}

/// Somebody who goes along X as `way` says, with her hands.
fn carried(human: &Human, fps: f32, seconds: f32, way: impl Fn(f32) -> f32) -> HandlingReport {
    let poses = (0..=(seconds * fps) as usize)
        .map(|k| {
            let mut pose = human.skeleton.rest();
            human.shift(&mut pose, Vec3::X * way(k as f32 / fps));
            pose
        })
        .collect();
    let take = Take::new(human.skeleton.clone(), fps, poses);
    let people = [(human, &take, Marks::default())];
    measure_handling(&Scene { people: &people, props: &Props::default(), grasps: &[], sheathed: &[], limits: &[Limits::default()] })
}

#[test]
fn a_natural_reach_has_one_peak_and_one_in_two_goes_has_two() {
    let human = mannequin::human();
    // As people reach: the smoothest way from one rest to the next.
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * t * (10.0 + t * (6.0 * t - 15.0))
    };
    let one = carried(&human, 120.0, 1.6, |t| 0.4 * smooth((t - 0.4) / 0.8));
    assert_eq!(one.reach_peaks.worst, 1.0);
    // Such a way has 60 times its length over the third power of its time at both ends. A few frames blur that a little.
    let exact = 60.0 * 0.4 / 0.8f32.powi(3);
    // It is the mean over a tenth of a second, so a little under the highest.
    assert!((0.70 * exact..1.02 * exact).contains(&one.reach_jerk.worst), "{} is not {exact}", one.reach_jerk.worst);

    let two = carried(&human, 60.0, 2.0, |t| 0.2 * smooth((t - 0.4) / 0.6) + 0.2 * smooth((t - 0.8) / 0.6));
    assert_eq!(two.reach_peaks.worst, 2.0);
    let rested = carried(&human, 60.0, 2.4, |t| 0.2 * smooth((t - 0.3) / 0.6) + 0.2 * smooth((t - 1.3) / 0.6));
    assert_eq!(rested.reach_peaks.worst, 1.0, "with a rest in between those are two ways");
    let snapped = carried(&human, 120.0, 1.6, |t| 0.4 * ((t - 0.4) / 0.8).clamp(0.0, 1.0));
    assert!(snapped.reach_jerk.worst > 4.0 * one.reach_jerk.worst, "{}", snapped.reach_jerk.worst);
    assert_eq!(carried(&human, 60.0, 1.0, |t| 0.02 * smooth(t)).reach_peaks.worst, 0.0, "a hand that hardly moves does not reach");
}

#[test]
fn every_moment_has_its_own_numbers() {
    let cube = make_box_prop(0.02, 0.02, 0.02);
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let pad = grasp::pad(&human, &posed, LEFT, Finger::Index);
    let hand = *posed.bone(human.arm[LEFT].end);
    // The thing slides off the pad, 1 mm in every 10 frames.
    let places = (0..31).map(|k| {
        let on = place_box_on_pad(&pad, 0.02);
        Place::new(on.at + pad.out * (k as f32 * 1e-4), on.turn).against(&hand)
    });
    let track = PropTrack::new(30.0, vec![Span { parent: Parent::Hand(0, LEFT), first: 0, places: places.collect() }], vec![], vec![]).unwrap();
    let props = Props::new(vec![(cube.clone(), track)]).unwrap();
    let take = static_take(&human, rest, 31, 30.0);
    let grasps =
        [Grasped { who: 0, side: LEFT, prop: 0, anchor: cube.anchor("grip").unwrap(), grip: Grip::Tip(Finger::Index), from: 0.0, until: 1.0, rolls: false }];
    let scene = Scene { people: &[(&human, &take, Marks::default())], props: &props, grasps: &grasps, sheathed: &[], limits: &[Limits::default()] };
    let (report, moments) = measure_in(&scene, None);
    assert_eq!(report, measure_handling(&scene));
    assert!(moments.at("pad_off", 0.0) < 0.05 && (moments.at("pad_off", 0.5) - 1.5).abs() < 0.05 && (moments.at("pad_off", 9.0) - 3.0).abs() < 0.05);
    for metric in &METRICS {
        assert!(metric.of(&report).worst.is_finite() && moments.at(metric.name, 0.5).is_finite());
    }
}

/// Every body among the exports: her bones, and the skin that is hers on the axes of the engine.
fn scanned() -> Vec<(Human, Vec<Vec3>)> {
    let home = std::env::var_os("HEAVEN_TEST_EXPORTS").expect("set HEAVEN_TEST_EXPORTS to the folder with the reference exports under raw/");
    let mut folders = vec![std::path::PathBuf::from(home).join("raw")];
    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|it| it == "SK_Fitting.heav") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty(), "no SK_Fitting.heav among the exports");
    let mut out = Vec::new();
    for path in files.into_iter().step_by(3).take(5) {
        let blobs = heaven_asset::blob::Blobs::open(&path).unwrap();
        let skin: heaven_asset::raw::Skin = blobs.header().unwrap();
        let from = heaven_bake::axes::From::read(&skin.axes);
        let rest = skin.bones.iter().map(|it| heaven_bake::axes::place(&it.rest)).map(|(at, turn, scale)| Place { at, turn, scale }).collect();
        let parents = skin.bones.iter().map(|it| u16::try_from(it.parent).ok()).collect();
        let whole = heaven_anim::Skeleton::new(skin.bones.iter().map(|it| it.name.clone()).collect(), parents, rest).unwrap();
        let points = blobs.get::<[f32; 3]>("points").unwrap().iter().map(|it| from.point(*it)).collect();
        out.push((Human::of(&whole).unwrap(), points));
    }
    out
}

/// Metres that the skin of a scanned hand is off what [`grasp`] says about the ends of its fingers.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn fingers_end_where_real_ones_do() {
    for (human, skin) in scanned() {
        for side in [LEFT, RIGHT] {
            for (finger, tip) in Finger::ALL.into_iter().zip(grasp::tips(&human, &human.still, side)) {
                let last = human.still.bone(*human.fingers[side][finger.index()].last().unwrap()).at;
                let way = (tip - last).normalize();
                let near = |it: &&Vec3| (**it - last).reject_from_normalized(way).length() < 0.011 && (**it - last).dot(way) > 0.0 && it.distance(last) < 0.045;
                let end = skin.iter().filter(near).map(|it| (*it - last).dot(way)).fold(0.0, f32::max);
                let off = (tip.distance(last) - end) * 1000.0;
                assert!(off.abs() < 4.0, "side {side} {finger:?}: {off:.1} mm");
            }
        }
    }
}

/// Bodies have no head in these files, so nobody held that part of the shape against skin.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn body_shape_lies_just_inside_real_skin() {
    for (human, skin) in scanned() {
        let body = BodyShape::of(&human, &human.still, Marks::default());
        // Nothing of the shape stands out of the skin by much, and most of the skin is near it. Hands are not in it.
        let mut all: BTreeMap<&str, Vec<f32>> = BTreeMap::new();
        for at in skin.iter().step_by(3) {
            let near = |bone: u16| human.still.bone(bone).at.distance(*at);
            if [LEFT, RIGHT].iter().any(|side| near(human.arm[*side].end) < 0.22) || at.z > human.still.bone(human.neck[0]).at.z - 0.06 {
                continue;
            }
            let point = Pill::new(*at, *at, 0.0);
            let nearest = body.pills().iter().map(|(part, pill)| (clear::pills(&point, pill), part.name())).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            all.entry(nearest.1).or_default().push(nearest.0 * 1000.0);
        }
        for (part, mut off) in all {
            off.sort_by(f32::total_cmp);
            let share = |share: f32| off[((off.len() - 1) as f32 * share) as usize];
            println!(
                "{part}: skin is {:.0} / {:.0} / {:.0} / {:.0} / {:.0} mm out (0, 5, 50, 95, 100 %)",
                off[0],
                share(0.05),
                share(0.5),
                share(0.95),
                share(1.0)
            );
        }
        println!();
    }
}

#[test]
fn somebody_or_something_that_is_nowhere_is_never_fine() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let mut bones = rest.bones().to_vec();
    bones[human.fingers[RIGHT][1][0] as usize].turn = Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0);
    let lost = Pose::new(bones);
    let report = alone(&human, &lost);
    assert!(!report.faults(&HandlingLimits::default()).is_empty(), "a finger that is no number passed: {report}");
    // One picture of many is enough.
    let mut poses = vec![rest.clone(); 9];
    poses[4] = lost;
    let take = Take::new(human.skeleton.clone(), 30.0, poses);
    let scene = Scene { people: &[(&human, &take, Marks::default())], props: &Props::default(), grasps: &[], sheathed: &[], limits: &[Limits::default()] };
    assert!(!measure_handling(&scene).faults(&HandlingLimits::default()).is_empty());
}

#[test]
fn a_grasp_that_never_comes_to_pass_is_never_fine() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let cube = make_box_prop(0.02, 0.02, 0.02);
    let anchor = cube.anchor("grip").unwrap();
    let lies = Place::new(Vec3::new(0.0, -2.0, 0.02), Quat::IDENTITY);
    let faults = |who: usize, prop: usize, from: f32, until: f32| {
        let grasp = Grasped { who, side: RIGHT, prop, anchor, grip: Grip::Pinch(Finger::Thumb, Finger::Index), from, until, rolls: false };
        still_with(&human, &rest, cube.clone(), Parent::World, lies, &[grasp]).faults(&HandlingLimits::default())
    };
    assert!(!faults(0, 0, 0.0, 0.1).is_empty(), "a hand that is not there");
    assert!(!faults(1, 0, 0.0, 0.1).is_empty(), "nobody");
    assert!(!faults(0, 1, 0.0, 0.1).is_empty(), "nothing");
    assert!(!faults(0, 0, 5.0, 6.0).is_empty(), "after the end");
    assert!(!faults(0, 0, 0.08, 0.02).is_empty(), "it ends before it begins");
}

#[test]
fn what_hangs_on_something_has_to_touch_it() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let seconds = |parent: Parent, at: Vec3| still_with(&human, &rest, ball(0.004), parent, Place::new(at, Quat::IDENTITY), &[]).held_by_nothing.worst;
    assert_eq!(seconds(Parent::Mark(0, Mark::Mouth), Vec3::ZERO), 0.0, "between her lips");
    assert!(seconds(Parent::Mark(0, Mark::Mouth), Vec3::new(0.0, -0.05, 0.0)) > 0.0, "5 cm before her lips");
    assert!(seconds(Parent::Mark(0, Mark::Chest), Vec3::new(0.0, -0.6, 0.0)) > 0.0, "60 cm before her chest");

    let cube = make_box_prop(0.02, 0.02, 0.02);
    let at = |x: f32, z: f32| Place::new(Vec3::new(x, 0.0, z), Quat::IDENTITY);
    let on = |place: Place| {
        let track = |parent: Parent, place: Place| PropTrack::new(30.0, vec![Span { parent, first: 0, places: vec![place; 31] }], vec![], vec![]).unwrap();
        let props = vec![(cube.clone(), track(Parent::World, at(0.0, 0.02))), (cube.clone(), track(Parent::Prop(0, None), place))];
        let props = Props::new(props).unwrap();
        measure_in(
            &Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] },
            Some(&World { ground: 0.0, under: None, gives: None, contacts: &[] }),
        )
        .0
    };
    assert!(on(at(0.0, 0.04)).faults(&HandlingLimits::default()).is_empty(), "it lies on it");
    within_5pct(on(at(0.0, 0.09)).held_by_nothing.worst, 1.0, "it hangs 5 cm over it");
    within_5pct(on(at(0.0, 0.034)).through.worst, 6.0, "6 mm in what it lies on");
}

#[test]
fn what_stands_or_lies_in_soft_ground_is_on_the_floor_of_its_print() {
    let snow = Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find("powder_snow").unwrap();
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let plate = make_box_prop(0.08, 0.08, 0.01);
    // Both feet and a plate press for a second, and she and the plate are that far down from the start.
    let run = |feet: f32, lies: f32| {
        let mut pose = rest.clone();
        human.shift(&mut pose, Vec3::NEG_Z * feet);
        let take = static_take(&human, pose, 61, 60.0);
        let props = make_still_props(plate.clone(), Parent::World, Place::new(Vec3::new(0.0, -1.0, 0.01 - lies), Quat::IDENTITY), 61, 60.0);
        let press = |at: Vec3, half: glam::Vec2, newtons: f32, source: u32| Contact {
            from: 0.0,
            seconds: 0.2,
            at: at.with_z(0.0),
            normal: Vec3::Z,
            impulse: Vec3::NEG_Z * newtons * 0.2,
            print: Print { half, yaw: 0.0, oval: false },
            slip: Vec3::ZERO,
            comes: Some(0.0),
            source,
        };
        let mut contacts = vec![press(Vec3::new(0.0, -1.0, 0.0), glam::Vec2::splat(0.16), 1200.0, 0)];
        for side in [LEFT, RIGHT] {
            let [heel, ball] = human.sole(&human.still, side);
            contacts.push(press((heel + ball) * 0.5, glam::Vec2::new(0.09, 0.2), 700.0, 1));
        }
        let mut bed = Bed::new(snow, 0.008).with(&contacts);
        bed.at(1.0);
        let deep = [-bed.high(human.sole(&human.still, LEFT)[0].truncate()), -bed.high(glam::Vec2::new(0.0, -1.0))];
        let scene = Scene { people: &[(&human, &take, Marks::default())], props: &props, grasps: &[], sheathed: &[], limits: &[Limits::default()] };
        (measure_in(&scene, Some(&World { ground: 0.0, under: None, gives: Some(snow), contacts: &contacts })).0, deep)
    };
    let (hangs, [foot, thing]) = run(0.0, 0.0);
    assert!(foot > 0.03 && thing > 0.02, "it gives way: {foot} {thing}");
    assert!((hangs.over_print.worst - foot.max(thing) * 1000.0).abs() < 3.0, "{:?} is not {foot} or {thing}", hangs.over_print);
    assert!(hangs.faults(&HandlingLimits::default()).iter().any(|it| it.metric == "over_print"));
    let (fits, _) = run(foot, thing);
    assert!(fits.over_print.worst < 3.0 && fits.in_print.worst < 8.0, "{:?} {:?}", fits.over_print, fits.in_print);
    let (deeper, _) = run(foot + 0.03, thing);
    assert!((25.0..40.0).contains(&deeper.in_print.worst) && deeper.in_print.who == Some(0), "{:?}", deeper.in_print);
}

#[test]
fn a_foot_with_only_its_toe_on_a_board_stands_on_the_board_and_one_beside_it_does_not() {
    let snow = Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find("powder_snow").unwrap();
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let take = static_take(&human, rest, 61, 60.0);
    let toes = [LEFT, RIGHT].map(|side| Pivot::Toe.point(&human, &human.still, side));
    let board = make_box_prop(0.4, 0.03, 0.01);
    // A board under both toes or just before them, over prints that are under the whole of both feet.
    let over = |ahead: f32| {
        let at = Place::new(Vec3::new(0.0, toes[0].y - ahead, -0.01), Quat::IDENTITY);
        let props = make_still_props(board.clone(), Parent::World, at, 61, 60.0);
        let contacts = [LEFT, RIGHT].map(|side| {
            let [heel, ball] = human.sole(&human.still, side);
            Contact {
                from: 0.0,
                seconds: 0.2,
                at: ((heel + ball) * 0.5).with_z(0.0),
                normal: Vec3::Z,
                impulse: Vec3::NEG_Z * 140.0,
                print: Print { half: glam::Vec2::new(0.09, 0.2), yaw: 0.0, oval: false },
                slip: Vec3::ZERO,
                comes: Some(0.0),
                source: 1,
            }
        });
        let scene = Scene { people: &[(&human, &take, Marks::default())], props: &props, grasps: &[], sheathed: &[], limits: &[Limits::default()] };
        measure_in(&scene, Some(&World { ground: 0.0, under: None, gives: Some(snow), contacts: &contacts })).0.over_print
    };
    assert_ne!(over(0.0).who, Some(0), "her toes are on it: {:?}", over(0.0));
    assert!(over(0.08).who == Some(0) && over(0.08).worst > 20.0, "it lies before her toes: {:?}", over(0.08));
}

#[test]
fn the_same_reach_is_as_smooth_at_any_rate() {
    let human = mannequin::human();
    // Half a metre in 0.8 seconds, as smooth as it can be, with rest before and after it.
    let way = |t: f32| {
        let u = ((t - 0.4) / 0.8).clamp(0.0, 1.0);
        0.5 * u * u * u * (10.0 + u * (6.0 * u - 15.0))
    };
    let all: Vec<HandlingReport> = [30.0, 60.0, 120.0].map(|fps| carried(&human, fps, 1.6, way)).into();
    let one = all[1].reach_jerk.worst;
    // The jerk of such a way is 60 times its length over the third power of its time at both ends, and 30 times that in its middle.
    assert!((25.0..65.0).contains(&one), "{one}");
    for report in &all {
        assert_eq!(report.reach_peaks.worst, 1.0);
        assert!((report.reach_jerk.worst / one - 1.0).abs() < 0.1, "{} is not {one}", report.reach_jerk.worst);
    }
}

#[test]
fn a_hand_that_only_pushes_one_way_holds_nothing() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let hand = HandShape::of(&human, &posed, LEFT);
    let (at, looks) = grasp::palm(&human, &posed, LEFT);
    let low = hand.palm().iter().flat_map(|it| [it.from, it.to].map(|end| end.dot(looks) + it.radius)).fold(f32::MIN, f32::max);
    let fingers: Fingers = vec![Finger::Index, Finger::Middle, Finger::Ring, Finger::Little].into();
    // A slab under the palm, and another one on the back of the fingers as well.
    let open = |back: bool| {
        let z = -looks;
        let x = z.any_orthonormal_vector();
        let turn = Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z));
        let high = fingers.iter().flat_map(|it| hand.finger(it)).flat_map(|it| [it.from, it.to].map(|end| end.dot(looks) - it.radius)).fold(f32::MAX, f32::min);
        let second = if back { format!(r#", {{"hull": {{"box": [0.2, 0.2, 0.01]}}, "at": [0, 0, {}]}}"#, low - high + 0.02) } else { String::new() };
        let sheet = format!(
            r#"{{"weight": 0.2, "solids": [{{"hull": {{"box": [0.2, 0.2, 0.01]}}}}{second}], "anchors": {{"grip": {{"at": [0, 0, 0.01], "along": [1, 0, 0], "out": [0, 0, 1], "wide": 0.02}}}}}}"#
        );
        let thing = Arc::new(Prop::read(&sheet).unwrap());
        let place = Place::new(at + looks * (low + 0.01 - at.dot(looks)), turn);
        let grasps =
            [Grasped { who: 0, side: LEFT, prop: 0, anchor: thing.anchor("grip").unwrap(), grip: Grip::Palm(fingers), from: 0.0, until: 0.1, rolls: false }];
        still_with(&human, &rest, thing.clone(), Parent::Hand(0, LEFT), place.against(posed.bone(human.arm[LEFT].end)), &grasps)
    };
    let pushes = open(false);
    assert!(pushes.open_grip.worst > 150.0, "{:?}", pushes.open_grip);
    assert!(pushes.faults(&HandlingLimits::default()).iter().any(|it| it.metric == "open_grip"));
    assert!(open(true).open_grip.worst < 5.0, "{:?}", open(true).open_grip);
}

/// What a scene of things alone gives, over 9 cm of soft snow that a contact pressed 8 cm deep.
fn over_a_print(things: Vec<(Arc<Prop>, Place)>) -> HandlingReport {
    let snow = Grounds::read(include_str!("../../../assets/grounds.json")).unwrap().find("powder_snow").unwrap();
    let press = Contact {
        from: 0.0,
        seconds: 0.2,
        at: Vec3::ZERO,
        normal: Vec3::Z,
        impulse: Vec3::NEG_Z * 500.0,
        print: Print { half: glam::Vec2::new(0.35, 0.95), yaw: 0.0, oval: false },
        slip: Vec3::NEG_Z * 0.08,
        comes: Some(0.0),
        source: 99,
    };
    let track = |place: Place| PropTrack::new(60.0, vec![Span { parent: Parent::World, first: 0, places: vec![place; 61] }], vec![], vec![]).unwrap();
    let props = Props::new(things.into_iter().map(|(prop, place)| (prop, track(place))).collect()).unwrap();
    measure_in(
        &Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] },
        Some(&World { ground: 0.0, under: None, gives: Some(snow), contacts: &[press] }),
    )
    .0
}

#[test]
fn a_board_that_touches_with_one_end_hangs_and_a_thing_on_another_one_does_not() {
    let snow_floor = {
        let flat = over_a_print(vec![(make_box_prop(0.045, 0.6, 0.007), Place::new(Vec3::Z * 0.007, Quat::IDENTITY))]);
        flat.over_print.worst / 1000.0
    };
    assert!(snow_floor > 0.05, "{snow_floor}");
    let board = make_box_prop(0.045, 0.6, 0.007);
    let tilt = (snow_floor / 1.2).atan();
    let leans = over_a_print(vec![(board.clone(), Place::new(Vec3::Z * (0.007 - snow_floor * 0.5), Quat::from_rotation_x(tilt)))]);
    assert!(leans.over_print.worst > 0.4 * snow_floor * 1000.0, "{:?}", leans.over_print);
    let lies = over_a_print(vec![
        (board, Place::new(Vec3::Z * (0.007 - snow_floor), Quat::IDENTITY)),
        (make_box_prop(0.03, 0.03, 0.02), Place::new(Vec3::Z * (0.034 - snow_floor), Quat::IDENTITY)),
    ]);
    assert!(lies.over_print.worst < 3.0, "{:?}", lies.over_print);
}

#[test]
fn nothing_turns_around_in_the_air_by_itself() {
    let cube = make_box_prop(0.02, 0.02, 0.02);
    // It falls 20 cm and goes up again, half a metre over the ground.
    let high = |t: f32| if t < 0.2 { 0.7 - 4.905 * t * t } else { 0.5038 + 1.5 * (t - 0.2) - 4.905 * (t - 0.2).powi(2) };
    let places = (0..31).map(|k| Place::new(Vec3::Z * high(k as f32 / 60.0), Quat::IDENTITY)).collect();
    assert!(by_itself(&cube, places, vec![], &[]).held_by_nothing.worst > 0.0);
}

#[test]
fn a_part_and_a_hand_that_are_nowhere_are_lost() {
    let lidded = r#"{"weight": 0.5, "solids": [{"hull": {"box": [0.03, 0.03, 0.03]}}, {"hull": {"box": [0.03, 0.03, 0.01]}, "at": [0, 0, 0.04], "part": "lid"}],
        "joints": {"lid": {"way": "turns", "at": [0, -0.03, 0.03], "axis": [1, 0, 0], "range": [0, 2.0], "heavy": 0.001}}}"#;
    let lidded = Arc::new(Prop::read(lidded).unwrap());
    let lost = |prop: &Arc<Prop>, parent: Parent, joints: Vec<Vec<f32>>| {
        let span = Span { parent, first: 0, places: vec![Place::new(Vec3::Z * 0.03, Quat::IDENTITY); 11] };
        let props = Props::new(vec![(prop.clone(), PropTrack::new(30.0, vec![span], joints, vec![]).unwrap())]).unwrap();
        measure_handling(&Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] }).lost.worst
    };
    assert_eq!(lost(&lidded, Parent::World, vec![vec![0.0]; 11]), 0.0);
    assert!(lost(&lidded, Parent::World, vec![vec![f32::NAN]; 11]) > 0.3);
    assert!(lost(&make_box_prop(0.02, 0.02, 0.02), Parent::Mark(7, Mark::Mouth), vec![]) > 0.3, "the mouth of nobody");
    assert!(lost(&make_box_prop(0.02, 0.02, 0.02), Parent::Hand(7, LEFT), vec![]) > 0.3, "the hand of nobody");
}

#[test]
fn ground_that_is_not_flat_is_measured_where_it_is() {
    let cube = make_box_prop(0.02, 0.02, 0.02);
    let slope = |at: glam::Vec2| 0.25 * at.y;
    let turn = Quat::from_rotation_x(0.25f32.atan());
    let on = |off: f32| {
        let place = Place::new(Vec3::new(0.0, 2.0, 0.5) + turn * Vec3::Z * (0.02 + off), turn);
        let track = PropTrack::new(60.0, vec![Span { parent: Parent::World, first: 0, places: vec![place; 61] }], vec![], vec![]).unwrap();
        let props = Props::new(vec![(cube.clone(), track)]).unwrap();
        measure_in(
            &Scene { people: &[], props: &props, grasps: &[], sheathed: &[], limits: &[] },
            Some(&World { ground: 0.0, under: Some(&slope), gives: None, contacts: &[] }),
        )
        .0
    };
    assert_eq!((on(0.0).held_by_nothing.worst, on(0.0).through.worst < 0.1), (0.0, true));
    assert!(on(0.05).held_by_nothing.worst > 0.9 && on(-0.01).through.worst > 8.0);
}

#[test]
fn an_anchor_beside_its_thing_and_the_nail_of_a_finger_hold_nothing() {
    let human = mannequin::human();
    let rest = human.skeleton.rest();
    let posed = human.place(&rest);
    let pad = grasp::pad(&human, &posed, LEFT, Finger::Index);
    let hand = *posed.bone(human.arm[LEFT].end);
    // A rod across the pad, or across the nail, whose solid lies that far from its anchor along it.
    let run = |beside: f32, nail: bool| {
        let sheet = format!(
            r#"{{"weight": 0.01, "solids": [{{"hull": {{"box": [0.02, 0.004, 0.004]}}, "at": [{beside}, 0, 0]}}],
                "anchors": {{"grip": {{"at": [0, 0, 0], "along": [1, 0, 0], "out": [0, 0, 1], "wide": 0.008, "long": 0.02}}}}}}"#
        );
        let rod = Arc::new(Prop::read(&sheet).unwrap());
        let out = if nail { -pad.out } else { pad.out };
        let across = out.any_orthonormal_vector();
        let turn = Quat::from_mat3(&glam::Mat3::from_cols(across, (-out).cross(across), -out));
        let deep = if nail { 2.0 * pad.deep } else { 0.0 };
        let place = Place::new(pad.at + out * (0.004 + deep), turn);
        let grasps =
            [Grasped { who: 0, side: LEFT, prop: 0, anchor: rod.anchor("grip").unwrap(), grip: Grip::Tip(Finger::Index), from: 0.0, until: 0.1, rolls: false }];
        still_with(&human, &rest, rod.clone(), Parent::Hand(0, LEFT), place.against(&hand), &grasps).pad_off.worst
    };
    assert!(run(0.0, false) < 0.1, "{}", run(0.0, false));
    assert!(run(0.08, false) > 40.0, "its solid is 8 cm away: {}", run(0.08, false));
    assert!(run(0.0, true) > 5.0, "a nail: {}", run(0.0, true));
}

#[test]
fn only_a_forward_reach_counts_elbow_height_along_the_trunk() {
    for h in both_humans() {
        let arm = h.arm[RIGHT];
        let reach = |upper: Vec3, lower: Vec3, prone: bool| {
            let mut pose = h.skeleton.rest();
            for (bone, end, way) in [(arm.root, arm.middle, upper), (arm.middle, arm.end, lower)] {
                let placed = h.place(&pose);
                let from = placed.bone(bone);
                let turn = Quat::from_rotation_arc((placed.bone(end).at - from.at).normalize(), way.normalize());
                h.stand(&mut pose, &placed, bone, turn * from.turn);
            }
            if prone {
                bend(&h, &mut pose, h.root, Vec3::X, 90.);
            }
            alone(&h, &pose).elbow.worst
        };
        let [_, b, c] = arm.joints(&h.still);
        let down = 0.2175 / b.distance(c);
        for prone in [false, true] {
            assert!((reach(Vec3::Z, Vec3::new(0., -(1. - down * down).sqrt(), -down), prone) - 0.2175).abs() < 1e-5);
            // The hand rests behind the head.
            assert_eq!(reach(Vec3::Z, Vec3::new(1., 0.6, -1.), prone), 0.);
        }
        // Face down, the elbow points towards the ceiling but not towards the head.
        assert!(reach(Vec3::new(-0.8, 0.6, 0.), Vec3::NEG_Y, true) < 1e-5);
    }
}

#[test]
fn a_thumb_press_a_cup_at_the_mouth_and_a_high_shelf_leave_room_for_the_elbow() {
    use heaven_anim::hold::Site;
    use heaven_asset::prop::facing;
    let tilted = facing(Quat::from_rotation_x(-0.55) * Vec3::Z, Vec3::NEG_X);
    for h in both_humans() {
        for (grip, at, turn, wide) in [
            (Grip::Tip(Finger::Thumb), Vec3::new(-0.14, -0.42, 1.22), facing(Vec3::X, Vec3::Y), 0.),
            (Grip::Palm(Finger::ALL.to_vec().into()), Vec3::new(-0.09, -0.18, 1.44), tilted, 0.03),
            (Grip::Tip(Finger::Index), Vec3::new(-0.165, -0.17, 1.85), tilted, 0.),
        ] {
            let site = Site { place: Place::new(at, turn), wide, long: 0.10, round: false };
            let plan = HandPlan::new(Hold::new(grip, site), vec![]).unwrap();
            let mut pose = h.skeleton.rest();
            let mut placed = h.place(&pose);
            hold(&h, &mut pose, &mut placed, RIGHT, &plan, &Ask::default()).unwrap();
            assert!(alone(&h, &pose).elbow.worst <= HandlingLimits::default().elbow);
        }
    }
}
