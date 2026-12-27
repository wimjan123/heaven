//! What a scene may say. How it is worked out has its own tests.

use std::path::Path;

use heaven_clip::scene::Scene;

fn folder() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("heaven-bench").join("scenes")
}

#[test]
fn every_scene_of_the_bench_can_be_read() {
    let mut count = 0;
    for file in std::fs::read_dir(folder()).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_some_and(|it| it == "json") {
            Scene::open(&path).unwrap_or_else(|why| panic!("{why:#}"));
            count += 1;
        }
    }
    assert!(count > 0);
}

#[test]
fn a_scene_says_what_is_wrong_with_it() {
    let text = std::fs::read_to_string(folder().join("pinch_from_box.json")).unwrap();
    for (from, to, says) in [
        (r#""anchor": "neck""#, r#""anchor": "nek""#, "neck"),
        (r#""who": "taker", "hand""#, r#""who": "somebody", "hand""#, "nobody called somebody"),
        (r#""from": 2.45, "until": 4.3"#, r#""from": 4.5, "until": 4.3"#, "seconds"),
    ] {
        assert!(text.contains(from), "{from}");
        let why = serde_json::from_str::<Scene>(&text.replacen(from, to, 1)).map_err(anyhow::Error::from).and_then(|it| it.check()).unwrap_err();
        assert!(format!("{why:#}").contains(says), "{why:#}");
    }
}

fn sample() -> Scene {
    Scene::open(&folder().join("pinch_from_box.json")).unwrap()
}

#[test]
fn the_clock_needs_finite_positive_seconds_and_frames() {
    for bad in [0.0, -0.5, f32::INFINITY, f32::NAN, f32::MAX, 10_000_000.0] {
        for rate in [false, true] {
            let mut s = sample();
            for person in s.people.values_mut() {
                if rate { person.score.fps = bad } else { person.score.duration = bad }
            }
            assert!(s.check().is_err());
        }
    }
}

#[test]
fn slots_cannot_form_a_circle() {
    use heaven_clip::scene::Start;
    let mut s = sample();
    for (name, other) in [("box", "second"), ("second", "third"), ("third", "box")] {
        let mut thing = s.props["box"].clone();
        thing.starts = Start::In { prop: other.into(), slot: "row".into(), tail: "side".into(), deep: 0.01 };
        s.props.insert(name.into(), thing);
    }
    assert!(s.check().unwrap_err().to_string().contains("itself"));
}

#[test]
fn along_is_perpendicular_to_out() {
    let mut s = sample();
    for act in &mut s.acts {
        if let heaven_clip::scene::Act::Goes { along, out, .. } = act {
            *along = Some(glam::Vec3::Y);
            *out = *along;
        }
    }
    assert!(format!("{:#}", s.check().unwrap_err()).contains("perpendicular"));
}

#[test]
fn two_moves_of_one_object_cannot_overlap() {
    let mut s = sample();
    let path = s.acts.iter().find(|it| matches!(it, heaven_clip::scene::Act::Goes { .. })).unwrap().clone();
    s.acts.push(path);
    assert!(format!("{:#}", s.check().unwrap_err()).contains("two ways"));
}

#[test]
fn neither_freedom_can_end_before_it_begins() {
    for slide in [true, false] {
        let mut s = sample();
        for act in &mut s.acts {
            if let heaven_clip::scene::Act::Takes { free, .. } = act {
                if slide { free.slides = [0.1, 0.0] } else { free.turns = [0.5, 0.1] }
            }
        }
        assert!(format!("{:#}", s.check().unwrap_err()).contains("freedom"));
    }
}

#[test]
fn landing_help_has_a_finite_budget() {
    use heaven_clip::scene::{Act, Lands};
    for (metres, degrees) in [(f32::INFINITY, 1.), (1., f32::INFINITY)] {
        let mut s = sample();
        s.acts.push(Act::Falls { prop: "rod".into(), from: 5., lands: Lands::At { at: glam::Vec3::ZERO, turn: glam::Quat::IDENTITY, metres, degrees } });
        assert!(format!("{:#}", s.check().unwrap_err()).contains("lands"));
    }
}

#[test]
fn the_tail_stays_above_the_bottom() {
    let mut scene = sample();
    let heaven_clip::scene::Start::In { deep, .. } = &mut scene.props.get_mut("rod").unwrap().starts else { panic!("rod needs a slot") };
    *deep = 0.09;
    assert!(scene.check().unwrap_err().to_string().contains("deeper"));
}

/// A scene of the bench with other acts after its own.
fn with(name: &str, acts: serde_json::Value) -> Result<Scene, String> {
    let mut scene: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder().join(format!("{name}.json"))).unwrap()).unwrap();
    scene["acts"].as_array_mut().unwrap().extend(acts.as_array().unwrap().iter().cloned());
    let scene: Scene = serde_json::from_value(scene).unwrap();
    scene.check().map(|()| scene).map_err(|why| format!("{why:#}"))
}

#[test]
fn nothing_that_a_scene_says_is_left_out_without_a_word() {
    use serde_json::json;
    let goes = |prop: &str, anchor: &str, from: f32, until: f32| json!({"does": "goes", "prop": prop, "anchor": anchor, "to": {"world": {"at": [0.0, -0.5, 1.0]}}, "from": from, "until": until});
    let lips = |who: &str, prop: &str, anchor: &str, from: f32| json!({"does": "lips", "who": who, "prop": prop, "anchor": anchor, "from": from});
    let steps = |prop: &str, anchor: &str, from: f32, until: f32| json!({"does": "steps", "who": "one", "foot": "right", "prop": prop, "anchor": anchor, "pivot": "toe", "from": from, "until": until, "lifts": 0.1});
    for (name, act, says) in [
        ("drop_long", goes("board", "grip", 2.0, 2.5), "fell at"),
        ("drop_long", goes("board", "grip", 1.0, 1.6), "fell at"),
        ("drop_soft", lips("one", "soft", "cuff", 2.0), "fell at"),
        ("drop_soft", steps("soft", "cuff", 2.0, 2.4), "nobody knows where soft lies"),
        ("step_in", steps("board", "step", 1.5, 2.8), "two places"),
        ("step_in", goes("board", "grip", 0.5, 1.0), "nobody has board"),
        ("step_in", lips("one", "board", "grip", 1.0), "nobody brings board"),
        ("step_in", lips("one", "board", "grip", 0.0), "nobody brings board"),
        ("pinch_from_box", goes("rod", "end", 4.4, 5.0), "nobody has rod"),
        (
            "pinch_from_box",
            json!({"does": "takes", "who": "taker", "hand": "left", "prop": "box", "anchor": "side", "grip": {"tip": "index"}, "from": 6.0}),
            "its seconds",
        ),
    ] {
        let why = with(name, json!([act.clone()])).expect_err(&format!("{name} with {act}"));
        assert!(why.contains(says), "{name} with {act}: {why}");
    }
    // One hand after another may have it on its way, and a foot may step on what fell exactly somewhere.
    let relay = json!([
        {"does": "takes", "who": "giver", "hand": "left", "prop": "box", "anchor": "side", "grip": {"tip": "index"}, "from": 1.0, "until": 3.0},
        goes("box", "side", 2.0, 5.0)
    ]);
    assert!(with("pinch_from_box", relay).is_ok());
    assert!(with("drop_long", json!([steps("board", "grip", 2.5, 2.9)])).is_ok());
}

#[test]
fn the_clock_and_places_have_an_end() {
    let mut s = sample();
    for person in s.people.values_mut() {
        (person.score.fps, person.score.duration) = (2.5e37, 1e-34);
    }
    assert!(s.check().is_err());
    let mut s = sample();
    s.props.get_mut("rod").unwrap().starts = heaven_clip::scene::Start::Lies { at: glam::Vec3::X * 1e30, turn: glam::Quat::IDENTITY };
    assert!(format!("{:#}", s.check().unwrap_err()).contains("where rod lies"));
}

#[test]
fn whoever_only_has_the_lid_of_a_thing_brings_it_nowhere() {
    let act = serde_json::json!([{"does": "lips", "who": "one", "prop": "case", "anchor": "low", "from": 1.0}]);
    let mut scene = with("flip_lid", serde_json::json!([])).unwrap();
    // Without the hand that has the case itself, only a thumb on its lid is left.
    scene.acts.retain(|it| !matches!(it, heaven_clip::scene::Act::Goes { .. } | heaven_clip::scene::Act::Takes { from: 0.0, .. }));
    scene.props.get_mut("case").unwrap().starts = heaven_clip::scene::Start::Lies { at: glam::Vec3::ZERO, turn: glam::Quat::IDENTITY };
    let lips: Vec<heaven_clip::scene::Act> = serde_json::from_value(act).unwrap();
    scene.acts.extend(lips.into_iter().map(|it| match it {
        heaven_clip::scene::Act::Lips { who, prop, anchor, until, .. } => heaven_clip::scene::Act::Lips { who, prop, anchor, from: 1.4, until },
        it => it,
    }));
    assert!(format!("{:#}", scene.check().unwrap_err()).contains("nobody brings case"));
}
