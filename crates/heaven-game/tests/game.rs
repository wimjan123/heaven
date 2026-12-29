//! A small scene played as somebody would, without a window and without a card: he walks to a thing, looks at it, waits for nobody, is
//! directed for a while, and goes on into the next scene from where he stands.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use anyhow::Result;
use glam::Vec3;
use heaven_asset::Fonts;
use heaven_game::{
    Game, Held, Key, Story, What,
    game::{Files, around},
    handles::{Handles, Pressed, Tells},
    ride::{Drawn, Hums, Part, Ride, Spots},
};
use heaven_scene::{Lies, plan::Plan};
use serde_json::{Value, json};

const TEXT: &str = r#"title: First
place: Box
cast: One, Two
kind: story
control: free
---
<<cue opens>>
<<jump First_Around>>
===
title: First_Around
---
-> Look at the table #look:table #once #line:first_a
    <<jump First_Around>>
-> Go to the door #look:door #line:first_b
    <<cue she_comes>>
    Two: Here I am. #line:first_c
===
"#;
const AFTER_A_LINE: &str = r#"title: Second
place: Box
cast: One, Two
kind: story
after: First
control: free
---
Two: I am over there. #line:second_b
<<cue she_waits>>
Two: There you are. #line:second_a
===
"#;
const AFTER: &str = r#"title: Second
place: Box
cast: One, Two
kind: story
after: First
control: free
---
<<cue she_waits>>
<<cue he_lights>>
Two: There you are. #line:second_a
===
"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }

    /// Beats one after the other, each with its seconds, and where it loops when it waits.
    fn plan(&self, scene: &str, beats: &[(&str, &str, u32, Option<u32>, i32)], directs: Value) -> Plan {
        let (mut rows, mut at) = (Vec::new(), 0);
        for (id, kind, seconds, again, before) in beats {
            let end = at + 30 * seconds;
            rows.push(json!({"id": id, "kind": kind, "in": at, "out": end, "speak": at, "hush": end, "loop": again.map_or(-1, |it| i64::from(at + it)),
                "runsOn": *id == "he_lights", "ends": false, "before": before}));
            at = end;
        }
        // A camera that stands at the table and looks along +Y, which is -Y of the files.
        let camera: Vec<u8> = (0..=at)
            .flat_map(|_| [100.0f32, -100.0, 150.0, 0.0, 0.0, -0.707_106_77, 0.707_106_77, 74.0, 4.0, 200.0, 0.0, 1.0, 1.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        self.write(&format!("Saved/Scenes/{scene}/Camera.bin"), camera);
        let plan = json!({"scene": scene, "key": "k", "fps": 30, "frames": at, "place": "Box", "origin": [0, 0, 0], "yaw": 0, "beats": rows, "cast": [], "sounds": [],
            "background": null, "lamps": [], "directs": directs, "glide": 1.0,
            "camera": {"file": "Camera.bin", "channels": ["fov", "fstop", "focus", "blur", "light", "lids", "smear"]}});
        self.write(&format!("Saved/Scenes/{scene}/plan.json"), plan.to_string());
        Plan::open(&self.0.join(format!("Saved/Scenes/{scene}/plan.json")), |_| anyhow::bail!("no clips")).unwrap()
    }
}

fn game(name: &str) -> Result<(Folder, Game, Plan)> {
    let folder = Folder(std::env::temp_dir().join(format!("heaven-game-{name}-{}", std::process::id())));
    folder.write("BuildData/Game.json", r#"{"player": "One", "first": "First"}"#);
    folder.write("BuildData/Motion/leaps.json", include_str!("leaps.json"));
    folder.write(
        "BuildData/Places/Box.json",
        r#"{"spots": {"start": {"at": [0, 0, 0]}, "table": {"at": [1, 1, 0], "bearing": 0}, "door": {"at": [0, 3, 0], "bearing": 0}},
            "boxes": [{"at": [0, 0, -0.1], "size": [20, 20, 0.2]}]}"#,
    );
    folder.write("BuildData/Story/First/First.yarn", TEXT);
    folder.write(
        "BuildData/Story/First/montage.json",
        r#"{"player": {"at": "start"}, "looks": {"table": {"at": "table", "high": 0.8}, "door": {"at": "door", "high": 1.2}}}"#,
    );
    folder.write("BuildData/Story/Second/Second.yarn", AFTER);
    folder.write(
        "BuildData/Story/Second/montage.json",
        r#"{"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": {"take": 1, "loop": 2, "waits": {"at": "door"}}}}"#,
    );
    let beats = [("opens", "Cue", 1, None, -1), ("first_a", "Choice", 3, Some(30), 0), ("she_comes", "Cue", 2, None, 1), ("first_c", "Line", 2, None, 2)];
    let plan = folder.plan("First", &beats, json!([[120, 240]]));
    let home = folder.0.join("home");
    let game = Game::new(Files::new(&folder.0, &home), &home, Fonts::empty(), "First", Story::default())?;
    Ok((folder, game, plan))
}

/// Lets seconds pass, in pictures.
fn go(game: &mut Game, plan: &Plan, now: &mut f64, seconds: f64) {
    for _ in 0..(seconds * 60.0) as usize {
        *now += 1.0 / 60.0;
        let there = around(plan, game.play.second(plan));
        game.until(plan, *now, &there);
        let staged = plan.at(game.play.second(plan)).view.map(|it| heaven_asset::Camera {
            eye: it.at,
            turn: it.turn * glam::Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
            width: 1.3,
            lens: None,
        });
        game.view(plan, staged.unwrap(), &there, 1.0 / 60.0);
    }
}

fn turn_to(game: &mut Game, at: [f32; 3]) {
    game.roam.as_mut().unwrap().walker.look_at(at.into());
}

#[test]
fn he_looks_at_things_in_any_order_and_the_story_goes_on() {
    let (folder, mut game, plan) = game("looks").unwrap();
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);
    assert_eq!(game.prompt(), None, "nothing is near him");
    // He walks to the table.
    turn_to(&mut game, [1.0, 1.0, 0.8]);
    game.roam.as_mut().unwrap().held.ahead = true;
    go(&mut game, &plan, &mut now, 0.8);
    game.roam.as_mut().unwrap().held.ahead = false;
    turn_to(&mut game, [1.0, 1.6, 0.8]);
    go(&mut game, &plan, &mut now, 0.5);
    assert_eq!(game.prompt().as_deref(), Some("Look at the table"));
    game.key(&plan, Key::Use);
    go(&mut game, &plan, &mut now, 1.0);
    assert_eq!(game.prompt(), None, "he looked at it, and once is enough");
    // To the door, where the staging takes over.
    turn_to(&mut game, [0.0, 3.6, 1.2]);
    game.roam.as_mut().unwrap().held.ahead = true;
    go(&mut game, &plan, &mut now, 1.3);
    game.roam.as_mut().unwrap().held.ahead = false;
    turn_to(&mut game, [0.0, 3.6, 1.2]);
    go(&mut game, &plan, &mut now, 0.4);
    assert_eq!(game.prompt().as_deref(), Some("Go to the door"));
    game.key(&plan, Key::Use);
    go(&mut game, &plan, &mut now, 0.5);
    assert!(game.is_directed(&plan), "the camera has him now");
    go(&mut game, &plan, &mut now, 4.0);
    assert!(game.play.is_over());
    assert!(game.happened.iter().any(|it| it.what == What::Begins("first_c".into())));
    assert_eq!(game.next().as_deref(), Some("Second"));

    // He goes on from where the camera left him, and she waits until he is at the door.
    let beats = [("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 2, None, 0)];
    let plan = folder.plan("Second", &beats, json!([]));
    let story = Story { now: None, ..game.play.story.clone() };
    game.enter("Second", story, now).unwrap();
    go(&mut game, &plan, &mut now, 0.2);
    let feet = game.roam.as_ref().unwrap().walker.feet;
    assert!(feet.distance(Vec3::new(1.0, 1.0, 0.0)) < 0.2, "the camera left him at the table, and he stands at {feet}");
    go(&mut game, &plan, &mut now, 6.0);
    assert_eq!(game.play.story.now.as_ref().unwrap().at, "she_waits", "he is not there yet");
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    go(&mut game, &plan, &mut now, 0.3);
    assert_eq!(game.play.story.now.as_ref().unwrap().at, "second_a");
}

/// Something that he can ride from the start, and whose motor starts when somebody turns the key.
#[derive(Default)]
struct Cart {
    key: Arc<AtomicBool>,
    rider: Option<heaven_scene::Mount>,
    view: Option<heaven_asset::Camera>,
    bends: bool,
}

impl Ride for Cart {
    fn begins(&mut self, _: &str, _: Option<&Value>, _: Spots) -> Result<()> {
        Ok(())
    }
    fn tick(&mut self, _: &Held, _: Vec3, _: Vec3, _: f32, _: Spots) -> Vec<String> {
        self.key.swap(false, Relaxed).then(|| "Starts".into()).into_iter().collect()
    }
    fn prompt(&self, _: Vec3) -> Option<String> {
        None
    }
    fn uses(&mut self) {}
    fn view(&self) -> Option<heaven_asset::Camera> {
        self.view
    }
    fn mounts(&self) -> Vec<(String, heaven_scene::Mount)> {
        self.rider.map(|it| ("One".into(), it)).into_iter().collect()
    }
    fn bends_on_foot(&self) -> bool {
        self.bends
    }
    fn stands(&self) -> Option<heaven_scene::Lies> {
        self.view.map(|_| Lies::default())
    }
    fn drawn(&self) -> Drawn {
        Drawn::default()
    }
    fn hums(&self) -> Vec<Hums> {
        Vec::new()
    }
    fn save(&self) -> Value {
        Value::Null
    }
    fn load(&mut self, _: &Value) -> Result<()> {
        Ok(())
    }
}

#[test]
fn a_ride_can_take_his_body_before_it_takes_his_view() {
    use heaven_anim::{Place, mannequin, mount};
    let (_folder, mut game, plan) = game("getting_on").unwrap();
    game.traces.drawn_feet = true;
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 0.1);
    let walker = &mut game.roam.as_mut().unwrap().walker;
    let upright = walker.camera();
    walker.pitch = -1.55;
    go(&mut game, &plan, &mut now, 0.6);
    let mut eye = game.roam.as_ref().unwrap().walker.seen().eye;
    assert!(eye.distance(upright.eye) > 0.15);
    let rider = mount::standing(&mannequin::human(), Place::HERE, upright.eye, glam::Quat::IDENTITY);
    // Carrying equipment can leave him free to lean, without moving either grip or boot.
    game.ride = Some(Box::new(Cart { rider: Some(rider), bends: true, ..Cart::default() }));
    go(&mut game, &plan, &mut now, 0.3);
    let walking = game.mounts()[0].1;
    assert_eq!(walking.soles, rider.soles);
    assert!(walking.chest.angle_between(rider.chest) > 0.4);
    assert!(walking.eyes.unwrap().distance(eye) < 0.015);
    for frame in 0..60 {
        if frame == 0 || frame == 4 {
            game.ride = Some(Box::new(Cart { rider: Some(rider), view: (frame == 4).then_some(upright), ..Cart::default() }));
        }
        now += 1.0 / 60.0;
        let there = around(&plan, game.play.second(&plan));
        game.until(&plan, now, &there);
        assert!(!game.roam.as_ref().unwrap().walker.leans_over);
        let view = game.view(&plan, upright, &there, 1.0 / 60.0).0;
        let aboard = game.mounts()[0].1;
        assert_eq!(aboard.soles, rider.soles);
        assert!(aboard.eyes.unwrap().distance(view.eye) < 0.015);
        assert!(eye.distance(view.eye) < 0.03, "{frame}: from {eye} to {}", view.eye);
        eye = view.eye;
    }
    assert!(eye.distance(upright.eye) < 0.001);
}

/// The name of the line or cue that is on after he stood at the door for a while, and after the motor started.
fn at_the_door(name: &str, goes_on: &Value) -> [String; 2] {
    let (folder, mut game, _) = game(name).unwrap();
    let cue = json!({"take": 1, "loop": 2, "waits": {"at": "door"}, "vehicle": {"goes_on": goes_on}});
    let staging = json!({"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": cue}});
    folder.write("BuildData/Story/Second/montage.json", staging.to_string());
    let beats = [("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 9, None, 0)];
    let plan = folder.plan("Second", &beats, json!([]));
    let key = Arc::<AtomicBool>::default();
    let mut now = 0.0;
    game.enter("Second", Story::default(), now).unwrap();
    game.ride = Some(Box::new(Cart { key: key.clone(), ..Cart::default() }));
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    let mut then = |started: bool| {
        key.store(started, Relaxed);
        go(&mut game, &plan, &mut now, 3.5);
        game.play.story.now.as_ref().unwrap().at.clone()
    };
    [then(false), then(true)]
}

#[test]
fn a_cue_can_wait_for_the_motor_and_not_for_the_place() {
    assert_eq!(at_the_door("either", &json!({"event": "Starts"})), ["second_a", "second_a"], "whichever comes first");
    assert_eq!(at_the_door("only", &json!({"event": "Starts", "only": true})), ["she_waits", "second_a"], "he is at the door, but the motor is off");
}

/// Something that has him from the first picture, stands where somebody puts it, and writes down which cues were behind him.
#[derive(Clone, Default)]
struct Raft(Arc<Mutex<(Vec3, Vec<String>)>>);

impl Ride for Raft {
    fn begins(&mut self, _: &str, _: Option<&Value>, _: Spots) -> Result<()> {
        Ok(())
    }
    fn passes(&mut self, cue: &str, _: &Value, ends: Option<heaven_scene::Lies>, _: Spots) -> Result<()> {
        let mut it = self.0.lock().unwrap();
        it.1.push(cue.into());
        it.0 = ends.map_or(it.0, |it| it.at);
        Ok(())
    }
    fn tick(&mut self, _: &Held, _: Vec3, _: Vec3, _: f32, _: Spots) -> Vec<String> {
        Vec::new()
    }
    fn prompt(&self, _: Vec3) -> Option<String> {
        None
    }
    fn uses(&mut self) {}
    fn view(&self) -> Option<heaven_asset::Camera> {
        None
    }
    fn stands(&self) -> Option<heaven_scene::Lies> {
        Some(heaven_scene::Lies::new(self.0.lock().unwrap().0, 0.0))
    }
    fn drawn(&self) -> Drawn {
        Drawn::default()
    }
    fn hums(&self) -> Vec<Hums> {
        Vec::new()
    }
    fn save(&self) -> Value {
        json!(self.0.lock().unwrap().0.to_array())
    }
    fn load(&mut self, from: &Value) -> Result<()> {
        self.0.lock().unwrap().0 = Vec3::from_array(serde_json::from_value(from.clone())?);
        Ok(())
    }
}

/// The second scene with something that carries him to the door, where its first cue waits for him for at least three seconds.
fn carried(name: &str) -> (Folder, Game, Plan, Raft) {
    let (folder, mut game, _) = game(name).unwrap();
    let cue = json!({"take": 3, "loop": 2, "waits": {"at": "door"}, "vehicle": {"name": "Raft"}});
    let staging = json!({"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": cue}});
    folder.write("BuildData/Story/Second/montage.json", staging.to_string());
    let plan = folder.plan("Second", &[("she_waits", "Cue", 5, Some(90), -1), ("second_a", "Line", 9, None, 0)], json!([]));
    game.enter("Second", Story::default(), 0.0).unwrap();
    let raft = Raft::default();
    game.ride = Some(Box::new(raft.clone()));
    (folder, game, plan, raft)
}

#[test]
fn whoever_drove_past_the_spot_does_not_have_to_come_back() {
    let on = |game: &Game| game.play.story.now.as_ref().unwrap().at.clone();
    let (_folder, mut game, plan, raft) = carried("drove_past");
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.0);
    let never = game.save();
    raft.0.lock().unwrap().0 = Vec3::new(0.0, 3.0, 0.0);
    go(&mut game, &plan, &mut now, 0.3);
    raft.0.lock().unwrap().0 = Vec3::new(0.0, -2.0, 0.0);
    go(&mut game, &plan, &mut now, 0.3);
    let kept = game.save();
    assert_eq!((on(&game).as_str(), never.came, kept.came), ("she_waits", false, true));
    go(&mut game, &plan, &mut now, 2.5);
    assert_eq!(on(&game), "second_a", "he passed the door in the first seconds of the cue");
    // The same in a game that was kept between the door and the end of the cue, and not in one from before the door.
    for (kept, then) in [(kept, "second_a"), (never, "she_waits")] {
        let kept = serde_json::from_str::<heaven_game::saves::Saved>(&serde_json::to_string(&kept).unwrap()).unwrap();
        game.enter("Second", kept.story.clone(), now).unwrap();
        game.ride = Some(Box::new(raft.clone()));
        game.stands_again(&kept);
        go(&mut game, &plan, &mut now, 4.0);
        assert_eq!(on(&game), then);
    }
}

#[test]
fn somebody_who_comes_in_halfway_is_where_the_cue_before_ends() {
    let (_folder, mut game, plan, raft) = carried("halfway");
    assert!(game.play.seek(&Story::default(), &plan, 6.0));
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 0.2);
    let it = raft.0.lock().unwrap();
    assert_eq!(it.1, ["she_waits"]);
    assert!(it.0.distance(Vec3::new(0.0, 3.0, 0.0)) < 1.0, "the door is where that cue waited for him, and he is at {}", it.0);
}

/// Something that he does with his hands in one cue, and that is done when somebody says so.
/// It also begins `he_lights`.
struct Buckle(&'static str, Arc<AtomicBool>);

impl Handles for Buckle {
    fn enters(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    fn begins(&mut self, cue: &str) -> bool {
        cue == self.0
    }
    fn is_done(&self, _: &str) -> bool {
        self.1.load(Relaxed)
    }
    fn asks(&self, cue: &str) -> bool {
        cue == "he_lights" && cue == self.0
    }
    fn began(&self, _: &str) -> bool {
        self.1.load(Relaxed)
    }
    fn ends(&mut self, _: &str) {}
    fn holds_him(&self) -> bool {
        false
    }
    fn prompt(&self, _: &heaven_asset::Camera, _: Spots) -> Option<(String, f32)> {
        (self.0 == "hold").then(|| ("Hold tight".into(), 0.375))
    }
    fn wants(&self, _: Spots) -> Option<(Vec3, Vec3)> {
        None
    }
    fn tick(&mut self, _: Pressed, _: &heaven_asset::Camera, _: f32, _: Spots) -> Vec<Tells> {
        Vec::new()
    }
    fn view(&self, camera: heaven_asset::Camera) -> heaven_asset::Camera {
        camera
    }
    fn drawn(&self, _: &heaven_asset::Camera) -> Vec<Part> {
        Vec::new()
    }
    fn save(&self) -> Value {
        Value::Null
    }
    fn load(&mut self, _: &Value) -> Result<()> {
        Ok(())
    }
}

#[test]
fn a_hold_fills_the_key_and_leaves_the_words_still() {
    let (_folder, mut game, plan) = game("hold").unwrap();
    game.handles = Some(Box::new(Buckle("hold", Arc::default())));
    go(&mut game, &plan, &mut 0.0, 1.5);
    assert_eq!(game.prompt().as_deref(), Some("Hold tight"));
    let mut out = Vec::new();
    game.draw(&plan, None, &heaven_asset::Camera::default(), std::iter::empty(), glam::vec2(1280.0, 720.0), 0.2, &mut out);
    assert!(out.iter().any(|it| matches!(it, heaven_asset::Stroke::Coffin { part: heaven_asset::ui::Part::Body(0.375), .. })));
}

/// The line that is on after so many seconds with something in his hands, and when it began. He is done after `done` seconds.
fn with_his_hands(name: &str, done: f64, seconds: f64) -> (String, f64) {
    let (folder, mut game, _) = game(name).unwrap();
    let beats = [("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 9, None, 0)];
    let plan = folder.plan("Second", &beats, json!([]));
    let is_done = Arc::<AtomicBool>::default();
    game.enter("Second", Story::default(), 0.0).unwrap();
    game.handles = Some(Box::new(Buckle("she_waits", is_done.clone())));
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, done.min(seconds));
    assert_eq!(game.play.story.now.as_ref().unwrap().at, "she_waits", "it lasts until he did it");
    is_done.store(true, Relaxed);
    go(&mut game, &plan, &mut now, seconds - done);
    let moment = game.play.story.now.as_ref().unwrap();
    (moment.at.clone(), moment.since)
}

#[test]
fn whoever_takes_long_with_his_hands_misses_nothing_of_what_comes_after() {
    let (at, since) = with_his_hands("hands", 20.0, 20.5);
    assert!(at == "second_a" && (since - 20.0).abs() < 0.1, "{at} began at {since:.1} s, and he was busy for 20 s");
}

#[test]
fn a_wait_keeps_the_grip_of_the_picture_that_is_still_on() {
    let (folder, mut game, _) = game("wait_grip").unwrap();
    let beats = [("she_waits", "Cue", 3, Some(30), -1), ("he_lights", "Cue", 2, None, 0), ("second_a", "Line", 3, None, 1)];
    let plan = folder.plan("Second", &beats, json!([]));
    game.enter("Second", Story::default(), 0.0).unwrap();
    game.handles = Some(Box::new(Buckle("he_lights", Arc::default())));
    game.traces.drawn_feet = true;
    Arc::make_mut(&mut game.staging).hands.insert("she_waits".into(), true);
    game.roam.as_mut().unwrap().put(Lies::new(Vec3::Y * 3.0, 0.0));
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 4.0);
    game.roam.as_mut().unwrap().walker.pitch = -1.55;
    for _ in 0..180 {
        go(&mut game, &plan, &mut now, 1.0 / 60.0);
        assert_eq!(game.play.held(&plan).unwrap().0, "he_lights");
        assert_eq!(game.staged_hands(&plan), Some(true));
        assert!(!game.roam.as_ref().unwrap().walker.leans_over);
    }
}

#[test]
fn a_cue_on_the_way_waits_until_he_begins_it() {
    let (folder, mut game, _) = game("asks").unwrap();
    let beats = [("she_waits", "Cue", 3, Some(30), -1), ("he_lights", "Cue", 2, None, 0), ("second_a", "Line", 3, None, 1)];
    let plan = folder.plan("Second", &beats, json!([]));
    let begins = |game: &Game, what: &str| game.happened.iter().any(|it| it.what == What::Begins(what.into()));
    for presses in [true, false] {
        let mut now = 0.0;
        let pressed = Arc::<AtomicBool>::default();
        game.happened.clear();
        game.enter("Second", Story::default(), 0.0).unwrap();
        game.handles = Some(Box::new(Buckle("he_lights", pressed.clone())));
        game.roam.as_mut().unwrap().put(heaven_scene::Lies::new([0.0, 3.0, 0.0].into(), 0.0));
        for _ in 0..8 {
            go(&mut game, &plan, &mut now, 1.0);
        }
        assert_eq!(game.play.held(&plan).unwrap().0, "he_lights");
        assert!((1.0..3.0).contains(&game.play.second(&plan)), "the loop before it goes on: {}", game.play.second(&plan));
        assert!(begins(&game, "she_waits") && !begins(&game, "he_lights"));
        assert_eq!(game.says(&plan), None, "nobody reads the line behind it yet");
        let ahead = game.play.ahead(&plan, now + 9.0);
        assert!(!ahead.is_empty() && ahead.iter().all(|it| it.strip.end <= 3.01), "nothing of it is heard yet: {ahead:?}");
        if presses {
            pressed.store(true, Relaxed);
            go(&mut game, &plan, &mut now, 0.5);
            assert!((3.4..3.6).contains(&game.play.second(&plan)) && begins(&game, "he_lights"), "{}", game.play.second(&plan));
            go(&mut game, &plan, &mut now, 2.0);
            assert!(game.play.held(&plan).is_none() && game.play.second(&plan) > 5.0, "and it goes on from there: {}", game.play.second(&plan));
        } else {
            go(&mut game, &plan, &mut now, 70.0);
            assert!(game.play.held(&plan).is_some(), "whoever plays has all the time");
        }
    }
}

#[test]
fn a_film_goes_on_without_what_nobody_gets_done_and_a_player_has_all_the_time() {
    let at = |name: &str, led: bool| {
        let (folder, mut game, _) = game(name).unwrap();
        let beats = [("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 9, None, 0)];
        let plan = folder.plan("Second", &beats, json!([]));
        game.enter("Second", Story::default(), 0.0).unwrap();
        game.handles = Some(Box::new(Buckle("she_waits", Arc::default())));
        game.roam.as_mut().unwrap().put(Lies::new([0.0, 3.0, 0.0].into(), 0.0));
        for picture in 0..65 * 30 {
            let there = around(&plan, game.play.second(&plan));
            if led {
                game.leads(&plan, None, &there, 1.0 / 30.0);
            }
            game.until(&plan, f64::from(picture) / 30.0, &there);
        }
        game.play.story.now.as_ref().unwrap().at.clone()
    };
    assert_eq!([at("film", true), at("patient", false)], ["second_a", "she_waits"]);
}

#[test]
fn sound_stays_in_the_loop_when_a_line_hands_over_to_a_waiting_cue() {
    let (folder, mut game, _) = game("wait_sound").unwrap();
    folder.write("BuildData/Story/Second/Second.yarn", AFTER_A_LINE);
    let beats = [("second_b", "Line", 1, None, -1), ("she_waits", "Cue", 3, Some(30), 0), ("second_a", "Line", 9, None, 1)];
    let plan = folder.plan("Second", &beats, json!([]));
    game.enter("Second", Story::default(), 0.0).unwrap();
    game.until(&plan, 0.0, &around(&plan, 0.0));
    game.until(&plan, 1.0, &around(&plan, 1.0));
    // The mixer asks on the change of cue, one tick before the first position check.
    let ahead = game.play.ahead(&plan, 9.0);
    assert!(ahead.len() > 1 && ahead.iter().all(|it| it.strip.end <= 4.0), "{ahead:?}");
    game.until(&plan, 6.0, &around(&plan, 2.0));
    assert_eq!(game.play.on(&plan), Some("she_waits"));
    game.roam.as_mut().unwrap().put(Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    game.until(&plan, 6.1, &around(&plan, 2.1));
    let resumed = game.play.ahead(&plan, 9.0);
    assert_eq!(resumed[0].strip.start, 4.0);
    assert_eq!(resumed[0].at, 6.1);
}

#[test]
fn a_cue_that_loops_from_its_first_picture_waits_for_him_after_a_line() {
    let (folder, mut game, _) = game("loops").unwrap();
    folder.write("BuildData/Story/Second/Second.yarn", AFTER_A_LINE);
    let beats = [("second_b", "Line", 1, None, -1), ("she_waits", "Cue", 2, Some(0), 0), ("second_a", "Line", 9, None, 1)];
    let plan = folder.plan("Second", &beats, json!([]));
    let mut now = 0.0;
    game.enter("Second", Story::default(), now).unwrap();
    // The one who gives the answers of a film runs along in every game, also when he has none to give.
    let mut sits = heaven_game::StandIn::default();
    let mut then = |game: &mut Game, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            now += 1.0 / 60.0;
            let there = around(&plan, game.play.second(&plan));
            game.until(&plan, now, &there);
            sits.until(&mut game.play, &plan, now, &mut game.happened).unwrap();
        }
        game.play.story.now.as_ref().unwrap().at.clone()
    };
    assert_eq!(then(&mut game, 0.9), "second_b");
    let ahead = game.play.ahead(&plan, 5.0);
    assert!(ahead.last().unwrap().strip.start >= 3.0, "the sound of the line behind the cue is there in time: {ahead:?}");
    assert_eq!(then(&mut game, 1.0), "she_waits", "he is not at the door yet");
    game.roam.as_mut().unwrap().put(Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    assert_eq!(then(&mut game, 0.2), "second_a", "he is, and it goes on");
}

#[test]
fn a_kept_game_begins_where_he_stood_also_when_the_camera_has_him() {
    let (_folder, mut game, plan) = game("camera").unwrap();
    let (mut now, spot) = (0.0, Vec3::new(2.0, -1.0, 0.0));
    let feet = |game: &Game| game.roam.as_ref().unwrap().walker.feet;
    let opens = |game: &mut Game, story: Story, now| {
        game.forgets();
        game.enter("First", story, now).unwrap();
    };
    go(&mut game, &plan, &mut now, 1.5);
    let start = feet(&game);
    game.roam.as_mut().unwrap().put(Lies::new(spot, 1.0));
    let saved = game.save();
    // He goes on until the staging has the view, from somewhere else in the same place.
    game.roam.as_mut().unwrap().put(Lies::new([0.0, 2.4, 0.0].into(), 0.0));
    turn_to(&mut game, [0.0, 3.6, 1.2]);
    go(&mut game, &plan, &mut now, 0.2);
    game.key(&plan, Key::Use);
    go(&mut game, &plan, &mut now, 0.5);
    assert!(game.is_directed(&plan));
    opens(&mut game, saved.story.clone(), now);
    game.stands_again(&saved);
    go(&mut game, &plan, &mut now, 0.1);
    assert!(!game.is_directed(&plan) && feet(&game).distance(spot) < 0.01, "he stands at {}", feet(&game));
    opens(&mut game, Story::default(), now);
    assert!(feet(&game).distance(start) < 0.01, "a new game begins at its beginning, and not at {}", feet(&game));
}

#[test]
fn whoever_goes_away_finds_the_game_waiting() {
    let (_folder, mut game, plan) = game("away").unwrap();
    go(&mut game, &plan, &mut 0.0, 1.5);
    game.rests();
    assert!(game.stands_still());
    game.menu.show(heaven_game::menu::Leaf::Games);
    game.rests();
    assert_eq!(game.menu.leaf(), Some(heaven_game::menu::Leaf::Games), "a page that he had open is still there");
    game.key(&plan, Key::Escape);
    game.key(&plan, Key::Escape);
    assert!(!game.stands_still(), "and he goes on when he wants");
}

#[test]
fn a_kept_game_goes_on_where_he_stood() {
    let (_folder, mut game, plan) = game("kept").unwrap();
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::new([2.0, -1.0, 0.0].into(), 1.0));
    let saved = game.save();
    let text = serde_json::to_string(&saved).unwrap();
    let saved: heaven_game::saves::Saved = serde_json::from_str(&text).unwrap();
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::default());
    game.enter("First", saved.story.clone(), now).unwrap();
    game.stands_again(&saved);
    let walker = &game.roam.as_ref().unwrap().walker;
    assert!(walker.feet.distance([2.0, -1.0, 0.0].into()) < 0.01 && (walker.yaw - 1.0).abs() < 1e-4);
    assert_eq!(game.play.story.now.as_ref().unwrap().at, "first_a");
    assert!(Path::new(&game.files.root).exists());
}

/// Pockets that get one thing fuller in every scene.
struct Pockets(Vec<String>);

impl Handles for Pockets {
    fn enters(&mut self, scene: &str) -> Result<()> {
        self.0.push(scene.into());
        Ok(())
    }
    fn begins(&mut self, _: &str) -> bool {
        false
    }
    fn is_done(&self, _: &str) -> bool {
        true
    }
    fn ends(&mut self, _: &str) {}
    fn holds_him(&self) -> bool {
        false
    }
    fn prompt(&self, _: &heaven_asset::Camera, _: Spots) -> Option<(String, f32)> {
        None
    }
    fn wants(&self, _: Spots) -> Option<(Vec3, Vec3)> {
        None
    }
    fn tick(&mut self, _: Pressed, _: &heaven_asset::Camera, _: f32, _: Spots) -> Vec<Tells> {
        Vec::new()
    }
    fn view(&self, camera: heaven_asset::Camera) -> heaven_asset::Camera {
        camera
    }
    fn drawn(&self, _: &heaven_asset::Camera) -> Vec<Part> {
        Vec::new()
    }
    fn save(&self) -> Value {
        json!(self.0)
    }
    fn load(&mut self, from: &Value) -> Result<()> {
        self.0 = serde_json::from_value(from.clone())?;
        Ok(())
    }
}

#[test]
fn another_game_begins_with_empty_pockets() {
    let (_folder, mut game, _) = game("pockets").unwrap();
    let empty = || -> Option<Box<dyn Handles>> { Some(Box::new(Pockets(Vec::new()))) };
    let begins = |game: &mut Game, name: &str, hands| {
        game.enter(name, Story::default(), 0.0).unwrap();
        game.takes_up(name, hands);
    };
    begins(&mut game, "First", empty());
    begins(&mut game, "Second", None);
    let kept = game.save();
    assert_eq!(kept.hands, json!(["First", "Second"]), "he takes it along into the next scene");
    begins(&mut game, "First", empty());
    assert_eq!(game.save().hands, json!(["First"]), "nothing of the game before");
    // A game that was kept before he had pockets, and one with something in them.
    begins(&mut game, "Second", empty());
    game.stands_again(&heaven_game::saves::Saved { hands: Value::Null, ..kept.clone() });
    assert_eq!(game.save().hands, json!(["Second"]));
    begins(&mut game, "Second", empty());
    game.stands_again(&kept);
    assert_eq!(game.save().hands, json!(["First", "Second"]));
}

/// Something to drive that writes down what it hears, and counts how often it moved.
struct Listens {
    heard: Arc<Mutex<Vec<String>>>,
    moved: u64,
}

impl Ride for Listens {
    fn begins(&mut self, cue: &str, asks: Option<&Value>, _: Spots) -> Result<()> {
        self.heard.lock().unwrap().push(format!("{cue} {}", asks.map_or("asks nothing", |it| it["name"].as_str().unwrap())));
        Ok(())
    }

    fn tick(&mut self, _: &Held, _: glam::Vec3, _: glam::Vec3, _: f32, _: Spots) -> Vec<String> {
        self.moved += 1;
        Vec::new()
    }

    fn prompt(&self, _: glam::Vec3) -> Option<String> {
        None
    }

    fn uses(&mut self) {}

    fn view(&self) -> Option<heaven_asset::Camera> {
        None
    }

    fn stands(&self) -> Option<Lies> {
        None
    }

    fn drawn(&self) -> Drawn {
        Drawn::default()
    }

    fn hums(&self) -> Vec<Hums> {
        Vec::new()
    }

    fn save(&self) -> Value {
        json!({"moved": self.moved})
    }

    fn load(&mut self, from: &Value) -> Result<()> {
        self.moved = from["moved"].as_u64().unwrap();
        self.heard.lock().unwrap().push(format!("moved {}", self.moved));
        Ok(())
    }
}

/// The first scene with a vehicle in its first cue, and what that hears from now on.
fn drives(folder: &Folder, game: &mut Game, now: f64) -> Arc<Mutex<Vec<String>>> {
    folder.write(
        "BuildData/Story/First/montage.json",
        r#"{"player": {"at": "start"}, "cues": {"opens": {"take": 1, "vehicle": {"name": "Cart"}}},
            "looks": {"table": {"at": "table", "high": 0.8}, "door": {"at": "door", "high": 1.2}}}"#,
    );
    game.enter("First", Story::default(), now).unwrap();
    brings(game)
}

/// As the program around the game does it after every scene that it enters.
fn brings(game: &mut Game) -> Arc<Mutex<Vec<String>>> {
    let heard = Arc::default();
    assert!(game.ride.is_none(), "the one of the scene before is still there");
    game.ride = Some(Box::new(Listens { heard: Arc::clone(&heard), moved: 0 }));
    heard
}

#[test]
fn a_kept_game_has_its_vehicle_where_it_was() {
    let (folder, mut game, plan) = game("drives").unwrap();
    let mut now = 0.0;
    let heard = drives(&folder, &mut game, now);
    go(&mut game, &plan, &mut now, 1.5);
    assert_eq!(*heard.lock().unwrap(), ["opens Cart", "first_a asks nothing"]);
    let first = game.save();
    assert!(first.ride["moved"].as_u64().unwrap() > 80);
    // He looks at the table, and the choice comes back. The cue with the vehicle is behind him now.
    game.play.answer(&plan, "first_a", &mut Vec::new());
    go(&mut game, &plan, &mut now, 0.5);
    let later = game.save();
    assert!(later.story.now.as_ref().unwrap().past.contains(&"opens".to_owned()));

    for (saved, tells) in [(first, ["moved", "opens Cart"].as_slice()), (later, &["opens Cart", "moved", "first_a asks nothing"])] {
        let text = serde_json::to_string(&saved).unwrap();
        let saved: heaven_game::saves::Saved = serde_json::from_str(&text).unwrap();
        game.enter("First", saved.story.clone(), now).unwrap();
        let heard = brings(&mut game);
        game.stands_again(&saved);
        assert_eq!(game.save().ride, saved.ride, "a game that is kept again at once loses nothing");
        go(&mut game, &plan, &mut now, 0.1);
        // It hears what was asked before it is put back, and what is asked now after that.
        let moved = format!("moved {}", saved.ride["moved"]);
        let tells: Vec<_> = tells.iter().map(|it| if *it == "moved" { moved.as_str() } else { it }).collect();
        assert_eq!(*heard.lock().unwrap(), tells);
    }
}

#[test]
fn a_scene_that_begins_again_has_a_vehicle_that_begins_again() {
    let (folder, mut game, plan) = game("again").unwrap();
    let mut now = 0.0;
    drives(&folder, &mut game, now);
    go(&mut game, &plan, &mut now, 0.5);
    game.enter("First", Story::default(), now).unwrap();
    let heard = brings(&mut game);
    go(&mut game, &plan, &mut now, 0.5);
    assert_eq!(*heard.lock().unwrap(), ["opens Cart"]);
}

#[test]
fn a_game_that_was_kept_before_vehicles_were_still_opens() {
    let old = r#"{"story": {"finished": ["First"]}, "mark": {"place": "Box", "at": [1, 2, 0], "yaw": 0.5, "pitch": 0}}"#;
    let saved: heaven_game::saves::Saved = serde_json::from_str(old).unwrap();
    assert!(saved.ride.is_null() && saved.mark.is_some());
    assert!(!serde_json::to_string(&saved).unwrap().contains("ride"), "a scene without a vehicle says nothing about one");
}

#[test]
fn a_scene_on_its_own_begins_on_the_floor_of_its_eyes() {
    let (folder, game, _) = game("storeys").unwrap();
    folder.write(
        "BuildData/Places/Box.json",
        r#"{"spots": {"start": {"at": [0, 0, 0]}, "table": {"at": [1, 1, 0]}, "door": {"at": [0, 3, 0]}},
            "boxes": [{"at": [0, 0, -0.1], "size": [20, 20, 0.2]}, {"at": [0, 0, -3.6], "size": [20, 20, 0.2]}, {"at": [0, 0, -7.1], "size": [20, 20, 0.2]}]}"#,
    );
    // The mark lies on the lowest floor. Standing, sitting, and eyes as high as those of somebody tall.
    for (eye, floor) in [(5.1, -3.5), (1.2, -7.0), (8.7, 0.0)] {
        folder.write("BuildData/Story/Second/montage.json", json!({"mark": {"at": [0, 0, -7]}, "player": {"at": [2, 0, eye]}}).to_string());
        let story = Story::default();
        let fresh = Game::new(game.files.clone(), &folder.0.join("home"), Fonts::empty(), "Second", story).unwrap();
        let feet = fresh.roam.as_ref().unwrap().walker.feet;
        assert!((feet.z - floor).abs() < 0.01, "eyes at {eye} stand on {} instead of {floor}", feet.z);
    }
}

#[test]
fn somebody_who_is_led_past_his_spot_comes_back_to_it() {
    let (folder, game, _) = game("past").unwrap();
    // The spot looks at a table some steps on, and he is between the two, half a metre past it.
    folder.write(
        "BuildData/Places/Box.json",
        r#"{"spots": {"start": {"at": [0, 0, 0]}, "door": {"at": [0, 3, 0], "bearing": 0, "radius": 0.4}},
            "boxes": [{"at": [0, 0, -0.1], "size": [20, 20, 0.2]}, {"at": [0, 4.5, 0.5], "size": [2, 0.7, 1]}]}"#,
    );
    let beats = [("she_waits", "Cue", 1, Some(30), -1), ("second_a", "Line", 9, None, 0)];
    let plan = folder.plan("Second", &beats, json!([]));
    let mut fresh = Game::new(game.files.clone(), &folder.0.join("home"), Fonts::empty(), "Second", Story::default()).unwrap();
    fresh.roam.as_mut().unwrap().put(heaven_scene::Lies::new([0.0, 3.5, 0.0].into(), 0.0));
    let mut now = 0.0;
    for _ in 0..390 {
        now += 1.0 / 30.0;
        let there = around(&plan, fresh.play.second(&plan));
        fresh.leads(&plan, None, &there, 1.0 / 30.0);
        fresh.until(&plan, now, &there);
    }
    assert!(fresh.play.is_over(), "he stands at {}", fresh.roam.as_ref().unwrap().walker.feet);
    assert!(fresh.notes.is_empty(), "{:?}", fresh.notes);
}

#[test]
fn thoughts_stand_in_a_file_of_their_own() {
    let (folder, game, _) = game("thoughts").unwrap();
    let opens = || Game::new(game.files.clone(), &folder.0.join("home"), Fonts::empty(), "Second", Story::default());
    assert!(opens().unwrap().staging.aims.is_empty());
    folder.write("BuildData/Story/Second/thoughts.json", r#"{"she_waits": {"says": "Out.", "again": "The door."}}"#);
    assert_eq!(opens().unwrap().staging.aims["she_waits"].again, "The door.");
    // A name that the scene no longer has would never be thought of, and nobody would know.
    folder.write("BuildData/Story/Second/thoughts.json", r#"{"she_waited": {"says": "Out."}}"#);
    let said = opens().map_or_else(|why| format!("{why:#}"), |it| it.stuck.unwrap_or_default());
    assert!(said.contains("thoughts.json") && said.contains("she_waited"), "{said}");
}

#[test]
fn whoever_comes_back_finds_his_last_game() {
    use heaven_game::{
        Wish,
        menu::{Leaf, Menu, Turned},
        saves::{Kept, Shelf, Slot},
    };
    let home = std::env::temp_dir().join(format!("heaven-game-comes-back-{}", std::process::id()));
    std::fs::remove_dir_all(&home).ok();
    let mut shelf = Shelf::new(&home);
    assert_eq!(shelf.newest(), None, "nobody played yet");
    let game = |place: &str, at: u64| Kept { place: place.into(), scene: place.into(), played: 100.0, at, ..Kept::default() };
    shelf.keep(Slot::Own(2), game("Ridge", 1000), None).unwrap();
    shelf.keep(Slot::Auto(1), game("Cabin", 2000), None).unwrap();
    shelf.keep(Slot::Own(1), game("Valley", 2000), None).unwrap();
    let last = shelf.newest().unwrap();
    assert_eq!(last.place, "Cabin", "the game keeps itself after he did");
    std::fs::write(heaven_game::settings::games(&home).join("auto.json"), "no game").unwrap();
    assert_eq!(shelf.newest().unwrap().place, "Valley", "a damaged one does not hide the others");

    let mut menu = Menu::new(&home);
    menu.welcomes(&last);
    assert_eq!((menu.leaf(), menu.played, menu.since), (Some(Leaf::Pause), 100.0, 0.0), "the game waits, and nothing is new in it");
    menu.key(Key::Down);
    assert_eq!(menu.key(Key::Enter), Turned::Stays, "his last game does not go without a question");
    assert!(matches!(menu.leaf(), Some(Leaf::Sure(_))));
    menu.key(Key::Down);
    assert!(matches!(menu.key(Key::Enter), Turned::Wish(Wish::New)));
    for goes_on in [Key::Enter, Key::Escape] {
        menu.welcomes(&last);
        assert_eq!(menu.key(goes_on), Turned::Shut, "he goes on");
        menu.show(Leaf::Pause);
        menu.key(Key::Down);
        menu.key(Key::Enter);
        assert_eq!(menu.leaf(), Some(Leaf::Pause), "a pause later offers no new game on its first page");
    }

    // Somebody who opens a game only to look does not write over what he had.
    menu.begins(100.0);
    menu.plays(50.0);
    assert!(!menu.is_new());
    menu.plays(20.0);
    assert!(menu.is_new());
    menu.kept();
    assert!(!menu.is_new(), "nothing happened since");
    menu.begins(100.0);
    menu.goes_on();
    menu.plays(6.0);
    assert!(menu.is_new(), "he came into the next scene");
    std::fs::remove_dir_all(&home).ok();
}

/// Something that he only sits on in a game that was kept that way, and that nobody can move or leave.
#[derive(Clone, Default)]
struct Sledge(Arc<Mutex<Option<Vec3>>>);

impl Ride for Sledge {
    fn begins(&mut self, _: &str, _: Option<&Value>, _: Spots) -> Result<()> {
        Ok(())
    }
    fn tick(&mut self, _: &Held, _: Vec3, _: Vec3, _: f32, _: Spots) -> Vec<String> {
        Vec::new()
    }
    fn prompt(&self, _: Vec3) -> Option<String> {
        None
    }
    fn uses(&mut self) {}
    fn view(&self) -> Option<heaven_asset::Camera> {
        None
    }
    fn stands(&self) -> Option<Lies> {
        self.0.lock().unwrap().map(|at| Lies::new(at, 0.0))
    }
    fn drawn(&self) -> Drawn {
        Drawn::default()
    }
    fn hums(&self) -> Vec<Hums> {
        Vec::new()
    }
    fn save(&self) -> Value {
        json!(self.0.lock().unwrap().map(|it| it.to_array()))
    }
    fn load(&mut self, from: &Value) -> Result<()> {
        *self.0.lock().unwrap() = serde_json::from_value::<Option<[f32; 3]>>(from.clone())?.map(Vec3::from);
        Ok(())
    }
}

#[test]
fn a_game_from_a_moment_that_is_gone_begins_its_scene_with_what_he_carries_and_nothing_else() {
    let (folder, mut game, _) = game("gone").unwrap();
    let cue = json!({"take": 1, "loop": 2, "waits": {"at": "door"}, "vehicle": {"name": "Sledge"}});
    let staging = json!({"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": cue}});
    folder.write("BuildData/Story/Second/montage.json", staging.to_string());
    let plan = folder.plan("Second", &[("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 1, None, 0)], json!([]));
    let mut now = 0.0;
    let begins = |game: &mut Game, story: Story, now: f64| {
        game.forgets();
        game.enter("Second", story, now).unwrap();
        let sledge = Sledge::default();
        game.ride = Some(Box::new(sledge.clone()));
        game.takes_up("Second", Some(Box::new(Pockets(vec!["a match".into()]))));
        sledge
    };
    // He sits on it far from the door when the scene is over, and that is the last one.
    let sledge = begins(&mut game, Story::default(), now);
    game.roam.as_mut().unwrap().put(Lies::new([0.0, 3.0, 0.0].into(), 0.0));
    go(&mut game, &plan, &mut now, 1.2);
    let middle = game.save();
    go(&mut game, &plan, &mut now, 1.0);
    assert!(game.play.is_over() && game.next().is_none());
    *sledge.0.lock().unwrap() = Some(Vec3::new(4.0, -4.0, 0.0));
    go(&mut game, &plan, &mut now, 0.1);
    let after = game.save();
    assert!(after.story.now.is_none() && !after.ride.is_null() && after.mark.is_some());
    // The same from a cue that has another name since, at which he was where it waited for him.
    let mut renamed = heaven_game::saves::Saved { story: Story { now: middle.story.now.clone(), ..Story::default() }, came: true, ..after.clone() };
    renamed.story.now.as_mut().unwrap().at = "she_hides".into();
    for (what, kept) in [("after the end", after), ("a cue with another name", renamed)] {
        // As it stands on a disk since before this was repaired.
        let kept: heaven_game::saves::Saved = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        let sledge = begins(&mut game, kept.story.clone(), now);
        game.stands_again(&kept);
        go(&mut game, &plan, &mut now, 4.0);
        assert_eq!(sledge.stands(), None, "{what}: he is not on what he drove then");
        let feet = game.roam.as_ref().unwrap().walker.feet;
        assert!(feet.length() < 0.2, "{what}: he stands at {feet} and not where the scene begins");
        assert_eq!(game.play.story.now.as_ref().unwrap().at, "she_waits", "{what}: nobody was at the door yet");
        assert_eq!(game.save().hands[0], json!("a match"), "{what}: what he has with him stays");
        assert_eq!(game.save().hands[2], json!("Second"), "{what}: and what he did with it in this scene begins again");
        game.roam.as_mut().unwrap().put(Lies::new([0.0, 3.0, 0.0].into(), 0.0));
        go(&mut game, &plan, &mut now, 2.0);
        assert!(game.play.is_over(), "{what}: and the scene can be finished");
    }
}

/// The second scene, with these words under `waits` in its first cue and a door as `door` says.
fn waits_so(name: &str, waits: &Value, door: &Value) -> (Folder, Game, Plan) {
    let (folder, first, _) = game(name).unwrap();
    folder.write(
        "BuildData/Places/Box.json",
        json!({"spots": {"start": {"at": [0, 0, 0]}, "table": {"at": [1, 1, 0]}, "door": door}, "boxes": [{"at": [0, 0, -0.1], "size": [40, 40, 0.2]}]})
            .to_string(),
    );
    let staging = json!({"player": {"at": "start"}, "cues": {"she_waits": {"take": 1, "loop": 2, "waits": waits}}});
    folder.write("BuildData/Story/Second/montage.json", staging.to_string());
    let plan = folder.plan("Second", &[("she_waits", "Cue", 3, Some(30), -1), ("second_a", "Line", 90, None, 0)], json!([]));
    let game = Game::new(first.files.clone(), &folder.0.join("home"), Fonts::empty(), "Second", Story::default()).unwrap();
    (folder, game, plan)
}

#[test]
fn a_cue_says_how_near_its_spot_he_has_to_be() {
    let (small, box_) = (json!({"at": [0, 5, 0]}), json!({"at": [0, 5, 0], "size": [1, 3, 2]}));
    let cases = [
        (&small, None, [0.0, 4.2], true),
        (&small, None, [0.0, 3.5], false),
        (&small, Some(2.5), [0.0, 2.7], true),
        (&small, Some(2.5), [2.3, 5.0], true),
        (&small, Some(2.5), [0.0, 2.3], false),
        (&small, Some(0.4), [0.0, 4.4], false),
        // A box of its own stays one, unless the cue says otherwise.
        (&box_, None, [0.0, 3.7], true),
        (&box_, None, [0.7, 5.0], false),
        (&box_, Some(2.0), [1.8, 5.0], true),
    ];
    for (index, (door, within, at, there)) in cases.into_iter().enumerate() {
        let waits = within.map_or(json!({"at": "door"}), |it| json!({"at": "door", "within": it}));
        for drives in [false, true] {
            let (_folder, mut game, plan) = waits_so(&format!("within{index}{drives}"), &waits, door);
            let at = Vec3::new(at[0], at[1], 0.0);
            if drives {
                game.ride = Some(Box::new(Raft(Arc::new(Mutex::new((at, Vec::new()))))));
            } else {
                game.roam.as_mut().unwrap().put(Lies::new(at, 0.0));
            }
            go(&mut game, &plan, &mut 0.0, 2.0);
            let on = game.play.story.now.as_ref().unwrap().at.clone();
            assert_eq!(on == "second_a", there, "{waits} at {at}, on something that he drives: {drives}");
        }
    }
}

#[test]
fn whoever_is_led_goes_as_near_as_the_cue_says() {
    for (name, within) in [("led_far", Some(3.0)), ("led_near", Some(0.5)), ("led_so", None)] {
        let waits = within.map_or(json!({"at": "door"}), |it| json!({"at": "door", "within": it}));
        let (_folder, mut game, plan) = waits_so(name, &waits, &json!({"at": [0, 6, 0]}));
        let most = within.unwrap_or(1.0);
        let (mut now, mut goal) = (0.0, 0.0);
        while game.play.story.now.as_ref().is_some_and(|it| it.at == "she_waits") {
            now += 1.0 / 30.0;
            assert!(now < 12.0, "{waits}: he never comes there");
            let there = around(&plan, game.play.second(&plan));
            goal = game.waits_at(&there).unwrap().1;
            game.leads(&plan, None, &there, 1.0 / 30.0);
            game.until(&plan, now, &there);
        }
        let off = game.roam.as_ref().unwrap().walker.feet.distance(Vec3::new(0.0, 6.0, 0.0));
        // The guide and whoever stands in go some way past the edge, so that he is there for sure.
        assert!(goal > 0.0 && goal < most && off <= most && off > most - 0.6, "{waits}: he is led to {goal} m, and it went on at {off} m");
        assert!(game.notes.is_empty(), "{:?}", game.notes);
    }
}

#[test]
fn his_hands_begin_in_a_cue_with_a_vehicle_that_asks_nothing_of_him() {
    // What stands under `vehicle`, and whether his hands have the cue.
    let cases = [
        (json!({"name": "Cart", "parked": "table"}), true),
        (json!({"name": "Cart", "holds": true}), true),
        (json!({"name": "Cart", "drives": false, "does": []}), true),
        (json!({"name": "Cart", "drives": true}), false),
        (json!({"name": "Cart", "does": [{"get_on": "left"}]}), false),
        (json!({"name": "Cart", "looks_at": "mirror"}), false),
        (json!({"name": "Cart", "goes_on": {"event": "Starts"}}), false),
    ];
    for (index, (asks, begins)) in cases.into_iter().enumerate() {
        for cue in ["she_waits", "he_lights"] {
            let (folder, mut game, _) = game(&format!("asks_nothing{index}{cue}")).unwrap();
            // He is where the first one waits for him, so that only his hands or the vehicle can hold it.
            let cues = if cue == "she_waits" { json!({"take": 1, "vehicle": asks, "waits": {"at": "start"}}) } else { json!({"take": 1, "vehicle": asks}) };
            let staging = json!({"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {cue: cues}});
            folder.write("BuildData/Story/Second/montage.json", staging.to_string());
            let beats = [("she_waits", "Cue", 2, None, -1), ("he_lights", "Cue", 2, None, 0), ("second_a", "Line", 90, None, 1)];
            let plan = folder.plan("Second", &beats, json!([]));
            let (starts, done) = (Arc::new(AtomicBool::new(true)), Arc::<AtomicBool>::default());
            game.enter("Second", Story::default(), 0.0).unwrap();
            game.ride = Some(Box::new(Cart { key: starts, ..Cart::default() }));
            game.handles = Some(Box::new(Buckle(cue, done.clone())));
            let mut now = 0.0;
            go(&mut game, &plan, &mut now, 6.0);
            // He has not done it yet. So the scene waits for his hands, or never heard of them.
            let waits = if cue == "he_lights" { game.play.held(&plan).is_some() } else { game.play.there == f64::INFINITY };
            assert_eq!(waits, begins, "{asks} in {cue}");
            done.store(true, Relaxed);
            go(&mut game, &plan, &mut now, 5.0);
            assert!(!game.play.is_over() && game.play.held(&plan).is_none() && game.play.second(&plan) > 4.0, "{asks} in {cue} goes on");
        }
    }
}

/// Plays the first scene to its end, with a match in his pockets.
fn over(name: &str) -> (Folder, Game, Plan, f64) {
    let (folder, mut game, plan) = game(name).unwrap();
    game.takes_up("First", Some(Box::new(Pockets(vec!["a match".into()]))));
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);
    game.play.answer(&plan, "first_b", &mut Vec::new());
    go(&mut game, &plan, &mut now, 5.0);
    assert!(game.play.is_over() && game.next().as_deref() == Some("Second"));
    game.roam.as_mut().unwrap().put(Lies::new([2.0, -1.0, 0.0].into(), 1.0));
    (folder, game, plan, now)
}

#[test]
fn a_next_scene_that_does_not_open_leaves_the_one_that_is_over() {
    let (folder, mut game, plan, mut now) = over("does_not_open");
    let staging = std::fs::read(folder.0.join("BuildData/Story/Second/montage.json")).unwrap();
    let (kept, ended) = (game.save(), game.play.ended());
    folder.write("BuildData/Story/Second/montage.json", "half");
    let story = Story { now: None, ..game.play.story.clone() };
    let why = game.enter("Second", story.clone(), now).unwrap_err();
    assert!(format!("{why:#}").contains("montage.json"), "{why:#}");
    go(&mut game, &plan, &mut now, 0.5);
    assert_eq!((game.save(), game.play.ended()), (kept.clone(), ended), "nothing of it changed");
    assert_eq!(game.next().as_deref(), Some("Second"), "so he can try again");

    // Now it opens, and its first picture does not work.
    folder.write("BuildData/Story/Second/montage.json", staging);
    game.sets_aside();
    assert!(!game.has_left());
    game.enter("Second", story.clone(), now).unwrap();
    game.takes_up("Second", None);
    assert!(game.has_left() && game.play.story.now.as_ref().unwrap().at == "she_waits");
    game.comes_back(Some(Box::new(Pockets(Vec::new()))), now);
    go(&mut game, &plan, &mut now, 0.5);
    assert_eq!((game.save(), game.play.ended()), (kept, ended), "the scene that was over is back with everything in it");
    assert_eq!(game.next().as_deref(), Some("Second"));
    game.enter("Second", story, now).unwrap();
    assert_eq!(game.play.story.now.as_ref().unwrap().at, "she_waits", "and in the end he goes on");
}

#[test]
fn a_scene_that_comes_back_is_as_it_was_with_what_he_drives_also_behind_a_page() {
    for (ends, another) in [(true, false), (false, false), (true, true), (false, true)] {
        let what = format!("over: {ends}, for another game: {another}");
        let (_folder, mut game, plan) = game(&format!("back{ends}{another}")).unwrap();
        let mut now = 0.0;
        let sledge = Sledge::default();
        game.ride = Some(Box::new(sledge.clone()));
        go(&mut game, &plan, &mut now, 1.5);
        if ends {
            game.play.answer(&plan, "first_b", &mut Vec::new());
            go(&mut game, &plan, &mut now, 5.0);
        }
        assert_eq!(game.play.is_over(), ends);
        // He sits on it, turned round and looking down.
        *sledge.0.lock().unwrap() = Some(Vec3::new(4.0, -4.0, 0.0));
        go(&mut game, &plan, &mut now, 0.1);
        let walker = &mut game.roam.as_mut().unwrap().walker;
        (walker.yaw, walker.pitch) = (2.0, -0.4);
        let (kept, second, ground) = (game.save(), game.play.second(&plan), game.roam.as_ref().unwrap().ground.solids.id);

        game.sets_aside();
        if another {
            game.forgets();
        }
        game.enter("Second", Story::default(), now).unwrap();
        game.ride = Some(Box::new(Sledge::default()));
        // The first pictures of the next one, in which he stands elsewhere.
        game.until(&plan, now, &around(&plan, 0.0));
        game.roam.as_mut().unwrap().put(Lies::default());
        game.comes_back(None, now);
        // A page is open, so nothing calls `until`, and he sees it and can keep it right then.
        assert_eq!(game.ride.as_ref().unwrap().stands(), sledge.stands(), "{what}");
        assert_eq!((game.save(), game.play.second(&plan)), (kept.clone(), second), "{what}");
        assert_eq!(game.roam.as_ref().unwrap().ground.solids.id, ground, "{what}: the same ground, with its doors as he left them");
        go(&mut game, &plan, &mut now, 0.1);
        assert_eq!((game.save().ride, game.play.is_over()), (kept.ride, ends), "{what}: and it stays so when he goes on");
    }
}

#[test]
fn a_scene_that_comes_back_has_no_ground_of_the_next_one() {
    let (folder, mut game, _) = game("groundless").unwrap();
    folder
        .write("BuildData/Story/Film/Film.yarn", "title: Film\nplace: Box\ncast: One, Two\nkind: story\ncontrol: camera\n---\nTwo: Look. #line:film_a\n===\n");
    folder.write("BuildData/Story/Film/montage.json", "{}");
    game.forgets();
    game.enter("Film", Story::default(), 0.0).unwrap();
    assert!(game.roam.is_none());
    game.sets_aside();
    game.enter("Second", Story::default(), 0.0).unwrap();
    assert!(game.roam.is_some());
    game.comes_back(None, 0.0);
    assert!(game.roam.is_none() && game.play.scene.name == "Film");
}

#[test]
fn the_page_says_why_the_next_scene_does_not_open_and_he_tries_again_or_quits() {
    use heaven_game::{
        Wish,
        menu::{Leaf, Menu, Turned},
        saves::{Kept, Lies as Found, Slot},
    };
    let home = Folder(std::env::temp_dir().join(format!("heaven-game-stops-{}", std::process::id())));
    let mut menu = Menu::new(&home.0);
    let game = |place: &str| Kept { place: place.into(), scene: place.into(), at: 1000, ..Kept::default() };
    menu.shelf.keep(Slot::Own(1), game("Ridge"), None).unwrap();
    let rows = |menu: &Menu| menu.reads().unwrap().1.into_iter().map(|it| it.0).collect::<Vec<_>>();
    // The game kept itself when this scene began, and he played it for some minutes.
    menu.goes_on();
    menu.kept();
    menu.plays(200.0);
    assert!(menu.is_new() && !menu.holds_back());

    menu.stops("Harbour has no plan");
    let (_, _, chosen, says) = menu.reads().unwrap();
    assert_eq!((menu.leaf(), chosen), (Some(Leaf::Games), 0));
    assert!(says.contains("Harbour has no plan"), "{says}");
    assert_eq!(rows(&menu)[..2], ["Try again", "Quit"]);
    assert!(menu.holds_back(), "nothing goes on while he reads");
    menu.key(Key::Down);
    menu.key(Key::Up);
    assert!(menu.reads().unwrap().3.contains("Harbour has no plan"), "it still says so when he comes back to it");
    // The rows below are still the games that they say.
    menu.key(Key::Down);
    menu.key(Key::Down);
    menu.key(Key::Down);
    assert_eq!(rows(&menu)[3], "Slot 1");
    menu.key(Key::Enter);
    assert_eq!(menu.leaf(), Some(Leaf::Game(Slot::Own(1))));
    menu.key(Key::Escape);
    menu.saved(Slot::Own(1), Ok(()));
    assert_eq!(menu.reads().unwrap().2, 3, "he stands on the slot that he saved in");

    // Every way back to the game tries again, and it stops again.
    for way in [vec![Key::Up, Key::Up, Key::Up, Key::Enter], vec![Key::Escape, Key::Escape], vec![Key::Shut]] {
        assert_eq!(way.into_iter().map(|it| menu.key(it)).last(), Some(Turned::Shut));
        assert!(!menu.is_open() && !menu.holds_back());
        menu.stops("Harbour has no plan");
        menu.key(Key::Down);
        menu.key(Key::Down);
        menu.key(Key::Down);
    }
    menu.stops("Harbour has no plan");
    menu.key(Key::Down);
    assert_eq!(menu.key(Key::Enter), Turned::Wish(Wish::Quit));
    assert!(matches!(menu.shelf.look(Slot::Own(1)), Found::Game(kept) if kept.place == "Ridge"));
    // Once the scene opens nothing of it is left.
    menu.goes_on();
    menu.plays(10.0);
    menu.show(Leaf::Games);
    assert!(menu.is_new() && !menu.holds_back() && rows(&menu)[0] == "Autosave");
}

#[test]
fn a_game_from_after_the_end_is_always_kept() {
    use heaven_game::{
        menu::Menu,
        saves::{Kept, Saved, Slot},
    };
    let kept = |knows: &[&str], at: u64, ends: bool| {
        let now = heaven_game::story::Moment { scene: "First".into(), at: "opens".into(), since: 0.0, from: None, passed: vec![], past: vec![] };
        let finished = if ends { ["First".into()].into() } else { Default::default() };
        let story = Story { finished, facts: knows.iter().copied().collect(), now: (!ends).then_some(now) };
        Kept { scene: "First".into(), at, saved: Saved { story, ..Default::default() }, ..Default::default() }
    };
    let home = Folder(std::env::temp_dir().join(format!("heaven-game-after-{}", std::process::id())));
    let mut menu = Menu::new(&home.0);
    // Another game stands in the same scene, and nothing on the disk tells the two apart for certain.
    Slot::autos().zip(1..).for_each(|(slot, at)| menu.shelf.keep(slot, kept(&[], 100 + at, false), None).unwrap());
    menu.begins(100.0);
    menu.plays(200.0);
    menu.stops("Harbour has no plan");
    assert!(menu.is_new());
    menu.keeps_itself(kept(&["Key"], 9000, true), None);
    assert!(menu.leaves());
    let story = menu.shelf.newest().unwrap().saved.story;
    assert!(story.facts.know("Key") && story.finished.contains("First"), "the next start knows everything up to here");
}

#[test]
fn a_scene_that_began_is_kept_after_some_pictures_and_also_when_he_quits_before() {
    let home = Folder(std::env::temp_dir().join(format!("heaven-game-settles-{}", std::process::id())));
    let mut menu = heaven_game::menu::Menu::new(&home.0);
    assert!(!menu.settles() && !menu.is_new());
    menu.goes_on();
    assert!(menu.is_new(), "he quits in its first picture");
    assert_eq!((1..30).find(|_| menu.settles()), Some(10));
    menu.goes_on();
    menu.kept();
    assert!(!menu.settles() && !menu.is_new(), "it was kept already");
}

#[test]
fn a_game_that_could_not_keep_itself_says_so_and_does_not_count_as_kept() {
    use heaven_game::{
        menu::{Leaf, Menu},
        saves::{Kept, Slot},
        settings,
    };
    let home = Folder(std::env::temp_dir().join(format!("heaven-game-full-{}", std::process::id())));
    // Where the folder of the games has to be lies a file.
    let games = settings::games(&home.0);
    std::fs::create_dir_all(games.parent().unwrap()).unwrap();
    std::fs::write(&games, "no folder").unwrap();
    let mut menu = Menu::new(&home.0);
    let game = |at: u64| Kept { place: "Ridge".into(), at, ..Kept::default() };
    // As the window asks in every picture.
    let hears = |menu: &mut Menu| {
        for _ in 0..500 {
            menu.hears();
            if !menu.is_keeping() {
                return std::mem::take(&mut menu.notes);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("nobody hears how it went");
    };
    menu.plays(70.0);
    menu.keeps_itself(game(1), None);
    menu.plays(1.0);
    let notes = hears(&mut menu);
    assert!(notes.len() == 1 && notes[0].contains(&games.display().to_string()), "for the log: {notes:?}");
    assert!(menu.is_new() && menu.is_due(), "it is still to be kept");
    // He reads it over the picture for a while, and on the pause screen for as long as it is so.
    assert!(menu.notice().is_some_and(|it| it.contains(&games.display().to_string())));
    assert!((0..30).all(|_| menu.pass(0.5).is_none()));
    assert_eq!(menu.notice(), None);
    menu.show(Leaf::Pause);
    assert!(menu.reads().unwrap().3.contains("could not save itself"), "{:?}", menu.reads());
    // One that fails while he looks at a page is on that page.
    menu.key(Key::Down);
    assert!(!menu.reads().unwrap().3.contains("could not save itself"));
    menu.keeps_itself(game(2), None);
    hears(&mut menu);
    assert!(menu.reads().unwrap().3.contains("could not save itself"));
    // Two in a row, of which nobody heard the first, are both in the log.
    menu.keeps_itself(game(3), None);
    menu.plays(2.0);
    menu.keeps_itself(game(4), None);
    assert_eq!(hears(&mut menu).len(), 2);

    // There is room again.
    std::fs::remove_file(&games).unwrap();
    menu.keeps_itself(game(5), None);
    assert!(hears(&mut menu).is_empty() && menu.since == 0.0 && !menu.is_new());
    assert!(!menu.reads().unwrap().3.contains("could not save itself"), "the page does not say what is over");
    menu.key(Key::Shut);
    menu.show(Leaf::Pause);
    assert!(!menu.reads().unwrap().3.contains("could not save itself"));
    assert!(Slot::autos().any(|it| matches!(menu.shelf.look(it), heaven_game::saves::Lies::Game(_))));
}

#[test]
fn whoever_quits_and_loses_something_is_told_before_the_window_goes() {
    use heaven_game::{
        Wish,
        menu::{Leaf, Menu, Turned},
        saves::Kept,
        settings,
    };
    let home = Folder(std::env::temp_dir().join(format!("heaven-game-leaves-{}", std::process::id())));
    let games = settings::games(&home.0);
    std::fs::create_dir_all(games.parent().unwrap()).unwrap();
    std::fs::write(&games, "no folder").unwrap();
    let mut menu = Menu::new(&home.0);
    menu.plays(70.0);
    let quits = |menu: &mut Menu| {
        menu.show(Leaf::Pause);
        menu.key(Key::Up);
        assert_eq!(menu.key(Key::Enter), Turned::Wish(Wish::Quit));
        menu.keeps_itself(Kept::default(), None);
        menu.leaves()
    };
    assert!(!quits(&mut menu), "it was not kept, so he hears that first");
    let (_, _, _, says) = menu.reads().unwrap();
    assert!(menu.leaf() == Some(Leaf::Pause) && says.contains("could not save itself") && says.contains("Quit again"), "{says}");
    assert!(quits(&mut menu), "and the second time he goes");
    // Whoever plays on is told again the next time.
    menu.key(Key::Shut);
    menu.plays(70.0);
    assert!(!quits(&mut menu));
    // The page is a pause, and that does not put another message in the place of this one.
    menu.key(Key::Down);
    menu.show(Leaf::Pause);
    assert!(!menu.is_due());
    menu.hears();
    assert!(menu.reads().unwrap().3.contains("Quit again"), "{:?}", menu.reads());
    std::fs::remove_file(&games).unwrap();
    assert!(quits(&mut menu), "with nothing lost he just goes");

    // The one at the beginning of a scene fails, and he quits a moment later.
    std::fs::remove_dir_all(&games).unwrap();
    std::fs::write(&games, "no folder").unwrap();
    menu.key(Key::Shut);
    menu.goes_on();
    menu.keeps_itself(Kept::default(), None);
    menu.listens();
    menu.plays(2.0);
    assert!(menu.is_new(), "it is tried again");
    assert!(!quits(&mut menu), "and he is told that it fails again");
    assert!(quits(&mut menu));
    // What went wrong with one game says nothing about the next.
    menu.keeps_itself(Kept::default(), None);
    menu.begins(0.0);
    assert!(menu.notice().is_none() && !menu.is_new());
}

#[test]
fn he_sees_the_notice_over_the_picture_and_the_page_draws_with_its_two_rows() {
    let (_folder, mut game, plan) = game("drawn").unwrap();
    let games = heaven_game::settings::games(&game.files.root.join("home"));
    std::fs::create_dir_all(games.parent().unwrap()).unwrap();
    std::fs::write(&games, "no folder").unwrap();
    let size = glam::vec2(1920.0, 1080.0);
    let strokes = |game: &mut Game| {
        let mut out = Vec::new();
        game.draw(&plan, None, &heaven_asset::Camera::default(), std::iter::empty(), size, 0.1, &mut out);
        out.len()
    };
    let before = strokes(&mut game);
    game.menu.keeps_itself(heaven_game::saves::Kept::default(), None);
    game.menu.shelf.wait();
    game.menu.hears();
    assert!(game.menu.notice().is_some() && strokes(&mut game) > before);
    game.menu.stops("Harbour has no plan");
    assert!(game.menu.notice().is_none() && strokes(&mut game) > before);
}

/// The box and a yard beside it, both with snow, and a hall with a door and a crate that somebody can move. The second scene is in the hall, and
/// the third one is back in the box.
fn winter(name: &str) -> (Folder, Game, Plan) {
    use heaven_asset::{blob::Writer, raw};
    let (folder, first, _) = game(name).unwrap();
    let home = folder.0.join("home");
    folder.write("BuildData/Runners.json", r#"{"Runner": {"from": -0.6, "until": 0.7, "half": 0.04}}"#);
    let snow = |on: &str| json!({"ground": "powder_snow", "on": [on], "sinks": 0.05, "deepest": 0.12, "runners": 0.03});
    folder.write("BuildData/Soft.json", json!({"Box": snow("box#0"), "Hall": snow("Floor")}).to_string());
    folder.write("BuildData/Places/Hall.json", json!({"spots": {"start": {"at": [0, 0, 0]}}}).to_string());
    folder.write("BuildData/Hall/layout.json", json!({"placements": [["Floor", 0, 0, 0], ["Leaf", 2, 0, 0], ["Crate", -3, 0, 0]]}).to_string());
    folder.write("BuildData/Hall/montage.json", "{}");
    folder.write("BuildData/Hall/export.json", json!({"movable": {"Leaf": {"swing": 90, "prompt": "door"}, "Crate": {}}}).to_string());
    for (mesh, size) in [("Floor", [20.0f32, 20.0, 0.0]), ("Leaf", [1.0, 0.05, 2.0]), ("Crate", [0.5, 0.5, 0.5])] {
        let low = if mesh == "Floor" { [-20.0, -20.0, 0.0] } else { [0.0; 3] };
        let mut writer = Writer::default();
        let corners = [[low[0], low[1], low[2]], [size[0], low[1], low[2]], [size[0], size[1], size[2]], [low[0], size[1], size[2]]];
        writer.put("points", "f32x3", &corners).put("indices", "u32x3", &[[0u32, 1, 2], [0, 2, 3]]);
        let about = raw::Skin { axes: "engine".into(), bounds: [low, size], ..Default::default() };
        writer.save(&home.join(format!("raw/Game/Hall/Meshes/{mesh}.heav")), "mesh", &about).unwrap();
    }
    folder.write("BuildData/Story/Second/Second.yarn", AFTER.replace("place: Box", "place: Hall"));
    folder.write(
        "BuildData/Story/Second/montage.json",
        r#"{"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": {"take": 1, "loop": 2}}}"#,
    );
    folder.write("BuildData/Story/Third/Third.yarn", AFTER.replace("title: Second", "title: Third").replace("second_a", "third_a"));
    folder.write("BuildData/Story/Third/montage.json", r#"{"player": {"at": "start"}, "cues": {"she_waits": {"take": 1, "loop": 2}}}"#);
    let beats = [("opens", "Cue", 60, None, -1), ("first_a", "Choice", 3, Some(30), 0), ("she_comes", "Cue", 2, None, 1), ("first_c", "Line", 2, None, 2)];
    let plan = folder.plan("First", &beats, json!([]));
    let game = Game::new(first.files.clone(), &home, Fonts::empty(), "First", Story::default()).unwrap();
    assert!(game.stuck.is_none(), "{:?}", game.stuck);
    (folder, game, plan)
}

/// Where each mark in a place is, in metres, with half its length: nothing for a foot.
fn marks(game: &Game, place: &str) -> Vec<(Vec3, f32)> {
    let kept = game.save().world;
    let text = kept.places.get(place).map_or(String::new(), |it| it.marks.clone().into());
    let row = |it: &str| {
        let all: Vec<f32> = it.split(' ').map(|it| it.parse().unwrap()).collect();
        (Vec3::new(all[2], all[3], all[4]) / 1000.0, all[7] / 1000.0)
    };
    text.split(';').filter(|it| !it.is_empty()).map(row).collect()
}

/// Goes ahead for so many seconds from where he stands, and then stands still.
fn walks(game: &mut Game, plan: &Plan, now: &mut f64, seconds: f64) {
    game.roam.as_mut().unwrap().held.ahead = true;
    go(game, plan, now, seconds);
    game.roam.as_mut().unwrap().held.ahead = false;
    go(game, plan, now, 1.0);
}

/// As a game that lies on the disk.
fn on_disk(game: &Game) -> heaven_game::saves::Saved {
    let kept = heaven_game::saves::Kept { version: heaven_game::saves::VERSION, saved: game.save(), ..Default::default() };
    heaven_game::saves::read(&serde_json::to_vec_pretty(&kept).unwrap()).unwrap().saved
}

/// As the program around the game opens a kept one.
fn loads(game: &mut Game, name: &str, saved: &heaven_game::saves::Saved, now: f64) {
    game.forgets();
    game.enter(name, saved.story.clone(), now).unwrap();
    game.stands_again(saved);
}

#[test]
fn his_feet_leave_prints_left_and_right_and_none_while_he_waits() {
    let (_folder, mut game, plan) = winter("prints");
    let mut now = 0.0;
    game.roam.as_mut().unwrap().put(Lies::new([0.0, -8.0, 0.0].into(), 0.0));
    go(&mut game, &plan, &mut now, 0.5);
    assert_eq!(marks(&game, "Box").len(), 2, "he stands there on both feet");
    walks(&mut game, &plan, &mut now, 6.0);
    let all = marks(&game, "Box");
    let far = game.roam.as_ref().unwrap().walker.feet.y + 8.0;
    assert!(all.len() > (far / 1.0) as usize && all.len() < (far / 0.5) as usize, "{} prints in {far} m", all.len());
    let steps = &all[2..all.len() - 2];
    assert!(steps.windows(2).all(|it| it[0].0.x * it[1].0.x < 0.0 && it[1].0.y > it[0].0.y), "one beside the other: {steps:?}");
    // Neither standing still nor a page changes anything.
    go(&mut game, &plan, &mut now, 2.0);
    for _ in 0..50 {
        game.until(&plan, now, &around(&plan, 0.0));
    }
    assert_eq!(marks(&game, "Box"), all);
    // Put elsewhere he leaves two more, and none on the way.
    game.roam.as_mut().unwrap().put(Lies::new([6.0, 0.0, 0.0].into(), 0.0));
    go(&mut game, &plan, &mut now, 0.5);
    let more = marks(&game, "Box").split_off(all.len());
    assert!(more.len() == 2 && more.iter().all(|it| (it.0.x - 6.0).abs() < 0.1), "{more:?}");
}

#[test]
fn a_place_without_soft_ground_and_a_game_without_marks_are_kept_as_before() {
    let (_folder, mut game, plan) = game("firm").unwrap();
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 0.3);
    walks(&mut game, &plan, &mut now, 0.6);
    assert!(game.save().world.is_empty() && !serde_json::to_string(&game.save()).unwrap().contains("world"));
}

#[test]
fn what_he_left_is_there_when_he_comes_back_from_another_place_and_in_a_kept_game() {
    use glam::Affine3A;
    let (folder, mut game, plan) = winter("lasting");
    folder.plan("Second", &[("she_waits", "Cue", 60, Some(30), -1), ("he_lights", "Cue", 2, None, 0), ("second_a", "Line", 9, None, 1)], json!([]));
    // The same in the hall.
    let file = folder.0.join("Saved/Scenes/Second/plan.json");
    let text = std::fs::read_to_string(&file).unwrap().replace(r#""place":"Box""#, r#""place":"Hall""#);
    folder.write("Saved/Scenes/Second/plan.json", text);
    let hall = Plan::open(&file, |_| anyhow::bail!("no clips")).unwrap();
    let mut now = 0.0;
    walks(&mut game, &plan, &mut now, 2.0);
    let outside = marks(&game, "Box");
    assert!(outside.len() > 3);
    game.enter("Second", Story::default(), now).unwrap();
    assert_eq!(game.roam.as_ref().map(|it| it.ground.name.as_str()), Some("Hall"), "{:?}", game.stuck);
    assert_eq!(marks(&game, "Box"), outside, "the box is not on, and nothing of it is lost");
    // He opens the door and puts the crate elsewhere.
    let to = Affine3A::from_translation(Vec3::new(-3.0, 5.0, 0.0));
    let roam = game.roam.as_mut().unwrap();
    roam.uses(0);
    assert!(roam.moves("Crate", to) && !roam.moves("Nothing", to) && !roam.moves("Crate", Affine3A::ZERO));
    walks(&mut game, &hall, &mut now, 1.0);
    let (inside, moved) = (marks(&game, "Hall"), game.moved("Hall"));
    assert_eq!((moved.len(), moved.iter().find(|it| it.0 == "Crate").unwrap().1), (2, to));
    assert!(!inside.is_empty());
    let saved = on_disk(&game);

    let is_there = |game: &Game, when: &str| {
        assert_eq!((marks(game, "Box"), marks(game, "Hall")), (outside.clone(), inside.clone()), "{when}");
        let now = game.moved("Hall");
        assert!(now.len() == 2 && now.iter().zip(&moved).all(|(a, b)| a.0 == b.0 && a.1.abs_diff_eq(b.1, 1e-4)), "{when}: {now:?}");
    };
    // To the box and back again. Whoever draws the hall meanwhile has the door and the crate as well.
    game.enter("Third", Story::default(), now).unwrap();
    is_there(&game, "from the box");
    game.enter("Second", Story::default(), now).unwrap();
    is_there(&game, "back in the hall");
    let roam = game.roam.as_ref().unwrap();
    assert!(roam.door(0).1 && roam.ground.solids.place(roam.ground.loose[0].2) == to, "and nobody walks through where he left them");

    // Another game has nothing of it, and the kept one all.
    game.forgets();
    game.enter("Second", Story::default(), now).unwrap();
    assert!(game.save().world.is_empty() && game.moved("Hall").is_empty() && !game.roam.as_ref().unwrap().door(0).1, "a new game begins anew");
    loads(&mut game, "Second", &saved, now);
    is_there(&game, "loaded");
    go(&mut game, &hall, &mut now, 1.0);
    is_there(&game, "and he stands in his own prints");
    // One from before any of this leaves nothing of the game that was on.
    let old = heaven_game::saves::Saved { world: Default::default(), ..saved };
    game.enter("Second", old.story.clone(), now).unwrap();
    game.stands_again(&old);
    assert!(game.save().world.is_empty() && game.moved("Hall").is_empty());
}

#[test]
fn a_scene_that_does_not_open_takes_nothing_from_the_world() {
    let (_folder, mut game, plan) = winter("rolls_back");
    let mut now = 0.0;
    walks(&mut game, &plan, &mut now, 2.0);
    let kept = game.save();
    assert!(!kept.world.is_empty());
    for another in [false, true] {
        game.sets_aside();
        if another {
            game.forgets();
        }
        game.enter("Second", Story::default(), now).unwrap();
        game.roam.as_mut().unwrap().uses(0);
        game.until(&plan, now, &around(&plan, 0.0));
        game.comes_back(None, now);
        assert_eq!(game.save(), kept, "for another game: {another}");
        assert!(game.moved("Hall").is_empty());
    }
}

/// Something on two runners that goes where somebody puts it.
#[derive(Clone)]
struct Glider(Arc<Mutex<(Lies, bool)>>);

impl Ride for Glider {
    fn begins(&mut self, _: &str, _: Option<&Value>, _: Spots) -> Result<()> {
        Ok(())
    }
    fn tick(&mut self, _: &Held, _: Vec3, _: Vec3, _: f32, _: Spots) -> Vec<String> {
        Vec::new()
    }
    fn prompt(&self, _: Vec3) -> Option<String> {
        None
    }
    fn uses(&mut self) {}
    fn view(&self) -> Option<heaven_asset::Camera> {
        None
    }
    fn stands(&self) -> Option<Lies> {
        Some(self.0.lock().unwrap().0)
    }
    fn drawn(&self) -> Drawn {
        let lies = self.0.lock().unwrap().0;
        let part = |mesh: &str, x: f32| Part {
            mesh: format!("/Game/Gear/Meshes/{mesh}"),
            material: None,
            place: glam::Affine3A::from_rotation_translation(glam::Quat::from_rotation_z(lies.yaw), lies.point(Vec3::X * x)),
        };
        Drawn { meshes: vec![part("Seat", 0.0), part("Runner", -0.3), part("Runner", 0.3)], lamps: Vec::new() }
    }
    fn hums(&self) -> Vec<Hums> {
        Vec::new()
    }
    fn was_put(&mut self) -> bool {
        std::mem::take(&mut self.0.lock().unwrap().1)
    }
    fn save(&self) -> Value {
        Value::Null
    }
    fn load(&mut self, _: &Value) -> Result<()> {
        Ok(())
    }
}

#[test]
fn what_he_drives_leaves_the_track_of_its_way_and_none_through_the_air() {
    let (_folder, mut game, plan) = winter("glides");
    let glider = Glider(Arc::new(Mutex::new((Lies::new(Vec3::new(0.0, -8.0, 0.0), 0.0), false))));
    game.ride = Some(Box::new(glider.clone()));
    let mut now = 0.0;
    let mut to = |game: &mut Game, x: f32, y: f32, z: f32, put: bool| {
        *glider.0.lock().unwrap() = (Lies::new(Vec3::new(x, y, z), 0.0), put);
        now += 1.0 / 60.0;
        game.until(&plan, now, &around(&plan, 0.0));
    };
    let covers = |game: &Game, x: f32, y: f32| marks(game, "Box").iter().any(|(at, half)| (at.x - x).abs() < 0.02 && (at.y - y).abs() <= *half);
    // Ahead, over a jump between -4 and 0, and on.
    for it in 0..=80 {
        let y = -8.0 + it as f32 * 0.15;
        to(&mut game, 0.0, y, if (-4.0..0.0).contains(&y) { 0.6 } else { 0.0 }, false);
    }
    (0..20).for_each(|_| to(&mut game, 0.0, 4.0, 0.0, false));
    let all = marks(&game, "Box");
    assert!(all.iter().all(|it| it.1 > 0.6 && (it.0.x.abs() - 0.3).abs() < 0.01), "two runners, and he leaves no steps beside them");
    for x in [-0.3, 0.3] {
        let along = |from: i32, until: i32| (from..until).map(|it| it as f32 * 0.1).collect::<Vec<_>>();
        assert!(along(-80, -45).into_iter().chain(along(6, 46)).all(|y| covers(&game, x, y)), "without a gap: {all:?}");
        assert!(along(-31, -7).into_iter().all(|y| !covers(&game, x, y)), "and nothing below the jump: {all:?}");
    }
    // Put half a metre aside, which it could have slid.
    to(&mut game, 0.5, 4.0, 0.0, true);
    let new = marks(&game, "Box").split_off(all.len());
    assert!(new.len() == 2 && new.iter().all(|it| (it.0.x - 0.5).abs() > 0.29), "{new:?}");
}

#[test]
fn only_a_weather_that_somebody_asks_for_fills_his_prints_also_where_he_is_not() {
    let (_folder, mut game, plan) = winter("weather");
    let mut now = 0.0;
    walks(&mut game, &plan, &mut now, 1.0);
    let before = marks(&game, "Box").len();
    go(&mut game, &plan, &mut now, 30.0);
    assert_eq!((marks(&game, "Box").len(), game.traces.fresh()), (before, 0.0), "dry for as long as nobody says anything");
    // Three centimetres in half a minute, while he is in the hall.
    game.enter("Second", Story::default(), now).unwrap();
    game.traces.weather.snow = 0.03 * 120.0;
    let pass = |game: &mut Game, now: &mut f64| {
        for _ in 0..300 {
            *now += 0.1;
            game.traces.pass(0.1);
        }
    };
    pass(&mut game, &mut now);
    assert!((game.traces.fresh() - 0.03).abs() < 1e-3);
    let saved = on_disk(&game);
    game.enter("Third", Story::default(), now).unwrap();
    pass(&mut game, &mut now);
    game.until(&plan, now, &around(&plan, 0.0));
    game.traces.weather = Default::default();
    game.until(&plan, now + 0.1, &around(&plan, 0.0));
    let left = marks(&game, "Box");
    assert!(left.len() <= 2, "six centimetres fill a print of five, and only his feet of now are there: {left:?}");
    // The kept one has the snow that lay then, and the weather itself is up to the game.
    loads(&mut game, "Third", &saved, now);
    assert!((game.traces.fresh() - 0.03).abs() < 1e-3 && game.traces.weather.is_dry());
    game.forgets();
    assert_eq!(game.traces.fresh(), 0.0);
}

/// Seconds that somebody leads him in her cue, and that she then speaks.
const LED: u32 = 10;
const SAID: u32 = 4;

/// The second scene, in which Two walks ten seconds along +Y from a spot behind the start, at a metre and a half a second with a short stand
/// in every half second, and then says something. `companion` is what the staging has under that name.
fn led(name: &str, companion: &Value, directs: Value) -> Result<(Folder, Game, Plan)> {
    let (folder, mut game, _) = game(name)?;
    let mut staging = json!({"starts": {"after": "First"}, "player": {"at": "start"}, "cues": {"she_waits": {"take": LED}}});
    if !companion.is_null() {
        staging["companion"] = companion.clone();
    }
    folder.write("BuildData/Story/Second/montage.json", staging.to_string());
    folder.plan("Second", &[("she_waits", "Cue", LED, None, -1), ("second_a", "Line", SAID, None, 0)], directs);
    let frames = 30 * (LED + SAID);
    let rows = (0..=frames).flat_map(|frame| {
        let walks = frame.min(30 * LED);
        let y = -5.0 + 0.75 * (walks / 15) as f32 + 0.0625 * (walks % 15).min(12) as f32;
        [0.0, -100.0 * y, 0.0, 0.0, 0.0, 90.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    });
    folder.write("Saved/Scenes/Second/Two.bin", rows.flat_map(f32::to_le_bytes).collect::<Vec<_>>());
    let path = folder.0.join("Saved/Scenes/Second/plan.json");
    let mut plan: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let body = json!({"asset": "A", "part": "Body", "file": "Two.bin", "start": 0, "frames": frames, "fps": 30, "names": ["root", "pelvis"], "offsets": [[0, 0, 0], [0, 0, 90]]});
    plan["cast"] = json!([{"name": "Two", "class": "Two.Two_C", "present": [0, frames], "viewer": false, "stays": false, "clips": [body]}]);
    plan["sounds"] = json!([{"asset": "Voice", "at": LED, "seconds": SAID, "speaker": "Two"}]);
    folder.write("Saved/Scenes/Second/plan.json", plan.to_string());
    let plan = Plan::open(&path, |_| anyhow::bail!("no clips"))?;
    game.enter("Second", Story::default(), 0.0)?;
    Ok((folder, game, plan))
}

fn leads() -> Value {
    json!({"who": "Two", "cues": ["she_waits"], "near": 2, "far": 5, "patience": 8})
}

/// Puts him somewhere for every picture of so many seconds, for where she is.
fn beside(game: &mut Game, plan: &Plan, now: &mut f64, seconds: f64, feet: impl Fn(Vec3) -> Vec3) {
    for _ in 0..(seconds * 60.0).round() as usize {
        let she = plan.stands(game.play.second(plan))[0].1.at;
        game.roam.as_mut().unwrap().walker.feet = feet(she);
        go(game, plan, now, 1.0 / 60.0 + 1e-9);
    }
}

#[test]
fn a_stand_in_closes_the_gap_when_the_guide_stops_inside_the_cue_radius() {
    let (_folder, mut game, plan) = led("waits_near", &leads(), json!([])).unwrap();
    let mut now = 0.0;
    let stays = plan.stands(1.0)[0].1.at;
    beside(&mut game, &plan, &mut now, 7.0, |_| stays);
    let near = heaven_game::staging::Reach::Near { who: "Two".into(), within: 10.0 };
    let at = game.play.story.now.as_ref().unwrap().at.clone();
    Arc::make_mut(&mut game.staging).waits.insert(at, (near, 0.0));
    let there = around(&plan, game.play.second(&plan));
    assert_eq!(game.companion.pace(), 0.0);
    assert!(game.waits_at(&there).is_some());
    let stopped = game.play.second(&plan);
    game.until(&plan, now + 0.75, &there);
    assert!((game.play.second(&plan) - stopped).abs() < 1e-6, "a late picture must not move either foot");
    assert!(!game.leads(&plan, None, &there, 1.0 / 30.0), "the guide still waits for him");
}

#[test]
fn whoever_leads_waits_for_him_and_her_words_come_later_and_whole() {
    let (_folder, mut game, plan) = led("led", &leads(), json!([])).unwrap();
    let mut now = 0.0;
    beside(&mut game, &plan, &mut now, 3.0, |she| she - Vec3::Y);
    assert!((game.play.second(&plan) - now).abs() < 0.02 && !game.play.drifted, "with him she goes as she was staged");
    // He stays where he is, and she walks on until he is too far behind.
    let stays = plan.stands(3.0)[0].1.at;
    beside(&mut game, &plan, &mut now, 7.0, |_| stays);
    let (stood, she) = (game.play.second(&plan), plan.stands(game.play.second(&plan))[0].1.at);
    assert!(game.companion.pace() == 0.0 && (4.5..7.5).contains(&(she.y - stays.y)), "she waits at {she} for him at {stays}");
    let reacts = game.companion.reacts.clone().unwrap();
    assert!(reacts.who == "Two" && reacts.waits && reacts.looks.is_some_and(|it| it.distance(stays) < 2.0), "and looks back at him: {reacts:?}");
    beside(&mut game, &plan, &mut now, 1.0, |_| stays);
    assert!((game.play.second(&plan) - stood).abs() < 1e-5);
    // He comes, and she goes on.
    beside(&mut game, &plan, &mut now, 2.0, |she| she - Vec3::Y);
    assert!(game.companion.pace() == 1.0 && game.play.second(&plan) > stood + 1.0);
    let late = now - game.play.second(&plan);
    while game.play.on(&plan) != Some("second_a") {
        beside(&mut game, &plan, &mut now, 1.0 / 60.0, |she| she - Vec3::Y);
        assert!(now < 30.0);
    }
    // He runs off in the middle of what she says, and that goes on at its own speed.
    let said = now - (game.play.second(&plan) - f64::from(LED));
    assert!((said - f64::from(LED) - late).abs() < 0.02, "{said} and {late}");
    beside(&mut game, &plan, &mut now, 3.0, |she| she - Vec3::Y * 9.0);
    assert!((game.play.second(&plan) - f64::from(LED) - (now - said)).abs() < 0.02 && !game.play.drifted);
    assert_eq!(game.companion.reacts, None);
    beside(&mut game, &plan, &mut now, 2.0, |she| she - Vec3::Y * 9.0);
    assert!(game.play.is_over());
}

#[test]
fn whoever_leads_holds_nobody_up_for_ever() {
    let (_folder, mut game, plan) = led("left", &leads(), json!([])).unwrap();
    let mut now = 0.0;
    beside(&mut game, &plan, &mut now, 40.0, |_| Vec3::Y * -5.0);
    assert!(game.play.is_over(), "he never comes, and she goes on after her patience");
    assert!((f64::from(LED + SAID) + 7.0..f64::from(LED + SAID) + 14.0).contains(&game.play.ended().unwrap()), "{:?}", game.play.ended());
}

#[test]
fn whoever_leads_goes_round_him_and_stands_where_there_is_no_room() {
    let blocks = |name: &str, walls: bool| {
        let (folder, mut game, plan) = led(name, &leads(), json!([])).unwrap();
        if walls {
            let wall = |x: f32| format!(r#"{{"at": [{x}, 0, 1], "size": [0.2, 20, 2]}}"#);
            let place = format!(
                r#"{{"spots": {{"start": {{"at": [0, 0, 0]}}, "door": {{"at": [0, 3, 0]}}}}, "boxes": [{{"at": [0, 0, -0.1], "size": [20, 20, 0.2]}}, {}, {}]}}"#,
                wall(-0.6),
                wall(0.6)
            );
            folder.write("BuildData/Places/Box.json", place);
            game.atlas = heaven_scene::Atlas::open(&folder.0.join("BuildData")).unwrap();
            game.forgets();
            game.enter("Second", Story::default(), 0.0).unwrap();
        }
        let (mut now, mut aside, mut stood) = (0.0, 0.0_f32, 0.0);
        while !game.play.is_over() {
            beside(&mut game, &plan, &mut now, 1.0 / 60.0, |she| if she.y < 1.0 { Vec3::new(0.1, 0.0, 0.0) } else { she - Vec3::Y });
            aside = aside.max(game.companion.reacts.as_ref().map_or(0.0, |it| it.aside.abs()));
            stood += if game.companion.pace() == 0.0 { 1.0 / 60.0 } else { 0.0 };
            assert!(now < 30.0, "he stands in her way for ever, and she gets by");
        }
        (aside, stood)
    };
    let (aside, stood) = blocks("open", false);
    assert!((0.4..0.56).contains(&aside) && stood == 0.0, "{aside} and {stood}");
    let (aside, stood) = blocks("narrow", true);
    assert!(aside == 0.0 && (0.5..3.0).contains(&stood), "{aside} and {stood}");
}

#[test]
fn nobody_heeds_him_unless_the_staging_asks_for_it_and_never_while_it_has_him() {
    let run = |name: &str, companion: Value, directs: Value| {
        let (_folder, mut game, plan) = led(name, &companion, directs).unwrap();
        let (mut now, mut seconds) = (0.0, Vec::new());
        while !game.play.is_over() {
            beside(&mut game, &plan, &mut now, 1.0 / 60.0, |_| Vec3::Y * -5.0);
            seconds.push(game.play.second(&plan));
            assert!(!game.play.drifted && game.companion.reacts.is_none());
        }
        (seconds, game.happened.clone())
    };
    let plain = run("plain", Value::Null, json!([]));
    assert!((plain.1.last().unwrap().at - f64::from(LED + SAID)).abs() < 1e-6);
    assert_eq!(run("no_cue", json!({"who": "Two", "cues": []}), json!([])), plain);
    assert_eq!(run("has_him", leads(), json!([[0, 30 * (LED + SAID)]])).1, plain.1);
}

#[test]
fn a_kept_game_goes_on_with_whoever_leads() {
    let (_folder, mut game, plan) = led("kept_led", &leads(), json!([])).unwrap();
    let mut now = 0.0;
    beside(&mut game, &plan, &mut now, 9.0, |_| Vec3::Y * -5.0);
    assert_eq!(game.companion.pace(), 0.0);
    let kept: heaven_game::saves::Saved = serde_json::from_str(&serde_json::to_string(&game.save()).unwrap()).unwrap();
    game.enter("Second", kept.story.clone(), now).unwrap();
    game.stands_again(&kept);
    assert_eq!(game.companion.pace(), 1.0, "the cue begins again, and nobody waits yet");
    let since = now;
    beside(&mut game, &plan, &mut now, 2.0, |she| she - Vec3::Y);
    assert!((game.play.second(&plan) - (now - since)).abs() < 0.04);
}

#[test]
fn a_companion_who_is_not_there_is_said_when_the_scene_opens() {
    let why = led("nobody", &json!({"who": "Three", "cues": ["she_waits"]}), json!([])).err().map(|it| format!("{it:#}"));
    assert!(why.is_some_and(|it| it.contains("companion") && it.contains("Three")));
}

#[test]
fn f10_debug_menu_opens_navigates_and_jumps_scenes() {
    let (folder, mut game, plan) = game("debug-scenes").unwrap();
    folder.write("Config/Tags/Story.ini", "GameplayTagList=(Tag=\"Memory.Chapter.MetTwo\",DevComment=\"Met Two.\")\n");
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);

    // Pause first, then F10 switches straight from Pause to Debug without losing control.
    game.key(&plan, Key::Escape);
    assert!(game.menu.is_open() && !game.is_debug_open());
    let pause_page = game.page();
    game.key(&plan, Key::Debug);
    assert!(!game.menu.is_open() && game.is_debug_open() && game.stands_still() && game.types());
    assert_ne!(game.page(), pause_page);

    // Losing focus while debug is open does not stack Pause on top.
    game.rests();
    assert!(!game.menu.is_open() && game.is_debug_open());

    // Scenes tab opens on the current scene/moment and lists campaign scenes in order.
    let (title, rows, _, _) = game.debug_reads(&plan).unwrap();
    assert_eq!(title, "Debug - Scenes");
    assert_eq!(rows[0].0, "1. First");
    assert_eq!(rows[1].0, "2. Second");

    // Search filters across scenes and picking a beat returns Wish::Open with Story brought along.
    for ch in "there you are".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    let (_, filtered, chosen, _) = game.debug_reads(&plan).unwrap();
    assert!(filtered.iter().any(|(text, _)| text.contains("There you are.")), "{filtered:?}");
    assert_eq!(chosen, 0);
    let wish = game.key(&plan, Key::Enter);
    assert!(
        matches!(&wish, Some(heaven_game::Wish::Open { scene, at: Some(at), story }) if scene == "Second" && at == "second_a" && story.finished.contains("First")),
        "{wish:?}"
    );

    // Rendering the debug screen produces strokes cleanly.
    game.key(&plan, Key::Debug);
    let mut strokes = Vec::new();
    game.draw(&plan, None, &heaven_asset::Camera::default(), std::iter::empty(), glam::vec2(1280.0, 720.0), 1.0 / 60.0, &mut strokes);
    assert!(!strokes.is_empty());

    // F10 closes the debug screen again.
    game.key(&plan, Key::Debug);
    assert!(!game.is_debug_open() && !game.stands_still());
}

#[test]
fn f10_debug_menu_places_people_memory_and_tools_work() {
    let (folder, mut game, plan) = game("debug-all").unwrap();
    folder.write("Config/Tags/Story.ini", "GameplayTagList=(Tag=\"Memory.Chapter.SawDoor\",DevComment=\"Saw the door.\")\n");
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);

    // Places tab: search for "door" and teleport there on foot.
    game.key(&plan, Key::Debug);
    game.key(&plan, Key::Tab);
    assert_eq!(game.debug_reads(&plan).unwrap().0, "Debug - Places");
    for ch in "door".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    game.key(&plan, Key::Enter);
    assert!(!game.is_debug_open() && game.debug_cut);
    let feet = game.roam.as_ref().unwrap().walker.feet;
    assert!(feet.distance(Vec3::new(0.0, 3.0, 0.0)) < 0.6, "moved to door spot: {feet}");

    // People tab: populate around with an actor and jump beside them.
    let there = heaven_scene::Around { people: vec![("Two".into(), Vec3::new(4.0, 0.0, 0.0))], things: Vec::new(), works: None };
    game.until(&plan, now + 0.02, &there);
    game.key(&plan, Key::Debug);
    game.key(&plan, Key::Tab);
    game.key(&plan, Key::Tab);
    let (title, rows, _, _) = game.debug_reads(&plan).unwrap();
    assert_eq!(title, "Debug - People");
    assert!(rows[0].0.starts_with("Two "), "{rows:?}");
    game.key(&plan, Key::Enter);
    assert!(!game.is_debug_open());
    assert!(game.roam.as_ref().unwrap().walker.feet.distance(Vec3::new(4.0, 0.0, 0.0)) < 2.0);

    // Memory tab: toggle a Config/Tags tag and a finished scene, then forget everything.
    game.key(&plan, Key::Debug);
    for _ in 0..3 {
        game.key(&plan, Key::Tab);
    }
    assert_eq!(game.debug_reads(&plan).unwrap().0, "Debug - Memory");
    for ch in "SawDoor".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    game.key(&plan, Key::Enter);
    assert!(game.play.story.facts.know("Memory.Chapter.SawDoor"));
    game.key(&plan, Key::Right);
    assert!(!game.play.story.facts.know("Memory.Chapter.SawDoor"));
    game.key(&plan, Key::Left);
    assert!(game.play.story.facts.know("Memory.Chapter.SawDoor"));
    // Clear search and pick "Forget everything" (row 0).
    for _ in 0..7 {
        game.key(&plan, Key::Back);
    }
    game.key(&plan, Key::Enter);
    assert!(!game.play.story.facts.know("Memory.Chapter.SawDoor") && game.play.story.finished.is_empty());

    // Tools tab: speed, freeze, times HUD, checkpoint keep/restore, seek, and free camera.
    game.key(&plan, Key::Tab);
    assert_eq!(game.debug_reads(&plan).unwrap().0, "Debug - Tools");
    // Row 0 is Playback speed (1x -> Right -> 2x -> Left -> 1x).
    assert_eq!(game.speed, 1.0);
    game.key(&plan, Key::Right);
    assert_eq!(game.speed, 2.0);
    game.key(&plan, Key::Left);
    assert_eq!(game.speed, 1.0);
    // Row 1 is Freeze simulation.
    game.key(&plan, Key::Down);
    game.key(&plan, Key::Enter);
    assert!(game.frozen);
    game.key(&plan, Key::Enter);
    assert!(!game.frozen);
    // Row 3 is Frame times HUD.
    game.key(&plan, Key::Down);
    game.key(&plan, Key::Down);
    game.key(&plan, Key::Enter);
    assert!(game.times);
    assert!(game.hud_note(&plan, 16.0, (0.02, 5.0), 512).contains("512 MB"));

    // Save and restore a debug checkpoint.
    for ch in "Keep debug".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    game.key(&plan, Key::Enter);
    for _ in 0..10 {
        game.key(&plan, Key::Back);
    }
    for ch in "Restore debug".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    let restore = game.key(&plan, Key::Enter);
    assert!(matches!(restore, Some(heaven_game::Wish::Restore(ref kept)) if kept.scene == "First"), "{restore:?}");

    // Free camera: activate, move forward and up while holding Shift, then exit on F10.
    game.key(&plan, Key::Debug);
    for _ in 0..4 {
        game.key(&plan, Key::Tab);
    }
    for ch in "Free camera".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    game.key(&plan, Key::Enter);
    assert!(game.is_flying() && !game.is_debug_open());
    let start_eye = game.fly_camera().unwrap().eye;
    game.fly_input(Held { ahead: true, hurries: true, ..Held::default() }, true, false);
    game.step_fly(0.5);
    let moved_eye = game.fly_camera().unwrap().eye;
    assert!(moved_eye.z > start_eye.z + 5.0 && moved_eye.distance(start_eye) > 10.0, "{start_eye} -> {moved_eye}");
    game.key(&plan, Key::Debug);
    assert!(!game.is_flying() && game.debug_cut);
}

#[test]
fn debug_seek_from_directed_to_free_and_back_across_places_lands_accurately() {
    let (folder, mut game, plan) = game("debug-seek-directed").unwrap();
    let mut now = 0.0;
    // Advance into the directed stretch [120, 240] (4.0..8.0 s) so `directed` and `seen` are set.
    game.seek(&plan, 5.0).unwrap();
    go(&mut game, &plan, &mut now, 0.2);
    assert!(game.is_directed(&plan));

    // Seek back to the free part at 1.5 s and place viewer; next `until` must keep the placed position instead of snapping to old `seen`.
    game.seek(&plan, 1.5).unwrap();
    game.place_viewer(&plan, 1.5);
    game.roam.as_mut().unwrap().put(heaven_scene::Lies::new(Vec3::new(-4.0, -4.0, 0.0), 0.0));
    go(&mut game, &plan, &mut now, 0.1);
    let feet = game.roam.as_ref().unwrap().walker.feet;
    assert!(feet.distance(Vec3::new(-4.0, -4.0, 0.0)) < 0.3, "expected viewer to stay at placed spot, got {feet}");

    // Two connected places 10 m apart: seeking back from Place B to Place A (start) must switch ground back to Place A.
    folder.write(
        "BuildData/Places/HallA.json",
        r#"{"joined": {"Shared": {"at": [0, 0, 0]}}, "spots": {"start": {"at": [0, 0, 0]}},
            "boxes": [{"at": [0, 0, -0.1], "size": [40, 40, 0.2]}]}"#,
    );
    folder.write(
        "BuildData/Places/HallB.json",
        r#"{"joined": {"Shared": {"at": [10, 0, 0]}}, "spots": {"start": {"at": [0, 0, 0]}},
            "boxes": [{"at": [0, 0, -0.1], "size": [40, 40, 0.2]}]}"#,
    );
    folder.write(
        "BuildData/Story/TwoPlaces/TwoPlaces.yarn",
        "title: TwoPlaces\nplace: HallA\ncast: One\nkind: story\ncontrol: free\n---\n<<cue part_a>>\n<<cue part_b>>\n===\n",
    );
    folder.write("BuildData/Story/TwoPlaces/montage.json", r#"{"player": {"at": "start"}}"#);
    let mut camera = Vec::new();
    for _ in 0..=180 {
        // Camera at [1, 1, 1.6] in HallA axes (cm: [100, -100, 160])
        camera.extend(
            [100.0f32, -100.0, 160.0, 0.0, 0.0, -0.707_106_77, 0.707_106_77, 74.0, 4.0, 200.0, 0.0, 1.0, 1.0, 0.0].into_iter().flat_map(f32::to_le_bytes),
        );
    }
    folder.write("Saved/Scenes/TwoPlaces/Camera.bin", camera);
    let two_plan_json = json!({
        "scene": "TwoPlaces", "key": "k2", "fps": 30, "frames": 180, "place": "HallA", "origin": [0, 0, 0], "yaw": 0,
        "goes": [{"at": 90, "to": "HallB"}],
        "beats": [
            {"id": "part_a", "kind": "Cue", "in": 0, "out": 90, "speak": 0, "hush": 90, "loop": -1, "runsOn": false, "ends": false, "before": -1},
            {"id": "part_b", "kind": "Cue", "in": 90, "out": 180, "speak": 90, "hush": 180, "loop": -1, "runsOn": false, "ends": false, "before": 0}
        ],
        "cast": [], "sounds": [], "background": null, "lamps": [], "directs": [], "glide": 0.0,
        "camera": {"file": "Camera.bin", "channels": ["fov", "fstop", "focus", "blur", "light", "lids", "smear"]}
    });
    folder.write("Saved/Scenes/TwoPlaces/plan.json", two_plan_json.to_string());
    let two_plan = Plan::open(&folder.0.join("Saved/Scenes/TwoPlaces/plan.json"), |_| anyhow::bail!("no clips")).unwrap();
    let home = folder.0.join("home2");
    let mut game2 = Game::new(Files::new(&folder.0, &home), &home, Fonts::empty(), "TwoPlaces", Story::default()).unwrap();
    // Move to HallB at 4.0 s, then seek back to HallA at 1.0 s.
    game2.place_viewer(&two_plan, 4.0);
    assert_eq!(game2.roam.as_ref().unwrap().ground.name, "HallB");
    assert!(game2.roam.as_ref().unwrap().walker.feet.distance(Vec3::new(11.0, 1.0, 0.0)) < 0.2);
    game2.place_viewer(&two_plan, 1.0);
    assert_eq!(game2.roam.as_ref().unwrap().ground.name, "HallA");
    let back = game2.roam.as_ref().unwrap().walker.feet;
    assert!(back.distance(Vec3::new(1.0, 1.0, 0.0)) < 0.2, "expected [1, 1, 0] in HallA, got {back}");
}

#[test]
fn debug_freeze_blocks_play_keys_and_clears_look_and_mutations_mark_debugged() {
    let (_folder, mut game, plan) = game("debug-freeze-autosave").unwrap();
    let mut now = 0.0;
    go(&mut game, &plan, &mut now, 1.5);
    assert!(!game.debugged);

    // Non-mutating debug toggles (Times, Freeze) do not mark `debugged`.
    game.key(&plan, Key::Debug);
    for _ in 0..4 {
        game.key(&plan, Key::Tab);
    }
    // Toggle Freeze (row 1).
    game.roam.as_mut().unwrap().look = glam::vec2(0.5, 0.2);
    game.key(&plan, Key::Down);
    game.key(&plan, Key::Enter);
    assert!(game.frozen && !game.debugged);
    assert_eq!(game.roam.as_ref().unwrap().look, glam::Vec2::ZERO);
    game.key(&plan, Key::Debug);

    // While frozen without free camera, play keys like Crouch/Jump/Use are ignored, while Esc/F10 still work.
    assert!(!game.roam.as_ref().unwrap().walker.wants_low);
    game.key(&plan, Key::Crouch);
    assert!(!game.roam.as_ref().unwrap().walker.wants_low);

    // Skip step advances the story and marks `debugged = true`.
    game.key(&plan, Key::Debug);
    for _ in 0..4 {
        game.key(&plan, Key::Tab);
    }
    for ch in "Skip current".chars() {
        game.key(&plan, Key::Letter(ch));
    }
    let before_at = game.play.story.now.as_ref().map(|it| it.at.clone());
    game.key(&plan, Key::Enter);
    assert!(game.debugged);
    assert_ne!(game.play.story.now.as_ref().map(|it| it.at.clone()), before_at);
}

#[test]
fn desk_scene_map_includes_staged_starts_after_for_pretend() {
    let (folder, _game, _plan) = game("debug-starts-after").unwrap();
    // Third has no `after:` in yarn, only `"starts": {"after": "Second"}` in montage.json.
    folder.write("BuildData/Story/Third/Third.yarn", "title: Third\nplace: Box\ncast: One\nkind: story\ncontrol: free\n---\nOne: Third. #line:third_a\n===\n");
    folder.write("BuildData/Story/Third/montage.json", r#"{"starts": {"after": "Second"}, "player": {"at": "start"}}"#);
    let home = folder.0.join("home3");
    let game = Game::new(Files::new(&folder.0, &home), &home, Fonts::empty(), "First", Story::default()).unwrap();
    let map = heaven_game::desk::scene_map(&game.scenes);
    let story = heaven_game::routes::pretend(&map, &game.play.story, "Third");
    assert!(story.finished.contains("First") && story.finished.contains("Second"), "{:?}", story.finished);
}
