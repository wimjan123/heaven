//! Where the hands, the box and the rod really are, also between the keys of a score.
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, mannequin,
    prop::{Mark, Parent, Somebody, Stage},
};
use heaven_clip::{
    scene::{Act, Bodies, Budget, Played, Scene, Start, play},
    score::Side,
};

fn scene() -> Scene {
    serde_json::from_str(include_str!("../../heaven-bench/scenes/pinch_from_box.json")).unwrap()
}
struct Cast;
impl Bodies for Cast {
    fn human(&self, _: &str) -> anyhow::Result<Human> {
        Ok(mannequin::human())
    }
}
struct Odd;
impl Bodies for Odd {
    fn human(&self, _: &str) -> anyhow::Result<Human> {
        Ok(mannequin::human_turned(|i| Quat::from_scaled_axis(Vec3::new((i as f32 * 1.75).sin(), (i as f32 * 0.9).cos(), (i as f32 * 0.52).sin()))))
    }
}

fn extracted(p: &Played) {
    let g = p.grasps[1];
    let track = p.props.track(g.prop);
    let rod = p.props.sheet(g.prop);
    let slot = p.sheathed[0];
    let carrier = p.props.sheet(slot.carrier);
    let line = carrier.at_slot(slot.slot);
    let depth = |t| {
        let m = p.at(t);
        let base = m.props[slot.carrier].place;
        let tail = m.props[g.prop].site(rod, slot.tail).place.at;
        let delta = base.turn.conjugate() * (tail - base.at) - line.at;
        if t < slot.until {
            assert!(delta.reject_from_normalized(line.out).length() < 0.0005);
        }
        -delta.dot(line.out)
    };
    let Start::In { deep, .. } = scene().props["rod"].starts else { panic!("rod needs a slot") };
    assert!((depth(2.4) - deep).abs() < 0.0001);
    assert!(slot.until > 2.5 && slot.until < 3.5);
    for i in 0..=60 {
        let t = 2.5 + (slot.until - 2.5) * i as f32 / 60.0;
        assert!(depth(t + 0.001) <= depth(t) + 1e-5);
    }
    assert!(depth(slot.until) <= 0.0001);
    assert!(depth(3.2) < -0.02);
    assert_eq!(track.parent(3.2), Parent::Hand(g.who, g.side));
    for t in [4.4, 4.75, 5.25, 6.0] {
        assert_eq!(track.parent(t), Parent::Mark(g.who, Mark::Mouth));
        let m = p.at(t);
        let body = &p.people[g.who];
        let stage = [Somebody { human: &body.human, marks: body.marks, posed: &m.people[g.who] }];
        let mouth = stage[..].mark(0, Mark::Mouth);
        let tip = m.props[g.prop].site(rod, rod.anchor("end").unwrap());
        assert!(tip.place.at.distance(mouth.point(Vec3::Y * 0.008)) < 0.0002);
    }
    for a in &p.people {
        assert!(a.report.jump.0 < 1.5, "{:?}", a.report.jump);
    }
    assert!(p.faults.is_empty());
}

#[test]
fn the_rod_leaves_the_box_before_it_turns_and_stays_between_the_lips() {
    let s = scene();
    let first = play(&s, &Cast, &Budget::default()).unwrap();
    extracted(&first);
    let taker = &first.people[1];
    let bent = taker
        .take
        .poses
        .iter()
        .filter(|pose| {
            let h = &taker.human;
            heaven_anim::anatomy::wrist(h, &h.place(pose), heaven_anim::RIGHT).bends.abs() > 45.0
        })
        .count();
    let share = bent as f32 / taker.take.poses.len() as f32;
    assert!(share * first.seconds <= 0.3, "{share:.3} of the take above 45 degrees");
    let again = play(&s, &Cast, &Budget::default()).unwrap();
    assert_eq!(first.contacts, again.contacts);
    for i in 0..2 {
        assert_eq!(first.props.track(i), again.props.track(i));
        for (a, b) in first.people[i].take.poses.iter().zip(&again.people[i].take.poses) {
            assert_eq!(a.bones(), b.bones());
        }
    }
    extracted(&play(&s, &Odd, &Budget::default()).unwrap());
}

#[test]
fn either_hand_and_either_person_can_take_the_rod() {
    for hands in [[Side::Left, Side::Left], [Side::Left, Side::Right], [Side::Right, Side::Left]] {
        let mut s = scene();
        for act in &mut s.acts {
            if let Act::Takes { hand, who, .. } = act {
                *hand = hands[usize::from(who == "taker")];
            }
        }
        extracted(&play(&s, &Cast, &Budget::default()).unwrap());
    }
    let mut s = scene();
    let a = s.people["giver"].clone();
    let b = s.people["taker"].clone();
    let x = s.people.get_mut("giver").unwrap();
    x.at = b.at;
    x.faces = b.faces;
    let x = s.people.get_mut("taker").unwrap();
    x.at = a.at;
    x.faces = a.faces;
    extracted(&play(&s, &Cast, &Budget::default()).unwrap());
}

#[test]
fn the_reach_follows_the_box_at_a_different_distance_or_angle() {
    for delta in [-0.05, 0.05] {
        let mut s = scene();
        s.people.get_mut("taker").unwrap().at.x += delta;
        extracted(&play(&s, &Cast, &Budget::default()).unwrap());
    }
    let base = play(&scene(), &Cast, &Budget::default()).unwrap();
    let frame = base.at(2.3);
    let h = &base.people[1].human;
    let normal = frame.props[0].site(base.props.sheet(0), base.grasps[0].anchor).out();
    let local = h.turned(&frame.people[1], h.chest()).conjugate() * normal;
    for degrees in [-25f32, 25.0] {
        let mut s = scene();
        for act in &mut s.acts {
            if let Act::Goes { prop, out, .. } = act
                && prop == "box"
            {
                *out = Some(Quat::from_rotation_z(degrees.to_radians()) * local.normalize());
            }
        }
        extracted(&play(&s, &Cast, &Budget::default()).unwrap());
    }
}

#[test]
fn a_missed_hand_is_named_and_measured() {
    let mut s = scene();
    s.people.get_mut("taker").unwrap().at.x -= 1.0;
    let err = play(&s, &Cast, &Budget::default()).unwrap_err().to_string();
    assert!(err.contains("giver") && err.contains("right hand") && err.contains("mm") && err.contains("box"), "{err}");
}
use serde_json::{Value, json};

fn small(thing: Value, acts: Value) -> Scene {
    serde_json::from_value(json!({"about":"A simple hold","people":{"a":{"score":{"about":"stand","fps":60,"duration":2.5,"beats":[{"time":0,"intent":"stand"}]}}},"props":{"object":thing},"acts":acts})).unwrap()
}

fn drop_scene(time: f32) -> Scene {
    small(
        json!({"starts":{"lies":{"at":[-0.18,-0.36,1.22]}},
         "is":{"weight":0.012, "feel":[0.5,0.0,2.0], "solids":[{"hull":{"ball":0.004}}],
         "anchors":{"centre":{"at":[0,0,0],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"round":true}}}}),
        json!([{"does":"takes","who":"a","prop":"object","anchor":"centre","hand":"right","grip":{"pinch":["thumb","index"]},"from":0,"goes":0.95},
         {"does":"falls","prop":"object","from":time,"lands":{"at":{"at":[-0.18,-0.36,0.004],"metres":0.015,"degrees":15}}}]),
    )
}

#[test]
fn a_drop_lands_exactly_even_when_the_hand_opens_between_frames() {
    for t in [0.8, 0.80833334] {
        let p = play(&drop_scene(t), &Cast, &Budget::default()).unwrap();
        let track = p.props.track(0);
        assert_eq!(track.parent(t - 0.001), Parent::Hand(0, heaven_anim::RIGHT));
        assert_eq!(track.parent(t), Parent::World);
        assert_eq!(p.at(2.5).props[0].place.at, Vec3::new(-0.18, -0.36, 0.004));
        assert!(p.contacts.iter().any(|c| c.source == 0 && c.from > t));
        assert!(p.contacts.is_sorted_by(|a, b| a.from <= b.from));
    }
}

#[test]
fn two_hands_share_one_track_and_the_first_to_take_it_leads() {
    for swap in [false, true] {
        let mut scene = small(
            json!({"starts":{"lies":{"at":[0,-0.36,1.22]}},
"is":{"weight":0.15,"solids":[{"hull":{"round":[0.004,0.2]},"turn":[0,0.70710677,0,0.70710677]}],
"anchors":{"one":{"at":[-0.16,0,0],"along":[1,0,0],"out":[0,1,0],"round":true,"wide":0.008},
"two":{"at":[0.16,0,0],"along":[1,0,0],"out":[0,1,0],"round":true,"wide":0.008}}}}),
            json!([{"does":"takes","who":"a","hand":"right","prop":"object","anchor":"one","grip":{"pinch":["thumb","index"]},"from":0,"until":if swap {1.38}else{2.5},"goes":1.0},
{"does":"takes","who":"b","hand":"right","prop":"object","anchor":"two","grip":{"pinch":["thumb","index"]},"from":if swap {1.05}else{0.0},"comes":1.0}]),
        );
        let mut b = scene.people["a"].clone();
        b.faces = 180.;
        b.at = Vec3::new(0., -0.72, 0.);
        scene.people.insert("b".into(), b);
        let p = play(&scene, &Cast, &Budget::default()).unwrap();
        let track = p.props.track(0);
        assert_eq!(track.parent(1.37), Parent::Hand(0, heaven_anim::RIGHT));
        assert_eq!(track.parent(1.39), Parent::Hand(usize::from(swap), heaven_anim::RIGHT));
        assert_eq!(p.measure().held_by_nothing.worst, 0.0);
        if !swap {
            // At 25 fps the authored release is halfway through a frame.
            // Only the open-ended grip lasts into the next picture.
            for person in scene.people.values_mut() {
                person.score.fps = 25.;
            }
            let p = play(&scene, &Cast, &Budget::default()).unwrap();
            let last = p.people[0].take.seconds();
            assert_eq!(p.seconds, 2.5);
            assert_eq!(last, 2.52);
            assert_eq!(p.grasps[0].until, p.seconds);
            assert_eq!(p.grasps[1].until, last);
            assert_eq!(p.props.track(0).parent(p.seconds - 0.001), Parent::Hand(0, heaven_anim::RIGHT));
            assert_eq!(p.props.track(0).parent(p.seconds), Parent::Hand(1, heaven_anim::RIGHT));
        }
    }
}

fn case(x: f32, z: f32) -> Scene {
    small(
        json!({"starts":"held","is":{"weight":0.07,
        "solids":[{"hull":{"box":[0.028,0.0115,0.0385]}},
            {"hull":{"box":[0.028,0.0115,0.016]},"at":[0,0,0.055],"part":"lid"}],
        "anchors":{"body":{"at":[0,0,0],"along":[0,0,1],"out":[0,1,0],"wide":0.023,"long":0.05},
         "lip":{"at":[x,0.0115,z],"along":[1,0,0],"out":[0,1,0],"part":"lid"}},
        "joints":{"lid":{"way":"turns","at":[0,-0.0115,0.039],"axis":[1,0,0],"range":[0,1.8],"heavy":0.00006,"snap":{"over":0.22,"pulls":[0.001,0.003]}}}}}),
        json!([{"does":"takes","who":"a","prop":"object","anchor":"body","hand":"right","grip":{"palm":["index","middle","ring","little"]},"from":0},
        {"does":"takes","who":"a","prop":"object","anchor":"lip","hand":"right","grip":{"tip":"thumb"},"from":0.6,"until":1.0666667},
        {"does":"works","prop":"object","joint":"lid","to":0.30,"from":0.9,"until":1.16}]),
    )
}
#[test]
fn a_thumb_flips_the_lid_while_four_fingers_keep_the_case() {
    let p = play(&case(-0.027, 0.062), &Cast, &Budget::default()).unwrap();
    assert!(p.snaps.is_sorted_by(|a, b| a.click.second <= b.click.second));
    assert_eq!(p.snaps[0].click.what, heaven_anim::hinge::Event::Over);
    assert!(p.snaps[0].click.second <= p.grasps[1].until);
    assert_eq!(p.snaps[1].click.what, heaven_anim::hinge::Event::End);
    assert!(p.snaps[1].click.second > p.grasps[1].until);
    assert_eq!(p.at(2.5).props[0].joints[0], 1.8);
    assert_eq!(p.props.track(0).parent(1.1), Parent::Hand(0, heaven_anim::RIGHT));
}

#[test]
fn the_end_of_a_pinch_agrees_at_thirty_sixty_and_a_hundred_twenty_frames_a_second() {
    let mut s = scene();
    let mut reference: Option<heaven_anim::Place> = None;
    for fps in [60., 30., 120.] {
        for person in s.people.values_mut() {
            person.score.fps = fps;
        }
        let p = play(&s, &Cast, &Budget::default()).unwrap();
        assert_eq!(p.fps, fps);
        extracted(&p);
        let at = p.at(p.seconds).props[1].place;
        let old = *reference.get_or_insert(at);
        assert!(at.at.distance(old.at) < 0.001, "{fps} fps moved the rod by {} mm", 1000. * at.at.distance(old.at));
        assert!(at.turn.angle_between(old.turn).to_degrees() < 0.5, "{fps} fps changed the rod's turn");
    }
}

#[test]
fn too_little_rod_above_the_rim_gives_the_missing_clearance() {
    let mut s = scene();
    let Start::In { deep, .. } = &mut s.props.get_mut("rod").unwrap().starts else { panic!("rod needs a slot") };
    *deep = 0.076;
    let err = play(&s, &Cast, &Budget::default()).unwrap_err().to_string();
    assert!(err.contains("stand out") && err.contains("mm") && err.contains("taker right hand") && err.contains("box") && err.contains("rod"), "{err}");
}

fn bench(name: &str) -> Scene {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("heaven-bench").join("scenes").join(format!("{name}.json"));
    Scene::open(&path).unwrap()
}

#[test]
fn the_release_clears_the_thumb_and_the_soft_pieces_land() {
    for name in ["drop_long", "drop_soft"] {
        let scene = bench(name);
        let p = play(&scene, &Cast, &Budget::default()).unwrap();
        assert!(p.contacts.iter().any(|c| c.source == 0 && c.from > p.grasps[0].until));
        let end = p.at(p.seconds);
        if name == "drop_soft" {
            let parts = &end.props[0].pieces;
            assert_eq!(parts.len(), 7);
            assert!(parts.iter().any(|part| part.turn.angle_between(parts[0].turn) > 0.1));
        } else {
            assert_eq!(end.props[0].place.at, Vec3::new(-0.42, -0.24, 0.007));
        }
    }
}

#[test]
fn a_boot_swings_onto_the_toe_then_lowers_the_heel() {
    use heaven_anim::{BodyMass, Touch, hold::Pivot, mass::GRAVITY};
    for name in ["step_in", "prints"] {
        let scene = bench(name);
        let p = play(&scene, &Cast, &Budget::default()).unwrap();
        let body = &p.people[0];
        let h = &body.human;
        assert!(body.report.jump.0 < 3.0, "{name} {:?}", body.report.jump);
        assert!(body.report.slide[1] < 5.0, "{name} {:?}", body.report.slide);
        let residual = BodyMass::standard(h).inverse_dynamics_residual(h, &body.take, GRAVITY);
        let mut free = 0;
        for (frame, touch) in body.take.touches.iter().enumerate() {
            if !touch.has(Touch::BALL[heaven_anim::RIGHT]) {
                free += 1;
                let outside = residual.frames[frame].zmp.unwrap().outside;
                assert!(outside < 0.030, "{name} frame {frame} is {:.1} mm out of balance", outside * 1000.);
            }
        }
        assert!(free >= 27);
        let Act::Steps { from, until, prop, anchor, .. } = scene.acts.last().unwrap() else { panic!("a step") };
        let index = p.names.iter().position(|it| it == prop).unwrap();
        let sheet = p.props.sheet(index);
        for i in 0..=10 {
            let m = p.at(from + (until - from) * i as f32 * 0.1);
            let at = m.props[index].site(sheet, sheet.anchor(anchor).unwrap()).place.at;
            assert!(Pivot::Toe.point(h, &m.people[0], heaven_anim::RIGHT).distance(at) < 0.0005);
        }
        assert!(p.contacts.is_sorted_by(|a, b| a.from <= b.from));
    }
}

#[test]
fn a_finger_that_lifts_before_the_snap_leaves_the_lid_shut_and_that_is_a_fault() {
    let mut scene = case(-0.027, 0.062);
    if let Act::Takes { until, .. } = &mut scene.acts[1] {
        *until = Some(0.956);
    }
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    assert!(!p.snaps.iter().any(|e| e.click.what == heaven_anim::hinge::Event::Over));
    assert!(p.at(2.5).props[0].joints[0] < 0.001);
    let why = play(&scene, &Cast, &Budget::default()).unwrap_err().to_string();
    assert!(why.contains("the lid of object is 0.300 short of 0.3"), "{why}");
}

#[test]
fn nothing_opens_when_nobody_touches_it() {
    let mut scene = case(-0.027, 0.062);
    // Without a snap or a spring only a finger moves it, and that lets go right away.
    let sheet = r#"{"weight":0.07,"solids":[{"hull":{"box":[0.028,0.0115,0.0385]}},{"hull":{"box":[0.028,0.0115,0.016]},"at":[0,0,0.055],"part":"lid"}],
        "anchors":{"body":{"at":[0,0,0],"along":[0,0,1],"out":[0,1,0],"wide":0.023,"long":0.05},"lip":{"at":[-0.027,0.0115,0.062],"along":[1,0,0],"out":[0,1,0],"part":"lid"}},
        "joints":{"lid":{"way":"turns","at":[0,-0.0115,0.039],"axis":[1,0,0],"range":[0,1.8],"heavy":0.00006}}}"#;
    scene.props.get_mut("object").unwrap().is = heaven_asset::Prop::read(sheet).unwrap();
    if let Act::Takes { until, .. } = &mut scene.acts[1] {
        *until = Some(0.95);
    }
    if let Act::Works { to, until, .. } = &mut scene.acts[2] {
        (*to, *until) = (1.6, 2.0);
    }
    let why = play(&scene, &Cast, &Budget::default()).unwrap_err().to_string();
    assert!(why.contains("the lid of object is 1.5") && why.contains("short of 1.6 at 2.00 s"), "{why}");
}

#[test]
fn a_step_that_is_too_far_says_so_once_for_each_foot() {
    for x in [-0.35, -0.45, -0.70] {
        let mut scene = bench("step_in");
        let Start::Lies { at, .. } = &mut scene.props.get_mut("board").unwrap().starts else { panic!("the board lies") };
        at.x = x;
        let why = play(&scene, &Cast, &Budget::default()).unwrap_err().to_string();
        assert!(why.contains(" foot ") || why.contains(" leg ") || why.contains("slides"), "{x}: {why}");
        assert!(why.lines().count() < 9, "{x}: {} lines", why.lines().count());
    }
}

#[test]
fn the_order_in_which_acts_are_written_changes_nothing() {
    let mut scene = drop_scene(1.4);
    let first = scene.acts.iter().find(|it| matches!(it, Act::Takes { .. })).unwrap().clone();
    let mut other = first;
    if let Act::Takes { hand, until, .. } = &mut other {
        (*hand, *until) = (Side::Left, Some(0.6));
    }
    scene.acts.push(other);
    let one = play(&scene, &Cast, &Budget::draft()).unwrap();
    scene.acts.reverse();
    let two = play(&scene, &Cast, &Budget::draft()).unwrap();
    assert_eq!(one.props.track(0), two.props.track(0));
    assert_eq!(one.faults, two.faults);
}

#[test]
fn the_lever_stays_down_while_she_pushes_the_leaf_and_walks_with_it() {
    use heaven_anim::{
        Place,
        clear::{BodyShape, between},
    };
    let p = play(&bench("open_door"), &Cast, &Budget::default()).unwrap();
    let sheet = p.props.sheet(0);
    let lever = sheet.joint("handle").unwrap();
    let leaf = sheet.joint("leaf").unwrap();
    assert!((p.at(2.4).props[0].joints[lever.index()] - 0.6).abs() < 0.001);
    assert!((p.at(4.).props[0].joints[leaf.index()] - 0.7).abs() < 0.001);
    assert!(p.at(3.35).props[0].joints[lever.index()].abs() < 0.001);
    let actor = &p.people[0];
    assert!(actor.report.jump.0 < 3.0, "{:?}", actor.report.jump);
    let h = &actor.human;
    for i in 0..=600 {
        let t = i as f32 / 120.;
        let m = p.at(t);
        let b = &m.people[0];
        let floor = (0..2).flat_map(|k| h.sole(b, k)).map(|at| at.z).fold(f32::INFINITY, f32::min);
        assert!(floor.abs() < 0.010, "at {t:.3} s her feet are {floor:.3} m from the floor");
        let body = BodyShape::of(h, b, actor.marks);
        for (solid, id) in sheet.solids() {
            if *id == Some(leaf) {
                let place = Place::new(solid.at, solid.turn).within(&m.props[0].part(sheet, *id));
                for (part, pill) in body.pills() {
                    assert!(between(pill, &solid.hull, &place).meters >= 0.0, "{part:?} crosses the leaf at {t:.3} s");
                }
            }
        }
    }
}

struct Hands(f32);
impl Bodies for Hands {
    fn human(&self, _: &str) -> anyhow::Result<Human> {
        let h = mannequin::human();
        let names = h.skeleton.names().to_vec();
        let mut rest = h.skeleton.rest();
        for &bone in h.fingers.iter().flatten().flatten() {
            rest.bone(bone).at *= self.0;
        }
        let parents = (0..names.len()).map(|i| h.skeleton.parent(i as u16)).collect();
        Human::of(&heaven_anim::Skeleton::new(names, parents, rest.bones().to_vec())?)
    }
}

#[test]
fn the_free_fingers_curl_in_order_and_leave_room_for_the_lid() {
    use heaven_anim::{anatomy, grasp, hold::Finger};
    let p = play(&scene(), &Cast, &Budget::default()).unwrap();
    let g = p.grasps[1];
    let h = &p.people[g.who].human;
    for t in [2.4, 2.8, 3.5] {
        let now = p.at(t);
        let [middle, ring, little] = [Finger::Middle, Finger::Ring, Finger::Little].map(|f| anatomy::finger(h, &now.people[g.who], g.side, f).unwrap().middle);
        assert!(middle > 30. && middle < ring && ring < little, "{t}: {middle}, {ring}, {little}");
    }

    let p = play(&bench("flip_lid"), &Cast, &Budget::default()).unwrap();
    let g = p.grasps[0];
    let pad = |t, f| {
        let now = p.at(t);
        let case = now.props[g.prop].place;
        case.turn.conjugate() * (grasp::pad(&p.people[g.who].human, &now.people[g.who], g.side, f).at - case.at)
    };
    for t in [0.5, 5.] {
        assert!(pad(t, Finger::Thumb).z < 0.045);
        assert!(pad(t, Finger::Index).x.abs() < 0.022);
    }
    assert!(pad(1.5, Finger::Index).x < -0.035);
    assert!(pad(1.8, Finger::Thumb).distance(pad(1.6, Finger::Thumb)) > 0.01);
}

#[test]
fn the_same_palm_hint_works_in_a_mirror() {
    let mut scene: Value = serde_json::from_str(include_str!("../../heaven-bench/scenes/flip_lid.json")).unwrap();
    let reflect = |v: &mut Value| v[0] = json!(-v[0].as_f64().unwrap());
    let case = &mut scene["props"]["case"]["is"];
    for solid in case["solids"].as_array_mut().unwrap() {
        reflect(&mut solid["at"]);
    }
    for anchor in case["anchors"].as_object_mut().unwrap().values_mut() {
        for key in ["at", "out", "along"] {
            reflect(&mut anchor[key]);
        }
    }
    for joint in case["joints"].as_object_mut().unwrap().values_mut() {
        reflect(&mut joint["at"]);
        joint["axis"][1] = json!(-joint["axis"][1].as_f64().unwrap());
    }
    for act in scene["acts"].as_array_mut().unwrap() {
        if act["does"] == "takes" {
            act["hand"] = json!("right");
        } else if act["does"] == "goes" {
            reflect(&mut act["to"]["chest"]["off"]);
            reflect(&mut act["out"]);
        }
    }
    for beat in scene["people"]["one"]["score"]["beats"].as_array_mut().unwrap() {
        reflect(&mut beat["gaze"]);
    }
    let measure = |s| play(&s, &Cast, &Budget::default()).unwrap().measure();
    let left = measure(bench("flip_lid"));
    let right = measure(serde_json::from_value(scene).unwrap());
    for (a, b) in [(left.pad_off, right.pad_off), (left.pad_slip, right.pad_slip), (left.through, right.through)] {
        assert!((a.worst - b.worst).abs() < 0.01, "{a:?} vs {b:?}");
    }
}

#[test]
fn one_hand_opens_the_lid_rolls_the_wheel_and_pushes_the_lid_shut() {
    use heaven_anim::{
        grasp,
        hinge::Event,
        hold::{Finger, Grip},
    };
    let s = bench("flip_lid");
    for cast in [&Hands(0.9) as &dyn Bodies, &Cast, &Odd, &Hands(1.1)] {
        let p = play(&s, cast, &Budget::default()).unwrap();
        let case = p.props.sheet(0);
        let lid = case.joint("lid").unwrap().index();
        let wheel = case.joint("wheel").unwrap().index();
        let clicks = p.snaps.iter().filter(|e| e.click.what == Event::Over).collect::<Vec<_>>();
        assert_eq!(clicks.len(), 2);
        let grip = p.grasps[0];
        let h = &p.people[grip.who].human;
        assert!(grip.grip.fingers().has(Finger::Ring) && grip.grip.fingers().has(Finger::Little));
        for (i, f) in [Finger::Thumb, Finger::Thumb, Finger::Index].into_iter().enumerate() {
            let g = p.grasps[i + 1];
            assert_eq!(g.side, grip.side);
            assert_eq!(g.grip, Grip::Tip(f));
            if i != 1 {
                let snap = clicks[i / 2].click.second;
                assert!((g.from..=g.until).contains(&snap));
            }
            // Measure the specified point on the moving part, not just how
            // close the finger came to any surface of the same thing.
            for j in 0..=80 {
                let t = g.from + (g.until - g.from) * j as f32 / 80.;
                let m = p.at(t);
                let pad = grasp::pad(h, &m.people[g.who], g.side, f);
                let distance = pad.at.distance(m.props[0].site(case, g.anchor).place.at);
                assert!(distance < 0.002, "{f:?} {} mm at {t}s", distance * 1000.);
            }
        }
        assert!((p.at(2.).props[0].joints[lid] - 2.3).abs() < 0.001);
        assert!((p.at(2.6).props[0].joints[wheel] - 1.5).abs() < 0.001);
        assert!(p.at(4.5).props[0].joints[lid].abs() < 0.001);
        // The middle finger rests beside the case throughout the presses.
        // At rest the thumb and index curl too, even with no pressure on them.
        for t in [0.5, 1.8, 3.0, 4.8] {
            let frame = p.at(t);
            let digit = |f| heaven_anim::anatomy::finger(h, &frame.people[grip.who], grip.side, f).unwrap();
            let thumb = digit(Finger::Thumb);
            assert!(thumb.bends > 12. && thumb.middle > 12. && thumb.last > 12., "{t}: {thumb:?}");
            assert!(digit(Finger::Index).middle > 35.);
            assert!(digit(Finger::Middle).middle > 40.);
        }
        let mut last = None;
        for i in 0..=(120.0 * p.seconds) as usize {
            let at = p.at(i as f32 / 120.);
            let body = at.props[0].place;
            let points = grasp::tips(h, &at.people[grip.who], grip.side).map(|point| body.turn.conjugate() * (point - body.at));
            if let Some(old) = last {
                for (j, (a, b)) in points.into_iter().zip(old).enumerate() {
                    let allowed = if j < 2 { 0.008 } else { 0.00005 };
                    assert!(a.distance(b) < allowed, "finger {j} moved {} mm at tick {i}", a.distance(b) * 1000.);
                }
            }
            last = Some(points);
        }
    }
}

fn steady_turn(p: &Played) -> [f32; 2] {
    let report = p.measure();
    assert_eq!(report.reach_peaks.worst, 1., "{report}");
    assert!(report.wrist_step.worst < 4.5, "{report}");
    [report.wrist_step.worst, report.reach_jerk.worst]
}

#[test]
fn a_small_change_of_the_box_keeps_the_same_smooth_turn() {
    use heaven_clip::scene::Goal;
    let base = play(&scene(), &Cast, &Budget::default()).unwrap();
    let at = base.at(2.3);
    let h = &base.people[1].human;
    let normal = at.props[0].site(base.props.sheet(0), base.grasps[0].anchor).out();
    let local = h.turned(&at.people[1], h.chest()).conjugate() * normal;
    let reference = steady_turn(&base);
    for (fps, mm, deg) in [(30., 0.1, 0.), (60., 0.5, 0.), (120., 2., 0.), (30., 10., 0.), (120., 0., 0.5), (60., 0., 3.)] {
        let mut s = scene();
        for p in s.people.values_mut() {
            p.score.fps = fps;
        }
        let Act::Goes { to: Goal::Chest { off, .. }, out, .. } = &mut s.acts[1] else { panic!("the box is offered at chest height") };
        off.x += mm * 0.001;
        if deg != 0.0 {
            *out = Some(Quat::from_rotation_z(f32::to_radians(deg)) * local.normalize());
        }
        let made = play(&s, &Cast, &Budget::default()).unwrap();
        let metrics = steady_turn(&made);
        for (a, b) in reference.into_iter().zip(metrics) {
            assert!(a.max(b) < 1.25 * a.min(b), "{fps} fps, {mm} mm, {deg} degrees: {reference:?} became {metrics:?}");
        }
    }
}

#[test]
fn what_begins_between_lips_can_be_taken_out_or_dropped() {
    let rod = json!({"starts":"held","is":{"weight":0.001,"solids":[{"hull":{"round":[0.004,0.042]}}],
        "anchors":{"end":{"at":[0,0,0.042],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"round":true},
         "neck":{"at":[0,0,-0.02],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"long":0.012,"round":true}}}});
    let falls =
        small(rod.clone(), json!([{"does":"lips","who":"a","prop":"object","anchor":"end","from":0,"until":1.0},{"does":"falls","prop":"object","from":1.0}]));
    let p = play(&falls, &Cast, &Budget::default()).unwrap();
    assert_eq!(p.props.track(0).parent(0.5), Parent::Mark(0, Mark::Mouth));
    assert!(p.at(2.4).props[0].place.at.z < 0.02, "it lies on the ground");
    let taken = small(
        rod,
        json!([{"does":"lips","who":"a","prop":"object","anchor":"end","from":0,"until":1.3},
         {"does":"takes","who":"a","prop":"object","anchor":"neck","hand":"right","grip":{"pinch":["thumb","index"]},"from":1.2}]),
    );
    let p = play(&taken, &Cast, &Budget::draft()).unwrap();
    assert_eq!(p.props.track(0).parent(2.0), Parent::Hand(0, heaven_anim::RIGHT));
    assert_eq!(p.measure().lost.worst, 0.0);
}

#[test]
fn a_step_is_the_same_at_a_slow_rate_and_nobody_steps_on_what_still_falls() {
    let mut scene = bench("step_in");
    scene.people.values_mut().for_each(|it| it.score.fps = 24.0);
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    assert!(!p.faults.iter().any(|it| it.contains("from where it steps")), "{:?}", p.faults);

    let mut scene = bench("drop_long");
    scene.acts.push(
        serde_json::from_value(
            json!({"does":"steps","who":"one","foot":"right","prop":"board","anchor":"grip","pivot":"toe","from":1.5,"until":1.7,"lifts":0.2}),
        )
        .unwrap(),
    );
    let why = play(&scene, &Cast, &Budget::default()).unwrap_err().to_string();
    assert!(why.contains("while it still falls"), "{why}");
}

#[test]
fn the_pad_follows_the_lid_through_a_release_between_frames() {
    use heaven_anim::{grasp, hold::Grip};
    for (fps, size) in [(30., 0.85), (30., 1.15), (60., 1.18), (120., 1.10)] {
        let mut scene = bench("flip_lid");
        for person in scene.people.values_mut() {
            person.score.fps = fps;
        }
        let p = play(&scene, &Hands(size), &Budget::default()).unwrap();
        assert_eq!(p.fps, fps);
        for g in &p.grasps {
            let Grip::Tip(f) = g.grip else { continue };
            let human = &p.people[g.who].human;
            for step in 0..=80 {
                let t = g.from + (g.until - g.from) * step as f32 / 80.;
                let b = p.at(t);
                let pad = grasp::pad(human, &b.people[g.who], g.side, f);
                let goal = b.props[g.prop].site(p.props.sheet(g.prop), g.anchor);
                let mm = 1000. * pad.at.distance(goal.place.at);
                assert!(mm < 2., "{fps} fps, {size} hand, {f:?} missed by {mm} mm at {t} s");
            }
        }
    }
}

#[test]
fn a_thumb_can_hold_the_case_when_it_does_not_press_the_lid() {
    use serde_json::json;
    let mut raw: serde_json::Value = serde_json::from_str(include_str!("../../heaven-bench/scenes/flip_lid.json")).unwrap();
    raw["acts"].as_array_mut().unwrap().truncate(2);
    raw["acts"][0]["grip"] = json!({"palm":["thumb","ring","little"]});
    for hint in [[0.004, 0.0135], [0.008, 0.015]] {
        raw["acts"][0]["palm"]["at"] = json!(hint);
        let scene: Scene = serde_json::from_value(raw.clone()).unwrap();
        let p = play(&scene, &Cast, &Budget::default()).unwrap();
        assert!(p.measure().pad_slip.worst < 0.01);
    }
}

#[test]
fn a_press_too_far_from_the_palm_reports_the_missed_anchor() {
    let mut raw: serde_json::Value = serde_json::from_str(include_str!("../../heaven-bench/scenes/flip_lid.json")).unwrap();
    raw["props"]["case"]["is"]["anchors"]["top"]["at"] = serde_json::json!([0.18, 0.006, 0.15]);
    let scene: Scene = serde_json::from_value(raw).unwrap();
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    assert!(
        p.faults.iter().any(|message| message.contains("one on case at 3.") && message.contains("left fingers") && message.contains("mm off")),
        "{:?}",
        p.faults
    );
}

fn standing(x: f32, y: f32, faces: f32, fps: f32, duration: f32) -> Value {
    json!({"at":[x,y,0],"faces":faces,"score":{"about":"stand","fps":fps,"duration":duration,"beats":[
        {"time":0,"intent":"stand","contacts":[
            {"part":"left_foot","at":[0.1,0.02,0],"friction":0.75,"start":0,"end":duration},
            {"part":"right_foot","at":[-0.1,0.02,0],"friction":0.75,"start":0,"end":duration}
        ]}
    ]}})
}

#[test]
fn a_raised_free_hand_faces_the_way_the_score_says() {
    use heaven_anim::{RIGHT, grasp};
    let mut person = standing(0., 0., 30., 60., 3.);
    person["score"]["beats"].as_array_mut().unwrap().push(json!({
        "time":1.2,"intent":"Shield a flame","targets":[{
            "part":{"hand":"right"},"at":[-0.05,-0.3,1.35],"anticipation":0.8,"follow_through":0.5,
            "facing":[[0,-0.8,0.6],[0.6,0.48,0.64]]
        }]
    }));
    let mut scene: Scene = serde_json::from_value(json!({"about":"Shield","people":{"one":person}})).unwrap();
    let p = play(&scene, &Cast, &Budget::default()).unwrap();
    let h = &p.people[0].human;
    let now = p.at(1.2);
    let at = &now.people[0];
    let turn = Quat::from_rotation_z(30_f32.to_radians());
    let (palm, normal) = grasp::palm(h, at, RIGHT);
    let fingers = h.turned(at, h.arm[RIGHT].end) * grasp::ways(h, RIGHT)[0];
    assert!(palm.distance(turn * Vec3::new(-0.05, -0.3, 1.35)) < 0.001);
    assert!(normal.dot(turn * Vec3::new(0.6, 0.48, 0.64)) > 0.999);
    assert!(fingers.dot(turn * Vec3::new(0., -0.8, 0.6)) > 0.999);
    assert_eq!(p.measure().wrist.worst, 0.);

    let score = &mut scene.people.get_mut("one").unwrap().score;
    score.beats[1].targets[0].facing = Some([Vec3::Z, Vec3::Z]);
    assert!(score.compile().is_err());
}

#[test]
fn the_spare_fingers_clear_the_table_and_the_retreat_clears_a_neighbour() {
    for (hand, sign) in [("left", 1.), ("right", -1.)] {
        let x = 0.15 * sign;
        let pinch = json!({"pinch":["thumb","index"]});
        let palm = json!({"palm":["thumb","index","middle","ring","little"]});
        for (hull, grip, z, width) in [
            (json!({"ball":0.02}), pinch.clone(), 1.16, 0.04),
            (json!({"round":[0.005,0.12]}), pinch, 1.26, 0.01),
            (json!({"round":[0.02,0.12]}), palm, 1.26, 0.04),
        ] {
            let mut people = json!({"a":standing(0.,0.,0.,60.,2.)});
            if width < 0.02 {
                people["b"] = standing(sign * 0.56, 0., 0., 60., 2.);
            }
            let mut anchor = json!({"at":[0,0,0],"along":[0,0,1],"out":[1,0,0],"wide":width,"round":true});
            if grip.get("palm").is_some() {
                anchor["out"] = json!([sign, 0, 0]);
                anchor["long"] = json!(0.12);
            }
            let scene: Scene = serde_json::from_value(json!({
                "about":"Take hold of the object on the table and let go.",
                "people":people,
                "props":{
                    "table":{"starts":{"lies":{"at":[x,-0.35,0.57]}},"is":{"weight":20,"solids":[{"hull":{"box":[0.15,0.15,0.57]}}]}},
                    "object":{"starts":{"lies":{"at":[x,-0.35,z]}},"is":{"weight":0.01,"solids":[{"hull":hull}],"anchors":{"centre":anchor}}}
                },
                "acts":[{"does":"takes","who":"a","hand":hand,"prop":"object","anchor":"centre","grip":grip,"from":1.15,"until":1.35,"goes":0.65}]
            }))
            .unwrap();
            play(&scene, &Cast, &Budget::default()).unwrap_or_else(|e| panic!("{hand} {hull}: {e}"));
        }
    }
}

fn relay(distance: f32, mirror: bool, backwards: bool) -> Scene {
    let (sign, first, last) = if mirror { (-1., "left", "right") } else { (1., "right", "left") };
    let faces = if backwards { -90. * sign } else { 90. * sign };
    let middle = if backwards { -0.35 } else { 0.30 };
    let anchor = |z: f32| json!({"at":[0,0,z],"along":[0,0,1],"out":[1,0,0],"wide":0.01,"round":true});
    let pinch = json!({"pinch":["thumb","index"]});
    let send =
        |x: f32, z: f32, start: f32| json!({"does":"goes","prop":"rod","anchor":"mid","to":{"world":{"at":[x*sign,-0.15,z]}},"from":start,"until":start+1.});
    serde_json::from_value(json!({
        "about":"Pass the rod from hand to hand.",
        "people":{
            "a":standing(-sign*distance,0.,faces,30.,6.),
            "b":standing(0.,middle,0.,30.,6.),
            "c":standing(sign*distance,0.,-faces,30.,6.)
        },
        "props":{"rod":{"starts":"held","is":{"weight":0.15,"solids":[{"hull":{"round":[0.005,0.21]}}],
            "anchors":{"low":anchor(-0.145),"mid":anchor(0.),"high":anchor(0.145)}}}},
        "acts":[
            {"does":"takes","who":"a","hand":first,"prop":"rod","anchor":"low","grip":pinch,"from":0,"until":2.2,"goes":0.6},
            send(-0.15,1.15,0.3),
            {"does":"takes","who":"b","hand":first,"prop":"rod","anchor":"mid","grip":pinch,"from":1.8,"until":4.2,"comes":0.6,"goes":0.6},
            send(0.15,1.15,2.4),
            {"does":"takes","who":"c","hand":last,"prop":"rod","anchor":"high","grip":pinch,"from":3.8,"comes":0.6},
            send(0.35,1.20,4.4)
        ]
    }))
    .unwrap()
}

#[test]
fn the_rod_passes_between_three_people_facing_each_other() {
    for mirror in [false, true] {
        for distance in [0.55, 0.6] {
            let p = play(&relay(distance, mirror, false), &Cast, &Budget::default()).unwrap();
            for (who, time) in [2., 4., 5.].into_iter().enumerate() {
                assert_eq!(p.props.track(0).parent(time), Parent::Hand(who, p.grasps[who].side));
            }
        }
    }
    let Err(e) = play(&relay(0.5, false, true), &Cast, &Budget::default()) else { panic!("the rod went through a body") };
    assert!(e.to_string().contains("trunk"), "{e}");
}

#[test]
fn a_foot_steps_in_without_touching_the_sides_at_any_rate() {
    std::thread::scope(|scope| {
        for (name, fps) in ["step_in", "prints"].into_iter().flat_map(|name| [24.0f32, 25.0, 30.0, 48.0, 60.0, 120.0].map(|fps| (name, fps))) {
            scope.spawn(move || {
                let mut scene = bench(name);
                scene.people.values_mut().for_each(|it| it.score.fps = fps);
                let p = play(&scene, &Cast, &Budget::draft()).unwrap();
                let report = p.measure();
                assert!(report.body.worst < 3.0, "{name} at {fps}: {:?}", report.body);
                assert_eq!(report.held_by_nothing.worst, 0.0, "{name} at {fps}: {:?}", report.held_by_nothing);
                assert!(p.people[0].report.slide[1] < 10.0 && !p.faults.iter().any(|it| it.contains("foot")), "{name} at {fps}: {:?}", p.faults);
            });
        }
    });
}

struct Pair {
    giver: f32,
    taker: f32,
}
impl Pair {
    fn scale(&self, who: &str) -> f32 {
        if who == "giver" { self.giver / 1.68 } else { self.taker / 1.68 }
    }
}
impl Bodies for Pair {
    fn human(&self, who: &str) -> anyhow::Result<Human> {
        let h = mannequin::human();
        let skeleton = &h.skeleton;
        let mut rest = skeleton.rest();
        for i in 0..skeleton.len() {
            rest.bone(i as u16).at *= self.scale(who);
        }
        let parents = (0..skeleton.len()).map(|i| skeleton.parent(i as u16)).collect();
        Human::of(&heaven_anim::Skeleton::new(skeleton.names().to_vec(), parents, rest.bones().to_vec())?)
    }
    fn marks(&self, who: &str) -> heaven_anim::prop::Marks {
        let mut marks = heaven_anim::prop::Marks::default();
        marks.mouth *= self.scale(who);
        marks
    }
}

#[test]
fn the_box_tips_only_as_far_as_the_wrist_needs_for_a_tall_partner() {
    let s = scene();
    for (giver, taker) in [(1.95, 1.95), (1.5, 1.95), (1.95, 1.5)] {
        let p = play(&s, &Pair { giver, taker }, &Budget::default()).unwrap();
        extracted(&p);
        let sample = p.at(1.7);
        let up = sample.props[0].place.turn * Vec3::Z;
        let carried = p.at(0.3 - 1. / p.people[0].take.fps).props[0].place.turn * Vec3::Z;
        let tilt = up.angle_between(carried).to_degrees();
        assert!(tilt < 30.1, "{giver} to {taker}: {tilt}");
        if giver < taker {
            assert!(tilt > 1.);
        } else if giver == taker {
            assert!(up.distance(carried) < 0.0001, "{carried:?} {up:?}");
        }
        let a = &p.people[0];
        for i in 1..=1440 {
            let now = p.at(i as f32 / 240.);
            let wrist = heaven_anim::anatomy::wrist(&a.human, &now.people[0], p.grasps[0].side);
            assert!(a.limits.beyond_wrist(&wrist) < 0.001, "{giver} to {taker} at sample {i}: {wrist:?}");
        }
    }
}

#[test]
fn the_same_seven_scenes_work_at_film_and_display_rates() {
    std::thread::scope(|scope| {
        for rates in [[24., 120.], [25., 60.], [30., 48.]] {
            scope.spawn(move || {
                for fps in rates {
                    for name in ["pinch_from_box", "flip_lid", "open_door", "drop_long", "drop_soft", "step_in", "prints"] {
                        let mut scene = bench(name);
                        for person in scene.people.values_mut() {
                            person.score.fps = fps;
                        }
                        let check = |scene: &Scene| {
                            let played = play(scene, &Cast, &Budget::default()).unwrap_or_else(|e| panic!("{name} at {fps} fps on {:?}: {e:#}", scene.ground));
                            let last = played.people[0].take.seconds();
                            for i in 0..played.props.len() {
                                let track = played.props.track(i);
                                assert!((track.frames() - 1) as f32 / track.fps() <= last + 1e-5);
                            }
                        };
                        check(&scene);
                        if name == "drop_soft" {
                            for ground in ["powder_snow", "cushion"] {
                                scene.ground = Some(ground.into());
                                check(&scene);
                            }
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn a_later_thumb_press_leaves_the_earlier_palm_closed() {
    let all = json!({"palm":["thumb","index","middle","ring","little"]});
    let scene: Scene = serde_json::from_value(json!({
        "about":"The thumb on the side will later press the top",
        "people":{"a":standing(0.,0.,0.,60.,3.)},
        "props":{"box":{"starts":"held","is":{"weight":0.05,
            "solids":[{"hull":{"box":[0.028,0.0115,0.0385]}}],
            "anchors":{
              "side":{"at":[0,0,0],"along":[0,0,1],"out":[0,1,0],"wide":0.023,"long":0.05},
              "top":{"at":[0,0,0.0385],"along":[1,0,0],"out":[0,0,1]}}}}},
        "acts":[
            {"does":"takes","who":"a","hand":"right","prop":"box","anchor":"side","grip":all,"from":0,"until":1,"goes":0.3},
            {"does":"takes","who":"a","hand":"left","prop":"box","anchor":"side","grip":all,"from":0.8,"comes":0.3},
            {"does":"takes","who":"a","hand":"right","prop":"box","anchor":"top","grip":{"tip":"thumb"},"from":1.6,"until":2.4,"comes":0.3,"goes":0.3}
        ]
    }))
    .unwrap();
    // Two full palms cannot occupy the same surface in the handover.
    // The later misses must not change the first contact.
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    let g = p.grasps[0];
    for i in 0..=120 {
        let now = p.at(i as f32 / 120.);
        let pad = heaven_anim::grasp::pad(&p.people[0].human, &now.people[0], g.side, heaven_anim::hold::Finger::Thumb);
        let gap = heaven_anim::handling::pad_gap(&pad, p.props.sheet(g.prop), &now.props[g.prop], g.anchor);
        assert!(gap.abs() < 0.002, "{i}: {gap}");
    }
}
#[test]
fn what_the_receiver_does_later_cannot_change_the_givers_retreat() {
    let anchor = |z: f32| json!({"at":[0,0,z],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"round":true});
    let mut scene:Scene=serde_json::from_value(json!({
        "about":"Pass the rod before it is raised or dropped",
        "people":{"a":standing(0.,0.,0.,60.,4.5),"b":standing(0.,-0.72,180.,60.,4.5)},
        "props":{"rod":{"starts":"held","is":{"weight":0.005,"solids":[{"hull":{"round":[0.004,0.06]}}],
            "anchors":{"low":anchor(-0.04),"mid":anchor(0.),"high":anchor(0.03),"end":anchor(0.06)}}}},
        "acts":[
            {"does":"takes","who":"a","hand":"right","prop":"rod","anchor":"low","grip":{"pinch":["thumb","index"]},"from":0,"until":1.4,"goes":0.6},
            {"does":"goes","prop":"rod","anchor":"mid","to":{"world":{"at":[0,-0.36,1.2]}},"from":0.2,"until":0.8},
            {"does":"takes","who":"b","hand":"right","prop":"rod","anchor":"high","grip":{"pinch":["thumb","index"]},"from":1.1,"until":3.5,"comes":0.6,"goes":0.6}
        ]
    })).unwrap();
    let reference = play(&scene, &Cast, &Budget::draft()).unwrap();
    for extra in [
        json!([{"does":"falls","prop":"rod","from":3.5}]),
        json!([{"does":"goes","prop":"rod","anchor":"end","to":{"mouth":{"who":"b"}},"from":2.2,"until":3.4,"along":[0,1,0]},
        {"does":"lips","who":"b","prop":"rod","anchor":"end","from":3.45}]),
    ] {
        scene.acts.truncate(3);
        scene.acts.extend(serde_json::from_value::<Vec<Act>>(extra).unwrap());
        let next = play(&scene, &Cast, &Budget::default()).unwrap();
        let h = &next.people[0].human;
        for i in 84..=120 {
            let t = i as f32 / 60.;
            let a = reference.at(t);
            let b = next.at(t);
            let right = heaven_anim::RIGHT;
            assert_eq!(a.people[0].bone(h.arm[right].end), b.people[0].bone(h.arm[right].end), "{t}");
            assert_eq!(heaven_anim::grasp::tips(h, &a.people[0], right), heaven_anim::grasp::tips(h, &b.people[0], right), "{t}");
        }
    }
}
#[test]
fn the_middle_finger_missing_a_button_does_not_move_the_rod() {
    let mut scene: Scene = serde_json::from_value(json!({
        "about":"The middle finger reaches while the thumb and index hold a rod",
        "people":{"a":standing(0.,0.,0.,60.,3.)},
        "props":{
            "rod":{"starts":"held","is":{"weight":0.01,"solids":[{"hull":{"round":[0.004,0.04]}}],
              "anchors":{"mid":{"at":[0,0,0],"along":[0,0,1],"out":[1,0,0],"wide":0.008,"round":true}}}},
            "button":{"starts":{"lies":{"at":[-0.15,-0.35,1.10]}},"is":{"weight":0.1,"solids":[{"hull":{"box":[0.02,0.02,0.02]}}],
              "anchors":{"top":{"at":[0,0,0.02],"along":[1,0,0],"out":[0,0,1]}}}}
        },
        "acts":[
            {"does":"takes","who":"a","hand":"right","prop":"rod","anchor":"mid","grip":{"pinch":["thumb","index"]},"from":0},
            {"does":"takes","who":"a","hand":"right","prop":"button","anchor":"top","grip":{"tip":"middle"},"from":1,"until":2,"comes":0.4,"goes":0.4}
        ]
    }))
    .unwrap();
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    assert!(p.faults.iter().any(|e| e.contains("a on button") && e.contains("mm")), "{:?}", p.faults);
    assert!(!p.faults.iter().any(|e| e.contains("on rod")), "{:?}", p.faults);
    scene.acts.pop();
    let reference = play(&scene, &Cast, &Budget::draft()).unwrap();
    let h = &p.people[0].human;
    for i in 36..=144 {
        let t = i as f32 / 60.;
        let now = p.at(t);
        let before = reference.at(t);
        for f in [heaven_anim::hold::Finger::Thumb, heaven_anim::hold::Finger::Index] {
            // The extra load moves the body a little. Compare on the rod.
            let pad = |m: &heaven_clip::scene::Moment| {
                let rod = m.props[p.grasps[0].prop].place;
                let tip = heaven_anim::grasp::pad(h, &m.people[0], heaven_anim::RIGHT, f).at;
                rod.turn.conjugate() * (tip - rod.at)
            };
            assert!(pad(&now).distance(pad(&before)) < 0.0001, "{f:?} at {t}");
        }
    }
}

#[test]
fn a_fingertip_and_a_flat_hand_carry_nothing_and_pull_nothing() {
    let ball = |grip: Value| {
        json!([{"does":"takes","who":"a","prop":"object","anchor":"top","hand":"right","grip":grip,"from":0},
            {"does":"goes","prop":"object","anchor":"top","to":{"world":{"at":[-0.2,-0.4,1.2]}},"from":0.2,"until":1.2}])
    };
    let thing = json!({"starts":"held","is":{"weight":2.0,"solids":[{"hull":{"ball":0.05}}],
        "anchors":{"top":{"at":[0,0,0.05],"along":[1,0,0],"out":[0,0,1],"wide":0.1}}}});
    for grip in [json!({"tip":"index"}), json!({"palm":[]})] {
        let why = small(thing.clone(), ball(grip)).check().unwrap_err();
        assert!(format!("{why:#}").contains("nobody has object"), "{why:#}");
    }
    let drawer = |to: f32, starts: f32| {
        small(
            json!({"starts":{"lies":{"at":[-0.18,-0.45,1.0]}},"is":{"weight":5.0,
                "solids":[{"hull":{"box":[0.2,0.2,0.1]},"at":[0,-0.25,0]},{"hull":{"box":[0.05,0.01,0.03]},"at":[0,0,0],"part":"drawer"}],
                "anchors":{"front":{"at":[0,0.01,0],"along":[1,0,0],"out":[0,1,0],"part":"drawer"}},
                "joints":{"drawer":{"way":"slides","at":[0,0,0],"axis":[0,1,0],"range":[0,0.2],"rest":starts,"heavy":0.5,"rubs":[0.5,2.0]}}}}),
            json!([{"does":"takes","who":"a","prop":"object","anchor":"front","hand":"right","grip":{"tip":"index"},"from":0.8,"until":2.0},
                {"does":"works","prop":"object","joint":"drawer","to":to,"from":0.9,"until":1.8}]),
        )
    };
    let faults = |scene: &Scene| play(scene, &Cast, &Budget::draft()).unwrap().faults.join("\n");
    for far in [0.005, 0.05] {
        assert!(faults(&drawer(far, 0.0)).contains("cannot pull the drawer"), "{far} {}", faults(&drawer(far, 0.0)));
    }
    assert!(!faults(&drawer(0.0, 0.05)).contains("cannot pull"), "it may push it shut");
    assert!(!faults(&drawer(0.05, 0.05)).contains("cannot pull"), "it may lean on one that stays");
    let mut flat = drawer(0.05, 0.0);
    let Act::Takes { grip, .. } = &mut flat.acts[0] else { unreachable!() };
    *grip = heaven_anim::hold::Grip::Palm(Default::default());
    assert!(faults(&flat).contains("a flat hand cannot pull the drawer"), "{}", faults(&flat));
}

#[test]
fn a_fingertip_on_a_knob_of_a_drawer_does_not_pull_the_drawer() {
    let with = |to: f32, starts: f32| {
        small(
            json!({"starts":{"lies":{"at":[-0.18,-0.45,1.0]}},"is":{"weight":5.0,
                "solids":[{"hull":{"box":[0.2,0.2,0.1]},"at":[0,-0.25,0]},{"hull":{"box":[0.05,0.01,0.03]},"at":[0,0,0],"part":"drawer"},
                    {"hull":{"box":[0.012,0.01,0.012]},"at":[0,0.02,0],"part":"latch"}],
                "anchors":{"knob":{"at":[0,0.03,0],"along":[1,0,0],"out":[0,1,0],"part":"latch"}},
                "joints":{"drawer":{"way":"slides","at":[0,0,0],"axis":[0,1,0],"range":[0,0.2],"rest":starts,"heavy":0.5,"rubs":[0.5,2.0]},
                    "latch":{"way":"turns","at":[0,0.02,0],"axis":[0,1,0],"range":[0,1],"heavy":0.0001,"on":"drawer"}}}}),
            json!([{"does":"takes","who":"a","prop":"object","anchor":"knob","hand":"right","grip":{"tip":"index"},"from":0.8,"until":2.0},
                {"does":"works","prop":"object","joint":"drawer","to":to,"from":0.9,"until":1.8}]),
        )
    };
    let faults = |scene: &Scene| play(scene, &Cast, &Budget::draft()).unwrap().faults.join("\n");
    assert!(faults(&with(0.05, 0.0)).contains("cannot pull the drawer"), "{}", faults(&with(0.05, 0.0)));
    assert!(!faults(&with(0.0, 0.05)).contains("cannot pull"), "it may push it shut");
}

#[test]
fn a_knob_that_was_turned_before_pulls_as_it_stands_now() {
    // Its side looks to the left at first. After a quarter turn it looks at her, and then she pulls the drawer.
    let scene = |quarter: f32| {
        small(
            json!({"starts":{"lies":{"at":[-0.18,-0.45,1.0]}},"is":{"weight":5.0,
                "solids":[{"hull":{"box":[0.2,0.2,0.1]},"at":[0,-0.25,0]},{"hull":{"box":[0.05,0.01,0.03]},"at":[0,0,0],"part":"drawer"},
                    {"hull":{"box":[0.012,0.012,0.012]},"at":[0,0.03,0],"part":"latch"}],
                "anchors":{"side":{"at":[-0.012,0.03,0],"along":[0,0,1],"out":[-1,0,0],"part":"latch"},"top":{"at":[0,0.03,0.012],"along":[1,0,0],"out":[0,0,1],"part":"latch"}},
                "joints":{"drawer":{"way":"slides","at":[0,0,0],"axis":[0,1,0],"range":[0,0.2],"heavy":0.5,"rubs":[0.5,2.0]},
                    "latch":{"way":"turns","at":[0,0.03,0],"axis":[0,0,1],"range":[-1.6,1.6],"heavy":0.0001,"on":"drawer"}}}}),
            json!([{"does":"takes","who":"a","prop":"object","anchor":"top","hand":"right","grip":{"tip":"index"},"from":0.3,"until":0.8},
                {"does":"works","prop":"object","joint":"latch","to":quarter,"from":0.35,"until":0.75},
                {"does":"takes","who":"a","prop":"object","anchor":"side","hand":"right","grip":{"tip":"index"},"from":1.4,"until":2.3},
                {"does":"works","prop":"object","joint":"drawer","to":0.05,"from":1.5,"until":2.2}]),
        )
    };
    let faults = |quarter: f32| play(&scene(quarter), &Cast, &Budget::draft()).unwrap().faults.join("\n");
    assert!(faults(-1.57).contains("cannot pull the drawer"), "{}", faults(-1.57));
    assert!(!faults(0.01).contains("cannot pull the drawer"), "{}", faults(0.01));
}

#[test]
fn a_flat_hand_stays_on_the_side_that_it_was_given_near_an_edge_too() {
    let tray = |y: f32| {
        let hand = |side: &str, anchor: &str| json!({"does":"takes","who":"a","prop":"object","anchor":anchor,"hand":side,"grip":{"palm":[]},"from":0});
        small(
            json!({"starts":"held","is":{"weight":1.0,"solids":[{"hull":{"box":[0.22,0.10,0.008]}}],"anchors":{
                "one":{"at":[0.14,y,-0.008],"along":[1,0,0],"out":[0,0,-1]},"other":{"at":[-0.14,y,-0.008],"along":[-1,0,0],"out":[0,0,-1]}}}}),
            json!([hand("left", "one"), hand("right", "other"),
                {"does":"goes","prop":"object","anchor":"one","to":{"world":{"at":[0.14,-0.36,1.1]}},"along":[1,0,0],"out":[0,0,-1],"from":0,"until":0.034}]),
        )
    };
    for y in [-0.06, 0.0, 0.04, 0.06, 0.08] {
        let p = play(&tray(y), &Cast, &Budget::draft()).unwrap();
        for side in 0..2 {
            let up = heaven_anim::grasp::palm(&p.people[0].human, &p.at(1.0).people[0], side).1.z;
            assert!(up > 0.95, "{y} side {side} looks {up} up");
        }
    }
}

#[test]
fn two_fingertips_on_top_lift_nothing_and_two_flat_hands_under_it_do() {
    let bar = |out: f32, grip: Value| {
        let hand = |side: &str, anchor: &str| json!({"does":"takes","who":"a","prop":"object","anchor":anchor,"hand":side,"grip":grip,"from":0});
        small(
            json!({"starts":"held","is":{"weight":2.0,"solids":[{"hull":{"box":[0.18,0.09,0.01]}}],"anchors":{
                "one":{"at":[0.12,0,0.01 * out],"along":[0,1,0],"out":[0,0,out]},"other":{"at":[-0.12,0,0.01 * out],"along":[0,1,0],"out":[0,0,out]}}}}),
            json!([hand("left", "one"), hand("right", "other"),
                {"does":"goes","prop":"object","anchor":"one","to":{"world":{"at":[0.12,-0.4,1.15]}},"along":[0,1,0],"out":[0,0,out],"from":0,"until":0.034}]),
        )
    };
    let held = |scene: &Scene| play(scene, &Cast, &Budget::draft()).unwrap().measure().held_by_nothing.worst;
    assert!(held(&bar(1.0, json!({"tip":"index"}))) > 1.0);
    // It starts on its side, and lies level after two pictures.
    assert!(held(&bar(-1.0, json!({"palm":[]}))) < 0.05);
}

#[test]
fn feet_that_stand_on_firm_ground_stay_there_when_they_walk_away() {
    let step = |part: &str, x: f32, y: f32, from: f32, until: f32| json!({"part":part,"at":[x,y,0],"friction":0.75,"start":from,"end":until});
    for ground in ["turf", "soil", "wet_sand", "packed_snow", "powder_snow"] {
        let scene: Scene = serde_json::from_value(json!({"about":"stands and walks away","ground":ground,"people":{"a":{"at":[0,0,0],"score":{
            "about":"walk","fps":60,"duration":4.0,"beats":[{"time":0,"intent":"walk","contacts":[
                step("left_foot", 0.1, 0.0, 0.0, 1.1), step("right_foot", -0.1, 0.0, 0.0, 1.5), step("left_foot", 0.1, -0.5, 1.3, 1.9),
                step("right_foot", -0.1, -0.5, 1.7, 2.3), step("left_foot", 0.1, -1.0, 2.1, 4.0), step("right_foot", -0.1, -1.0, 2.5, 4.0)]}]}}}}))
        .unwrap();
        let p = play(&scene, &Cast, &Budget::draft()).unwrap();
        let m = p.measure();
        assert!(p.faults.is_empty(), "{ground} {:?}", p.faults);
        assert!(m.over_print.worst < 5.0 && m.in_print.worst < 5.0, "{ground} over {} in {}", m.over_print.worst, m.in_print.worst);
    }
}

#[test]
fn a_thing_stays_as_it_is_when_the_next_hand_takes_it_over() {
    let tool = json!({"starts":"held","is":{"weight":0.3,"solids":[{"hull":{"round":[0.014,0.12]}}],
        "anchors":{"high":{"at":[0,0,0.07],"along":[0,0,1],"out":[1,0,0],"wide":0.028,"long":0.08,"round":true},
         "low":{"at":[0,0,-0.07],"along":[0,0,1],"out":[1,0,0],"wide":0.028,"long":0.08,"round":true}}}});
    let stands =
        |at: [f32; 3], faces: f32| json!({"at":at,"faces":faces,"score":{"about":"stand","fps":60,"duration":3.0,"beats":[{"time":0,"intent":"stand"}]}});
    let all = json!(["thumb", "index", "middle", "ring", "little"]);
    let scene: Scene = serde_json::from_value(
        json!({"about":"A tool goes from one hand to another","people":{"a":stands([0.0,0.0,0.0],0.0),"b":stands([0.0,-0.85,0.0],180.0)},
        "props":{"tool":tool},"acts":[
        {"does":"takes","who":"a","hand":"right","prop":"tool","anchor":"high","grip":{"palm":all},"from":0,"until":2.2},
        {"does":"goes","prop":"tool","anchor":"high","to":{"world":{"at":[-0.05,-0.42,1.15]}},"from":0.1,"until":1.0},
        {"does":"takes","who":"b","hand":"right","prop":"tool","anchor":"low","grip":{"palm":all},"from":1.9}]}),
    )
    .unwrap();
    let p = play(&scene, &Cast, &Budget::draft()).unwrap();
    for i in 0..60 {
        let [one, two] = [i, i + 1].map(|k| p.at(1.9 + k as f32 / 60.0).props[0].place.turn);
        let degrees = one.angle_between(two).to_degrees();
        assert!(degrees < 1.5, "at {:.3} s it turns {degrees:.1} degrees in one picture", 1.9 + i as f32 / 60.0);
    }
}

mod prints {
    use super::*;
    use heaven_anim::{Place, Skeleton, hold::Pivot};

    const RATES: [f32; 4] = [24., 30., 60., 120.];

    struct Pair(f32, f32);
    impl Bodies for Pair {
        fn human(&self, name: &str) -> anyhow::Result<Human> {
            let h = mannequin::human();
            let scale = if name == "leader" { self.0 } else { self.1 } / 1.68;
            let sk = &h.skeleton;
            let parents = (0..sk.len()).map(|i| sk.parent(i as u16)).collect();
            let rest = sk.rest().bones().iter().map(|p| Place::new(p.at * scale, p.turn)).collect();
            Human::of(&Skeleton::new(sk.names().to_vec(), parents, rest)?)
        }
    }

    fn walker(fps: f32, offset: f32, stride: f32, duration: f32, times: [[f32; 2]; 6]) -> Value {
        let contacts: Vec<_> = times
            .into_iter()
            .enumerate()
            .map(|(i, [start, end])| {
                let (part, x) = if i % 2 == 0 { ("left_foot", 0.10) } else { ("right_foot", -0.10) };
                json!({"part":part,"at":[x,-stride*(i/2) as f32,0],"friction":0.75,"start":start,"end":end})
            })
            .collect();
        json!({"at":[0,offset,0],"score":{"about":"Walk and stop","fps":fps,"duration":duration,"beats":[
            {"time":0,"intent":"walk","contacts":contacts}
        ]}})
    }

    #[test]
    fn heels_and_balls_find_the_floor_of_an_earlier_step() {
        for fps in RATES {
            let one = walker(fps, 0., 0.6, 3., [[0., 0.5], [0., 0.9], [0.7, 1.4], [1.1, 1.8], [1.6, 3.], [2., 3.]]);
            let two = walker(fps, 0.6, 0.6, 3., [[0., 1.1], [0., 1.5], [1.3, 2.1], [1.7, 2.5], [2.3, 3.], [2.7, 3.]]);
            let first = walker(fps, 0., 0.55, 3.5, [[0., 0.4], [0., 0.8], [0.6, 1.2], [1., 1.6], [1.4, 3.5], [1.8, 3.5]]);
            let second = walker(fps, 0.55, 0.55, 3.5, [[0., 1.1], [0., 1.5], [1.3, 2.], [1.7, 2.4], [2.2, 3.5], [2.6, 3.5]]);
            for (cast, people) in [
                (Pair(1.92, 1.52), json!({"leader":one})),
                (Pair(1.92, 1.52), json!({"leader":one,"follower":two})),
                (Pair(1.68, 1.68), json!({"leader":first,"follower":second})),
                (Pair(1.85, 1.55), json!({"leader":first,"follower":second})),
            ] {
                let s: Scene = serde_json::from_value(json!({"about":"Walk through shared prints","ground":"powder_snow","people":people})).unwrap();
                let p = play(&s, &cast, &Budget::draft()).unwrap();
                let m = p.measure();
                assert!(m.over_print.worst < 5. && m.in_print.worst < 5., "{fps} {:?} {:?}", m.over_print, m.in_print);
                assert!(p.faults.is_empty(), "{fps} {:?}", p.faults);
            }
        }
    }

    #[test]
    fn a_step_reaches_the_box_that_landed_in_a_print() {
        for fps in RATES {
            for earlier in [false, true] {
                let (start, next, drop) =
                    if earlier { ([-0.10, 0.0, 0.0], [-0.15, -0.32, 0.0], [-0.10, -0.075]) } else { ([-0.15, -0.32, 0.0], [-0.10, 0.0, 0.0], [-0.15, -0.32]) };
                let s: Scene = serde_json::from_value(json!({
                    "about": "step on box dropped into earlier footprint",
                    "ground": "powder_snow",
                    "people": {
                        "a": {
                            "score": {
                                "about": "make print then drop box into print then step on box",
                                "fps": fps,
                                "duration": 3.4,
                                "beats": [{
                                    "time": 0.0,
                                    "intent": "stand",
                                    "contacts": [
                                        { "part": "left_foot",  "at": [0.10,  0.00, 0.0], "friction": 0.75, "start": 0.0, "end": 3.4 },
                                        { "part": "right_foot", "at": start, "friction": 0.75, "start": 0.0, "end": 0.5 },
                                        { "part": "right_foot", "at": next, "friction": 0.75, "start": 0.8, "end": 1.9 }
                                    ]
                                }]
                            }
                        }
                    },
                    "props": {
                        "pad": {
                            "starts": "held",
                            "is": {
                                "weight": 0.3,
                                "feel": [0.5, 0.0, 2.0],
                                "solids": [{ "hull": { "box": [0.035, 0.035, 0.015] } }],
                                "anchors": {
                                    "grip": { "at": [0.0, 0.0, 0.0], "along": [0, 0, 1], "out": [1, 0, 0], "wide": 0.07, "long": 0.03 },
                                    "top":  { "at": [0.0, 0.0, 0.015], "along": [0, -1, 0], "out": [0, 0, 1], "long": 0.04 }
                                }
                            }
                        }
                    },
                    "acts": [
                        { "does": "takes", "who": "a", "hand": "right", "prop": "pad", "anchor": "grip", "grip": { "palm": ["thumb", "index", "middle", "ring"] }, "from": 0.0, "until": 1.2 },
                        { "does": "goes", "prop": "pad", "anchor": "grip", "to": { "world": { "at": [drop[0], drop[1], 0.65] } }, "from": 0.8, "until": 1.15 },
                        { "does": "falls", "prop": "pad", "from": 1.2, "lands": { "at": { "at": [drop[0], drop[1], 0.015], "metres": 0.15, "degrees": 180.0 } } },
                        { "does": "steps", "who": "a", "foot": "right", "prop": "pad", "anchor": "top", "pivot": "toe", "from": 2.3, "until": 3.0, "lifts": 0.08 }
                    ]
                }))
                .unwrap();
                let p = play(&s, &Cast, &Budget::draft()).unwrap();

                // This score deliberately tests a landing independent of the grip.
                // With a level first stance there is already a print under the box.
                let anchor = p.props.sheet(0).anchor("top").unwrap();
                for i in (2.3 * fps).ceil() as usize..p.people[0].take.poses.len() {
                    let mom = p.at(i as f32 / fps);
                    let toe = Pivot::Toe.point(&p.people[0].human, &mom.people[0], 1);
                    let top = mom.props[0].site(p.props.sheet(0), anchor).place.at;
                    assert!(toe.distance(top) < 0.002, "{fps} frame {i} {toe} vs {top} {:?}", p.faults);
                    if earlier {
                        let print = p.contacts.iter().find(|c| c.source != 0 && c.from == 0. && (c.at - top).truncate().length() < 0.01).unwrap();
                        assert!(print.slip.z < -0.04 && top.z - 0.03 <= print.slip.z + 0.001, "{fps} {top} {print:?}");
                    }
                }
            }
        }
    }
}

fn lips_and_back() -> Value {
    serde_json::from_str(include_str!("../../heaven-bench/scenes/lips_and_back.json")).unwrap()
}

#[test]
fn the_thumb_stays_on_the_same_spot_when_the_lips_let_go() {
    // A one-way reach with no return path from which to infer the grip.
    let mut scene = lips_and_back();
    scene["people"]["one"] = standing(0., 0., 0., 60., 3.5);
    scene["acts"].as_array_mut().unwrap().truncate(3);
    for field in ["until", "comes", "goes"] {
        scene["acts"][1].as_object_mut().unwrap().remove(field);
    }
    let scene = serde_json::from_value(scene).unwrap();
    let p = play(&scene, &Cast, &Budget::default()).unwrap();
    let g = p.grasps[0];
    let at = p.at(3.2).props[0].site(p.props.sheet(0), g.anchor).place.at;
    assert!(at.distance(Vec3::new(-0.15, -0.35, 1.25)) < 0.0002);
    assert!(p.measure().pad_slip.worst < 0.1);
}

fn round_trip(scene: &Scene, cast: &dyn Bodies, goal: Vec3, mark: Option<Mark>) {
    let p = play(scene, cast, &Budget::default()).unwrap();
    let g = p.grasps[0];
    let actor = &p.people[g.who];
    let track = p.props.track(g.prop);
    let rod = p.props.sheet(g.prop);
    let tip = rod.anchor("end").unwrap();
    for t in [0.0, 1.4, 4.2, 5.4, 6.4] {
        assert_eq!(track.parent(t), Parent::Mark(g.who, Mark::Mouth));
        let m = p.at(t);
        let stage = [Somebody { human: &actor.human, marks: actor.marks, posed: &m.people[g.who] }];
        let lips = stage[..].mark(0, Mark::Mouth).point(Vec3::Y * 0.008);
        assert!(m.props[g.prop].site(rod, tip).place.at.distance(lips) < 0.0005, "rod misses the lips at {t} s");
    }
    for t in [2.6, 3., 7.6, 8.] {
        assert_eq!(track.parent(t), Parent::Hand(g.who, g.side));
        let m = p.at(t);
        let stage = [Somebody { human: &actor.human, marks: actor.marks, posed: &m.people[g.who] }];
        let target = mark.map_or(goal, |name| stage[..].mark(0, name).point(goal));
        let at = m.props[g.prop].site(rod, g.anchor).place.at;
        assert!(at.distance(target) < 0.0005, "at {t} s the hand stopped {:.2} mm short", at.distance(target) * 1000.);
    }
    let report = p.measure();
    assert_eq!(report.reach_peaks.worst, 1.);
    assert_eq!(report.body.worst, 0.);
}

/// The four tests below cross every rate with every hand size and both hands. The fingers, contact and destination alternate, so every
/// pair of settings occurs. They are four, so that they can run side by side.
fn either_pair_of_pads_can_take_the_rod_from_the_lips_twice(rate: usize) {
    let fps = [24, 30, 60, 120][rate];
    for (size, scale) in [0.85, 1., 1.18].into_iter().enumerate() {
        for (side, (hand, sign)) in [("right", -1.), ("left", 1.)].into_iter().enumerate() {
            let near = (size + side) % 2 == 0;
            let thumb = (rate + side) % 2 == 0;
            let goal =
                [Vec3::new(sign * 0.31, -0.22, -0.02), Vec3::new(sign * 0.15, -0.32, -0.19), Vec3::new(sign * 0.10, -0.37, 0.)][(rate + size + side) % 3];
            let mut scene = lips_and_back();
            scene["people"]["one"]["score"]["fps"] = json!(fps);
            scene["props"]["rod"]["is"]["anchors"]["neck"]["at"][2] = json!(if near { 0.02 } else { -0.025 });
            for act in scene["acts"].as_array_mut().unwrap() {
                if act["does"] == "takes" {
                    act["hand"] = json!(hand);
                    act["grip"]["pinch"] = if thumb { json!(["thumb", "index"]) } else { json!(["index", "middle"]) };
                }
                if act["does"] == "goes" && act["anchor"] == "neck" {
                    act["to"] = json!({"chest":{"who":"one","off":goal}});
                }
            }
            round_trip(&serde_json::from_value(scene).unwrap(), &Hands(scale), goal, Some(Mark::Chest));
        }
    }
}

#[test]
fn either_pair_of_pads_can_take_the_rod_from_the_lips_twice_at_24() {
    either_pair_of_pads_can_take_the_rod_from_the_lips_twice(0);
}

#[test]
fn either_pair_of_pads_can_take_the_rod_from_the_lips_twice_at_30() {
    either_pair_of_pads_can_take_the_rod_from_the_lips_twice(1);
}

#[test]
fn either_pair_of_pads_can_take_the_rod_from_the_lips_twice_at_60() {
    either_pair_of_pads_can_take_the_rod_from_the_lips_twice(2);
}

#[test]
fn either_pair_of_pads_can_take_the_rod_from_the_lips_twice_at_120() {
    either_pair_of_pads_can_take_the_rod_from_the_lips_twice(3);
}

#[test]
fn a_new_set_of_bone_axes_keeps_the_rod_on_its_way() {
    let mut scene = bench("lips_and_back");
    for (side, sign) in [(Side::Right, -1.), (Side::Left, 1.)] {
        let goal = Vec3::new(sign * 0.15, -0.35, 1.25);
        for act in &mut scene.acts {
            match act {
                Act::Takes { hand, .. } => *hand = side,
                Act::Goes { to: heaven_clip::scene::Goal::World { at }, .. } => *at = goal,
                // On the return the lips themselves supply the direction.
                Act::Goes { to: heaven_clip::scene::Goal::Mouth { .. }, along, .. } => *along = None,
                _ => {}
            }
        }
        for cast in [&Cast as &dyn Bodies, &Odd] {
            round_trip(&scene, cast, goal, None);
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Round,
    Capsule,
    Taper,
    Box,
    Bottle,
    Mug,
    Handle,
    Pinch,
}

fn pickup(kind: Shape, size: usize, hand: &str, fps: u32, height: f32, neighbor: bool) -> Value {
    let side = if hand == "left" { 1.0 } else { -1.0 };
    let radius = [0.009, 0.015, 0.021][size];
    let mut grip = json!({"palm":["thumb","index","middle","ring","little"]});
    let mut at = Vec3::ZERO;
    let out = Vec3::new(side, 0., 0.);
    let (solids, wide, half, round) = match kind {
        Shape::Round => (json!([{"hull":{"round":[radius,0.12]}}]), 2. * radius, 0.12, true),
        Shape::Capsule => (json!([{"hull":{"pill":[radius,0.10]}}]), 2. * radius, 0.10 + radius, true),
        Shape::Taper => {
            let mut points = vec![];
            for z in [-0.10, 0.10] {
                for i in 0..12 {
                    let a = i as f32 * std::f32::consts::TAU / 12.;
                    let r = radius * (1. - z);
                    points.push([a.cos() * r, a.sin() * r, z]);
                }
            }
            (json!([{"hull":{"tight":points}}]), 2. * radius, 0.10, true)
        }
        Shape::Box => (json!([{"hull":{"box":[radius,0.014,0.10]}}]), 2. * radius, 0.10, false),
        Shape::Bottle => {
            at.z = 0.135;
            (json!([{"hull":{"round":[0.035,0.08]}},{"hull":{"round":[radius,0.055]},"at":at}]), 2. * radius, 0.08, true)
        }
        Shape::Mug | Shape::Handle => {
            let r = [0.031, 0.035, 0.04][size];
            let across = if matches!(kind, Shape::Handle) { side } else { -side };
            let handle = (r + 0.035) * across;
            let x = (r + 0.016) * across;
            let solids = json!([{"hull":{"round":[r,0.062]}},{"hull":{"box":[0.020,0.006,0.006]},"at":[x,0,0.045]},
                {"hull":{"box":[0.020,0.006,0.006]},"at":[x,0,-0.045]},{"hull":{"box":[0.006,0.006,0.045]},"at":[handle,0,0]}]);
            if matches!(kind, Shape::Handle) {
                at.x = handle;
                grip = json!({"palm":["index","middle","ring"]});
                (solids, 0.012, 0.062, false)
            } else {
                (solids, 2. * r, 0.062, true)
            }
        }
        Shape::Pinch => {
            grip = json!({"pinch":["thumb","index"]});
            at.z = 0.05;
            let r = [0.004, 0.005, 0.006][size];
            (json!([{"hull":{"round":[r,0.10]}}]), 2. * r, 0.10, true)
        }
    };
    let base = Vec3::new(0.20 * side, -0.34, height + half);
    let point = base + at;
    let mut scene = json!({"about":"lift, put back and take again","people":{"one":standing(0.,0.,0.,fps as f32,5.)},
    "props":{
        "stand":{"starts":{"lies":{"at":[base.x,-0.40,height*0.5]}},"is":{"weight":40.,"solids":[{"hull":{"box":[0.14,0.16,height*0.5]}}]}},
        "handle":{"starts":{"lies":{"at":base}},"is":{"weight":0.25,"solids":solids,"anchors":{"g":{"at":at,"along":[0,0,1],"out":out,"wide":wide,"long":0.09,"round":round}}}}
    },
    "acts":[
        {"does":"takes","who":"one","hand":hand,"prop":"handle","anchor":"g","grip":grip,"from":1.0,"until":2.5,"comes":0.8,"goes":0.7},
        {"does":"goes","prop":"handle","anchor":"g","to":{"world":{"at":point+Vec3::Z*0.1}},"from":1.1,"until":1.6},
        {"does":"goes","prop":"handle","anchor":"g","to":{"world":{"at":point}},"from":1.9,"until":2.4},
        {"does":"takes","who":"one","hand":hand,"prop":"handle","anchor":"g","grip":grip,"from":4.25,"comes":0.8}
    ]});
    if neighbor {
        let width = if matches!(kind, Shape::Bottle) {
            0.035
        } else if matches!(kind, Shape::Mug | Shape::Handle) {
            [0.031, 0.035, 0.04][size]
        } else if matches!(kind, Shape::Box) {
            0.014
        } else {
            wide / 2.
        };
        scene["props"]["beside"] =
            json!({"starts":{"lies":{"at":[base.x,base.y-width-0.06-0.012,height+0.09]}},"is":{"weight":0.2,"solids":[{"hull":{"round":[0.012,0.09]}}]}});
    }
    scene
}

/// A hand lifts a thing off the table, puts it back and takes it again. Over the four tests below every pair of shape, size, hand
/// scale, side, frame rate, height and presence of a neighbour appears at least once. They are four, so that they can run side by side.
fn lifts_puts_back_and_takes_again(cases: [(Shape, usize, f32, &str, u32, f32, bool); 8]) {
    for (shape, size, scale, hand, fps, height, near) in cases {
        let scene: Scene = serde_json::from_value(pickup(shape, size, hand, fps, height, near)).unwrap();
        let p = play(&scene, &Hands(scale), &Budget::default()).unwrap_or_else(|e| panic!("{shape:?} size {size} {scale} {hand} {fps} Hz {height} m: {e}"));
        let g = p.grasps[0];
        let raised = |t| p.at(t).props[g.prop].place.at.z;
        let floor = raised(0.);
        assert!((raised(1.7) - floor - 0.1).abs() < 0.001);
        assert!((raised(3.5) - floor).abs() < 0.001);
        assert_eq!(p.grasps.len(), 2);
        // At two thirds the pads straddle the object. A small handle
        // should not call for a fully splayed thumb.
        if !matches!(shape, Shape::Handle) {
            use heaven_anim::{grasp, hold::Finger};
            let h = &p.people[g.who].human;
            let gap = |t| {
                let frame = p.at(t);
                let pad = |f| grasp::pad(h, &frame.people[g.who], g.side, f).at;
                pad(Finger::Thumb).distance(pad(Finger::Index))
            };
            let width = p.at(0.).props[g.prop].site(p.props.sheet(g.prop), g.anchor).wide;
            let opening = gap(g.from - 0.8 / 3.);
            let release = gap(g.until + 0.7 / 3.);
            for d in [opening, release] {
                assert!(d > width && d < width + 0.070 * scale, "{shape:?} width {width}, opening {d}");
            }
        }
    }
}

#[test]
fn a_hand_lifts_puts_back_and_takes_again_round_and_long() {
    use Shape::*;
    lifts_puts_back_and_takes_again([
        (Round, 0, 1.0, "left", 24, 0.7, true),
        (Round, 1, 1.18, "left", 30, 0.95, false),
        (Round, 2, 1.18, "right", 60, 1.2, true),
        (Round, 0, 0.85, "left", 120, 1.2, false),
        (Capsule, 2, 0.85, "left", 24, 1.2, false),
        (Capsule, 2, 1.18, "right", 30, 0.95, false),
        (Capsule, 1, 1.18, "left", 60, 0.95, true),
        (Capsule, 0, 1.0, "right", 120, 0.7, false),
    ]);
}

#[test]
fn a_hand_lifts_puts_back_and_takes_again_tapered_and_square() {
    use Shape::*;
    lifts_puts_back_and_takes_again([
        (Taper, 1, 1.0, "right", 24, 1.2, true),
        (Taper, 1, 0.85, "left", 30, 0.7, false),
        (Taper, 0, 0.85, "left", 60, 1.2, false),
        (Taper, 2, 1.18, "left", 120, 0.95, true),
        (Box, 0, 1.0, "right", 24, 0.7, true),
        (Box, 2, 0.85, "left", 30, 0.95, false),
        (Box, 1, 1.18, "left", 60, 0.7, true),
        (Box, 0, 1.18, "right", 120, 1.2, true),
    ]);
}

#[test]
fn a_hand_lifts_puts_back_and_takes_again_bottles_and_mugs() {
    use Shape::*;
    lifts_puts_back_and_takes_again([
        (Bottle, 1, 0.85, "left", 24, 0.95, true),
        (Bottle, 0, 1.0, "left", 30, 1.2, false),
        (Bottle, 2, 1.0, "right", 60, 0.7, false),
        (Bottle, 2, 1.18, "left", 120, 0.95, true),
        (Mug, 1, 1.18, "right", 24, 0.95, false),
        (Mug, 0, 0.85, "left", 30, 0.7, false),
        (Mug, 2, 1.0, "left", 60, 1.2, true),
        (Mug, 2, 1.0, "right", 120, 0.7, true),
    ]);
}

#[test]
fn a_hand_lifts_puts_back_and_takes_again_by_a_handle_and_in_a_pinch() {
    use Shape::*;
    lifts_puts_back_and_takes_again([
        (Handle, 2, 1.0, "right", 24, 0.95, false),
        (Handle, 0, 0.85, "left", 30, 0.95, false),
        (Handle, 0, 1.18, "right", 60, 0.7, true),
        (Handle, 1, 1.0, "right", 120, 1.2, true),
        (Pinch, 1, 1.0, "left", 24, 0.7, true),
        (Pinch, 2, 1.18, "right", 30, 0.95, true),
        (Pinch, 0, 0.85, "right", 60, 1.2, false),
        (Pinch, 1, 1.18, "left", 120, 0.95, false),
    ]);
}

#[test]
fn flat_hands_find_room_under_the_same_crate() {
    let push = |who: &str, hand: &str, anchor: &str| json!({"does":"takes","who":who,"hand":hand,"prop":"crate","anchor":anchor,"grip":{"palm":[]},"from":0.0});
    let under = |x: f32, y: f32| json!({"at":[x,y,-0.06],"along":[x.signum(),0,0],"out":[0,0,-1],"long":0.10});
    let s: Scene = serde_json::from_value(json!({
        "about":"Four hands on a crate",
        "people":{"a":standing(0.,0.,0.,60.,2.5),"b":standing(0.,-0.96,180.,60.,2.5)},
        "props":{"crate":{"starts":{"lies":{"at":[0,-0.48,1.08]}},"is":{
            "weight":5.0,"solids":[{"hull":{"box":[0.18,0.18,0.06]}}],
            "anchors":{"a_l":under(0.13,0.10),"a_r":under(-0.13,0.10),"b_l":under(-0.13,-0.10),"b_r":under(0.13,-0.10)}
        }}},
        "acts":[push("a","left","a_l"),push("a","right","a_r"),push("b","left","b_l"),push("b","right","b_r"),
          {"does":"goes","prop":"crate","anchor":"a_r","to":{"world":{"at":[-0.13,-0.38,1.12]}},"from":0.3,"until":1.8}]
    }))
    .unwrap();
    let p = play(&s, &Cast, &Budget::default()).unwrap();
    assert_eq!(p.grasps.len(), 4);
    assert!((p.at(2.).props[0].place.at.z - 1.18).abs() < 0.001);
}

#[test]
fn the_flat_hand_follows_the_face_of_a_turning_door() {
    let s: Scene = serde_json::from_value(json!({
        "about":"Push the door with an open hand",
        "people":{"a":standing(0.,0.,0.,60.,2.5)},
        "props":{"door":{"starts":{"lies":{"at":[0,-0.45,0]}},"is":{
            "weight":20.0,"solids":[{"hull":{"box":[0.04,0.04,0.50]},"at":[-0.45,0,0.50]},
                {"hull":{"box":[0.22,0.02,0.50]},"at":[-0.21,0,1.00],"part":"leaf"}],
            "joints":{"leaf":{"way":"turns","at":[-0.43,0,1],"axis":[0,0,1],"range":[-1.2,0],"heavy":1.0,"rubs":[0.5,1.0]}},
            "anchors":{"push":{"at":[-0.15,0.02,1.08],"along":[1,0,0],"out":[0,1,0],"long":0.12,"part":"leaf"}}
        }}},
        "acts":[{"does":"takes","who":"a","hand":"right","prop":"door","anchor":"push","grip":{"palm":[]},"from":0.6,"until":2.0,"comes":0.5,"goes":0.4},
            {"does":"works","prop":"door","joint":"leaf","to":-0.45,"from":0.7,"until":1.8}]
    }))
    .unwrap();
    let p = play(&s, &Cast, &Budget::default()).unwrap();
    assert!(p.at(1.8).props[0].joints[0] < -0.4);
}

#[test]
fn an_elbow_hint_is_measured_instead_of_clamped_to_the_budget() {
    let mut s = bench("lips_and_back");
    let Act::Takes { elbow, .. } = &mut s.acts[1] else { panic!() };
    *elbow = Some(Vec3::Z);
    let mut budget = Budget::default();
    assert_eq!(budget.limits.elbow, 0.10);
    budget.limits.elbow = 0.03;
    let error = play(&s, &Cast, &budget).err().unwrap().to_string();
    assert!(error.contains("one right elbow") && error.contains(" m at ") && error.contains(" s (limit 0.03 m)"), "{error}");
}

#[test]
fn the_spare_fingers_open_before_the_board_falls() {
    use heaven_anim::{
        anatomy,
        hold::{
            Finger::{Index, Little, Middle, Ring, Thumb},
            Grip,
        },
    };
    for fingers in [vec![Thumb, Middle, Ring, Little], vec![Thumb, Ring, Little]] {
        let mut scene = bench("drop_long");
        let Act::Takes { grip, .. } = &mut scene.acts[0] else { panic!() };
        *grip = Grip::Palm(fingers.into());
        for fps in [60., 24.] {
            scene.people.get_mut("one").unwrap().score.fps = fps;
            let p = play(&scene, &Cast, &Budget::default()).unwrap();
            let g = p.grasps[0];
            let bend = |t| anatomy::finger(&p.people[g.who].human, &p.at(t).people[g.who], g.side, Index).unwrap().middle;
            assert!(bend(g.until - 0.4) > 30.);
            assert!(bend(g.until) < 20.);
            assert!(p.measure().through.worst < 1.);
        }
    }
}

#[test]
fn the_spare_index_rests_the_same_way_when_contact_starts_between_frames() {
    use heaven_anim::{
        anatomy,
        hold::{Finger, Grip},
    };
    let mut scene = bench("lift_bottle");
    let Act::Takes { grip, from, .. } = &mut scene.acts[0] else { panic!() };
    *grip = Grip::Palm(vec![Finger::Thumb, Finger::Middle, Finger::Ring, Finger::Little].into());
    *from = 1.05;
    let mut reference = None;
    for fps in [60., 30., 24., 25., 48., 120.] {
        scene.people.get_mut("one").unwrap().score.fps = fps;
        let p = play(&scene, &Cast, &Budget::default()).unwrap();
        let g = p.grasps[0];
        let digit = anatomy::finger(&p.people[g.who].human, &p.at(1.75).people[g.who], g.side, Finger::Index).unwrap();
        let angles = [digit.bends, digit.leans, digit.middle, digit.last];
        let first = *reference.get_or_insert(angles);
        assert!(digit.middle > 30.);
        assert!(angles.iter().zip(first).all(|(a, b)| (a - b).abs() < 0.1), "{fps} fps: {angles:?}, expected {first:?}");
    }
}

#[test]
fn the_scene_in_the_guide_plays() {
    let guide = include_str!("../../../docs/scenes.md");
    let (_, rest) = guide.split_once("```json\n").unwrap();
    let scene: Scene = serde_json::from_str(rest.split_once("```").unwrap().0).unwrap();
    scene.check().unwrap();
    play(&scene, &Cast, &Budget::default()).unwrap();
}
