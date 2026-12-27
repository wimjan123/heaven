//! Where clips go and when they are made again. Everything happens in a made-up project with a home of its own.

mod common;

use std::path::{Path, PathBuf};

use common::{World, face};

fn jaw(take: &heaven_anim::Take) -> f32 {
    *take.curves["CTRL_expressions_jawOpen"].last().unwrap()
}

/// A glTF of a face, with its numbers in a file beside it.
fn gltf(world: &World, folder: &str, most: f32) -> PathBuf {
    let numbers = |values: &[f32]| values.iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<u8>>();
    let times: Vec<f32> = (0..31).map(|it| it as f32 / 30.0).collect();
    let values: Vec<f32> = times.iter().map(|it| it * most).collect();
    world.write(&format!("{folder}/jaw.bin"), &numbers(&[times, values].concat()));
    let about = serde_json::json!({
        "asset": {"version": "2.0"}, "buffers": [{"uri": "jaw.bin", "byteLength": 248}],
        "bufferViews": [{"buffer": 0, "byteLength": 124}, {"buffer": 0, "byteOffset": 124, "byteLength": 124}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 31, "type": "SCALAR", "max": [1.0]}, {"bufferView": 1, "componentType": 5126, "count": 31, "type": "SCALAR"}],
        "meshes": [{"primitives": [{}], "extras": {"targetNames": ["jawOpen"]}}], "nodes": [{"name": "face", "mesh": 0}],
        "animations": [{"samplers": [{"input": 0, "output": 1}], "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}]}]
    });
    world.write(&format!("{folder}/talk.gltf"), about.to_string().as_bytes())
}

/// What lies outside the folder with recordings.
fn outside(world: &World) -> Vec<PathBuf> {
    world.below(&world.root).into_iter().filter(|path| path.extension().is_some_and(|it| it == "heav")).collect()
}

#[test]
fn a_private_recording_stays_in_its_folder() {
    let world = World::new();
    let take = world.write(world.recordings.join("iPhone/secret.csv").to_str().unwrap(), face(0.5).as_bytes());
    let recipe = world.write("BuildData/Motion/Clips/Secret.json", serde_json::json!({"from": take}).to_string().as_bytes());
    let results = world.recordings.canonicalize().unwrap().join("Results");
    for name in [&take, &recipe] {
        assert!(world.clip(name, None, None).unwrap().starts_with(&results));
        assert!(world.take(name).unwrap().private);
        let lying = world.lay(name, false).unwrap();
        assert!(lying.private && lying.file.starts_with(&results), "{}", lying.file.display());
        for to in [world.root.join("Saved/Scenes/take.heav"), world.recordings.join("Results/../../out.heav")] {
            let wrong = world.clip(name, None, Some(&to)).unwrap_err().to_string();
            assert!(wrong.contains("a real person"), "{wrong}");
        }
        assert!(world.clip(name, None, Some(&results.join("mine.heav"))).is_ok(), "a name of your own is fine in there");
    }
    // A clip made of one is as private, and so is a way through a scene that comes from one.
    assert!(world.lay(&results.join("mine.heav"), false).unwrap().private);
    let public = world.write("walk.csv", face(0.5).as_bytes());
    assert!(!world.lay(&public, false).unwrap().private);
    assert!(world.lay(&public, true).unwrap().file.starts_with(&results));
    assert_eq!(outside(&world).into_iter().filter(|path| !path.to_string_lossy().contains("walk")).collect::<Vec<_>>(), Vec::<PathBuf>::new());
}

#[test]
fn a_link_does_not_lead_out_of_the_folder() {
    let world = World::new();
    let take = world.write(world.recordings.join("iPhone/secret.csv").to_str().unwrap(), face(0.5).as_bytes());
    let link = world.root.join("harmless.csv");
    std::os::unix::fs::symlink(&take, &link).unwrap();
    assert!(world.take(&link).unwrap().private);
    // And a public recording that needs one private file is private.
    let public = gltf(&world, "talks", 0.5);
    let bin = world.root.join("talks/jaw.bin");
    let private = world.recordings.join("jaw.bin");
    std::fs::rename(&bin, &private).unwrap();
    std::os::unix::fs::symlink(&private, &bin).unwrap();
    assert!(world.take(&public).unwrap().private);
    assert_eq!(outside(&world), Vec::<PathBuf>::new());
}

#[test]
fn nothing_is_written_over_a_recording() {
    let world = World::new();
    let take = world.write(world.recordings.join("iPhone/take.csv").to_str().unwrap(), face(0.5).as_bytes());
    let public = world.write("walk.csv", face(0.5).as_bytes());
    assert!(world.clip(&public, None, Some(&take)).unwrap_err().to_string().contains("between the recordings"));
    assert_eq!(std::fs::read(&take).unwrap(), face(0.5).as_bytes());
}

#[test]
fn a_clip_on_somebody_else_is_another_clip() {
    let world = World::new();
    let check = world.clip(&world.write("walk.csv", face(0.5).as_bytes()), None, Some(&world.root.join("check.heav"))).unwrap();
    let before = std::fs::read(&check).unwrap();
    let on = world.clip(&check, Some("ActorB"), None).unwrap();
    assert_ne!(on, check);
    let again = world.clip(&check, None, None).unwrap();
    assert!(again != check && again != on, "somebody else is somewhere else");
    let link = world.root.join("link.heav");
    std::os::unix::fs::symlink(&check, &link).unwrap();
    for to in [&check, &world.root.join("Saved/../check.heav"), &link] {
        assert!(world.clip(&check, Some("ActorB"), Some(to)).unwrap_err().to_string().contains("made from"));
    }
    assert_eq!(std::fs::read(&check).unwrap(), before);
}

#[test]
fn a_clip_says_everything_it_was_made_from() {
    let world = World::new();
    gltf(&world, "talks", 0.5);
    let recipe = world.write("BuildData/Motion/Clips/Talk.json", br#"{"from": "talks/talk.gltf", "then": [{"from": "talks/talk.gltf"}]}"#);
    let there = |lying: &heaven_clip::Lying| {
        let root = world.root.canonicalize().unwrap();
        let mut names: Vec<String> = lying
            .inputs
            .iter()
            .filter(|(_, state)| state.is_some())
            .map(|(path, _)| Path::new(path).canonicalize().unwrap().strip_prefix(&root).unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let whole = ["BuildData/Motion/Clips/Talk.json", "BuildData/Motion/arkit.json", "people/ActorB", "talks/jaw.bin", "talks/talk.gltf"];
    let first = world.lay(&recipe, false).unwrap();
    assert_eq!(there(&first), whole);
    assert_eq!(first.version, "1");
    // The second time it comes from the shelf, and that knows as much.
    assert_eq!(there(&world.lay(&recipe, false).unwrap()), whole);
    // A place that was looked at first counts too, for whoever puts a file there later.
    let beside = world.root.join("BuildData/Motion/Clips/talks/talk.gltf");
    assert!(first.inputs.iter().any(|(path, state)| state.is_none() && Path::new(path).ends_with(beside.strip_prefix(&world.root).unwrap())));
}

#[test]
fn two_folders_with_the_same_name_do_not_share_a_clip() {
    let world = World::new();
    let [one, two] = [("one", 0.25), ("two", 0.75)].map(|(folder, most)| (world.write(&format!("{folder}/walk.csv"), face(most).as_bytes()), most));
    for _ in 0..2 {
        for (path, most) in [&one, &two] {
            assert!((jaw(&world.take(path).unwrap().take) - most).abs() < 1e-3);
        }
    }
    assert_eq!(world.below(&world.root.join("Saved/Clips")).len(), 2);
}

#[test]
fn a_clip_is_made_again_when_anything_it_needs_changed() {
    let world = World::new();
    let talk = gltf(&world, "talks", 0.5);
    let recipe = world.write("Talk.json", br#"{"from": "talks/talk.gltf"}"#);
    let time = |world: &World| world.below(&world.root.join("Saved/Clips"))[0].metadata().unwrap().modified().unwrap();
    world.take(&recipe).unwrap();
    let made = time(&world);
    world.take(&recipe).unwrap();
    assert_eq!(time(&world), made, "nothing changed");
    // Older than the clip, as after going back to an earlier version of a file.
    let old = |path: &Path| {
        std::fs::File::options().write(true).open(path).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1)).unwrap()
    };
    gltf(&world, "talks", 0.75);
    old(&world.root.join("talks/jaw.bin"));
    assert!((jaw(&world.take(&recipe).unwrap().take) - 0.75).abs() < 1e-3, "the numbers beside it");
    world.write("Talk.json", br#"{"from": "talks/talk.gltf", "trim": [0, 0.5]}"#);
    old(&recipe);
    assert!((world.take(&recipe).unwrap().take.seconds() - 0.5).abs() < 1e-3, "the recipe");
    for needed in ["BuildData/Motion/arkit.json", "people/ActorA"] {
        let made = time(&world);
        old(&world.root.join(needed));
        world.take(&recipe).unwrap();
        assert_ne!(time(&world), made, "{needed}");
    }
    let made = time(&world);
    world.order_of("2", |shelf| shelf.take(&shelf.find(recipe.to_str().unwrap(), None).unwrap())).unwrap();
    assert_ne!(time(&world), made, "the code");
    world.take(&recipe).unwrap();
    std::fs::remove_file(world.root.join("talks/jaw.bin")).unwrap();
    let wrong = format!("{:#}", world.take(&talk).err().unwrap());
    assert!(wrong.contains("jaw.bin"), "{wrong}");
    assert!(world.take(&recipe).is_err(), "what is gone is not good enough any more");
}

#[test]
fn half_a_clip_is_made_again() {
    let world = World::new();
    let walk = world.write("walk.csv", face(0.5).as_bytes());
    let cut = |path: &Path| {
        let bytes = std::fs::read(path).unwrap();
        std::fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
    };
    world.take(&walk).unwrap();
    cut(&world.below(&world.root.join("Saved/Clips"))[0]);
    assert!((jaw(&world.take(&walk).unwrap().take) - 0.5).abs() < 1e-3);
    let lying = world.lay(&walk, false).unwrap();
    let whole = std::fs::read(&lying.file).unwrap();
    cut(&lying.file);
    assert_eq!(world.lay(&walk, false).unwrap().file, lying.file);
    assert_eq!(std::fs::read(&lying.file).unwrap(), whole);
    assert_eq!(world.below(&world.root.join("Saved/Scenes")).len(), 1, "and nothing else is left behind");
}
