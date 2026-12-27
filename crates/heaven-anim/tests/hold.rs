use glam::{Quat, Vec3, vec3};
use heaven_anim::{
    Human, LEFT, Place, Pose, RIGHT,
    anatomy::{self, Limits},
    grasp,
    hold::{Finger::*, *},
    mannequin,
};
use heaven_asset::prop::facing;

fn bodies() -> [Human; 2] {
    [mannequin::human(), mannequin::human_turned(mannequin::odd)]
}

/// The most degrees that two pads may be away from opposed. A thumb whose last joint bends back no more than 15 degrees does not come quite
/// opposite the middle finger, and 20 is where a rod begins to slip out.
fn squints(a: Finger, b: Finger) -> f32 {
    if (a, b) == (Finger::Thumb, Finger::Middle) { 20.0 } else { 12.0 }
}

fn sign(side: usize) -> f32 {
    if side == LEFT { 1.0 } else { -1.0 }
}

fn rod(at: Vec3, angle: f32, a: Finger, b: Finger) -> HandPlan {
    let turn = Quat::from_rotation_y(angle);
    HandPlan::new(Hold::new(Grip::Pinch(a, b), Site { place: Place::new(at, turn), wide: 0.008, long: 0.12, round: true }), vec![]).unwrap()
}

#[test]
fn both_pads_meet_a_thin_rod_all_across_the_chest() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for [a, b] in [[Index, Middle], [Thumb, Index]] {
                for x in [-0.08, 0.12, 0.26] {
                    for y in [-0.32, -0.46] {
                        for z in [1.12, 1.3, 1.45] {
                            let at = vec3(x * sign(side), y, z);
                            let plan = rod(at, 0.55, a, b);
                            let mut pose = h.skeleton.rest();
                            let mut posed = h.place(&pose);
                            let held = hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap_or_else(|e| panic!("{a:?} {side} {at} {e:?}"));
                            let site = plan.leads().site;
                            let out = Quat::from_axis_angle(site.along(), held.turn) * site.out();
                            for (finger, normal) in [(a, out), (b, -out)] {
                                let pad = grasp::pad(&h, &posed, side, finger);
                                let gap = pad.at.distance(at + normal * 0.004);
                                assert!(pad.out.dot(-normal) > 0.9, "{finger:?} looks away from the rod");
                                let bone = pad.at - pad.out * pad.deep - at;
                                let clearance = (bone - site.along() * bone.dot(site.along())).length() - 0.004;
                                assert!(clearance > pad.deep - 0.001, "{finger:?} goes into the rod");
                                assert!(gap < 0.002, "{finger:?} {side} {at} {gap}");
                            }
                            assert_eq!(Limits::default().beyond_wrist(&anatomy::wrist(&h, &posed, side)), 0.0);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_turning_rod_keeps_the_contact_and_never_snaps_an_arm() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for [first, second] in [[Index, Middle], [Thumb, Index]] {
                let at = vec3(sign(side) * 0.12, -0.42, 1.24);
                let mut last: Option<Pose> = None;
                let mut before = None;
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                for degree in -60..=60 {
                    let plan = rod(at, (degree as f32).to_radians(), first, second);
                    let result = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { before: before.as_ref(), ..Ask::default() });
                    before = Some(result.unwrap_or_else(|e| panic!("{degree} {e:?}")));
                    let midpoint = (grasp::pad(&h, &posed, side, first).at + grasp::pad(&h, &posed, side, second).at) * 0.5;
                    assert!(midpoint.distance(at) < 0.0001);
                    let [a, b, c] = h.arm[side].joints(&posed);
                    let [x, y, z] = h.arm[side].joints(&h.still);
                    assert!((a.distance(b) - x.distance(y)).abs() < 1e-5 && (b.distance(c) - y.distance(z)).abs() < 1e-5);
                    assert_eq!(Limits::default().beyond_wrist(&anatomy::wrist(&h, &posed, side)), 0.0);
                    if let Some(last) = &last {
                        for (i, (a, b)) in last.bones().iter().zip(pose.bones()).enumerate() {
                            let angle = a.turn.angle_between(b.turn).to_degrees();
                            assert!(angle < 6.0, "{degree} {} turned {angle}", h.skeleton.names()[i]);
                        }
                    }
                    last = Some(pose.clone());
                }
            }
        }
    }
}

fn case(side: usize, fingers: Vec<Finger>) -> Hold {
    let at = vec3(0.14 * sign(side), -0.42, 1.22);
    let along = Quat::from_rotation_x(-0.55) * Vec3::Z;
    Hold::new(Grip::Palm(fingers.into()), Site { place: Place::new(at, facing(along, Vec3::X * sign(side))), wide: 0.023, long: 0.10, round: false })
}

#[test]
fn two_lower_fingers_hold_a_case_while_two_others_pinch_a_rod() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let lead = case(side, vec![Ring, Little]);
            let site = lead.site;
            let forward = Quat::from_rotation_x(-0.55) * Vec3::NEG_Y;
            let at = site.place.at + forward * 0.069 + site.along() * 0.008 - site.out() * 0.012;
            let mut rod = Hold::new(
                Grip::Pinch(Index, Middle),
                Site { place: Place::new(at - forward * 0.02, facing(forward, site.along())), wide: 0.008, long: 0.1, round: true },
            );
            rod.free.slides = [0.02, 0.02];
            let plan = HandPlan::new(lead, vec![rod]).unwrap();
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let alone = HandPlan::new(lead, vec![]).unwrap();
            hold(&h, &mut pose, &mut posed, side, &alone, &Ask::default()).unwrap();
            let original = pose.clone();
            hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
            for (bone, (a, b)) in original.bones().iter().zip(pose.bones()).enumerate() {
                if ![Index, Middle].iter().any(|f| h.fingers[side][f.index()].contains(&(bone as u16))) {
                    assert_eq!(a, b, "a second hold moved {}", h.skeleton.names()[bone]);
                }
            }
            let (palm, normal) = grasp::palm(&h, &posed, side);
            assert!(palm.distance(site.place.at) < 1e-5 && normal.dot(-site.out()) > 0.999);
            for f in [Ring, Little] {
                assert!(((grasp::pad(&h, &posed, side, f).at - palm).dot(normal) - 0.023).abs() < 0.002);
            }
            for (f, d) in [(Index, 0.004), (Middle, -0.004)] {
                let pad = grasp::pad(&h, &posed, side, f);
                assert!(pad.at.distance(at + site.along() * d) < 0.002);
                assert!(pad.out.dot(-site.along()) * d.signum() > 0.8);
            }
        }
    }
}

#[test]
fn a_boot_can_rock_around_each_part_of_the_sole() {
    let limits = Limits::default().in_boots(8.0, 6.0, 4.0);
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for pivot in [Pivot::Toe, Pivot::Ball, Pivot::Heel] {
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                let at = pivot.point(&h, &posed, side);
                for i in (0..=24).chain((0..24).rev()) {
                    let stand = Stand { planted: true, pivot, at, flat: Quat::from_rotation_z(0.055 * sign(side)), lifts: (i as f32).to_radians() };
                    let hips = h.hips(&posed);
                    let shift = stand_on(&h, &mut pose, &mut posed, side, &stand, &limits).unwrap();
                    assert!(h.hips(&posed).distance(hips + shift) < 1e-6);
                    let [heel, ball] = h.sole(&posed, side);
                    let point = match pivot {
                        Pivot::Toe => ball + (ball - heel) * 0.56,
                        Pivot::Ball => ball,
                        Pivot::Heel => heel - (ball - heel) * 0.375,
                    };
                    assert!(point.distance(at) < 0.0001);
                    let pitch = if pivot == Pivot::Heel { -stand.lifts } else { stand.lifts };
                    let ahead = stand.flat * Quat::from_rotation_x(pitch) * Vec3::NEG_Y;
                    assert!(ahead.dot((ball - heel).normalize()) > 0.99999);
                    let [hip, knee, ankle] = h.leg[side].joints(&posed);
                    let foot = (ankle - hip).normalize();
                    let pole = knee - hip - foot * (knee - hip).dot(foot);
                    assert!(pole.dot(ahead) > -1e-5, "a knee bent backwards");

                    assert_eq!(limits.beyond_ankle(&anatomy::ankle(&h, &posed, side)), 0.0);
                }
            }
        }
    }
}

#[test]
fn the_thumb_rolls_a_wheel_without_moving_the_case() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let lead = case(side, vec![Index, Middle, Ring, Little]);
            let site = lead.site;
            let forward = Quat::from_rotation_x(-0.55) * Vec3::NEG_Y;
            let centre = site.place.at + forward * 0.012 + site.along() * 0.017 - site.out() * 0.036;
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            for degree in -45..=45 {
                let out = Quat::from_axis_angle(forward, (degree as f32).to_radians()) * site.along();
                let wheel = Hold::new(Grip::Tip(Thumb), Site { place: Place::new(centre, facing(forward, out)), wide: 0.01, long: 0.01, round: true });
                let plan = HandPlan::new(lead, vec![wheel]).unwrap();
                let result = hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default());
                let pad = grasp::pad(&h, &posed, side, Thumb);
                assert!(pad.out.dot(-out) > 0.4, "{degree}: the wrong side of the thumb");
                result.unwrap_or_else(|e| panic!("{degree}: {e:?}"));
                assert!(pad.at.distance(centre + out * 0.005) < 0.002);
                assert!(grasp::palm(&h, &posed, side).0.distance(site.place.at) < 0.0001);
            }
        }
    }
}

#[test]
fn a_miss_reports_the_missing_length_or_the_wrist_angle() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let mut lead = case(side, vec![]);
            lead.site.place.at.y = -1.2;
            let plan = HandPlan::new(lead, vec![]).unwrap();
            let miss = hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap_err();
            assert_eq!(miss.why, Why::Far);
            let gap = grasp::palm(&h, &posed, side).0.distance(lead.site.place.at);
            assert!((miss.by - gap).abs() < 0.0001, "{miss:?} {gap}");
            let plan = HandPlan::new(case(side, vec![]), vec![]).unwrap();
            let limits = Limits { wrist_bends: [0.0; 2], wrist_leans: [0.0; 2], wrist_twists: [0.0; 2], ..Limits::default() };
            let miss = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { limits, ..Ask::default() }).unwrap_err();
            assert_eq!(miss.why, Why::Wrist);
            assert!((miss.by - limits.beyond_wrist(&anatomy::wrist(&h, &posed, side))).abs() < 0.001);
        }
    }
}

#[test]
fn the_whole_track_chooses_one_smooth_way_around_a_rod() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let poses = vec![h.skeleton.rest(); 300];
            let plans: Vec<_> = (0..300)
                .map(|i| {
                    let t = i as f32 / 299.0;
                    let at = vec3(sign(side) * (0.03 + 0.20 * t), -0.45, 1.21 + 0.14 * t);
                    Some(rod(at, t * 2.0 - 1.0, Index, Middle))
                })
                .collect();
            let choices = choose(&h, &poses, side, &plans, &Ask::default());
            assert_eq!(choices.len(), poses.len());
            for pair in choices.windows(2) {
                let jump = (pair[0].unwrap().0 - pair[1].unwrap().0).abs().to_degrees();
                assert!(jump <= 15.0, "jumped {jump} degrees");
            }
        }
    }
}

#[test]
fn an_open_pinch_leaves_room_on_both_sides_and_honours_the_elbow() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for [a, b] in [[Index, Middle], [Thumb, Index]] {
                let at = vec3(0.1 * sign(side), -0.42, 1.26);
                let mut lead = *rod(at, 0.2, a, b).leads();
                lead.much = 0.25;
                lead.free.slides = [0.01, 0.03];
                let plan = HandPlan::new(lead, vec![]).unwrap();
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                let pole = vec3(sign(side), 0.4, -1.0);
                let held = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { elbow: Some(pole), ..Ask::default() }).unwrap();
                assert!((0.01..=0.03).contains(&held.slide));
                let out = Quat::from_axis_angle(lead.site.along(), held.turn) * lead.site.out();
                for (finger, d) in [(a, 0.013), (b, -0.013)] {
                    let goal = at + lead.site.along() * held.slide + out * d;
                    assert!(grasp::pad(&h, &posed, side, finger).at.distance(goal) < 0.002);
                }
                let [shoulder, elbow, wrist] = h.arm[side].joints(&posed);
                let way = (wrist - shoulder).normalize();
                assert!((elbow - shoulder).dot(pole - way * pole.dot(way)) > 0.0);
            }
        }
    }
}

#[test]
fn room_can_choose_a_different_side_or_rule_out_a_hold() {
    let h = mannequin::human();
    let side = LEFT;
    let at = vec3(0.12, -0.42, 1.26);
    let plan = rod(at, 0.2, Index, Middle);
    let mut pose = h.skeleton.rest();
    let mut posed = h.place(&pose);
    hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
    let blocked = grasp::pad(&h, &posed, side, Index).at;
    let room = |p: &heaven_anim::Posed| grasp::pad(&h, p, side, Index).at.distance(blocked) - 0.002;
    hold(&h, &mut pose, &mut posed, side, &plan, &Ask { room: Some(&room), ..Ask::default() }).unwrap();
    assert!(room(&posed) >= 0.0);
    let miss = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { room: Some(&|_| -0.003), ..Ask::default() }).unwrap_err();
    assert_eq!(miss.why, Why::Room);
    assert!((miss.by - 0.003).abs() < 1e-5);
}

#[test]
fn one_pad_can_press_a_fixed_point_with_its_own_normal() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for finger in [Index, Thumb] {
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                let mut lead = case(side, vec![]);
                lead.grip = Grip::Tip(finger);
                lead.site.wide = 0.0;
                lead.site.place.turn = facing(Vec3::X, Vec3::Y);
                let plan = HandPlan::new(lead, vec![]).unwrap();
                hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
                let pad = grasp::pad(&h, &posed, side, finger);
                assert!(pad.at.distance(lead.site.place.at) < 0.0001);
                assert!(pad.out.dot(-lead.site.out()) > 0.999);
            }
        }
    }
}

#[test]
fn a_fist_can_wrap_with_the_thumb_too() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let lead = case(side, Finger::ALL.to_vec());
            let plan = HandPlan::new(lead, vec![]).unwrap();
            hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
            for finger in Finger::ALL {
                let pad = grasp::pad(&h, &posed, side, finger);
                assert!(((lead.site.place.at - pad.at).dot(lead.site.out()) - lead.site.wide).abs() < 0.002);
            }
        }
    }
}

#[test]
fn the_collarbone_joins_a_long_reach_before_the_arm_locks() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let mut lead = case(side, vec![]);
            lead.site.place.at.y = -0.61;
            lead.site.place.at.z = 1.38;
            lead.site.place.turn = facing(Vec3::Z, Vec3::X * sign(side));
            let plan = HandPlan::new(lead, vec![]).unwrap();
            let arm = h.arm[side];
            let shoulder = posed.bone(arm.root).at;
            let base = posed.bone(h.clavicle[side]).at;
            hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
            let [moved, _, wrist] = arm.joints(&posed);
            assert!(shoulder.distance(wrist) > arm.length(&h.still));
            assert!(arm.bend(&posed) > 5.0);
            assert!((moved.distance(base) - shoulder.distance(base)).abs() < 1e-5);
            assert!(grasp::palm(&h, &posed, side).0.distance(lead.site.place.at) < 1e-5);
        }
    }
}

#[test]
fn the_track_respects_slides_and_breaks_between_holds() {
    let h = mannequin::human();
    let mut lead = case(LEFT, vec![]);
    lead.free.slides = [-0.02, 0.02];
    let plan = HandPlan::new(lead, vec![]).unwrap();
    let plans = [Some(plan.clone()), Some(plan.clone()), None, Some(plan)];
    let poses = vec![h.skeleton.rest(); plans.len()];
    let room = |p: &heaven_anim::Posed| (grasp::palm(&h, p, LEFT).0 - lead.site.place.at).dot(lead.site.along()) - 0.01;
    let picks = choose(&h, &poses, LEFT, &plans, &Ask { room: Some(&room), ..Ask::default() });
    assert_eq!(picks[2], None);
    for pick in [picks[0], picks[1], picks[3]] {
        let (turn, slide) = pick.unwrap();
        assert_eq!(turn, 0.0);
        assert!((0.01..=0.02).contains(&slide));
    }
}

#[test]
fn the_whole_fingertip_touches_the_rod_and_unused_fingers_stay_clear() {
    use heaven_anim::{
        clear::{self, HandShape},
        prop::PropPose,
    };
    use heaven_asset::{Prop, prop::Hull};
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for [a, b] in [[Index, Middle], [Thumb, Index], [Thumb, Middle]] {
                for mm in [4, 8, 14] {
                    let radius = mm as f32 * 0.0005;
                    let rod = Prop::read(&format!(r#"{{"weight":0.001,"solids":[{{"hull":{{"round":[{radius},0.05]}}}}]}}"#)).unwrap();
                    let mut off = 0.0_f32;
                    let mut into = 0.0_f32;
                    let mut other = 0.0_f32;
                    let mut tilt = 0.0_f32;
                    let mut middle = 0.0_f32;
                    let mut failed = 0;
                    for k in 0..24 {
                        let at = vec3(sign(side) * (0.02 + 0.06 * (k % 4) as f32), -0.30 - 0.03 * (k / 4 % 3) as f32, 1.15 + 0.12 * (k / 12) as f32);
                        let along = Quat::from_rotation_z(0.5 * k as f32) * vec3(0.3, 0.1, 1.0).normalize();
                        let site = Site { place: Place::new(at, facing(along, along.any_orthonormal_vector())), wide: radius * 2.0, long: 0.02, round: true };
                        let grip = Grip::Pinch(a, b);
                        let plan = HandPlan::new(Hold::new(grip, site), vec![]).unwrap();
                        let mut pose = h.skeleton.rest();
                        let mut posed = h.place(&pose);
                        failed += usize::from(hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).is_err());
                        let shape = HandShape::of(&h, &posed, side);
                        let place = Place::new(at, Quat::from_rotation_arc(Vec3::Z, along));
                        let prop_pose = PropPose { place, joints: vec![], pieces: vec![] };
                        other = other.max(-clear::room(&shape, &rod, &prop_pose, grip.fingers()) * 1000.0);
                        for f in [a, b] {
                            let pills = shape.finger(f);
                            let gap = clear::between(&pills[2], &Hull::Round(radius, 0.04), &place).meters * 1000.0;
                            off = off.max(gap);
                            into = into.max(-gap);
                            for pill in &pills[..2] {
                                middle = middle.max(-clear::between(pill, &Hull::Round(radius, 0.04), &place).meters * 1000.0);
                            }
                        }
                        let [p, q] = [a, b].map(|f| grasp::pad(&h, &posed, side, f).out);
                        tilt = tilt.max(p.angle_between(-q).to_degrees());
                    }
                    assert_eq!(failed, 0, "{side} {a:?}-{b:?} {mm} mm");
                    assert!(
                        into <= 1.5 && off <= 1.0 && other <= 0.5 && middle <= 0.5,
                        "{side} {a:?}-{b:?} {mm} mm: {into} in, {off} off, {other} other, {middle} middle"
                    );
                    assert!(tilt <= squints(a, b), "{side} {a:?}-{b:?} {mm} mm: {tilt} degrees from opposed");
                }
            }
        }
    }
}

#[test]
fn a_free_boot_follows_the_shin_without_moving_the_hips() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let leg = h.leg[side];
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let rotated = Quat::from_scaled_axis(vec3(0.65, 0.12, 0.24));
            h.stand(&mut pose, &posed, leg.middle, rotated * posed.bone(leg.middle).turn);
            pose.place(&h.skeleton, &mut posed);
            let before = h.hips(&posed);
            let joints = leg.joints(&posed);
            let limits = Limits::default().in_boots(2.0, 2.0, 1.0);
            let stand = Stand { planted: false, ..Stand::default() };
            assert_eq!(stand_on(&h, &mut pose, &mut posed, side, &stand, &limits).unwrap(), Vec3::ZERO);
            assert_eq!(h.hips(&posed), before);
            assert_eq!(leg.joints(&posed), joints);
            let angle = anatomy::ankle(&h, &posed, side);
            assert!(angle.bends.abs() < 0.001 && angle.tilts.abs() < 0.001, "{angle:?}");
        }
    }
}

fn small_rod() -> std::sync::Arc<heaven_asset::Prop> {
    let source = r#"{
        "weight":0.001,
        "solids":[{"hull":{"round":[0.004,0.042]}}],
        "anchors":{"neck":{"at":[0,0,0],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"long":0.012,"round":true}}
    }"#;
    std::sync::Arc::new(heaven_asset::Prop::read(source).unwrap())
}

#[test]
fn the_meter_finds_where_the_rod_moved_even_when_the_fingers_stay_still() {
    use heaven_anim::{
        Take,
        handling::{Grasped, Scene, measure_handling},
        prop::{Marks, Parent, PropPose, PropTrack, Props, Span},
    };
    let rod = small_rod();
    let anchor = rod.anchor("neck").unwrap();
    let grip = Grip::Pinch(Thumb, Index);
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let place = Place::new(vec3(sign(side) * 0.1, -0.32, 1.2), Quat::IDENTITY);
            let prop = PropPose { place, joints: vec![], pieces: vec![] };
            let site = prop.site(&rod, anchor);
            let plan = HandPlan::new(Hold::new(grip, site), vec![]).unwrap();
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default()).unwrap();
            let [thumb, index] = [Thumb, Index].map(|f| grasp::pad(&h, &posed, side, f));
            // Move the rod 3 mm perpendicular to the line between the two caps.
            // Each contact normal turns by atan(offset / distance to cap centre).
            let offset = 0.003;
            let shift = site.along().cross(thumb.out).normalize() * offset;
            let moved = Place { at: place.at + shift, ..place };
            let track = PropTrack::new(60., vec![Span { parent: Parent::World, first: 0, places: vec![place, moved] }], vec![], vec![]).unwrap();
            let props = Props::new(vec![(rod.clone(), track)]).unwrap();
            let take = Take::new(h.skeleton.clone(), 60., vec![pose.clone(), pose]);
            let people = [(&h, &take, Marks::default())];
            let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip, from: 0., until: 1. / 60., rolls: false }];
            let r = measure_handling(&Scene { people: &people, props: &props, grasps: &grasps, sheathed: &[], limits: &[Limits::default()] });
            let expected = [thumb, index].map(|pad| offset.atan2(pad.deep + 0.004).to_degrees()).iter().sum::<f32>();
            assert!((r.opposed.worst - expected).abs() < 0.1, "{} vs {expected}", r.opposed.worst);
            assert!(r.pad_slip.worst > 0.95 && r.pad_off.worst > 0.35, "{r}");
        }
    }
}

#[test]
fn a_closed_hand_carries_the_same_spot_on_a_moving_rod() {
    use heaven_anim::{
        Take,
        handling::{Grasped, Scene, measure_handling},
        prop::{Marks, Parent, PropPose, PropTrack, Props, Span},
    };
    let rod = small_rod();
    let anchor = rod.anchor("neck").unwrap();
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for grip in [Grip::Pinch(Index, Middle), Grip::Pinch(Thumb, Index), Grip::Pinch(Thumb, Middle)] {
                let (mut poses, mut places) = (Vec::new(), Vec::new());
                let mut before: Option<Held> = None;
                for k in 0..60 {
                    let t = k as f32 / 59.0;
                    let place =
                        Place::new(vec3(sign(side) * (0.05 + 0.1 * t), -0.32, 1.2 + 0.1 * t), Quat::from_rotation_z(0.5 * t) * Quat::from_rotation_x(0.3));
                    let prop = PropPose { place, joints: vec![], pieces: vec![] };
                    let mut pose = h.skeleton.rest();
                    let mut posed = h.place(&pose);
                    let plan = HandPlan::new(Hold::new(grip, prop.site(&rod, anchor)), vec![]).unwrap();
                    let held = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { before: before.as_ref(), ..Ask::default() }).unwrap();
                    if let Some(last) = &before {
                        assert_eq!(held.slide, last.slide);
                        assert!((held.turn - last.turn).abs() < 0.021);
                        if held.turn != last.turn {
                            assert!(anatomy::wrist(&h, &posed, side).leans > 18.0);
                        }
                    }
                    before = Some(held);
                    places.push(place.against(posed.bone(h.arm[side].end)));
                    poses.push(pose);
                }
                let take = Take::new(h.skeleton.clone(), 60.0, poses);
                let track = PropTrack::new(60.0, vec![Span { parent: Parent::Hand(0, side), first: 0, places }], vec![], vec![]).unwrap();
                let props = Props::new(vec![(rod.clone(), track)]).unwrap();
                let people = [(&h, &take, Marks::default())];
                let grasps = [Grasped { who: 0, side, prop: 0, anchor, grip, from: 0.0, until: 59.0 / 60.0, rolls: false }];
                let most = if let Grip::Pinch(a, b) = grip { squints(a, b) } else { 0.0 };
                let r = measure_handling(&Scene { people: &people, props: &props, grasps: &grasps, sheathed: &[], limits: &[Limits::default()] });
                assert!(
                    r.pad_slip.worst <= 1.0 && r.opposed.worst <= most && r.through.worst <= 0.5 && r.wrist.worst == 0.0 && r.wrist_step.worst <= 6.0,
                    "{side} {grip:?}: {r:?}"
                );
            }
        }
    }
}

#[test]
fn the_same_second_of_motion_ends_at_the_same_hand_angle_at_different_frame_rates() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let run = |fps: usize| {
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                let mut before = None;
                let mut misses = 0;
                for k in 0..=fps {
                    let t = k as f32 / fps as f32;
                    let place = Place::new(
                        vec3(sign(side) * (0.05 + 0.15 * t), -0.32 - 0.06 * t, 1.2 + 0.15 * t),
                        Quat::from_rotation_z(sign(side) * 1.4 * t) * Quat::from_rotation_x(0.3 + 1.8 * t),
                    );
                    let site = Site { place, wide: 0.008, long: 0.12, round: true };
                    let plan = HandPlan::new(Hold::new(Grip::Pinch(Index, Middle), site), vec![]).unwrap();
                    let ask = Ask { before: before.as_ref(), seconds: 1.0 / fps as f32, ..Ask::default() };
                    match hold(&h, &mut pose, &mut posed, side, &plan, &ask) {
                        Ok(held) => {
                            if let Some(prev) = &before {
                                let roll = (held.hand.unwrap().conjugate() * prev.hand.unwrap()).to_scaled_axis().length();
                                assert!(roll <= 4.32 * ask.seconds + 1e-5);
                                assert!((held.turn - prev.turn).abs() <= 2.4 * ask.seconds + 1e-5);
                                assert!((held.slide - prev.slide).abs() <= 0.03 * ask.seconds + 1e-6);
                            }
                            before = Some(held)
                        }
                        Err(_) => misses += 1,
                    }
                }
                (misses, posed.bone(h.arm[side].end).turn)
            };
            let ends = [30, 60, 120].map(run);
            let mut worst = 0.0f32;
            for (_, a) in ends {
                for (_, b) in ends {
                    worst = worst.max((a.conjugate() * b).to_scaled_axis().length().to_degrees());
                }
            }
            assert!(worst < 2.0 && ends.iter().all(|(m, _)| *m == 0));
        }
    }
}

#[test]
fn a_spare_finger_can_avoid_the_rod_and_an_obstacle_at_once() {
    let h = mannequin::human();
    let at = vec3(0.12, -0.42, 1.24);
    for k in 0..24 {
        let along = Quat::from_rotation_z(0.5 * k as f32) * vec3(0.3, 0.1, 1.0).normalize();
        let site = Site { place: Place::new(at, facing(along, along.any_orthonormal_vector())), wide: 0.008, long: 0.12, round: true };
        let plan = HandPlan::new(Hold::new(Grip::Pinch(Thumb, Index), site), vec![]).unwrap();
        let mut pose = h.skeleton.rest();
        let mut posed = h.place(&pose);
        let held = hold(&h, &mut pose, &mut posed, LEFT, &plan, &Ask::default()).unwrap();
        let obstacles = [Middle, Ring].map(|f| (f, grasp::pad(&h, &posed, LEFT, f).at));
        let room = |p: &heaven_anim::Posed| obstacles.iter().map(|&(f, at)| grasp::pad(&h, p, LEFT, f).at.distance(at) - 0.003).fold(f32::INFINITY, f32::min);
        let mut pose = h.skeleton.rest();
        let mut posed = h.place(&pose);
        let ask = Ask { before: Some(&held), room: Some(&room), ..Ask::default() };
        hold(&h, &mut pose, &mut posed, LEFT, &plan, &ask).unwrap_or_else(|e| panic!("k={k}: {e:?}"));
        assert!(room(&posed) >= 0.0);
    }
}

#[test]
fn only_finite_ordered_ranges_can_enter_a_hand_plan() {
    let lead = *rod(Vec3::ZERO, 0.0, Index, Middle).leads();
    for invalid in [[0.5, -0.5], [0.0, f32::NAN], [f32::NEG_INFINITY, 1.0], [0.0, f32::INFINITY]] {
        for free in [Freedom { turns: invalid, ..Freedom::default() }, Freedom { slides: invalid, ..Freedom::default() }] {
            assert!(HandPlan::new(Hold { free, ..lead }, vec![]).is_err());
            assert!(HandPlan::new(lead, vec![Hold { grip: Grip::Tip(Thumb), free, ..lead }]).is_err());
        }
    }
}

#[test]
fn a_boot_cannot_invert_an_ankle_range() {
    let h = mannequin::human();
    let mut pose = h.skeleton.rest();
    let mut posed = h.place(&pose);
    let limits = Limits::default().in_boots(5.0, -10.0, 4.0);
    let _ = stand_on(&h, &mut pose, &mut posed, LEFT, &Stand::default(), &limits);
    assert_eq!(limits.ankle_bends, [0.0, 5.0]);
    let locked = Limits::default().in_boots(-10.0, f32::NAN, -2.0);
    assert_eq!(locked.ankle_bends, [0.0; 2]);
    assert_eq!(locked.ankle_tilts, [0.0; 2]);
    let limits = Limits { ankle_bends: [9.0, 15.0], ankle_tilts: [-15.0, -6.0], ..Limits::default() }.in_boots(5.0, 1.0, 4.0);
    assert_eq!(limits.ankle_bends, [9.0, 9.0]);
    assert_eq!(limits.ankle_tilts, [-6.0, -6.0]);
}

#[test]
fn the_thumb_and_finger_make_a_round_pinch_across_the_chest() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            for other in [Index, Middle] {
                for mm in [4, 8, 14] {
                    for x in [-0.08, 0.12, 0.26] {
                        for y in [-0.32, -0.46] {
                            for z in [1.12, 1.3, 1.45] {
                                let at = vec3(x * sign(side), y, z);
                                let mut lead = *rod(at, 0.55, Thumb, other).leads();
                                lead.site.wide = mm as f32 * 0.001;
                                let plan = HandPlan::new(lead, vec![]).unwrap();
                                let mut pose = h.skeleton.rest();
                                let mut posed = h.place(&pose);
                                let held = hold(&h, &mut pose, &mut posed, side, &plan, &Ask::default())
                                    .unwrap_or_else(|e| panic!("{side} {other:?} {mm} {at} {e:?}"));
                                let thumb = anatomy::finger(&h, &posed, side, Thumb).unwrap();
                                let finger = anatomy::finger(&h, &posed, side, other).unwrap();
                                if other == Index {
                                    let [middle, ring, little] = [Middle, Ring, Little].map(|f| anatomy::finger(&h, &posed, side, f).unwrap());
                                    for [a, b] in [[middle, ring], [ring, little]] {
                                        assert!(a.middle < b.middle && a.bends < b.bends && (a.leans - b.leans).abs() < 4.0, "{side} {mm} {at} {a:?} {b:?}");
                                    }
                                }
                                assert!(
                                    (40.0..=55.0).contains(&finger.bends)
                                        && (35.0..=55.0).contains(&finger.middle)
                                        && (10.0..=25.0).contains(&finger.last)
                                        && (-5.0..=20.0).contains(&thumb.last),
                                    "{side} {other:?} {mm} {thumb:?} {finger:?}"
                                );
                                let axis = Quat::from_axis_angle(lead.site.along(), held.turn) * lead.site.out();
                                for (f, out) in [(Thumb, axis), (other, -axis)] {
                                    let pad = grasp::pad(&h, &posed, side, f);
                                    assert!(pad.at.distance(at + out * lead.site.wide * 0.5) < 0.002);
                                    let bone = *h.fingers[side][f.index()].last().unwrap();
                                    let end = h.turned(&posed, bone) * grasp::end(&h, side, f);
                                    let share = (pad.at - posed.bone(bone).at).dot(end) / end.length_squared();
                                    let tilt = pad.out.dot(end.normalize()).asin().to_degrees();
                                    assert!((0.70..=0.85).contains(&share) && (15.0..=35.0).contains(&tilt), "{side} {f:?} {mm} {share} {tilt}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn an_obstacle_cannot_force_a_spare_finger_beyond_its_limits() {
    let mut limits = Limits::default();
    limits.finger[0] = [-30.0, 50.0];
    limits.finger[2] = [0.0, 60.0];
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let plan = rod(vec3(sign(side) * 0.15, -0.35, 1.15), 0.0, Thumb, Index);
            let mut pose = h.skeleton.rest();
            let mut posed = h.place(&pose);
            let room = |p: &heaven_anim::Posed| 0.09 - grasp::tips(&h, p, side)[Middle.index()].distance(p.bone(h.arm[side].end).at);
            let result = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { limits, room: Some(&room), ..Ask::default() });
            assert!(matches!(result, Err(Missed { why: Why::Room, .. })), "{result:?}");
            for f in [Middle, Ring, Little] {
                let digit = anatomy::finger(&h, &posed, side, f).unwrap();
                assert!(limits.beyond_finger(f, &digit).0 < 0.01, "{f:?} {digit:?}");
            }
        }
    }
}

#[test]
fn spread_does_not_add_bend_beyond_a_knuckle_limit() {
    for h in bodies() {
        for side in [LEFT, RIGHT] {
            let mut limits = Limits::default();
            limits.finger[0] = [-10., 20.];
            limits.finger[2] = [0., 15.];
            limits.thumb[0] = [0., 20.];
            for wide in [0.008, 0.02, 0.03, 0.05] {
                let site = Site { place: Place::new(vec3(sign(side) * 0.15, -0.35, 1.15), Quat::IDENTITY), wide, long: 0.02, round: true };
                let plan = HandPlan::new(Hold::new(Grip::Pinch(Thumb, Index), site), vec![]).unwrap();
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                // Even a missed pinch must leave every joint within bounds.
                let _ = hold(&h, &mut pose, &mut posed, side, &plan, &Ask { limits, ..Ask::default() });
                for finger in Finger::ALL {
                    let actual = anatomy::finger(&h, &posed, side, finger).unwrap();
                    assert!(limits.beyond_finger(finger, &actual).0 < 0.01, "{side} {wide} {finger:?} {actual:?}");
                }
            }
        }
    }
}
