//! Recipes on made-up recordings.

mod common;

use common::{World, body, face, human};
use heaven_clip::{Controls, Made, Recipe, save};

fn made(world: &World, recipe: &str) -> anyhow::Result<Made> {
    let recipe: Recipe = serde_json::from_str(recipe).unwrap();
    recipe.make(&world.root, &world.root, &Controls::read(&world.root.join("BuildData/Motion/arkit.json")).unwrap(), &world.people())
}

/// Two recordings: one of the whole body, one of only its right arm.
fn world() -> World {
    let world = World::new();
    std::fs::create_dir_all(&world.root).unwrap();
    save(&body(|_| true, "upperarm_l"), "whole", &world.root.join("whole.heav")).unwrap();
    save(&body(|name| name.ends_with("arm_r") || name == "hand_r", "upperarm_r"), "arm", &world.root.join("arm.heav")).unwrap();
    world.write("face.csv", face(0.5).as_bytes());
    world
}

#[test]
fn joined_recordings_keep_the_bones_of_all_of_them() {
    let world = world();
    let human = human();
    for (recipe, first) in
        [(r#"{"from": "face.csv", "then": [{"from": "whole.heav"}]}"#, "face"), (r#"{"from": "whole.heav", "then": [{"from": "face.csv"}]}"#, "body")]
    {
        let made = made(&world, recipe).unwrap();
        assert!(
            ["pelvis", "upperarm_l", "calf_r", "head"].iter().all(|bone| made.take.moved[usize::from(human.skeleton.find(bone).unwrap())]),
            "{first} first"
        );
        assert!(made.take.curves.contains_key("CTRL_expressions_jawOpen"));
        assert!(made.report.is_some(), "{first} first: the repairs of a body come behind the joins");
        assert_eq!(made.take.touches.len(), made.take.poses.len());
    }
}

#[test]
fn a_mirror_turns_a_face_around() {
    let world = world();
    let [plain, mirrored] = ["false", "true"].map(|mirror| made(&world, &format!(r#"{{"from": "face.csv", "mirror": {mirror}}}"#)).unwrap().take);
    assert_eq!(plain.curves["CTRL_expressions_eyeBlinkL"], mirrored.curves["CTRL_expressions_eyeBlinkR"]);
    assert!(mirrored.curves.get("CTRL_expressions_eyeBlinkL").is_none_or(|row| row.iter().all(|value| *value == 0.0)));
    assert_eq!(plain.curves["CTRL_expressions_jawOpen"], mirrored.curves["CTRL_expressions_jawOpen"]);
    let [a, b] = [&plain, &mirrored].map(|take| common::last(take, "head").turn);
    assert!(a.z.abs() > 0.1 && (a.z + b.z).abs() < 1e-3, "the head looks to the other side: {a} and {b}");
}

#[test]
fn a_part_of_one_picture_is_named_instead_of_a_crash() {
    let world = world();
    for (recipe, part) in [
        (r#"{"from": "whole.heav", "then": [{"from": "whole.heav"}, {"from": "face.csv", "trim": [0, 0]}]}"#, "part 3, face.csv"),
        (r#"{"from": "whole.heav", "trim": [0, 0], "then": [{"from": "face.csv"}]}"#, "part 1, whole.heav"),
        // Long enough for its own rate, but not for that of the part before it.
        (r#"{"from": "whole.heav", "then": [{"from": "face.csv", "trim": [0, 0.017]}]}"#, "part 2, face.csv"),
        (r#"{"from": "whole.heav", "trim": [0, 0], "loop": 0.3}"#, "whole.heav"),
        (r#"{"from": "face.csv", "trim": [0, 0], "loop": 0.3}"#, "face.csv"),
    ] {
        let wrong = made(&world, recipe).err().expect("one picture is too few").to_string();
        assert!(wrong.contains(part) && wrong.contains("single picture"), "{wrong}");
    }
}

#[test]
fn a_recipe_can_physicalize_a_body_and_rejects_an_unknown_preset() {
    let world = world();
    let plain = made(&world, r#"{"from": "whole.heav"}"#).unwrap();
    let phys = made(&world, r#"{"from": "whole.heav", "physicalize": "heavy_tired"}"#).unwrap();
    assert_eq!(phys.take.poses.len(), plain.take.poses.len());
    let report = phys.report.expect("body clip produces a report");
    assert!(report.ghost_force[1].is_finite());
    assert!(report.slide[1] < 5.0, "re-planting after physicalize must keep standing feet planted: {report}");
    assert!(report.beyond.0 <= 0.1, "re-planting after physicalize must stay within joint limits: {report}");

    let err = made(&world, r#"{"from": "whole.heav", "physicalize": "marshmallow"}"#).err().expect("unknown preset must fail");
    assert!(err.to_string().contains("marshmallow"), "{err}");
}
