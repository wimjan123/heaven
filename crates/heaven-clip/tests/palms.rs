//! Check the final bones against the prop, including between frames.
use glam::Vec3;
use heaven_anim::{Human, Place, Skeleton, handling::HandlingLimits, mannequin};
use heaven_clip::scene::{Bodies, Budget, Scene, play};
use serde_json::json;

struct Person(Human);

impl Bodies for Person {
    fn human(&self, _: &str) -> anyhow::Result<Human> {
        Ok(self.0.clone())
    }
}

fn person(scale: f32, turned: bool) -> Person {
    let h = if turned { mannequin::human_turned(mannequin::odd) } else { mannequin::human() };
    let sk = &h.skeleton;
    let rest = sk.rest().bones().iter().map(|p| Place::new(p.at * scale, p.turn)).collect();
    let parents = (0..sk.len()).map(|i| sk.parent(i as u16)).collect();
    let skeleton = Skeleton::new(sk.names().to_vec(), parents, rest).unwrap();
    Person(Human::of(&skeleton).unwrap())
}

/// Dimensions in millimetres. Zero width means a cylinder with this diameter.
fn scene(hand: &str, width: u32, thick: u32, scale: f32) -> serde_json::Value {
    let half = thick as f32 * 0.0005;
    let hull = if width == 0 { json!({"round":[half,0.10]}) } else { json!({"box":[width as f32*0.0005,half,0.10]}) };
    let side = if hand == "left" { 1.0 } else { -1.0 };
    json!({
        "about":"Take a thing in one hand.",
        "people":{"one":{"at":[0,0,0],"faces":0,"score":{
            "about":"Stand","fps":30,"duration":0.8,"beats":[{"time":0,"intent":"stand","contacts":[
                {"part":"left_foot","at":[0.1,0.02,0],"friction":0.75,"start":0,"end":0.8},
                {"part":"right_foot","at":[-0.1,0.02,0],"friction":0.75,"start":0,"end":0.8}
            ]}]
        }}},
        "props":{"object":{"starts":"held","is":{
            "weight":0.2,"solids":[{"hull":hull}],
            "anchors":{"body":{"at":[0,0,0],"along":[0,0,1],"out":[0,1,0],"wide":2.0*half,"long":0.12,"round":width==0}}
        }}},
        "acts":[
            {"does":"takes","who":"one","hand":hand,"prop":"object","anchor":"body",
             "grip":{"palm":["thumb","index","middle","ring","little"]},"from":0.0},
            {"does":"goes","prop":"object","anchor":"body","to":{"world":{"at":[side*0.18*scale,-0.36*scale,1.12*scale]}},"from":0.1,"until":0.7}
        ]
    })
}

#[test]
fn different_hands_close_on_edges_faces_and_cylinders() {
    let limits = HandlingLimits::default();
    let mut errors = Vec::new();
    for scale in [0.85, 1.0, 1.18] {
        for turned in [false, true] {
            let cast = person(scale, turned);
            for hand in ["left", "right"] {
                for (width, thick) in [
                    (15, 6),
                    (15, 70),
                    (30, 20),
                    (40, 40),
                    (56, 23),
                    (60, 45),
                    (72, 24),
                    (90, 14),
                    (100, 20),
                    (120, 16),
                    (120, 70),
                    (0, 12),
                    (0, 30),
                    (0, 50),
                    (0, 70),
                    (0, 90),
                ] {
                    let s: Scene = serde_json::from_value(scene(hand, width, thick, scale)).unwrap();
                    let played = play(&s, &cast, &Budget::draft()).unwrap();
                    let m = played.measure();
                    if !played.faults.is_empty()
                        || m.pad_off.worst > limits.pad_gap
                        || m.pad_in.worst > limits.pad_gap
                        || m.pad_slip.worst > limits.slip
                        || m.through.worst > limits.through
                        || m.palm_off.worst > limits.palm_off
                        || m.open_grip.worst > limits.open_grip
                        || m.fingers.worst > limits.fingers
                        || m.joints.worst > 0.01
                    {
                        errors.push(format!("{scale:.2} {turned} {hand} {width}x{thick} {:?} joint {:.3}", played.faults, m.joints.worst));
                    }
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_thickest_grip_depends_on_the_hand() {
    for hand in ["left", "right"] {
        let mut previous = 0;
        for scale in [0.85, 1.0, 1.18] {
            let cast = person(scale, true);
            let played = play(&serde_json::from_value(scene(hand, 0, 220, scale)).unwrap(), &cast, &Budget::draft()).unwrap();
            let maximum = played.faults.iter().find_map(|s| s.split_once("hand can hold at most ")?.1.split_whitespace().next()?.parse::<u32>().ok());
            let maximum = maximum.unwrap_or_else(|| panic!("{:?}", played.faults));
            assert!(maximum > previous && (90..220).contains(&maximum), "{previous} mm, {maximum} mm");
            previous = maximum;
        }
    }
}

#[test]
fn the_pads_land_on_the_walls_of_an_open_box() {
    for scale in [0.85, 1.0, 1.18] {
        for turned in [false, true] {
            let cast = person(scale, turned);
            for hand in ["left", "right"] {
                let mut s = scene(hand, 56, 23, scale);
                let body = &mut s["props"]["object"]["is"];
                body["anchors"]["body"]["long"] = json!(0.05);
                body["solids"] = json!([
                    {"hull":{"box":[0.028,0.0005,0.0385]},"at":[0,-0.011,0]},
                    {"hull":{"box":[0.028,0.0005,0.0385]},"at":[0,0.011,0]},
                    {"hull":{"box":[0.0005,0.0115,0.0385]},"at":[-0.0275,0,0]},
                    {"hull":{"box":[0.0005,0.0115,0.0385]},"at":[0.0275,0,0]}
                ]);
                body["slots"] = json!({"end":{"at":[-0.012,-0.0045,0.0385],"out":[0,0,1],"deep":0.076,"size":[0.0086,0.0086]}});
                let played = play(&serde_json::from_value(s).unwrap(), &cast, &Budget::draft()).unwrap();
                assert!(played.faults.is_empty(), "{scale} {hand} {:?}", played.faults);
            }
        }
    }
}

#[test]
fn the_unoccupied_fingers_clear_the_prop() {
    let cast = person(1., false);
    for hand in ["left", "right"] {
        for (width, thick) in [(56, 24), (0, 50)] {
            for fingers in [
                vec!["thumb", "index"],
                vec!["ring", "little"],
                vec!["index", "middle"],
                vec!["middle", "ring", "little"],
                vec!["index", "middle", "ring", "little"],
            ] {
                let mut s = scene(hand, width, thick, 1.);
                s["acts"][0]["grip"]["palm"] = json!(fingers);
                let played = play(&serde_json::from_value(s).unwrap(), &cast, &Budget::draft()).unwrap();
                assert!(played.faults.is_empty(), "{hand} {width} {fingers:?} {:?}", played.faults);
                let now = played.at(0.5);
                let g = played.grasps[0];
                let shape = heaven_anim::clear::HandShape::of(&cast.0, &now.people[0], g.side);
                let sheet = played.props.sheet(0);
                let mut room = f32::INFINITY;
                for finger in heaven_anim::hold::Finger::ALL {
                    if !g.grip.fingers().has(finger) {
                        for pill in shape.finger(finger) {
                            room = room.min(heaven_anim::clear::between(pill, &sheet.solids()[0].0.hull, &now.props[0].place).meters);
                        }
                    }
                }
                assert!(room >= -0.001, "{hand} {width} {fingers:?} {room}");
            }
        }
    }
}

#[test]
fn a_hand_at_an_edge_never_moves_to_the_other_edge() {
    let cast = person(1., false);
    let mut held = 0;
    for hand in ["left", "right"] {
        for edge in [-0.075, 0.075] {
            let mut s = scene(hand, 150, 24, 1.);
            s["props"]["object"]["is"]["anchors"]["body"]["at"] = json!([edge, 0, 0]);
            let played = play(&serde_json::from_value(s).unwrap(), &cast, &Budget::draft()).unwrap();
            let now = played.at(0.5);
            let palm = heaven_anim::grasp::palm(&cast.0, &now.people[0], played.grasps[0].side).0;
            let place = now.props[0].place;
            let local = place.turn.conjugate() * (palm - place.at);
            assert!((local.x - edge).abs() < 0.025, "{hand} {edge} {local}");
            if played.faults.is_empty() {
                held += 1;
            }
        }
    }
    assert!(held >= 2);
}

fn held(cast: &Person, s: serde_json::Value, label: &str) -> heaven_clip::scene::Played {
    let p = play(&serde_json::from_value(s).unwrap(), cast, &Budget::draft()).unwrap();
    let m = p.measure();
    let limits = HandlingLimits::default();
    assert!(p.faults.is_empty(), "{label} {:?}", p.faults);
    assert!(m.pad_in.worst.max(m.pad_off.worst) <= limits.pad_gap, "{label}");
    assert!(m.open_grip.worst <= limits.open_grip && m.through.worst <= limits.through, "{label}");
    assert!(m.pad_slip.worst <= limits.slip && m.joints.worst <= 0.01, "{label}");
    p
}

#[test]
fn the_shape_under_the_hand_sets_the_grip() {
    for scale in [0.85, 1., 1.18] {
        for turned in [false, true] {
            let cast = person(scale, turned);
            for hand in ["left", "right"] {
                let check = |s, what| {
                    held(&cast, s, &format!("{hand} {scale} {turned} {what}"));
                };
                let mut neck = scene(hand, 0, 26, scale);
                let body = &mut neck["props"]["object"]["is"];
                body["solids"] = json!([{"hull":{"round":[0.037,0.08]}},{"hull":{"round":[0.013,0.04]},"at":[0,0,0.12]}]);
                body["anchors"]["body"]["at"] = json!([0, 0, 0.12]);
                body["anchors"]["body"]["long"] = json!(0.05);
                check(neck, "neck");
                let mut mug = scene(hand, 12, 12, scale);
                let body = &mut mug["props"]["object"]["is"];
                body["solids"] = json!([
                    {"hull":{"round":[0.04,0.05]}},
                    {"hull":{"box":[0.015,0.006,0.006]},"at":[-0.05,0,0.03]},
                    {"hull":{"box":[0.015,0.006,0.006]},"at":[-0.05,0,-0.03]},
                    {"hull":{"box":[0.006,0.006,0.03]},"at":[-0.065,0,0]}
                ]);
                body["anchors"]["body"] = json!({"at":[-0.065,0,0],"along":[0,0,1],"out":[-1,0,0],"long":0.05,"wide":0.012});
                for fingers in [json!(["index", "middle"]), json!(["index", "middle", "ring"])] {
                    mug["acts"][0]["grip"]["palm"] = fingers;
                    check(mug.clone(), "handle");
                }
                mug["props"]["object"]["is"]["solids"][3]["hull"]["box"][2] = json!(0.036);
                check(mug, "longer handle");
                let mut small = scene(hand, 0, 40, scale);
                small["props"]["object"]["is"]["solids"] = json!([{"hull":{"ball":0.02}}]);
                small["props"]["object"]["is"]["anchors"]["body"]["long"] = json!(0.);
                small["acts"][0]["grip"]["palm"] = json!(["thumb", "index", "middle"]);
                check(small, "ball");
                check(scene(hand, 0, 1, scale), "wire");
                let mut wedge = scene(hand, 50, 28, scale);
                wedge["props"]["object"]["is"]["solids"] = json!([{"hull":{"tight":[
                    [-0.025,-0.008,-0.08],[-0.025,0.008,-0.08],[0.025,-0.02,-0.08],[0.025,0.02,-0.08],
                    [-0.025,-0.008,0.08],[-0.025,0.008,0.08],[0.025,-0.02,0.08],[0.025,0.02,0.08]
                ]}}]);
                check(wedge, "wedge");
            }
        }
    }
}

#[test]
fn the_pads_ride_the_bar_as_the_panel_slides_or_swings() {
    for scale in [0.85, 1., 1.18] {
        for turned in [false, true] {
            let cast = person(scale, turned);
            for (hand, sign) in [("left", 1.), ("right", -1.)] {
                for (way, axis, to) in [("turns", [0, 0, -1], 0.12), ("slides", [0, 1, 0], 0.03)] {
                    let mut s = scene(hand, 0, 28, scale);
                    let z = 1.12 * scale;
                    s["props"]["object"] = json!({
                        "starts":{"lies":{"at":[sign*0.18*scale,-0.36*scale-0.04,0]}},
                        "is":{"weight":20.,"solids":[
                            {"hull":{"box":[0.04,0.04,0.65]},"at":[0,-0.16,0.65]},
                            {"part":"panel","hull":{"round":[0.014,0.06]},"at":[0,0.04,z]},
                            {"part":"panel","hull":{"box":[0.24,0.015,0.1]},"at":[0,-0.065,z]}
                        ],
                        "joints":{"panel":{"way":way,"axis":axis,"at":[0.24,-0.065,z],"range":[0,0.8],"heavy":0.01}},
                        "anchors":{"body":{"part":"panel","along":[0,0,1],"out":[0,1,0],"at":[0,0.04,z],"wide":0.028,"long":0.08,"round":true}}}
                    });
                    s["acts"][1] = json!({"does":"works","prop":"object","joint":"panel","from":0.1,"until":0.7,"to":to});
                    let p = held(&cast, s, &format!("{hand} {scale} {turned} {way}"));
                    assert!(p.at(0.7).props[0].joints[0] > to * 0.9);
                }
            }
        }
    }
}

#[test]
fn small_changes_to_size_and_orientation_keep_the_same_grip() {
    use heaven_anim::{anatomy, grasp, hold::Finger};
    let cast = person(1., false);
    let h = &cast.0;
    for hand in ["left", "right"] {
        for (width, thick) in [(56, 23), (85, 16), (0, 50), (56, 9), (56, 67), (85, 67)] {
            let mut s = scene(hand, width, thick, 1.);
            let base = held(&cast, s.clone(), "original");
            let side = base.grasps[0].side;
            let a = &base.at(0.5).people[0];
            for (extra, angle) in [(0.1, 0.), (0.5, 0.), (1., 0.), (2., 0.), (0., 0.5f32), (0., 1.), (0., 2.)] {
                let body = &mut s["props"]["object"]["is"];
                let wide = (thick as f32 + extra) * 0.001;
                let hull = &mut body["solids"][0]["hull"];
                if width == 0 {
                    hull["round"][0] = json!(wide / 2.);
                } else {
                    hull["box"][1] = json!(wide / 2.);
                }
                body["anchors"]["body"]["wide"] = json!(wide);
                let (sin, cos) = angle.to_radians().sin_cos();
                body["anchors"]["body"]["out"] = json!([sin, cos, 0]);
                let changed = held(&cast, s.clone(), "perturbed");
                let b = &changed.at(0.5).people[0];
                for f in Finger::ALL {
                    let pad = |p: &heaven_anim::Posed| {
                        let wrist = p.bone(h.arm[side].end);
                        wrist.turn.conjugate() * (grasp::pad(h, p, side, f).at - wrist.at)
                    };
                    let angles = |p: &heaven_anim::Posed| {
                        let q = anatomy::finger(h, p, side, f).unwrap();
                        [q.bends, q.leans, q.middle, q.last]
                    };
                    let step = angles(a).into_iter().zip(angles(b)).map(|(x, y)| (x - y).abs()).fold(0., f32::max);
                    let slip = pad(a).distance(pad(b));
                    // On the thick boxes the palm rolls over the corner.
                    // The pads at the end of that arc have further to go.
                    let travel = if thick == 67 { 0.003_f32.max(extra * 0.0025) } else { 0.003 };
                    assert!(step < 6. && slip < travel, "{hand} {width}x{thick} +{extra} mm, {angle} degrees, {f:?} {step} {slip}");
                }
            }
        }
    }
}

#[test]
fn the_lower_fingers_and_thumb_hold_a_short_case_without_a_hint() {
    let mut scene: serde_json::Value = serde_json::from_str(include_str!("../../heaven-bench/scenes/flip_lid.json")).unwrap();
    scene["acts"].as_array_mut().unwrap().truncate(2);
    let take = scene["acts"][0].as_object_mut().unwrap();
    take.remove("palm");
    take.insert("grip".into(), json!({"palm":["thumb","ring","little"]}));
    for scale in [0.85, 1., 1.18] {
        for turned in [false, true] {
            held(&person(scale, turned), scene.clone(), "low grip");
        }
    }
}

#[test]
fn the_pads_face_the_surface_even_at_a_rim() {
    use heaven_anim::{
        clear::{self, Pill},
        grasp,
    };
    let mut cone = Vec::new();
    for i in 0..12 {
        let angle = i as f32 * std::f32::consts::TAU / 12.;
        for (r, z) in [(0.018, -0.08), (0.038, 0.08)] {
            cone.push([r * angle.cos(), r * angle.sin(), z]);
        }
    }
    for hand in ["left", "right"] {
        for turned in [false, true] {
            for (scale, width, thick, hull) in [
                (0.85, 15, 70, json!({"box":[0.0075,0.035,0.10]})),
                (1., 0, 56, json!({"tight":cone})),
                (1.25, 0, 50, json!({"round":[0.025,0.08]})),
                (1., 0, 40, json!({"ball":0.02})),
            ] {
                let cast = person(scale, turned);
                let mut s = scene(hand, width, thick, scale);
                if hull.get("ball").is_some() {
                    s["props"]["object"]["is"]["anchors"]["body"]["long"] = json!(0.);
                    s["acts"][0]["grip"]["palm"] = json!(["thumb", "index", "middle", "ring"]);
                }
                s["props"]["object"]["is"]["solids"][0]["hull"] = hull;
                let label = format!("{hand} {scale} {turned} {width}x{thick}");
                let p = held(&cast, s, &label);
                let g = &p.grasps[0];
                let sheet = p.props.sheet(g.prop);
                let (solid, part) = &sheet.solids()[0];
                for t in [0.1, 0.5, 0.7] {
                    let now = p.at(t);
                    let place = Place::new(solid.at, solid.turn).within(&now.props[g.prop].part(sheet, *part));
                    for f in g.grip.fingers().iter() {
                        let pad = grasp::pad(&cast.0, &now.people[g.who], g.side, f);
                        // At a rim, the nearest point to the bone can be on a
                        // different face from the one the skin actually touches.
                        for at in [pad.at, pad.at - pad.out * pad.deep] {
                            let normal = clear::between(&Pill::new(at, at, 0.), &solid.hull, &place).out;
                            let angle = pad.out.angle_between(-normal).to_degrees();
                            assert!(angle <= 60., "{label} {f:?} at {t}s faces {angle} degrees away");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_thumb_wraps_a_handle_beside_the_index() {
    use heaven_anim::{clear::HandShape, grasp, hold::Finger};
    for (scale, turned) in [(0.85, false), (1., true), (1.18, false)] {
        let cast = person(scale, turned);
        let h = &cast.0;
        for hand in ["left", "right"] {
            for (width, thick, hull) in [
                (0, 30, json!({"round":[0.015,0.08]})),
                (0, 50, json!({"pill":[0.025,0.07]})),
                (30, 20, json!({"box":[0.015,0.01,0.10]})),
                (
                    50,
                    32,
                    json!({"tight":[
                        [-0.025,-0.01,-0.08],[-0.025,0.01,-0.08],[0.025,-0.01,-0.08],[0.025,0.01,-0.08],
                        [-0.025,-0.022,0.08],[-0.025,0.022,0.08],[0.025,-0.022,0.08],[0.025,0.022,0.08]
                    ]}),
                ),
            ] {
                let mut s = scene(hand, width, thick, scale);
                s["props"]["object"]["is"]["solids"][0]["hull"] = hull;
                let label = format!("{hand} {scale} {width}x{thick}");
                let p = held(&cast, s, &label);
                let side = p.grasps[0].side;
                let wrist = h.arm[side].end;
                for t in [0.1, 0.5, 0.7] {
                    let now = p.at(t);
                    let posed = &now.people[0];
                    let frame = now.props[0].place;
                    let axis = frame.turn * Vec3::Z;
                    let palm = posed.bone(wrist).at + h.turned(posed, wrist) * grasp::middle(h, side);
                    let index = grasp::pad(h, posed, side, Finger::Index).at;
                    let thumb = grasp::pad(h, posed, side, Finger::Thumb).at;
                    let radial = |at: Vec3| (at - frame.at).reject_from_normalized(axis);
                    let angle = radial(palm).angle_between(radial(thumb)).to_degrees();
                    let width = 2. * HandShape::of(h, posed, side).finger(Finger::Index)[0].radius;
                    let high = (thumb - index).dot(axis);
                    assert!(angle >= 90. && high.abs() <= width, "{label} at {t}s, {angle} degrees round, {high} m above index of width {width} m");
                }
            }
        }
    }
}
