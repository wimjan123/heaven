//! A game that somebody plays: the scene that is on, the player who walks through it, his keys, and what stands in front of the picture.
//! It needs neither a window nor a card, so a test can play it too.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use glam::{Affine3A, Quat, Vec2, Vec3, Vec3Swizzles, vec2};
use heaven_asset::{Camera, Eyes, Fonts, Hand, Rect, Stroke, live, seen::Seen};
use heaven_scene::{
    Around, Atlas, Lies, Store,
    atlas::Spot,
    plan::{Kind as Beats, Plan, View},
};
use serde_json::Value;

use crate::{
    About, Companion, Handles, Held, Ride, Roam, captions, desk,
    front::{self, Act, Front, Row},
    guide::Guide,
    handles::{Pressed, Tells},
    ink::{BONE, INK, Pen, ROSE, SILVER, with},
    keys::{Press, spaced},
    menu::{self, Leaf, Menu},
    play::{Event, Play},
    ride::Sounds,
    roam::Aims,
    routes,
    saves::{self, Kept, Mark, Saved, Slot},
    scene::{self, Scene, Step},
    screen::{self, Choice, Hint, Line, Screen},
    settings::{self, Captions},
    staging::{Begins, Reach, Staging, Where},
    story::Story,
    traces::{Traces, World},
    walker::Walker,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// 1 to 9.
    Number(usize),
    /// E, or whatever he put it on.
    Use,
    Escape,
    /// F10.
    Debug,
    Up,
    Down,
    Left,
    Right,
    /// Put away everything in front of the game.
    Shut,
    /// A whole screen up or down.
    Far(i64),
    Enter,
    Tab,
    Before,
    Jump,
    /// Down, and up again.
    Crouch,
    Back,
    /// Something typed.
    Letter(char),
}

/// What only the program around the game can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Quit,
    /// The player chose another picture.
    Picture,
    /// Keep this game, or go on with another one.
    Save(Slot),
    Load(Slot),
    /// Begin again from the start, with nothing done yet.
    New,
    /// Open another scene (or restart this one), optionally jumping to a beat id.
    Open {
        scene: String,
        at: Option<String>,
        story: Box<Story>,
    },
    /// Seek to a second on the strip of the current scene.
    Seek(f64),
    /// Restore a debug checkpoint saved outside player save slots.
    Restore(Box<Kept>),
}

/// Where the files of a game are.
#[derive(Clone, Debug)]
pub struct Files {
    /// The checkout, with BuildData, Config and Saved in it.
    pub root: PathBuf,
    /// The folder that the room builder writes to.
    pub own: PathBuf,
    pub store: Store,
}

impl Files {
    pub fn new(root: &Path, home: &Path) -> Self {
        let own = heaven_scene::own(root);
        Self { root: root.into(), store: Store::new(home).with_own(&own), own }
    }
}

/// Every scene of a game with what its staging says to the player, by name.
pub type Scenes = BTreeMap<String, (Arc<Scene>, Arc<Staging>)>;

/// All scenes that can be read, and what is wrong with the others.
pub fn scenes(root: &Path, atlas: &Atlas) -> (Scenes, Vec<String>) {
    let (mut out, mut wrong) = (Scenes::new(), Vec::new());
    for folder in live::folder(&root.join("BuildData/Story")) {
        let Some(name) = folder.file_name().map(|it| it.to_string_lossy().into_owned()).filter(|it| scene::file(root, it).exists()) else { continue };
        let read = || -> Result<_> {
            let scene = Scene::open(root, &name)?;
            let staging = Staging::open(root, &scene, atlas)?;
            Ok((Arc::new(scene), Arc::new(staging)))
        };
        match read() {
            Ok(it) => drop(out.insert(name, it)),
            Err(why) => wrong.push(format!("{name}: {why:#}")),
        }
    }
    (out, wrong)
}

/// A scene that was read and is not on yet, with its staging.
pub struct Opened(Arc<Scene>, Arc<Staging>);

impl Opened {
    /// Whether he drives something in it.
    pub fn drives(&self) -> bool {
        !self.1.vehicles.is_empty()
    }
}

pub struct Game {
    pub files: Files,
    pub about: About,
    pub atlas: Atlas,
    pub scenes: Scenes,
    pub menu: Menu,
    pub play: Play,
    pub staging: Arc<Staging>,
    /// The player who walks. None as long as nothing says where that would be, or where that place has no floor.
    pub roam: Option<Roam>,
    /// What he drives in the scenes that say so, and the cue that it heard of last.
    pub ride: Option<Box<dyn Ride>>,
    rides: Option<String>,
    /// What he works with his own hands, for a game that has such things.
    pub handles: Option<Box<dyn Handles>>,
    /// What he leaves in the world, also where he is not any more: tracks, open doors and things that he moved.
    pub traces: Traces,
    /// The cue that the hands heard last, whether it lasts until he is done, and since when.
    handled: Option<(String, bool, f64, f64)>,
    /// What sounded in his hands since somebody last asked.
    pub rustles: Vec<Sounds>,
    /// How a kept game has it, until it hears of its first cue.
    parked: Value,
    /// Why nobody can walk here.
    pub stuck: Option<String>,
    screen: Screen,
    /// The camera of the staging had him in the last picture.
    directed: bool,
    /// Where the staging has the player when it directs him, for when it lets go of him.
    seen: Option<Camera>,
    /// What he can look at now, and which answers those are.
    looks: Vec<(String, Vec3, f32)>,
    aims: Option<Aims>,
    /// Since when he is where a cue waits for him.
    came: Option<(String, f64)>,
    walked: f64,
    /// What helps him when he does not know where to go.
    pub guide: Guide,
    glance: crate::glance::Glance,
    /// Who leads him, in a scene that asks for it.
    pub companion: Companion,
    /// The button that nobody has to press any more was offered in the picture before.
    eased: bool,
    /// The staging does already what the prompt asks for.
    runs: bool,
    /// Seconds since the picture went to black to put him somewhere, and where that is.
    cuts: Option<(f32, Option<Lies>)>,
    /// Seconds that he moved by himself, on his feet and on what he drives, and seconds that he could and did not.
    moved: [f32; 2],
    waited: f32,
    /// What the guide wants to sound.
    pub calls: Vec<crate::ride::Sounds>,
    /// What went wrong while he played, for the log.
    pub notes: Vec<String>,
    /// Seconds that somebody has led him to the same thing.
    led: f32,
    /// Somebody who stands in for a player leads him in this picture.
    stands_in: bool,
    /// Where a stand-in has to be now, when that is something else than where the cue waits.
    led_to: Option<(Vec3, f32)>,
    text: Seen,
    looked: f64,
    /// What is wrong with the text as it lies on the disk now.
    pub wrong: String,
    pub speed: f64,
    /// Say in every picture how long it took.
    pub times: bool,
    /// Pause the simulation clock while allowing free camera movement.
    pub frozen: bool,
    /// Set by debug camera transitions so the next rendered frame cuts cleanly.
    pub debug_cut: bool,
    /// Set once a state-mutating F10 debug action is used, preventing autosaves from overwriting player progress.
    pub debugged: bool,
    pub happened: Vec<Event>,
    /// The scene that was on, while nobody knows yet whether the next one works.
    before: Option<Box<Before>>,
    home: PathBuf,
    front: Option<Front>,
    tags: Option<BTreeSet<String>>,
    kept: Option<Kept>,
    around_people: Vec<(String, Vec3)>,
    last_camera: Camera,
    flies: Option<Fly>,
}

/// Free camera state for the F10 debug menu.
#[derive(Clone, Copy, Debug)]
struct Fly {
    at: Vec3,
    yaw: f32,
    pitch: f32,
    held: Held,
    up: bool,
    down: bool,
    look: Vec2,
}

/// A scene that was set aside with everything of it that is on no disk.
struct Before {
    play: Play,
    staging: Arc<Staging>,
    text: Seen,
    walker: Option<Walker>,
    stuck: Option<String>,
    directed: bool,
    seen: Option<Camera>,
    came: Option<(String, f64)>,
    rides: Option<String>,
    parked: Value,
    handled: Option<(String, bool, f64, f64)>,
    hands: Value,
    world: World,
    /// The ground with its doors, and what he drives. They come here when the next scene lets go of them.
    roam: Option<Roam>,
    ride: Option<Box<dyn Ride>>,
}

/// Seconds between two looks at the text.
const LOOK: f64 = 0.2;
/// From chin to hair is about as far as this around the eyes, whichever way somebody holds the head. In metres.
const HEAD: f32 = 0.13;
/// This much nearer or further away in height is another floor.
const STOREY: f32 = 1.5;
/// Seconds that somebody who never moved does nothing before the keys for it are on the screen.
const LEARNS: f32 = 2.0;
/// Seconds of black, there and back, while he is put somewhere else.
const CUTS: f32 = 0.5;
/// Seconds that he looks for a way before he just tries.
const THINKS: f32 = 6.0;
/// Seconds after which somebody who is led gives up walking.
const LEADS: f32 = 14.0;
/// Seconds after which a cue goes on without what he had to do in it, for somebody who stands in for a player.
const PATIENT: f64 = 60.0;
/// Debug checkpoint filename stored beside settings without touching player save slots.
const KEPT: &str = "kept.json";
/// Playback speeds available in the debug menu.
const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
/// Base free camera speed in metres a second (multiplied by 4 while Shift is held).
const FLY_SPEED: f32 = 6.0;

/// What a plan has where at a second, before anybody drew it.
pub fn around(plan: &Plan, second: f64) -> Around {
    let moment = plan.at(second);
    let things = plan.things().zip(&moment.things).filter(|it| it.1.visible).map(|((name, ..), it)| (name.to_owned(), it.place.matrix())).collect();
    Around { people: plan.stands(second).into_iter().map(|(name, lies)| (name, lies.at)).collect(), things, works: None }
}

impl Game {
    /// `root` is the checkout, and `home` the folder for what belongs to the player.
    pub fn new(files: Files, home: &Path, fonts: Fonts, name: &str, story: Story) -> Result<Self> {
        let about = About::open(&files.root)?;
        let atlas = Atlas::open(&files.root.join("BuildData"))?;
        let (scenes, wrong) = scenes(&files.root, &atlas);
        wrong.iter().for_each(|it| eprintln!("{it}"));
        let Opened(scene, staging) = Self::read(&files.root, &atlas, name)?;
        let mut made = Self {
            play: Play::new(scene, about.talk, story, 0.0),
            staging,
            screen: Screen::new(fonts),
            menu: Menu::new(home),
            text: Seen::of(&scene::file(&files.root, name)),
            files,
            about,
            atlas,
            scenes,
            roam: None,
            ride: None,
            rides: None,
            handles: None,
            traces: Traces::default(),
            handled: None,
            rustles: Vec::new(),
            parked: Value::Null,
            stuck: None,
            directed: false,
            seen: None,
            looks: Vec::new(),
            aims: None,
            came: None,
            walked: 0.0,
            guide: Guide::default(),
            glance: Default::default(),
            companion: Companion::default(),
            eased: false,
            runs: false,
            cuts: None,
            moved: [0.0; 2],
            waited: 0.0,
            calls: Vec::new(),
            notes: Vec::new(),
            led: 0.0,
            stands_in: false,
            led_to: None,
            looked: 0.0,
            wrong: String::new(),
            speed: 1.0,
            times: false,
            frozen: false,
            debug_cut: false,
            debugged: false,
            happened: Vec::new(),
            before: None,
            home: home.into(),
            front: None,
            tags: None,
            kept: settings::load(&home.join(KEPT)),
            around_people: Vec::new(),
            last_camera: Camera::default(),
            flies: None,
        };
        made.arrive(None);
        Ok(made)
    }

    fn read(root: &Path, atlas: &Atlas, name: &str) -> Result<Opened> {
        let scene = Scene::open(root, name)?;
        let staging = Staging::open(root, &scene, atlas).with_context(|| format!("the staging of {name}"))?;
        Ok(Opened(Arc::new(scene), Arc::new(staging)))
    }

    /// Reads another scene and leaves the one that is on as it is, for whoever has more to open before he goes on there.
    pub fn open(&self, name: &str) -> Result<Opened> {
        Self::read(&self.files.root, &self.atlas, name)
    }

    /// Another game begins in the scene that comes now, so nothing of this one stays: where he stood, its doors, what he left in the world, and
    /// the camera that had him.
    pub fn forgets(&mut self) {
        self.leaves_ground();
        self.traces.forgets();
        (self.stuck, self.seen, self.directed) = (None, None, false);
        (self.led_to, self.rustles, self.calls) = (None, Vec::new(), Vec::new());
        self.glance = Default::default();
        self.flies = None;
        self.frozen = false;
    }

    /// Goes on in another scene, at this second of the clock. When it fails, the scene that was on goes on as it was.
    pub fn enter(&mut self, name: &str, story: Story, now: f64) -> Result<()> {
        let opened = self.open(name)?;
        self.begin(opened, story, now);
        Ok(())
    }

    /// Seeks the active scene to `second` on its strip, resetting per-cue latches and camera handoff state cleanly.
    pub fn seek(&mut self, plan: &Plan, second: f64) -> Result<()> {
        let before = Story { facts: self.play.story.facts.clone(), finished: self.play.story.finished.clone(), now: None };
        let max = (f64::from(plan.frames()) / plan.fps().max(1.0) - 0.05).max(0.0);
        let target = second.clamp(0.0, max);
        anyhow::ensure!(self.play.seek(&before, plan, target), "no way through {} leads to {target:.1} s", self.play.scene.name);
        (self.came, self.handled, self.rides, self.cuts, self.seen, self.directed) = (None, None, None, None, None, false);
        self.guide.starts_over();
        let scene = self.play.scene.name.clone();
        self.takes_up(&scene, None);
        self.debug_cut = true;
        Ok(())
    }

    /// Places the walking player where `plan` leaves them at `second`, switching ground maps across connected places as needed.
    pub fn place_viewer(&mut self, plan: &Plan, second: f64) {
        if self.roam.is_none() {
            return;
        }
        let Some(mut lies) = plan.leaves(second) else { return };
        let target = plan.place_at(second).to_owned();
        let start = self.play.scene.place.clone();
        if target != start {
            if let Some(across) = self.atlas.across(&target, &start) {
                lies = lies.within(&across);
            }
        }
        self.moves_to(&target);
        if let Some(roam) = &mut self.roam {
            roam.put(lies);
            roam.walker.pitch = 0.0;
            roam.look = Vec2::ZERO;
        }
        (self.seen, self.directed) = (None, false);
    }

    /// The same in a scene that is open already, so nothing can go wrong any more.
    pub fn begin(&mut self, Opened(scene, staging): Opened, story: Story, now: f64) {
        let name = scene.name.clone();
        let was = self.play.scene.place.clone();
        // A story that was kept in the middle of this scene goes on there.
        let goes_on = story.now.as_ref().is_some_and(|it| it.scene == name && scene.find(&it.at).is_some());
        let rules = self.about.talk;
        self.play = if goes_on { Play::resume(scene, rules, story, now) } else { Play::new(scene, rules, story, now) };
        self.staging = staging;
        self.text = Seen::of(&scene::file(&self.files.root, &name));
        (self.came, self.aims, self.walked, self.cuts) = (None, None, now, None);
        (self.guide, self.companion) = (Guide::default(), Companion::default());
        // Whatever he drove belongs to the scene before, also when it is the same one again.
        let ride = self.ride.take();
        if let Some(before) = &mut self.before {
            before.ride = ride;
        }
        (self.rides, self.parked) = (None, Value::Null);
        self.looks.clear();
        self.front = None;
        self.flies = None;
        self.frozen = false;
        self.arrive(Some(was));
    }

    /// Sets the scene that is on aside while he goes to another one, until [`Self::arrives`] or [`Self::comes_back`].
    pub fn sets_aside(&mut self) {
        self.before = Some(Box::new(Before {
            play: self.play.clone(),
            staging: self.staging.clone(),
            text: self.text.clone(),
            walker: self.roam.as_ref().map(|it| it.walker.clone()),
            stuck: self.stuck.clone(),
            directed: self.directed,
            seen: self.seen,
            came: self.came.clone(),
            rides: self.rides.clone(),
            parked: self.parked.clone(),
            handled: self.handled.clone(),
            hands: self.handles.as_ref().map(|it| it.save()).unwrap_or_default(),
            world: self.world(),
            roam: None,
            ride: None,
        }));
    }

    /// Whether another scene is on than the one that was set aside.
    pub fn has_left(&self) -> bool {
        self.before.as_ref().is_some_and(|it| !Arc::ptr_eq(&it.play.scene, &self.play.scene))
    }

    /// The scene that is on works, so nobody needs the one before it any more.
    pub fn arrives(&mut self) {
        self.before = None;
    }

    /// The scene that was set aside is on again as it was, because the one that he left it for does not work. The next one had what he
    /// carries, so that comes back out of new `hands`.
    pub fn comes_back(&mut self, hands: Option<Box<dyn Handles>>, now: f64) {
        // Where he walked on over the same ground nobody let go of it yet.
        let weather = self.traces.weather;
        self.forgets();
        self.traces.weather = weather;
        let Some(before) = self.before.take() else { return };
        let Before { play, staging, text, walker, stuck, directed, seen, came, rides, parked, handled, hands: held, world, roam, ride } = *before;
        (self.play, self.staging, self.text) = (play, staging, text);
        (self.stuck, self.directed, self.seen, self.came) = (stuck, directed, seen, came);
        (self.ride, self.rides, self.parked) = (ride, rides, parked);
        self.traces.begins(world);
        self.roam = roam.zip(walker).map(|(mut roam, walker)| {
            roam.walker = walker;
            roam
        });
        (self.play.cut, self.walked, self.cuts, self.aims) = (true, now, None, None);
        (self.guide, self.companion) = (Guide::default(), Companion::default());
        self.looks.clear();
        let scene = self.play.scene.name.clone();
        self.takes_up(&scene, hands);
        self.carries(&held);
        // New hands hear of the cue that is on. After the end none begins any more.
        self.handled = handled.filter(|_| self.play.is_over());
    }

    /// Lets go of the ground that he walks on. The first one belongs to the scene that was set aside.
    fn leaves_ground(&mut self) {
        let roam = self.roam.take();
        if let Some(roam) = &roam {
            self.traces.stands(&roam.ground.name, roam.left());
        }
        if let Some(before) = self.before.as_mut().filter(|it| it.roam.is_none()) {
            before.roam = roam;
        }
    }

    /// Puts the player where the scene expects him: where he already stands when he comes from the same place.
    fn arrive(&mut self, from: Option<String>) {
        let place = self.play.scene.place.clone();
        let walks = self.play.scene.free && self.roam.is_some();
        if walks && from.as_deref() == Some(place.as_str()) && !(self.staging.moves && self.staging.player.is_some()) {
            return;
        }
        if !self.play.scene.free {
            return;
        }
        self.walk_in(&place, self.staging.player);
    }

    /// Opens the ground of a place with the player in it.
    fn walk_in(&mut self, place: &str, lies: Option<Lies>) {
        self.leaves_ground();
        let Files { root, own, store } = &self.files;
        match Roam::open(root, store, own, &self.atlas, &self.about, place, lies) {
            Ok(mut made) => {
                made.restores(self.traces.moved(place));
                (self.roam, self.stuck) = (Some(made), None);
            }
            Err(why) => (self.roam, self.stuck) = (None, Some(format!("nobody can walk in {place}: {why:#}"))),
        }
        (self.directed, self.seen) = (false, None);
    }

    /// The story goes on in another map from here, or back in the first one, with the player where he is in the world.
    pub fn moves_to(&mut self, place: &str) {
        let Some(roam) = self.roam.as_ref().filter(|it| it.ground.name != place) else { return };
        let here = Lies::new(roam.walker.feet, roam.walker.yaw);
        let lies = self.atlas.across(place, &roam.ground.name).map(|across| here.within(&across));
        let held = roam.held;
        self.walk_in(place, lies);
        if let Some(roam) = &mut self.roam {
            roam.held = held;
        }
        // Whatever these know is in the numbers of the other map.
        self.guide.starts_over();
        (self.led_to, self.cuts) = (None, None);
        self.looks.clear();
    }

    /// Whether the staging has the view at this second, and not the player.
    pub fn is_directed(&self, plan: &Plan) -> bool {
        !self.play.scene.free || self.roam.is_none() || self.play.held(plan).is_none() && plan.directs(self.play.second(plan))
    }

    /// The scene that begins after this one, when it is over.
    pub fn next(&self) -> Option<String> {
        if !self.play.is_over() {
            return None;
        }
        let done = &self.play.scene.name;
        let begins = |it: &Staging, scene: &Scene| match &it.begins {
            Some(Begins::After(other)) => other == done,
            Some(Begins::At(spot)) => self.stands_on(&scene.place, spot, None),
            Some(_) => false,
            // A scene that nobody staged yet follows the one that its text waits for.
            None => scene.after.last() == Some(done),
        };
        self.scenes.values().find(|(scene, staging)| scene.name != *done && begins(staging, scene) && self.play.story.may(scene)).map(|it| it.0.name.clone())
    }

    fn stands_on(&self, place: &str, spot: &str, within: Option<f32>) -> bool {
        self.roam.as_ref().zip(self.spot(place, spot, within)).is_some_and(|(roam, it)| it.holds(roam.walker.feet))
    }

    /// A spot of this place on the axes of the map that he walks in, and as large as a circle of `within` when somebody says so.
    fn spot(&self, place: &str, name: &str, within: Option<f32>) -> Option<Spot> {
        let here = &self.roam.as_ref()?.ground.name;
        let mut spot = self.atlas.spot(place, name)?;
        if here != place {
            spot.lies = spot.lies.within(&self.atlas.across(here, place)?);
        }
        if let Some(within) = within {
            (spot.radius, spot.half) = (within, Vec2::ZERO);
        }
        Some(spot)
    }

    /// While something stands in front of it, the game stands still.
    pub fn stands_still(&self) -> bool {
        self.front.is_some() || self.menu.is_open()
    }

    /// Whether the F10 debug screen is currently open.
    pub fn is_debug_open(&self) -> bool {
        self.front.is_some()
    }

    /// Whether printable keyboard input should go to the debug search box.
    pub fn types(&self) -> bool {
        self.front.is_some()
    }

    /// Whether the debug free camera is active.
    pub fn is_flying(&self) -> bool {
        self.flies.is_some()
    }

    /// The debug free camera, when active.
    pub fn fly_camera(&self) -> Option<Camera> {
        let fly = self.flies?;
        let turn = Quat::from_rotation_z(fly.yaw) * Quat::from_rotation_x(fly.pitch);
        Some(Camera { eye: fly.at, turn, width: 85.0_f32.to_radians(), lens: None })
    }

    /// Updates movement inputs for the free camera.
    pub fn fly_input(&mut self, held: Held, up: bool, down: bool) {
        if let Some(fly) = &mut self.flies {
            (fly.held, fly.up, fly.down) = (held, up, down);
        }
    }

    /// Adds yaw and pitch look deltas to the free camera.
    pub fn fly_look(&mut self, look: Vec2) {
        if let Some(fly) = &mut self.flies {
            fly.look += look;
        }
    }

    /// Advances the free camera using wall-clock seconds, even while scene time is frozen.
    pub fn step_fly(&mut self, seconds: f32) {
        let Some(fly) = &mut self.flies else { return };
        let way = fly.held.goes();
        let look = std::mem::take(&mut fly.look);
        fly.yaw = crate::walker::around(fly.yaw + look.x);
        fly.pitch = (fly.pitch + look.y).clamp(-1.5, 1.5);
        let ahead = heaven_scene::atlas::ahead(fly.yaw) * fly.pitch.cos() + Vec3::Z * fly.pitch.sin();
        let right = heaven_scene::atlas::ahead(fly.yaw - std::f32::consts::FRAC_PI_2);
        let rise = f32::from(fly.up) - f32::from(fly.down);
        let speed = FLY_SPEED * if fly.held.hurries { 4.0 } else { 1.0 };
        fly.at += (ahead * way.y + right * way.x + Vec3::Z * rise) * speed * seconds;
    }

    /// Identifies the active overlay page so held keys and sticks reset cleanly across transitions.
    pub fn page(&self) -> u64 {
        let mut sum = DefaultHasher::new();
        (self.menu.page(), self.front.as_ref().map(|it| it.page), self.flies.is_some()).hash(&mut sum);
        sum.finish()
    }

    /// Displays a status or error message on the F10 debug screen, opening it if closed.
    pub fn debug_notice(&mut self, message: impl Into<String>) {
        if self.front.is_none() {
            let mut front = Front::new(front::Page::Scenes, &self.play.scene.name);
            front.planned = desk::planned_scenes(&self.files.root, &self.scenes);
            self.front = Some(front);
        }
        if let Some(front) = &mut self.front {
            front.status = message.into();
        }
    }

    /// What stands on the F10 debug screen, for automated inspection via `--tells`.
    pub fn debug_reads(&self, plan: &Plan) -> Option<(String, Vec<(String, String)>, usize, String)> {
        let front = self.front.as_ref()?;
        let rows = self.debug_rows(front, plan);
        let chosen = front.chosen.min(rows.len().saturating_sub(1));
        let note = if front.status.is_empty() { front.search.clone() } else { front.status.clone() };
        Some((format!("Debug - {}", front.page.title()), rows.into_iter().map(|it| (it.text, it.note)).collect(), chosen, note))
    }

    /// One-line telemetry summary for the F10 debug header.
    pub fn summary(&self, plan: &Plan) -> String {
        let second = self.play.second(plan);
        let beat = self.play.story.now.as_ref().map_or("end", |it| it.at.as_str());
        let place = self.current_place();
        let (at, yaw_deg) = if let Some(fly) = &self.flies {
            (fly.at, (-fly.yaw.to_degrees()).rem_euclid(360.0))
        } else if let Some(roam) = &self.roam {
            (roam.walker.feet, (-roam.walker.yaw.to_degrees()).rem_euclid(360.0))
        } else {
            let ahead = self.last_camera.turn * Vec3::Y;
            (self.last_camera.eye, (-crate::walker::course(ahead).to_degrees()).rem_euclid(360.0))
        };
        let mode = if self.flies.is_some() {
            "Fly"
        } else if self.is_directed(plan) {
            "Directed"
        } else if self.ride.as_ref().is_some_and(|it| it.stands().is_some()) {
            "Ride"
        } else {
            "Free"
        };
        let frozen = if self.frozen { "  FROZEN" } else { "" };
        format!(
            "{}  {}:{:02} ({beat})  |  {place}  [{:.1}, {:.1}, {:.1}]  {:.0} deg  |  {mode}  {}x{frozen}",
            self.play.scene.name,
            second as u32 / 60,
            second as u32 % 60,
            at.x,
            at.y,
            at.z,
            yaw_deg,
            self.speed
        )
    }

    /// Telemetry HUD line shown in the corner when `times` is enabled.
    pub fn hud_note(&self, plan: &Plan, frame_ms: f64, longest: (f64, f64), vram_mb: u64) -> String {
        let fps = if frame_ms > 0.05 { 1000.0 / frame_ms } else { 0.0 };
        format!("{frame_ms:.1} ms ({fps:.0} fps), max {:.1} ms at {:.1}s  |  {}  |  {vram_mb} MB", longest.0 * 1000.0, longest.1, self.summary(plan))
    }

    /// Whoever plays went away, so the game waits for him on its first page. A page that is there already stays.
    pub fn rests(&mut self) {
        if !self.stands_still() {
            self.menu.show(Leaf::Pause);
        }
    }

    /// Lets the player walk until this second of the clock, and then the story. Call it before the picture of that second. `around` says
    /// where everybody was in the last one.
    pub fn until(&mut self, plan: &Plan, now: f64, around: &Around) {
        self.around_people.clone_from(&around.people);
        self.place(plan);
        let seconds = (now - self.walked).clamp(0.0, 0.25) as f32;
        self.walked = now;
        self.traces.pass(seconds);
        // What a cue asks counts in a directed part as well, such as to get off.
        self.drives(plan, None);
        let held = self.works(plan, now, seconds);
        if !self.is_directed(plan) {
            let happened = self.drives(plan, Some(seconds));
            self.guides(plan, around, seconds);
            if self.ride.as_ref().is_none_or(|it| it.stands().is_none()) && !held {
                self.walk(plan, seconds, around);
            }
            self.treads(seconds);
            self.wait(now, around, &happened);
            self.waits_for_hands(now);
            self.leave(around);
        } else {
            if let Some(ride) = &mut self.ride {
                ride.clear_feedback();
            }
            if let Some(roam) = &mut self.roam {
                roam.walker.straighten();
            }
            // Wherever the staging has him meanwhile, no track leads there.
            self.traces.lifts();
            self.play.there = f64::NEG_INFINITY;
            self.companion.rests();
            self.guide.passes(seconds);
            self.cuts = None;
        }
        self.stands_in = false;
        self.play.asked();
        if !self.is_directed(plan) {
            self.heeds(plan, around, now, seconds);
        }
        self.play.until(plan, now, &mut self.happened);
        self.look(around, plan);
    }

    /// Leaves in the ground what his feet did in the last step, and what he drives.
    fn treads(&mut self, seconds: f32) {
        let Some(roam) = &mut self.roam else { return };
        self.traces.goes_to(&self.files.root.join("BuildData"), &roam.ground.name);
        let feet = std::mem::take(&mut roam.feet);
        if !self.traces.tracks.as_ref().is_some_and(|it| it.is_soft()) {
            return;
        }
        if !self.traces.drawn_feet {
            self.traces.steps(&roam.ground.solids, &feet);
        }
        if let Some(ride) = &mut self.ride {
            if ride.was_put() {
                self.traces.lifts();
            }
            self.traces.glides(&roam.ground.solids, &ride.glides(), seconds);
        }
    }

    /// Every door and thing of a place that he left elsewhere than its map has it, for whoever draws that place.
    pub fn moved(&self, place: &str) -> Vec<(String, Affine3A)> {
        match self.roam.as_ref().filter(|it| it.ground.name == place) {
            Some(roam) => roam.moved(),
            None => self.traces.moved(place).iter().map(|it| (it.name.clone(), it.place())).collect(),
        }
    }

    /// What there is to keep of what he left in the world.
    fn world(&self) -> World {
        let mut world = self.traces.world();
        if let Some(roam) = &self.roam {
            world.stands(&roam.ground.name, roam.left());
        }
        world
    }

    /// Tells his hands which cue is on, and lets them go on. True while he looks at something and does not walk.
    fn works(&mut self, plan: &Plan, now: f64, seconds: f32) -> bool {
        let directed = self.is_directed(plan);
        let (Some(hands), Some(roam)) = (&mut self.handles, &mut self.roam) else { return false };
        if self.play.begins.is_none() {
            // The staging does it for him in a directed part.
            let own =
                |it: &&heaven_scene::plan::Beat| it.runs_on && !plan.directs((f64::from(it.from) + 1e-6) / plan.fps()) && self.staging.frees_hands(&it.id);
            let asks = plan.beats().iter().filter(own).filter(|it| hands.asks(&it.id)).map(|it| it.id.clone());
            self.play.begins = Some(if self.play.scene.free { asks.collect() } else { Default::default() });
        }
        let waits = self.play.held(plan);
        let cue = waits.as_ref().map(|it| it.0.clone()).or_else(|| plan.beat_at(self.play.second(plan)).map(|it| plan.beats()[it].id.clone()));
        let runs = waits.is_none() && cue.as_ref().is_some_and(|it| self.play.begins.as_ref().is_some_and(|asks| asks.contains(it)));
        if let Some(cue) = cue.filter(|it| self.handled.as_ref().is_none_or(|known| known.0 != *it)) {
            if let Some((before, ..)) = &self.handled {
                hands.ends(before);
            }
            let lasts = self.staging.frees_hands(&cue) && hands.begins(&cue);
            self.handled = Some((cue, lasts, now, f64::NEG_INFINITY));
        }
        let (atlas, place, here) = (&self.atlas, &self.play.scene.place, &roam.ground.name);
        let spots = |name: &str| {
            let spot = atlas.spot(place, name)?.lies;
            if place == here { Some(spot) } else { Some(spot.within(&atlas.across(here, place)?)) }
        };
        let holds = !directed && hands.holds_him();
        let look = if holds { std::mem::take(&mut roam.look) } else { Vec2::ZERO };
        // The staging does it for him in a directed part.
        let eye = roam.walker.camera();
        // The staging goes on with it once he began, so nobody has to press for the rest of it. Whoever plays has all the time to begin, and
        // the guide helps him. A film does not wait for ever.
        let eases = runs && !directed && !holds && hands.prompt(&eye, &spots).is_some();
        let pressed = Pressed { uses: (roam.held.uses || eases && self.eased) && !directed, turn: vec2(-look.x, look.y) };
        (self.eased, self.runs) = (eases, runs);
        for told in hands.tick(pressed, &eye, seconds, &spots) {
            match told {
                Tells::Sounds { name, at } => self.rustles.push(Sounds { name, loud: 1.0, at }),
                Tells::Learns(tag) => self.play.story.facts.learn(&tag),
                Tells::Moves { name, to } => {
                    if !roam.moves(&name, to) {
                        eprintln!("{name} is nothing in {} that he can put elsewhere", roam.ground.name);
                    }
                }
            }
        }
        if waits.is_some_and(|(cue, since)| hands.began(&cue) || self.stands_in && since > PATIENT) {
            self.play.goes(plan, &mut self.happened);
        }
        holds
    }

    /// A cue about something that he does lasts until he did it, however long somebody takes who plays: the guide helps whoever is lost.
    /// A film does not wait for ever for something that its actor does not get done.
    fn waits_for_hands(&mut self, now: f64) {
        let (Some(hands), Some((cue, true, since, busy))) = (&self.handles, &mut self.handled) else { return };
        if self.play.story.now.as_ref().is_none_or(|it| it.at != *cue) {
            return;
        }
        if !hands.is_done(cue) && (!self.stands_in || now - *since < PATIENT || hands.holds_him()) {
            *busy = now;
            self.play.there = f64::INFINITY;
        } else {
            if !hands.is_done(cue) {
                let why = format!("nobody got done what his hands have to do at {cue}");
                if self.notes.last() != Some(&why) {
                    self.notes.push(why);
                }
            }
            // What comes next begins when he is done, and not when the cue would have been over without him.
            self.play.there = self.play.there.max(*busy);
        }
    }

    /// Tells the vehicle which cue is on, and lets it go on for so many seconds. Gives what happened to it.
    fn drives(&mut self, plan: &Plan, seconds: Option<f32>) -> Vec<String> {
        let (Some(ride), Some(roam)) = (&mut self.ride, &mut self.roam) else { return Vec::new() };
        let second = self.play.second(plan);
        let cue = plan.beat_at(second).map(|it| plan.beats()[it].id.clone());
        let (atlas, place, here) = (&self.atlas, &self.play.scene.place, &roam.ground.name);
        let spots = |name: &str| {
            let spot = atlas.spot(place, name)?.lies;
            if place == here { Some(spot) } else { Some(spot.within(&atlas.across(here, place)?)) }
        };
        if cue.is_some() && cue != self.rides {
            let name = cue.clone().unwrap_or_default();
            if let Some(moment) = self.play.story.now.as_ref().filter(|_| self.rides.is_none()) {
                // Somebody who comes in halfway has a vehicle that heard none of what was asked before.
                for before in moment.past.iter().chain(moment.passed.iter().take_while(|it| **it != name)) {
                    let Some((asks, _)) = self.staging.vehicles.get(before) else { continue };
                    let ends = self.staging.waits.get(before).and_then(|it| if let Reach::At { spot, .. } = &it.0 { spots(spot) } else { None });
                    if let Err(why) = ride.passes(before, asks, ends, &spots) {
                        eprintln!("`vehicle` of {before}: {why:#}");
                    }
                }
                let parked = std::mem::take(&mut self.parked);
                if let Some(why) = (!parked.is_null()).then(|| ride.load(&parked).err()).flatten() {
                    eprintln!("the vehicle of a kept game begins again at its cue: {why:#}");
                }
            }
            let asks = self.staging.vehicles.get(&name).map(|it| &it.0);
            if let Err(why) = ride.begins(&name, asks, &spots) {
                eprintln!("`vehicle` of {name}: {why:#}");
            }
            self.rides = cue;
            // A cue can put it somewhere, and nobody sees that a track begins anew where it lies.
            self.traces.lifts();
        }
        let Some(seconds) = seconds else { return Vec::new() };
        let was = ride.stands();
        let happened = ride.tick(&roam.held, roam.walker.feet, roam.walker.aim(), seconds, &spots);
        match (ride.stands(), was) {
            (Some(lies), _) => {
                // His body goes along, and his eyes keep turning against the way it faces.
                let look = std::mem::take(&mut roam.look);
                let turned = crate::walker::around(lies.yaw - was.map_or(lies.yaw, |it| it.yaw));
                roam.walker.carried(lies.at, look, turned, seconds);
            }
            (None, Some(lies)) => roam.put(lies),
            (None, None) => {}
        }
        happened
    }

    /// Follows the scene into the map where it goes on.
    pub fn place(&mut self, plan: &Plan) {
        if self.play.scene.free {
            let place = plan.place_at(self.play.second(plan)).to_owned();
            self.moves_to(&place);
        }
    }

    /// Whose hands are shown in this picture. The next cue can be waiting while the previous one still plays.
    pub fn staged_hands(&self, plan: &Plan) -> Option<bool> {
        let beat = plan.beat_at(self.play.second(plan))?;
        self.staging.hands.get(&plan.beats()[beat].id).copied()
    }

    fn walk(&mut self, plan: &Plan, seconds: f32, around: &Around) {
        let staged = self.staged_hands(plan).is_some();
        let Some(roam) = &mut self.roam else { return };
        let others: Vec<Vec3> = around.people.iter().map(|it| it.1).collect();
        roam.staged(&around.things);
        if self.directed {
            // The staging lets go of him where it had him.
            if let Some(camera) = self.seen.take() {
                roam.takes_over(&camera);
            }
        }
        self.directed = false;
        if seconds > 0.0 {
            // A ride can already have his body while he is still on foot.
            roam.walker.leans_over = self.traces.drawn_feet
                && !staged
                && !self
                    .ride
                    .as_ref()
                    .is_some_and(|ride| ride.view().is_some() || !ride.bends_on_foot() && ride.mounts().iter().any(|(who, _)| who == &roam.walker.gait.name));
            roam.tick(&others, seconds);
        }
    }

    /// Where the cue that is on waits for him, at the height of a chest or a head, how near he has to come, and what he faces on that spot.
    pub fn waits_at(&self, around: &Around) -> Option<(Vec3, f32, Option<Vec3>)> {
        let at = &self.play.story.now.as_ref()?.at;
        match &self.staging.waits.get(at)?.0 {
            Reach::At { spot, within } => {
                let spot = self.spot(&self.play.scene.place, spot, *within)?;
                let faces = spot.turned.then(|| spot.lies.at + spot.lies.ahead() * crate::staging::REACHES + Vec3::Z * 1.3);
                Some((spot.lies.at + Vec3::Z * 1.3, spot.reach() * 0.6, faces))
            }
            Reach::Near { who, within } => {
                let at = around.people.iter().find(|it| it.0 == *who)?.1 + Vec3::Z * 1.55;
                Some((at, self.companion.reach(who, within * 0.8), None))
            }
        }
    }

    /// The answers that he can give now, as he sees them: the name, the words, its number in the list or none when it stands on a thing, and
    /// where that thing is and how near he has to be.
    pub fn offers(&self) -> Vec<(String, String, Option<usize>, Option<(Vec3, f32)>)> {
        let listed: Vec<&str> = self.listed().into_iter().map(|it| it.id.as_str()).collect();
        let open = self.play.story.open(&self.play.scene).into_iter();
        open.map(|it| {
            let number = listed.iter().position(|id| *id == it.id).map(|it| it + 1);
            let thing = self.looks.iter().find(|look| look.0 == it.id).map(|it| (it.1, it.2));
            (it.id.clone(), it.text.clone(), number, thing)
        })
        .collect()
    }

    /// What somebody says now, as it stands under the picture.
    pub fn says(&self, plan: &Plan) -> Option<(String, String)> {
        match self.play.story.step(&self.play.scene) {
            Some(Step::Line { speaker, text, .. }) if self.play.held(plan).is_none() && speaks(plan, self.play.second(plan)) => {
                Some((speaker.clone(), text.clone()))
            }
            _ => None,
        }
    }

    /// Leads him as somebody would play: to the thing that the answer with this name stands on, or to where a cue waits for him, and with his
    /// eyes on whoever speaks. True when he is there, or has nowhere to go. What stands in his way for too long he goes past.
    pub fn leads(&mut self, plan: &Plan, wants: Option<&str>, around: &Around, seconds: f32) -> bool {
        self.stands_in = true;
        if self.is_directed(plan) || self.stands_still() {
            return true;
        }
        let feet = self.roam.as_ref().map_or(Vec3::ZERO, |it| it.walker.feet);
        let mut rides = None;
        if let Some(ride) = &mut self.ride {
            if ride.prompt(feet).is_some() {
                ride.uses();
            }
            rides = ride.stands();
        }
        let head = |name: &str| around.people.iter().find(|it| it.0 == name).map(|it| it.1 + Vec3::Z * 1.55);
        let look = wants.and_then(|id| self.looks.iter().find(|it| it.0 == id)).map(|it| (it.1, it.2 * 0.75));
        let waits = self.waits_at(around);
        // On the spot itself he looks at what it faces, and not at the floor below him.
        let faces = waits.and_then(|it| it.2);
        let waits = waits.map(|it| (it.0, it.1));
        let speaks = match self.play.story.step(&self.play.scene) {
            Some(Step::Line { speaker, .. }) => head(speaker),
            _ => None,
        };
        // What his hands have to do goes before that: he presses the button now and then, and lets go of it again.
        let works = self.hands_offer().is_some() || self.handles.as_ref().is_some_and(|it| it.holds_him());
        let hands = self.hands_want().map(|(stand, aims)| (aims, stand));
        let goal = look.or(hands.map(|(_, stand)| (stand + Vec3::Z * 1.3, 0.3))).or(waits).or_else(|| self.company(plan, around));
        let faces = hands.map(|it| it.0).or(faces);
        // What the prompt already offers him needs no other step.
        let offered = matches!(self.aims, Some(Aims::Thing(index)) if wants.is_some() && self.looks.get(index).map(|it| it.0.as_str()) == wants);
        let shut = if let Some(Aims::Door(door)) = self.aims { Some(door) } else { None };
        let Some(roam) = &mut self.roam else { return true };
        roam.held.uses = works && self.walked % 2.4 > 0.6;
        if offered || works {
            roam.held.ahead = false;
            self.led = 0.0;
            return true;
        }
        let faces = faces.filter(|_| look.is_none());
        let Some(eyes) = faces.or(goal.map(|it| it.0)).or(speaks) else {
            roam.held.ahead = false;
            return true;
        };
        if let Some(lies) = rides {
            // On something that he drives he goes on, and steers for where he has to be.
            let own = goal.and_then(|it| self.ride.as_ref()?.steers(it.0));
            let off = goal.map_or(0.0, |it| crate::walker::around(crate::walker::course(it.0 - lies.at) - lies.yaw));
            // Someone who has to turn far eases off first.
            let eases = ((off.abs() - 0.25) / 0.5).clamp(0.0, 1.0);
            roam.held.ahead = false;
            roam.held.way = own.unwrap_or(vec2((-1.5 * off).clamp(-1.0, 1.0), 1.0 - 0.7 * eases));
            return look.is_none();
        }
        roam.held.way = Vec2::ZERO;
        self.led_to = goal;
        let far = goal.map_or(0.0, |(at, within)| (at - roam.walker.feet).xy().length() - within);
        // Straight above or below it is still another floor.
        let far = goal.map_or(far, |(at, _)| if (at.z - 1.3 - roam.walker.feet.z).abs() > 1.9 { far.max(1.0) } else { far });
        let next = self.guide.next().map(|it| it + Vec3::Z * crate::walker::EYES);
        // Until he is there he walks to the spot itself, because what it faces lies past it.
        let way = if far > 0.0 { next.or(goal.map(|it| it.0)).unwrap_or(eyes) } else { eyes } - roam.walker.eye();
        // He looks ahead of him while he walks, and at the thing when he is there.
        let (yaw, pitch) = (crate::walker::course(way), if far > 0.0 { -0.1 } else { way.z.atan2(way.xy().length()) });
        let most = 2.6 * seconds;
        roam.look += vec2(crate::walker::around(yaw - roam.walker.yaw).clamp(-most, most), (pitch - roam.walker.pitch).clamp(-most, most));
        let faces = crate::walker::around(yaw - roam.walker.yaw).abs() < 0.5;
        // He thinks for a moment about how to go, and does not walk into the wall meanwhile.
        let thinks = far > 1.0 && self.guide.has_way().is_none() && self.guide.stalls() < THINKS;
        roam.held.ahead = far > 0.0 && faces && !thinks;
        // As long as he comes nearer along his way he is not stuck, however far it is.
        self.led = if goal.is_some() && far > 0.0 { self.guide.stalls() } else { 0.0 };
        if let Some(door) = roam.jams {
            // He makes room for the door that he opened himself.
            let back = (roam.walker.feet - door).xy().normalize_or_zero();
            (roam.held.ahead, roam.held.way) = (false, Vec2::from_angle(-roam.walker.yaw).rotate(back));
        }
        // A door that is in his way he opens, as anybody would.
        if let Some(door) = shut.filter(|it| !roam.door(*it).1).filter(|_| self.led > 1.0 && self.led % 2.0 < seconds) {
            roam.uses(door);
        }
        if self.led > LEADS {
            goal.into_iter().for_each(|it| self.cuts_to(it));
            self.led = 0.0;
        }
        goal.is_none() || far <= 0.0 && (look.is_none() || self.aims.is_some())
    }

    /// Helps him on his way: with what she thinks, with her view, and with a cut when there is no way.
    fn guides(&mut self, plan: &Plan, around: &Around, seconds: f32) {
        let drives = self.ride.as_ref().is_some_and(|it| it.stands().is_some());
        let hands = self.hands_want().map(|(stand, _)| (stand + Vec3::Z * 1.3, 0.3));
        // What he has to begin comes first, and only then where the story waits for him.
        let held = self.play.held(plan).map(|it| it.0);
        let goal = self.led_to.take().or(hands).or(self.waits_at(around).filter(|_| held.is_none()).map(|it| (it.0, it.1)));
        let name = held.or_else(|| self.play.story.now.as_ref().map(|it| it.at.clone())).unwrap_or_default();
        let busy = self.says(plan).is_some() || !self.listed().is_empty() || self.handles.as_ref().is_some_and(|it| it.holds_him());
        let Some(roam) = &mut self.roam else { return };
        if let Some((since, to)) = &mut self.cuts {
            *since += seconds;
            // It is black now, so nobody sees how he gets there.
            if let Some(to) = to.take_if(|_| *since >= CUTS / 2.0) {
                roam.put(to);
            }
            if *since >= CUTS {
                self.cuts = None;
            }
            return;
        }
        let goes = roam.held.goes() != Vec2::ZERO;
        let acts = roam.look.length() > 1e-4 || goes;
        self.moved[usize::from(drives)] += if goes { seconds } else { 0.0 };
        self.waited = if goes { 0.0 } else { self.waited + seconds };
        let people: Vec<Vec3> = around.people.iter().map(|it| it.1).collect();
        let helps = self.guide.tick(roam, &people, &name, self.staging.aims.get(&name), goal, drives, busy, acts, seconds);
        if !self.menu.settings.alone {
            roam.walker.yaw = crate::walker::around(roam.walker.yaw + helps.turns.x);
            roam.walker.pitch += helps.turns.y;
            self.calls.extend(helps.sound);
            let cue = self.play.on(plan).filter(|it| !drives && self.staging.hands.contains_key(*it));
            roam.walker.pitch += self.glance.tick(cue, roam.walker.eye(), roam.walker.pitch, around.works, acts, seconds);
        }
        if let Some(goal) = goal.filter(|_| helps.cuts) {
            self.cuts_to(goal);
        }
    }

    /// Puts him near where he has to be, behind half a second of black.
    fn cuts_to(&mut self, (at, within): (Vec3, f32)) {
        let Some(roam) = self.roam.as_mut().filter(|_| self.cuts.is_none()) else { return };
        let feet = roam.walker.feet;
        let back = (feet - at).with_z(0.0).normalize_or(Vec3::NEG_Y) * (within * 0.9).min(0.7);
        // It may be on another floor of the same house.
        let below = at.z - 1.3;
        let floor = if (below - feet.z).abs() > 1.6 { below } else { feet.z };
        roam.ground.solids.fetch((at + back).with_z(floor), 6.0);
        // Beside a table and not on it.
        let there = crate::roam::beside(roam, (at + back).with_z(floor), 0.25).unwrap_or((at + back).with_z(floor));
        let cue = self.play.story.now.as_ref().map(|it| it.at.clone()).unwrap_or_default();
        let why = match (self.guide.has_way(), roam.against(at - feet)) {
            (Some(false), _) => "no way leads there".into(),
            (_, Some(it)) => format!("{} is in front of him", it.rsplit('/').next().unwrap_or(it)),
            _ => "he came no nearer".into(),
        };
        let note = format!(
            "stuck in {} at {cue}, {:.1} s: he stood at {feet:.1} in {}, {why}, and is put at {at:.1}",
            self.play.scene.name, self.walked, roam.ground.name
        );
        eprintln!("{note}");
        self.notes.push(note);
        self.guide.starts_over();
        self.cuts = Some((0.0, Some(Lies::new(there, crate::walker::course(at - there)))));
    }

    /// Notes whether he is where the cue that is on waits for him.
    fn wait(&mut self, now: f64, around: &Around, happened: &[String]) {
        self.play.there = f64::NEG_INFINITY;
        let Some(moment) = &self.play.story.now else { return };
        let event = self.staging.vehicles.get(&moment.at).and_then(|it| it.1.as_ref());
        // Once it happened it stays true, however long the rest of the cue takes. The same for a spot that he drove past: nobody turns round
        // to stand on it, and on foot he would be waiting there.
        let stays = event.is_some() || self.ride.as_ref().is_some_and(|it| it.stands().is_some());
        let done = event.is_some_and(|it| happened.contains(&it.event)) || stays && self.came.as_ref().is_some_and(|it| it.0 == moment.at);
        let Some((reach, most)) = self.staging.waits.get(&moment.at).filter(|_| !event.is_some_and(|it| it.only)) else {
            if event.is_none() {
                return;
            }
            if done && self.came.as_ref().is_none_or(|it| it.0 != moment.at) {
                self.came = Some((moment.at.clone(), now));
            }
            self.play.there = self.came.as_ref().filter(|_| done).map_or(f64::INFINITY, |it| it.1);
            return;
        };
        let there =
            done || match (reach, &self.roam) {
                (_, None) => true,
                (Reach::At { spot, within }, Some(_)) => self.stands_on(&self.play.scene.place, spot, *within),
                (Reach::Near { who, within }, Some(roam)) => around
                    .people
                    .iter()
                    .find(|it| it.0 == *who)
                    .is_none_or(|it| (it.1 - roam.walker.feet).xy().length() <= *within && (it.1.z - roam.walker.feet.z).abs() < STOREY),
            } || *most > 0.0 && now - moment.since > f64::from(*most);
        if !there {
            self.came = None;
            self.play.there = f64::INFINITY;
            return;
        }
        let since = self.came.as_ref().filter(|it| it.0 == moment.at).map_or(now, |it| it.1);
        self.came = Some((moment.at.clone(), since));
        self.play.there = since;
    }

    /// Walking away ends a scene that allows it.
    fn leave(&mut self, around: &Around) {
        let (Some(moment), Some(roam)) = (&self.play.story.now, &self.roam) else { return };
        let feet = roam.walker.feet;
        let left = self.staging.leave.iter().any(|it| {
            let from = around.people.iter().find(|one| one.0 == it.from).map(|it| it.1);
            let from = from.or_else(|| Some(self.atlas.spot(&self.play.scene.place, &it.from)?.lies.at));
            (it.during.is_empty() || it.during.contains(&moment.at)) && from.is_some_and(|at| at.distance(feet) > it.beyond)
        });
        if left {
            self.play.leave(&mut self.happened);
        }
    }

    /// What he can use from where he stands.
    fn look(&mut self, around: &Around, plan: &Plan) {
        self.looks.clear();
        self.aims = None;
        if self.is_directed(plan) || self.stands_still() {
            return;
        }
        for answer in self.play.story.open(&self.play.scene) {
            let Some(look) = answer.look.as_ref().and_then(|it| self.staging.looks.get(it)) else { continue };
            let at = match &look.at {
                Where::Point(at) => Some(*at),
                // A shape has several parts, and the first one stands for all of it.
                Where::Thing(name, high) => {
                    let mine = |it: &&(String, Affine3A)| it.0 == *name || it.0.strip_suffix("_0") == Some(name);
                    around.things.iter().find(mine).map(|it| Vec3::from(it.1.translation) + Vec3::Z * *high)
                }
            };
            if let Some(at) = at {
                self.looks.push((answer.id.clone(), at, look.within));
            }
        }
        let things: Vec<(Vec3, f32)> = self.looks.iter().map(|it| (it.1, it.2)).collect();
        self.aims = self.roam.as_ref().and_then(|it| it.aims(&things));
        let feet = self.roam.as_ref().map_or(Vec3::ZERO, |it| it.walker.feet);
        if self.ride.as_ref().is_some_and(|it| it.prompt(feet).is_some()) {
            self.aims = Some(Aims::Ride);
        }
        if !self.is_directed(plan) && self.hands_offer().is_some() {
            self.aims = Some(Aims::Hands);
        }
    }

    /// The scene that begins, for his hands. With new ones he has nothing in his pockets and did nothing yet, as another game begins, and
    /// without them he keeps what he has.
    pub fn takes_up(&mut self, scene: &str, hands: Option<Box<dyn Handles>>) {
        self.handled = None;
        self.handles = hands.or(self.handles.take());
        if let Some(why) = self.handles.as_mut().and_then(|it| it.enters(scene).err()) {
            eprintln!("nothing to take in hand in {scene}: {why:#}");
        }
    }

    /// Where he has to stand for the next thing that his hands can do, and what it is.
    fn hands_want(&self) -> Option<(Vec3, Vec3)> {
        let (hands, roam) = (self.handles.as_ref()?, self.roam.as_ref()?);
        let (atlas, place, here) = (&self.atlas, &self.play.scene.place, &roam.ground.name);
        let spots = |name: &str| {
            let spot = atlas.spot(place, name)?.lies;
            if place == here { Some(spot) } else { Some(spot.within(&atlas.across(here, place)?)) }
        };
        hands.wants(&spots)
    }

    /// What his hands can do now, and how full the button is.
    fn hands_offer(&self) -> Option<(String, f32)> {
        let (hands, roam) = (self.handles.as_ref()?, self.roam.as_ref()?);
        let (atlas, place, here) = (&self.atlas, &self.play.scene.place, &roam.ground.name);
        let spots = |name: &str| {
            let spot = atlas.spot(place, name)?.lies;
            if place == here { Some(spot) } else { Some(spot.within(&atlas.across(here, place)?)) }
        };
        hands.prompt(&roam.walker.camera(), &spots)
    }

    /// The answers in the list on the screen, without those that stand on a thing. Somebody who cannot walk sees all of them.
    fn listed(&self) -> Vec<&scene::Answer> {
        let walks = self.roam.is_some() && self.play.scene.free;
        self.play.story.open(&self.play.scene).into_iter().filter(|it| it.look.is_none() || !walks).collect()
    }

    /// Takes over text that changed on disk. Call it for every picture, with a second that also passes while the game stands still.
    pub fn refresh(&mut self, second: f64) {
        if second < self.looked + LOOK {
            return;
        }
        self.looked = second;
        let name = self.play.scene.name.clone();
        if self.text.is_still(&scene::file(&self.files.root, &name)) {
            return;
        }
        self.text = Seen::of(&scene::file(&self.files.root, &name));
        match Self::read(&self.files.root, &self.atlas, &name) {
            Ok(Opened(scene, staging)) => {
                self.wrong.clear();
                match self.play.reword(scene) {
                    true => {
                        self.staging = staging;
                        println!("{name} has new text");
                    }
                    false => self.wrong = format!("the line that is on now is gone from {name}, so the old text goes on"),
                }
            }
            Err(why) => self.wrong = format!("{why:#}. The old text goes on"),
        }
    }

    pub fn key(&mut self, plan: &Plan, key: Key) -> Option<Wish> {
        if self.front.is_some() {
            return self.key_in_front(plan, key);
        }
        if self.menu.is_open() {
            if key == Key::Debug && !self.menu.tries() && !self.menu.busy && !self.menu.waits() {
                self.menu.key(Key::Shut);
                self.show_debug(plan, front::Page::Scenes);
                return None;
            }
            let turned = self.menu.key(key);
            return self.turned(turned);
        }
        if self.flies.is_some() {
            if matches!(key, Key::Debug | Key::Escape) {
                self.flies = None;
                self.debug_cut = true;
            }
            return None;
        }
        if self.frozen {
            match key {
                Key::Escape => self.rests(),
                Key::Debug => self.show_debug(plan, front::Page::Scenes),
                _ => {}
            }
            return None;
        }
        match key {
            Key::Escape => self.rests(),
            Key::Debug => self.show_debug(plan, front::Page::Scenes),
            Key::Number(number) => self.answer(plan, number),
            Key::Up => self.menu.list.step(-1),
            Key::Down => self.menu.list.step(1),
            Key::Use if self.aims.is_some() => self.uses(plan),
            Key::Use if self.menu.list.picks().is_some() => {
                if let Some(number) = self.menu.list.picks().filter(|it| *it > 0) {
                    self.answer(plan, number);
                }
            }
            Key::Jump => self.roam.iter_mut().for_each(|it| it.walker.jump()),
            Key::Crouch => self.roam.iter_mut().for_each(|it| it.walker.wants_low = !it.walker.wants_low),
            _ => {}
        }
        None
    }

    /// Uses what is in front of him: a door, or something to look at.
    fn uses(&mut self, plan: &Plan) {
        match self.aims {
            Some(Aims::Door(door)) => self.roam.iter_mut().for_each(|it| it.uses(door)),
            Some(Aims::Thing(index)) => {
                if let Some((id, ..)) = self.looks.get(index).cloned() {
                    self.play.answer(plan, &id, &mut self.happened);
                }
            }
            Some(Aims::Ride) => self.ride.iter_mut().for_each(|it| it.uses()),
            // They see for themselves how long the button is down.
            Some(Aims::Hands) | None => {}
        }
        self.aims = None;
    }

    fn turned(&mut self, turned: menu::Turned) -> Option<Wish> {
        match turned {
            menu::Turned::Wish(wish) => Some(wish),
            menu::Turned::Stays | menu::Turned::Shut => None,
        }
    }

    /// The answer with this number on the screen.
    pub fn answer(&mut self, plan: &Plan, number: usize) {
        let id = self.listed().get(number.wrapping_sub(1)).map(|answer| answer.id.clone());
        if let Some(id) = id {
            self.play.answer(plan, &id, &mut self.happened);
        }
    }

    pub fn point(&mut self, at: Vec2) {
        if let Some(front) = &mut self.front {
            front.point(at);
            return;
        }
        self.menu.point(at);
    }

    pub fn click(&mut self, plan: &Plan, at: Vec2) -> Option<Wish> {
        if let Some(front) = &mut self.front {
            return front.click(at).then(|| self.key_in_front(plan, Key::Enter)).flatten();
        }
        if self.menu.is_open() {
            let turned = self.menu.click(at);
            return self.turned(turned);
        }
        if self.flies.is_some() || self.frozen {
            return None;
        }
        match self.screen.answer_at(at) {
            Some(number) => self.answer(plan, number),
            None if self.aims.is_some() => self.uses(plan),
            None => {}
        }
        None
    }

    fn show_debug(&mut self, plan: &Plan, page: front::Page) {
        if self.tags.is_none() {
            self.tags = Some(desk::tags(&self.files.root));
        }
        let mut front = Front::new(page, &self.play.scene.name);
        front.planned = desk::planned_scenes(&self.files.root, &self.scenes);
        front.chosen = self.debug_rows(&front, plan).iter().rposition(|row| row.here).unwrap_or(0);
        self.front = Some(front);
    }

    fn key_in_front(&mut self, plan: &Plan, key: Key) -> Option<Wish> {
        let mut front = self.front.take()?;
        let rows = self.debug_rows(&front, plan);
        match front.press(key, rows.len()) {
            front::Turned::Shut => return None,
            front::Turned::Picks => {
                let Some(act) = rows.get(front.chosen).map(|row| row.act.clone()) else {
                    self.front = Some(front);
                    return None;
                };
                return self.debug_act(plan, act, 0, front);
            }
            front::Turned::Turns(by) => {
                let Some(act) = rows.get(front.chosen).map(|row| row.act.clone()) else {
                    self.front = Some(front);
                    return None;
                };
                if matches!(act, Act::Speed | Act::Freeze | Act::Times | Act::Fact(_) | Act::Over(_)) {
                    return self.debug_act(plan, act, by, front);
                }
            }
            front::Turned::Stays => {}
        }
        self.front = Some(front);
        None
    }

    fn debug_act(&mut self, plan: &Plan, act: Act, by: i64, mut front: Front) -> Option<Wish> {
        match act {
            Act::Show(scene) => {
                (front.scene, front.search, front.status) = (scene, String::new(), String::new());
            }
            Act::Go { scene, at } => {
                self.debugged = true;
                let map = desk::scene_map(&self.scenes);
                let story = routes::pretend(&map, &self.play.story, &scene);
                return Some(Wish::Open { scene, at, story: Box::new(story) });
            }
            Act::Spot { place, spot } => {
                self.debugged = true;
                self.go_to_spot(plan, &place, &spot);
                return None;
            }
            Act::Beside(who) => {
                self.debugged = true;
                self.go_beside(plan, &who);
                return None;
            }
            Act::Fact(tag) => {
                self.debugged = true;
                if self.play.story.facts.iter().any(|it| it == tag) {
                    self.play.story.facts.forget(&tag);
                } else {
                    self.play.story.facts.learn(&tag);
                }
            }
            Act::Forget => {
                self.debugged = true;
                self.play.story.facts = Default::default();
                self.play.story.finished.clear();
                front.status = "Cleared all memories and finished scenes.".into();
            }
            Act::Over(name) => {
                self.debugged = true;
                if !self.play.story.finished.remove(&name) {
                    self.play.story.finished.insert(name);
                }
            }
            Act::Speed => {
                let at = SPEEDS.iter().position(|it| (*it - self.speed).abs() < 1e-6).unwrap_or(2) as i64;
                let next = if by == 0 { (at + 1).rem_euclid(SPEEDS.len() as i64) } else { (at + by).clamp(0, SPEEDS.len() as i64 - 1) };
                self.speed = SPEEDS[next as usize];
            }
            Act::Freeze => {
                self.frozen = !self.frozen;
                if let Some(roam) = &mut self.roam {
                    roam.look = Vec2::ZERO;
                    roam.held = Held::default();
                }
            }
            Act::Fly => {
                if self.flies.is_some() {
                    self.flies = None;
                } else {
                    self.start_fly();
                }
                self.debug_cut = true;
                return None;
            }
            Act::Times => self.times = !self.times,
            Act::Skip => {
                self.debugged = true;
                if self.play.skip_step(plan, &mut self.happened) {
                    self.came = None;
                } else if !self.listed().is_empty() {
                    self.answer(plan, 1);
                } else {
                    let open = self.play.story.open(&self.play.scene);
                    if let Some(id) = open.iter().find(|it| !it.once).or_else(|| open.first()).map(|it| it.id.clone()) {
                        self.play.answer(plan, &id, &mut self.happened);
                    }
                }
                return None;
            }
            Act::Seek(delta) => {
                self.debugged = true;
                let target = (self.play.second(plan) + delta).max(0.0);
                return Some(Wish::Seek(target));
            }
            Act::Restart => {
                self.debugged = true;
                let scene = self.play.scene.name.clone();
                let map = desk::scene_map(&self.scenes);
                let story = routes::pretend(&map, &self.play.story, &scene);
                return Some(Wish::Open { scene, at: None, story: Box::new(story) });
            }
            Act::NextScene(scene) => {
                self.debugged = true;
                let map = desk::scene_map(&self.scenes);
                let story = routes::pretend(&map, &self.play.story, &scene);
                return Some(Wish::Open { scene, at: None, story: Box::new(story) });
            }
            Act::Keep => {
                let kept = Kept {
                    place: spaced(&self.play.scene.name),
                    played: self.menu.played,
                    at: saves::now(),
                    scene: self.play.scene.name.clone(),
                    saved: self.save(),
                    ..Kept::default()
                };
                match settings::save(&self.home.join(KEPT), &kept) {
                    Ok(()) => {
                        front.status = format!("Saved debug checkpoint at {}.", checkpoint_label(&kept));
                        self.kept = Some(kept);
                    }
                    Err(why) => front.status = format!("Could not save checkpoint: {why:#}"),
                }
            }
            Act::Back => {
                if let Some(kept) = self.kept.clone() {
                    self.debugged = true;
                    return Some(Wish::Restore(Box::new(kept)));
                }
                front.status = "No debug checkpoint saved yet.".into();
            }
            Act::Where => {
                let report = self.debug_report(plan);
                println!("{report}");
                front.status = format!("Printed to terminal: {}", self.summary(plan));
            }
            Act::None => {}
        }
        self.front = Some(front);
        None
    }

    fn current_place(&self) -> &str {
        self.roam.as_ref().map_or(self.play.scene.place.as_str(), |it| it.ground.name.as_str())
    }

    fn start_fly(&mut self) {
        let camera = self.last_camera;
        let ahead = camera.turn * Vec3::Y;
        let yaw = crate::walker::course(ahead);
        let pitch = ahead.z.clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
        self.flies = Some(Fly { at: camera.eye, yaw, pitch, held: Held::default(), up: false, down: false, look: Vec2::ZERO });
    }

    fn go_to_spot(&mut self, plan: &Plan, place: &str, name: &str) {
        let here = self.current_place().to_owned();
        let Some(mut spot) = self.atlas.find(place).and_then(|it| it.spots.get(name)).cloned() else { return };
        let on_foot = !self.is_directed(plan) && self.roam.is_some() && self.ride.as_ref().is_none_or(|it| it.stands().is_none());
        if on_foot {
            if place != here {
                self.moves_to(place);
            }
            if let Some(roam) = &mut self.roam {
                if roam.ground.name != place {
                    if let Some(across) = self.atlas.across(&roam.ground.name, place) {
                        spot.lies = spot.lies.within(&across);
                    }
                }
                roam.put(spot.lies);
                roam.walker.pitch = 0.0;
            }
            self.flies = None;
        } else {
            if place != here {
                if let Some(across) = self.atlas.across(&here, place) {
                    spot.lies = spot.lies.within(&across);
                }
            }
            self.flies = Some(Fly {
                at: spot.lies.at + Vec3::Z * crate::walker::EYES,
                yaw: spot.lies.yaw,
                pitch: 0.0,
                held: Held::default(),
                up: false,
                down: false,
                look: Vec2::ZERO,
            });
        }
        self.debug_cut = true;
    }

    fn go_beside(&mut self, plan: &Plan, who: &str) {
        let Some(at) = self.around_people.iter().find(|(name, _)| name == who).map(|(_, at)| *at) else { return };
        let on_foot = !self.is_directed(plan) && self.roam.is_some() && self.ride.as_ref().is_none_or(|it| it.stands().is_none());
        if on_foot {
            if let Some(roam) = &mut self.roam {
                let offset = (roam.walker.feet - at).with_z(0.0).normalize_or(Vec3::NEG_Y) * 1.25;
                let near = crate::roam::beside(roam, at + offset, 0.3).unwrap_or(at + offset);
                roam.put(Lies::new(near, crate::walker::course(at - near)));
                roam.walker.pitch = 0.0;
            }
            self.flies = None;
        } else {
            let offset = (self.last_camera.eye - at).with_z(0.0).normalize_or(Vec3::NEG_Y) * 1.6;
            let eye = at + offset + Vec3::Z * crate::walker::EYES;
            let way = (at + Vec3::Z * 1.45) - eye;
            let yaw = crate::walker::course(way);
            let pitch = way.z.atan2(way.xy().length()).clamp(-1.4, 1.4);
            self.flies = Some(Fly { at: eye, yaw, pitch, held: Held::default(), up: false, down: false, look: Vec2::ZERO });
        }
        self.debug_cut = true;
    }

    fn debug_report(&self, plan: &Plan) -> String {
        let second = self.play.second(plan);
        let beat = self.play.story.now.as_ref().map_or("end", |it| it.at.as_str());
        let place = self.current_place();
        let eye = self.fly_camera().map_or(self.last_camera.eye, |it| it.eye);
        let feet = self.roam.as_ref().map(|it| it.walker.feet);
        let facts: Vec<&str> = self.play.story.facts.iter().filter(|it| !it.starts_with("Talk.")).collect();
        let feet_text = feet.map_or_else(|| "none".into(), |it| format!("[{:.3}, {:.3}, {:.3}]", it.x, it.y, it.z));
        let yaw_deg = self.roam.as_ref().map_or_else(
            || (-crate::walker::course(self.last_camera.turn * Vec3::Y).to_degrees()).rem_euclid(360.0),
            |it| (-it.walker.yaw.to_degrees()).rem_euclid(360.0),
        );
        format!(
            "[debug] scene={} second={:.2} beat={} place={} feet={} bearing={:.1} eye=[{:.3}, {:.3}, {:.3}] speed={}x frozen={} flying={} facts={:?}",
            self.play.scene.name,
            second,
            beat,
            place,
            feet_text,
            yaw_deg,
            eye.x,
            eye.y,
            eye.z,
            self.speed,
            self.frozen,
            self.flies.is_some(),
            facts
        )
    }

    fn debug_rows(&self, front: &Front, plan: &Plan) -> Vec<Row> {
        match front.page {
            front::Page::Scenes => desk::moments(&self.scenes, &self.about.first, &self.play.story, &self.play.scene.name, front, Some(plan)),
            front::Page::Places => desk::spots(&self.atlas, self.current_place(), front),
            front::Page::People => {
                let origin = self.fly_camera().map_or_else(|| self.roam.as_ref().map_or(self.last_camera.eye, |it| it.walker.feet), |it| it.eye);
                let mut people: Vec<_> = self.around_people.iter().map(|(name, at)| (name, *at, at.distance(origin))).collect();
                people.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(b.0)));
                let mut out: Vec<Row> = people
                    .into_iter()
                    .filter(|(name, ..)| front.fits(name))
                    .map(|(name, at, far)| {
                        Row::new(format!("{name}   [{:.1}, {:.1}, {:.1}]", at.x, at.y, at.z), format!("{far:.1} m"), Act::Beside(name.clone()))
                    })
                    .collect();
                if out.is_empty() && front.search.is_empty() {
                    out.push(Row::new("No other people in this moment", "", Act::None));
                }
                out
            }
            front::Page::Memory => {
                let empty = BTreeSet::new();
                let known = self.tags.as_ref().unwrap_or(&empty);
                desk::memories(&self.scenes, &self.about.first, known, &self.play.story, front)
            }
            front::Page::Tools => {
                let second = self.play.second(plan);
                let total = f64::from(plan.frames()) / plan.fps().max(1.0);
                let step_label = self.play.story.now.as_ref().map_or_else(|| "none".into(), |it| it.at.clone());
                let kept_label = self.kept.as_ref().map_or_else(|| "-".into(), checkpoint_label);
                let mut out = vec![
                    Row::new("Playback speed (Left / Right)", format!("{}x", self.speed), Act::Speed),
                    Row::new("Freeze scene simulation", desk::tick(self.frozen), Act::Freeze),
                    Row::new("Free camera (WASD, Space/C, Shift fast, F10 exit)", desk::tick(self.flies.is_some()), Act::Fly),
                    Row::new("Show frame times and telemetry HUD", desk::tick(self.times), Act::Times),
                    Row::new(format!("Skip current step ({step_label})"), "step", Act::Skip),
                    Row::new("Seek forward +10 s", format!("-> {}", format_clock((second + 10.0).min(total))), Act::Seek(10.0)),
                    Row::new("Seek backward -10 s", format!("-> {}", format_clock((second - 10.0).max(0.0))), Act::Seek(-10.0)),
                    Row::new(format!("Restart {}", spaced(&self.play.scene.name)), "0:00", Act::Restart),
                ];
                if let Some(next) = desk::next_scene(&self.scenes, &self.about.first, &self.play.scene.name) {
                    out.push(Row::new(format!("Jump to next scene ({})", spaced(&next)), "next", Act::NextScene(next)));
                }
                out.push(Row::new("Keep debug checkpoint", "", Act::Keep));
                out.push(Row::new(format!("Restore debug checkpoint ({kept_label})"), "", Act::Back));
                out.push(Row::new("Print debug state and coordinates", "", Act::Where));
                out.retain(|it| front.fits(&format!("{} {}", it.text, it.note)));
                out
            }
        }
    }

    /// Keep a rider's head with his view while he straightens up. The grips and soles stay on the ride.
    pub fn mounts(&self) -> Vec<(String, heaven_scene::Mount)> {
        let mut mounts = self.ride.as_ref().map(|it| it.mounts()).unwrap_or_default();
        if let Some(roam) = &self.roam {
            for (who, mount) in &mut mounts {
                if *who == roam.walker.gait.name {
                    roam.walker.bend_mount(mount);
                }
            }
        }
        mounts
    }

    /// The view of this picture. `staged` is that of the staging, and `seconds` passed since the last picture. True when somebody else has
    /// the view than in the picture before.
    pub fn view(&mut self, plan: &Plan, staged: Camera, around: &Around, seconds: f32) -> (Camera, bool) {
        let (camera, changed) = self.own_view(plan, staged, around, seconds);
        self.last_camera = camera;
        (camera, changed)
    }

    fn own_view(&mut self, plan: &Plan, staged: Camera, around: &Around, seconds: f32) -> (Camera, bool) {
        let directed = self.is_directed(plan);
        let others: Vec<Vec3> = around.people.iter().map(|it| it.1).collect();
        if directed {
            self.seen = Some(staged);
            return (staged, !std::mem::replace(&mut self.directed, true));
        }
        let changed = self.directed;
        if let Some(view) = self.ride.as_ref().and_then(|it| it.view()) {
            self.directed = false;
            let roam = self.roam.as_ref();
            // He turns his head on top of where it carries him.
            let head = roam.map_or(glam::Quat::IDENTITY, |it| {
                let aside = crate::walker::around(it.walker.yaw - self.ride.as_ref().and_then(|it| it.stands()).map_or(it.walker.yaw, |it| it.yaw));
                glam::Quat::from_rotation_z(aside) * glam::Quat::from_rotation_x(it.walker.pitch)
            });
            let eye = view.eye + roam.map_or(Vec3::ZERO, |it| it.walker.bow());
            return (Camera { eye, turn: view.turn * head, ..view }, changed);
        }
        if changed {
            // The story turned within this picture, and he has not walked since.
            self.walk(plan, 0.0, around);
        }
        let own = self.roam.as_mut().map_or(staged, |it| it.view(&others, seconds));
        (self.handles.as_ref().map_or(own, |it| it.view(own)), changed)
    }

    /// Whether the last picture was one of the staging.
    pub fn was_directed(&self) -> bool {
        self.directed
    }

    /// Everything over the picture. `heads` are the points between the eyes of everybody whose face can be seen, and
    /// `passed` counts real seconds since the last picture.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        plan: &Plan,
        view: Option<&View>,
        camera: &Camera,
        heads: impl Iterator<Item = Vec3>,
        size: Vec2,
        passed: f32,
        out: &mut Vec<Stroke>,
    ) -> Eyes {
        let second = self.play.second(plan);
        let captions = self.menu.settings.captions;
        let caption = (captions != Captions::Off).then(|| captions.line());
        let faces: Vec<Rect> = heads.filter_map(|at| head(camera, size, at)).collect();
        let speaker = |name: &str| self.about.names.get(name).cloned().unwrap_or_else(|| name.to_owned());
        let said = match self.play.story.step(&self.play.scene) {
            Some(Step::Line { id, speaker: who, text, .. }) if self.play.held(plan).is_none() && speaks(plan, second) => {
                Some((id.clone(), speaker(who), text.clone()))
            }
            _ => None,
        };
        // A long line comes in pieces, each when it is spoken.
        let beat = plan.beat_at(second).map(|it| &plan.beats()[it]);
        let piece = said.as_ref().zip(beat).and_then(|((id, _, text), beat)| {
            let (speak, hush) = (f64::from(beat.speak) / plan.fps(), f64::from(beat.hush) / plan.fps());
            let pieces = captions::cut(text, plan.words(id), hush - speak);
            let index = pieces.iter().rposition(|it| it.at <= second - speak + 0.05).unwrap_or(0);
            pieces.into_iter().nth(index).map(|it| (format!("{id} {index}"), it.text))
        });
        let line = said.as_ref().zip(piece.as_ref()).map(|((_, name, _), (id, text))| Line { id, name: Some(name), text });
        let answers: Vec<String> = self.listed().iter().map(|it| it.text.clone()).collect();
        let answers: Vec<&str> = answers.iter().map(String::as_str).collect();
        let id = self.play.story.now.as_ref().map_or(String::new(), |it| it.at.clone());
        let eyes = view.filter(|_| self.is_directed(plan)).map_or(Eyes::default(), |view| Eyes { lids: view.lids, smear: view.smear });
        self.menu.list.show(&id, answers.len(), passed);
        let prompt = self.action();
        let keys = self.menu.signs();
        let mut hints: Vec<_> = prompt.iter().map(|(text, full)| Hint { key: keys.label(Press::Use), text, full: *full }).collect();
        // Whoever never moved yet does not know how, and nobody else has to read it.
        let drives = self.ride.as_ref().is_some_and(|it| it.stands().is_some());
        if hints.is_empty() && self.waited > LEARNS && self.moved[usize::from(drives)] < 0.6 && !self.is_directed(plan) {
            let [moves, looks] = keys.moves();
            hints.push(Hint { key: moves, text: if drives { "Steer" } else { "Walk" }, full: 0.0 });
            hints.extend((!drives).then_some(Hint { key: looks, text: "Look around", full: 0.0 }));
        }
        let now = screen::Now {
            line,
            choice: Some(Choice { id: &id, answers: &answers }),
            faces: &faces,
            dark: plan.dark(second).max(self.cuts.as_ref().map_or(0.0, |it| (1.0 - (2.0 * it.0 / CUTS - 1.0).abs()) * 2.0).min(1.0)),
            thought: self.guide.thinks().filter(|_| !self.menu.settings.alone),
            covered: self.stands_still() || self.flies.is_some(),
            hints: &hints,
        };
        let passed = if self.stands_still() { 0.0 } else { passed };
        self.screen.draw(&screen::Page { size, caption }, &now, &keys, plan.titles(second), passed, out);
        if !self.stands_still() && (self.flies.is_some() || self.frozen) {
            let banner = match (self.flies.is_some(), self.frozen) {
                (true, true) => "FREE CAMERA | FROZEN   WASD move, Space/C up/down, Shift fast, F10 exit",
                (true, false) => "FREE CAMERA   WASD move, Space/C up/down, Shift fast, F10 exit",
                (false, true) => "SIMULATION FROZEN   F10 -> Tools to resume",
                (false, false) => "",
            };
            let mut pen = Pen { fonts: &mut self.screen.fonts, out };
            let em = (0.018 * size.y).clamp(12.0, 20.0);
            let wide = pen.wide(banner, Hand::Reading, em);
            let pad = vec2(0.7 * em, 0.4 * em);
            let top = if self.times { 2.55 * em } else { 0.65 * em };
            let low = vec2(size.x - wide - 2.0 * pad.x - 0.8 * em, top);
            let rect = Rect::new(low, low + vec2(wide + 2.0 * pad.x, em + 2.0 * pad.y));
            pen.out.push(Stroke::Plain { rect, ink: with(INK, 0.76) });
            pen.out.push(Stroke::Plain { rect: Rect::new(low, vec2(low.x + 3.0, rect.high.y)), ink: ROSE });
            pen.write(banner, Hand::Reading, em, vec2(low.x + pad.x, low.y + pad.y + 0.8 * em), BONE);
        }
        if let Some(mut front) = self.front.take() {
            let summary = self.summary(plan);
            let rows = self.debug_rows(&front, plan);
            front.draw(size, &summary, &rows, &mut Pen { fonts: &mut self.screen.fonts, out });
            self.front = Some(front);
        }
        self.menu.draw(size, captions.line(), &mut Pen { fonts: &mut self.screen.fonts, out });
        eyes
    }

    /// What E does now, in words.
    pub fn prompt(&self) -> Option<String> {
        self.action().map(|(text, _)| text)
    }

    fn action(&self) -> Option<(String, f32)> {
        let text = match self.aims? {
            Aims::Ride => self.ride.as_ref()?.prompt(self.roam.as_ref()?.walker.feet)?,
            Aims::Hands if self.runs => return None,
            Aims::Hands => return self.hands_offer(),
            Aims::Thing(index) => {
                let id = &self.looks.get(index)?.0;
                self.play.story.open(&self.play.scene).into_iter().find(|it| it.id == *id)?.text.clone()
            }
            Aims::Door(index) => {
                let roam = self.roam.as_ref()?;
                format!("{} {}", if roam.door(index).1 { "Close" } else { "Open" }, roam.calls(index))
            }
        };
        Some((text, 0.0))
    }

    /// Everything there is to keep of this game.
    pub fn save(&self) -> Saved {
        let mark =
            self.roam.as_ref().map(|it| Mark { place: it.ground.name.clone(), at: it.walker.feet.to_array(), yaw: it.walker.yaw, pitch: it.walker.pitch });
        let ride = if self.parked.is_null() { self.ride.as_ref().map(|it| it.save()).unwrap_or_default() } else { self.parked.clone() };
        let hands = self.handles.as_ref().map(|it| it.save()).unwrap_or_default();
        let came = self.play.story.now.as_ref().zip(self.came.as_ref()).is_some_and(|(moment, came)| moment.at == came.0);
        Saved { story: self.play.story.clone(), mark, ride, hands, came, world: self.world() }
    }

    /// Puts the player back where a kept game has him, with what he drives. Somebody who kept it after the end of the scene, or at a moment
    /// that the text does not have any more, begins the scene again. Where he stood and what he drove belong to that other moment and can
    /// lock this one, so he only has what he carries. The world is as he left it in both.
    pub fn stands_again(&mut self, saved: &Saved) {
        // How far up he looked before he saw his hands was in the game that he leaves.
        self.glance = Default::default();
        self.carries(&saved.hands);
        self.traces.begins(saved.world.clone());
        if let Some(roam) = &mut self.roam {
            roam.restores(self.traces.moved(&roam.ground.name));
        }
        let on = |story: &Story| story.now.as_ref().map(|it| (it.scene.clone(), it.at.clone()));
        if on(&self.play.story) != on(&saved.story) {
            // What he did with his hands in it begins again too.
            let scene = self.play.scene.name.clone();
            self.takes_up(&scene, None);
            return;
        }
        self.parked = saved.ride.clone();
        self.came = self.play.story.now.as_ref().filter(|_| saved.came).map(|it| (it.at.clone(), self.play.now()));
        let Some(mark) = &saved.mark else { return };
        self.moves_to(&mark.place);
        if let Some(roam) = self.roam.as_mut().filter(|it| it.ground.name == mark.place) {
            roam.put(Lies::new(Vec3::from(mark.at), mark.yaw));
            roam.walker.pitch = mark.pitch;
        }
    }

    /// He has with him what [`Handles::save`] gave.
    fn carries(&mut self, hands: &Value) {
        if let Some(why) = self.handles.as_mut().filter(|_| !hands.is_null()).and_then(|it| it.load(hands).err()) {
            eprintln!("what he had with him in a kept game is not there any more: {why:#}");
        }
    }

    /// What is wrong with the files, for whoever is writing them.
    pub fn warn(&mut self, wrong: &[String], size: Vec2, out: &mut Vec<Stroke>) {
        crate::trouble::draw(wrong, size, &mut Pen { fonts: &mut self.screen.fonts, out });
    }

    /// A line in the corner, for how long a picture took.
    pub fn note(&mut self, text: &str, size: Vec2, out: &mut Vec<Stroke>) {
        let em = (0.018 * size.y).clamp(12.0, 20.0);
        let mut pen = Pen { fonts: &mut self.screen.fonts, out };
        let wide = pen.wide(text, Hand::Reading, em);
        let pad = vec2(0.6 * em, 0.35 * em);
        let low = vec2(0.6 * em, 0.55 * em);
        let rect = Rect::new(low, low + vec2(wide + 2.0 * pad.x, em + 2.0 * pad.y));
        pen.out.push(Stroke::Plain { rect, ink: with(INK, 0.74) });
        pen.write(text, Hand::Reading, em, vec2(low.x + pad.x, low.y + pad.y + 0.8 * em), SILVER);
    }
}

fn format_clock(second: f64) -> String {
    let cur = second.max(0.0) as u32;
    format!("{}:{:02}", cur / 60, cur % 60)
}

fn checkpoint_label(kept: &Kept) -> String {
    let beat = kept.saved.story.now.as_ref().map(|it| it.at.as_str()).unwrap_or("end");
    format!("{} ({beat})", kept.place)
}

/// Whether somebody talks at this second of the strip. A caption waits for the voice and stays a moment after it.
fn speaks(plan: &Plan, second: f64) -> bool {
    let frame = second * plan.fps();
    plan.beat_at(second)
        .map(|beat| &plan.beats()[beat])
        .is_some_and(|beat| beat.kind == Beats::Line && frame >= f64::from(beat.speak) && frame <= f64::from(beat.hush) + plan.fps() / 2.0)
}

/// The box around a head in the picture. None for one that is behind him, outside the picture or too small to recognise.
pub(crate) fn head(camera: &Camera, size: Vec2, at: Vec3) -> Option<Rect> {
    let there = camera.turn.inverse() * (at - camera.eye);
    let scale = size.x / 2.0 / (camera.width / 2.0).tan();
    let middle = size / 2.0 + vec2(there.x, -there.z) / there.y * scale;
    let half = Vec2::splat(HEAD / there.y * scale);
    let rect = Rect::new(middle - half, middle + half);
    let inside = rect.high.cmpgt(Vec2::ZERO).all() && rect.low.cmplt(size).all();
    (there.y > HEAD && half.y > 0.02 * size.y && inside).then_some(rect)
}
