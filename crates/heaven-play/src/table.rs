//! A game with everything it is drawn with: the scene that is on, the player in it, and the picture of both.

use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    sync::Arc,
};

use anyhow::{Context, Result};
use glam::{Quat, Vec2, Vec3};
use heaven_asset::Lens;
use heaven_game::{
    Game, Handles, Ride, StandIn, Story,
    game::{Files, Opened, around},
    keys::spaced,
    menu::Leaf,
    saves::{self, Kept},
    settings,
    sound::{Heard, Mixer, Order, Score, World},
    walker,
};
use heaven_gpu::{Gpu, Mistake, Timing};
use heaven_render::{Camera, Frame, MaterialId, Photo, ShapeId, Thing};
use heaven_scene::{Around, Carry, Uses};

use crate::{
    Host, Shot,
    session::{Open, Session},
};

pub struct Table {
    pub session: Session,
    pub host: Host,
    pub shot: Shot,
    pub game: Game,
    pub sits: StandIn,
    pub frame: Frame,
    pub score: Arc<Score>,
    /// The last picture was one of this scene.
    drawn: bool,
    /// Where everybody was in the last picture.
    around: Around,
    pub world: World,
    /// The shapes of what he drives, by mesh, with what holds them on the card. None for one that nobody made.
    rides: HashMap<(String, Option<String>), (Option<(ShapeId, Vec<MaterialId>)>, Uses)>,
    /// How often the session had renewed what is on the card when those came there.
    renewed: u32,
    /// A view that still comes from somewhere else: from where, for how many seconds, and how many of those are over.
    glides: Option<(Camera, f32, f32)>,
    /// How near his eyes are focused while he sees his staged hands at work, in one over metres.
    near: f32,
    /// What is wrong with files as they lie on the disk now.
    pub wrong: Vec<String>,
}

/// How it went to go to another scene.
#[derive(Debug)]
pub enum Went {
    On,
    /// It does not work, for this reason, and the scene before it is on as it was.
    Stays(anyhow::Error),
}

/// Does something that can fail, and then goes `back`. An error when that fails as well, with both reasons.
fn or_back<T>(it: &mut T, goes: impl FnOnce(&mut T) -> Result<()>, back: impl FnOnce(&mut T) -> Result<()>) -> Result<Went> {
    let Err(why) = goes(it) else { return Ok(Went::On) };
    back(it).with_context(|| format!("{why:#}. The scene before it does not come back either"))?;
    Ok(Went::Stays(why))
}

/// Everything of a scene that is not on yet.
struct Opening {
    scene: Opened,
    score: Arc<Score>,
    ride: Option<Box<dyn Ride>>,
}

/// Part of the way from one view to another, softly at both ends.
fn blend(from: &Camera, to: &Camera, share: f32) -> Camera {
    let t = share.clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    let near = if from.turn.dot(to.turn) < 0.0 { -from.turn } else { from.turn };
    Camera {
        eye: from.eye.lerp(to.eye, t),
        turn: near.slerp(to.turn, t),
        width: from.width + (to.width - from.width) * t,
        lens: if t < 0.5 { from.lens } else { to.lens },
    }
}

/// Where a picture is seen from while the view glides to these eyes, or when that `begins` in this picture. None when it does not.
fn gliding(glides: Option<&(Camera, f32, f32)>, before: &Camera, begins: bool, own: Vec3) -> Option<Vec3> {
    match glides {
        Some((from, whole, gone)) => Some(blend(from, &Camera { eye: own, ..*from }, gone / whole).eye),
        None => Some(before.eye).filter(|it| begins && it.distance(own) < FAR),
    }
}

/// The pupil of an eye that sees its own hands at work, in millimetres, and how fast it focuses on something else.
const PUPIL: f32 = 3.0;
const FOCUSES: f32 = 5.0;

/// Eyes that are focused on something, seen with the angle of this camera.
fn focused(camera: Camera, near: f32) -> Camera {
    let long = 18.0 / (camera.width / 2.0).tan();
    Camera { lens: Some(Lens { fstop: long / PUPIL, focus: 1.0 / near.max(0.01) }), ..camera }
}

/// Further than this in a moment is another place, and no view glides there. In metres.
const FAR: f32 = 6.0;
/// The pieces of what he drives count from here on in a picture.
const RIDES: u64 = 1 << 42;
/// Seconds of black after a scene that ends in it.
const AFTER: f64 = 0.4;

impl Table {
    pub fn new(host: &Host, gpu: Gpu, shot: Shot, scene: &str, sits: StandIn) -> Result<Self> {
        Self::new_with_sharpest(host, gpu, shot, scene, sits, 4096)
    }

    pub fn new_with_sharpest(host: &Host, gpu: Gpu, shot: Shot, scene: &str, sits: StandIn, sharpest: u32) -> Result<Self> {
        let session = Session::new_with_sharpest(host, gpu, &shot, sharpest)?;
        Self::from_session(session, host, shot, scene, sits)
    }

    /// Reuses an already-open [`Session`] so batch runs keep shaders, cast and loaded places warm on the card.
    pub fn from_session(mut session: Session, host: &Host, shot: Shot, scene: &str, sits: StandIn) -> Result<Self> {
        session.ready(&shot)?;
        let game = Game::new(Files::new(&host.root, &host.home), &settings::home(), host.fonts()?, scene, Story::default())?;
        let mut made = Self {
            session,
            host: host.clone(),
            shot,
            game,
            sits,
            frame: Frame::default(),
            score: Arc::default(),
            drawn: false,
            around: Around::default(),
            world: World::open(&host.root)?,
            rides: HashMap::new(),
            renewed: 0,
            glides: None,
            near: 0.0,
            wrong: Vec::new(),
        };
        let Opening { score, ride, .. } = made.open(scene)?;
        let hands = made.hands()?;
        made.begins(score, ride, hands)?;
        Ok(made)
    }

    pub fn into_session(mut self) -> Session {
        self.session.reset_play_states();
        self.session
    }

    /// Opens everything of a scene that can go wrong, and leaves the one that is on as it is.
    fn open(&mut self, name: &str) -> Result<Opening> {
        let scene = self.game.open(name)?;
        let stage = &self.session.stage(name)?.stage;
        let score = Arc::new(Score::open(&stage.plan)?);
        let ride = match self.host.rides.filter(|_| scene.drives()) {
            Some(rides) => Some(rides(&self.host.root)?),
            None => None,
        };
        if scene.drives() && ride.is_none() {
            eprintln!("{name} asks for a vehicle, and this game brings none");
        }
        Ok(Opening { scene, score, ride })
    }

    /// The scene that is on now has its sound and what he drives in it.
    fn begins(&mut self, score: Arc<Score>, ride: Option<Box<dyn Ride>>, hands: Option<Box<dyn Handles>>) -> Result<()> {
        (self.score, self.game.ride, self.drawn) = (score, ride, false);
        let on = self.game.play.scene.name.clone();
        self.game.takes_up(&on, hands);
        let name = self.scene().to_owned();
        let plan = &self.session.stage(&name)?.stage.plan;
        self.around = around(plan, self.game.play.second(plan));
        if let Some(why) = &self.game.stuck {
            eprintln!("{why}");
        }
        Ok(())
    }

    /// Where everybody was in the last picture.
    pub fn around(&self) -> &Around {
        &self.around
    }

    pub fn scene(&self) -> &str {
        &self.game.play.scene.name
    }

    /// Hands with nothing in them, for whoever begins another game.
    fn hands(&self) -> Result<Option<Box<dyn Handles>>> {
        self.host.handles.map(|open| open(&self.host.root)).transpose()
    }

    /// Begins another game in this scene, a new one or one that was kept. When something of it does not open, the one that is on stays as
    /// it is.
    pub fn enter(&mut self, name: &str, story: Story, now: f64) -> Result<()> {
        let hands = self.hands()?;
        let opened = self.opens(name)?;
        self.game.forgets();
        self.goes(opened, story, now, hands)
    }

    /// The same as [`Self::open`]. When it fails, only what the scene that is on needs stays on the card.
    fn opens(&mut self, name: &str) -> Result<Opening> {
        self.open(name).inspect_err(|_| self.session.only(&self.game.play.scene.name))
    }

    /// Goes on in another scene. Without new hands he keeps what he has with him.
    fn goes(&mut self, Opening { scene, score, ride }: Opening, story: Story, now: f64, hands: Option<Box<dyn Handles>>) -> Result<()> {
        self.game.begin(scene, story, now);
        // The next one may drive something else.
        self.rides.clear();
        self.session.only(&self.game.play.scene.name);
        self.begins(score, ride, hands)
    }

    /// Brings meshes to the card as something in his hands does.
    pub(crate) fn brings(&mut self, meshes: &[String]) -> Result<()> {
        let name = self.scene().to_owned();
        let Open { gpu, renderer, library, .. } = self.session.stage(&name)?;
        for mesh in meshes {
            if library.load(gpu, renderer, &[(mesh.clone(), Vec::new())])?.0.remove(0).is_some() {
                library.dress(mesh, &[])?;
            }
        }
        Ok(())
    }

    /// Draws every moment of the scene that has a name, as its staging has it. Gives how many there are.
    pub(crate) fn moments(&mut self) -> Result<usize> {
        let name = self.scene().to_owned();
        let mut open = self.session.stage(&name)?;
        let moments = open.stage.plan.moments();
        for at in &moments {
            open.stage.alone = !open.stage.plan.directs(*at);
            open.stage.frame(*at, &mut self.frame);
            self.frame.cut = true;
            self.frame.words.clear();
            open.weather(*at, 1.0 / 60.0, &mut self.frame)?;
            open.renderer.draw(open.gpu, &self.frame)?;
        }
        Ok(moments.len())
    }

    /// Goes to a second of the strip of the scene that is on, along the way that part was staged after.
    pub fn seek(&mut self, second: f64) -> Result<()> {
        let name = self.scene().to_owned();
        let plan = &self.session.stage(&name)?.stage.plan;
        let before = Story { facts: self.game.play.story.facts.clone(), finished: self.game.play.story.finished.clone(), now: None };
        anyhow::ensure!(self.game.play.seek(&before, plan, second), "no way through {name} leads to {second} s");
        self.around = around(plan, second);
        Ok(())
    }

    /// Opens `name` with `story`, optionally jumping to beat `at` and placing the player where that moment happens.
    pub fn enter_at(&mut self, name: &str, at: Option<&str>, story: Story, now: f64) -> Result<()> {
        let before = story.clone();
        self.enter(name, story, now)?;
        if let Some(at) = at {
            anyhow::ensure!(self.game.play.jump(&before, at), "no way through {name} leads to {at}");
            let second = {
                let plan = &self.session.stage(name)?.stage.plan;
                let second = self.game.play.second(plan);
                self.around = around(plan, second);
                second
            };
            self.place_viewer(name, second)?;
            self.glides = None;
        }
        Ok(())
    }

    /// Seeks the active scene to `second` on its strip for the F10 debug menu, repositioning the player when on foot.
    pub fn seek_to(&mut self, second: f64) -> Result<()> {
        let name = self.scene().to_owned();
        let actual = {
            let plan = &self.session.stage(&name)?.stage.plan;
            self.game.seek(plan, second)?;
            let actual = self.game.play.second(plan);
            self.around = around(plan, actual);
            actual
        };
        if self.game.ride.is_some() {
            if let Some(open) = self.host.rides {
                self.game.ride = Some(open(&self.host.root)?);
            }
        }
        self.place_viewer(&name, actual)?;
        self.glides = None;
        Ok(())
    }

    fn place_viewer(&mut self, name: &str, second: f64) -> Result<()> {
        if self.game.roam.is_none() {
            return Ok(());
        }
        let (lies, target) = {
            let plan = &self.session.stage(name)?.stage.plan;
            (plan.leaves(second), plan.place_at(second).to_owned())
        };
        let Some(mut lies) = lies else { return Ok(()) };
        let start = self.game.play.scene.place.clone();
        if target != start {
            if let Some(across) = self.game.atlas.across(&target, &start) {
                lies = lies.within(&across);
            }
            self.game.moves_to(&target);
        }
        if let Some(roam) = &mut self.game.roam {
            roam.put(lies);
            roam.walker.pitch = 0.0;
        }
        Ok(())
    }

    /// The scene that comes now, because the one that is on is over and its black is too.
    pub fn over(&mut self, now: f64) -> Result<Option<String>> {
        let name = self.scene().to_owned();
        let after = if self.session.stage(&name)?.stage.plan.ends_black() { AFTER } else { 0.0 };
        if self.game.play.ended().is_none_or(|at| now < at + after) {
            return Ok(None);
        }
        Ok(self.game.next())
    }

    /// Goes on in the next scene with everything he did so far.
    pub fn goes_on(&mut self, next: &str, now: f64) -> Result<()> {
        println!("{} is over with {} MB on the card, and {next} begins at {now:.1} s", self.scene(), self.session.gpu.memory() >> 20);
        let story = Story { now: None, ..self.game.play.story.clone() };
        let opened = self.opens(next)?;
        self.goes(opened, story, now, None)
    }

    /// Goes to another scene or another game and draws it for the first time. Something can be wrong that only shows in those pictures. Then
    /// the scene that was on comes back as it was. An error when that does not work either, and then nothing here is worth keeping.
    pub fn goes_or_stays(&mut self, now: f64, goes: impl FnOnce(&mut Self) -> Result<()>) -> Result<Went> {
        let (score, near) = (self.score.clone(), self.near);
        self.game.sets_aside();
        let went = or_back(self, |it| goes(it).and_then(|()| it.first(now)), |it| if it.game.has_left() { it.comes_back(score, near, now) } else { Ok(()) });
        self.game.arrives();
        went
    }

    fn comes_back(&mut self, score: Arc<Score>, near: f32, now: f64) -> Result<()> {
        let hands = self.hands()?;
        self.game.comes_back(hands, now);
        (self.score, self.near, self.glides, self.drawn) = (score, near, None, false);
        self.rides.clear();
        // What does not work can fill the card, so that goes first.
        let name = self.scene().to_owned();
        self.session.only(&name);
        let plan = &self.session.stage(&name)?.stage.plan;
        self.around = around(plan, self.game.play.second(plan));
        // Behind a page it is there as it was, and a game that is kept now has its picture.
        self.first(now)
    }

    /// The next scene begins when it is time for it. True when one did.
    pub fn follows(&mut self, now: f64) -> Result<bool> {
        let next = self.over(now)?;
        next.as_deref().map(|next| self.goes_on(next, now)).transpose().map(|it| it.is_some())
    }

    /// Draws a scene for the first time, for nobody. The second picture still has to make room for everybody who moves, and before the
    /// first one its shaders have to be there.
    pub fn first(&mut self, now: f64) -> Result<()> {
        for _ in 0..3 {
            self.until(now)?;
            self.draw(0.0, 0.0, None)?;
        }
        Ok(())
    }

    /// Lets time pass until this second of the clock. True when something happened that the sound has to know.
    pub fn until(&mut self, now: f64) -> Result<bool> {
        let name = self.scene().to_owned();
        let stage = self.session.stage(&name)?.stage;
        let walk = self.game.about.walk;
        self.game.traces.drawn_feet = walk.body && stage.embodies(walk.recordings.then(|| self.host.root.join("BuildData")).as_deref());
        let plan = &stage.plan;
        let before = self.game.happened.len();
        if self.sits.otherwise.is_some() || !self.sits.answers.is_empty() {
            let wants = self.sits.heads_for(&self.game.play, plan);
            let seconds = (now - self.game.play.now()).clamp(0.0, 0.1) as f32;
            self.sits.walks = !self.game.leads(plan, wants.as_deref(), &self.around, seconds) && wants.is_some();
        }
        if let (Some(weaves), Some(roam), true) = (self.sits.weaves, &mut self.game.roam, self.game.ride.as_ref().is_some_and(|it| it.stands().is_some())) {
            roam.held.way.x = (std::f32::consts::TAU * now as f32 / weaves).sin();
        }
        self.game.until(plan, now, &self.around);
        // Somebody who stands in answers what is asked, and is at whatever he looks at in no time.
        self.sits.until(&mut self.game.play, plan, now, &mut self.game.happened)?;
        Ok(self.game.happened.len() != before || self.game.play.cut)
    }

    /// Draws the moment that is on. `passed` counts seconds of the game since the last picture and `real` those of the wall.
    pub fn draw(&mut self, passed: f32, real: f32, note: Option<&str>) -> Result<f32> {
        let name = self.scene().to_owned();
        let renewed = self.session.renewed;
        let mut open = self.session.stage(&name)?;
        let Open { gpu, renderer, stage, library, .. } = &mut open;
        let game = &mut self.game;
        let flying = game.is_flying();
        let debug_cut = std::mem::take(&mut game.debug_cut);
        let cut = std::mem::take(&mut game.play.cut) || debug_cut;
        if debug_cut {
            self.glides = None;
        }
        if !game.play.is_over() {
            stage.played = Some(game.play.played(&stage.plan));
        }
        stage.passed = (!cut).then_some(passed);
        stage.melts = game.play.melts(&stage.plan);
        let second = game.play.second(&stage.plan);
        let directed = game.is_directed(&stage.plan);
        // The one we look through walks himself, so his staged body is not there beside him.
        stage.alone = !directed;
        let place = stage.plan.place_at(second);
        stage.doors = game.moved(place);
        // What he left in the ground is drawn together with what the staging leaves there, and comes back after the picture.
        game.traces.goes_to(&self.host.root.join("BuildData"), place);
        stage.tracks = game.traces.tracks.take();
        stage.walks = game.play.scene.free && game.roam.is_some();
        let before = self.frame.camera;
        self.frame.cut = cut;
        stage.moves = if directed { Vec::new() } else { game.ride.as_ref().map(|it| it.others()).unwrap_or_default() };
        stage.mounts = if directed { Vec::new() } else { game.ride.as_ref().map(|it| it.mounts()).unwrap_or_default() };
        stage.reacts = game.companion.reacts.clone().filter(|_| !directed);
        let mut drawn = game.ride.as_ref().map(|it| it.drawn()).unwrap_or_default();
        stage.glide(second, drawn.meshes.iter_mut().map(|it| (it.mesh.as_str(), &mut it.place)));
        stage.whole = self.sits.beside.is_some() || flying;
        // A view that glides into his eyes comes from outside, from where the staging was or from where he stood himself. Nobody may see him
        // without a head meanwhile.
        let turns = !flying && game.was_directed() != directed && passed > 0.0 && stage.plan.glide() > 0.0;
        stage.lens = (!flying && (turns || self.glides.is_some()))
            .then(|| if directed { stage.plan.at(second).view.map(|it| it.at) } else { game.ride.as_ref().and_then(|it| it.view()).map(|it| it.eye) })
            .flatten()
            .and_then(|own| gliding(self.glides.as_ref(), &before, turns, own));
        // What hangs before his eyes hangs before the ones of this picture, and so do his hands. So his view comes before his body, and only
        // that of the staging comes with it.
        let own = (!directed && game.roam.is_some()).then(|| game.view(&stage.plan, self.frame.camera, &self.around, passed));
        stage.carry = if flying {
            None
        } else {
            own.as_ref().zip(game.roam.as_ref()).and_then(|((camera, _), roam)| {
                // A game without things to handle still shows the hands that its staging asks for.
                let hands = game.handles.as_ref().map(|it| it.hands(camera, &|switch, state| stage.viewer_has(switch, state))).unwrap_or_default();
                // Our body at rest faces the other way than a view does.
                let round = Quat::from_rotation_z(std::f32::consts::PI);
                let feet = heaven_scene::Stands::new(roam.walker.feet, Quat::from_rotation_z(roam.walker.yaw) * round);
                let lifts = hands.iter().any(Option::is_some);
                let staged = stage.plan.beat_at(second).and_then(|it| game.staging.hands.get(&stage.plan.beats()[it].id).copied()).filter(|_| !lifts);
                (lifts || staged.is_some()).then(|| Carry { feet, eyes: camera.eye, looks: camera.turn * round, hands, staged })
            })
        };
        if game.traces.drawn_feet {
            // Whoever gets on something is on his feet until that has all of him.
            let rides = game.ride.as_ref().is_some_and(|it| it.view().is_some()) && stage.mounts.iter().all(|it| it.1.much >= 1.0);
            let goes =
                own.as_ref().zip(game.roam.as_mut()).filter(|(_, roam)| roam.walker.own_eyes && !rides).map(|((camera, _), roam)| roam.walker.goes(camera));
            let ground = |at: Vec2| game.roam.as_ref().map_or(f32::NEG_INFINITY, |it| walker::ground(&it.ground.solids, it.walker.feet, at));
            let beat = stage.walks(goes.as_ref(), &ground);
            if let Some(roam) = &mut game.roam {
                roam.walker.treads(beat);
                if stage.tracks.as_ref().is_some_and(|it| it.place == roam.ground.name) {
                    stage.footprints(&roam.ground.solids);
                }
            }
        }
        stage.eyes = own.as_ref().map(|it| it.0.eye);
        stage.frame(second, &mut self.frame);
        game.traces.tracks = stage.tracks.take();
        self.around = stage.around();
        let (camera, changed) = own.unwrap_or_else(|| game.view(&stage.plan, self.frame.camera, &self.around, passed));
        let camera = if stage.mounts.is_empty() { camera } else { self.sits.sees(camera) };
        let works = stage.carry.as_ref().is_some_and(|it| it.staged.is_some());
        let near = self.around.works.filter(|_| works).map_or(0.0, |it| 1.0 / it.distance(camera.eye).max(0.2));
        self.near = if works { self.near + (near - self.near) * (1.0 - (-FOCUSES * passed).exp()) } else { 0.0 };
        let camera = if works { focused(camera, self.near) } else { camera };
        if let Some(hands) = game.handles.as_ref().filter(|_| !directed) {
            drawn.meshes.extend(hands.drawn(&camera));
        }
        self.frame.lamps.extend(drawn.lamps);
        // Its shapes come to the card when they are first there, and again when somebody changed a file of them.
        if std::mem::replace(&mut self.renewed, renewed) != renewed {
            self.rides.clear();
        }
        for (index, heaven_game::ride::Part { mesh, material, place }) in drawn.meshes.into_iter().enumerate() {
            let name = (mesh, material);
            if !self.rides.contains_key(&name) {
                let materials: Vec<String> = name.1.iter().cloned().collect();
                let (mut loaded, uses) = library.load(gpu, renderer, &[(name.0.clone(), materials.clone())])?;
                let made = loaded.remove(0).map(|(shape, _)| anyhow::Ok((shape, library.dress(&name.0, &materials)?))).transpose()?;
                self.rides.insert(name.clone(), (made, uses));
            }
            if let Some((Some((shape, materials)), _)) = self.rides.get(&name) {
                self.frame.things.push(Thing {
                    id: RIDES + index as u64,
                    shape: *shape,
                    place,
                    materials: materials.clone(),
                    bend: None,
                    seen: true,
                    shadow: true,
                    person: false,
                });
            }
        }
        if let Some(fly) = game.fly_camera() {
            self.frame.camera = fly;
            self.glides = None;
        } else {
            self.frame.camera = camera;
            let glide = stage.plan.glide();
            if changed && glide > 0.0 && passed > 0.0 && before.eye.distance(camera.eye) < FAR {
                self.glides = Some((before, glide, 0.0));
            } else if changed {
                self.frame.cut = true;
            }
            if let Some((from, whole, gone)) = self.glides {
                self.frame.camera = blend(&from, &camera, gone / whole);
                self.glides = (gone < whole).then_some((from, whole, gone + passed));
            }
        }
        self.frame.words.clear();
        if let Some((puffs, color)) = game.ride.as_ref().filter(|_| !directed).and_then(|it| it.dust()).filter(|(puffs, _)| !puffs.is_empty()) {
            open.renderer.prepare_smoke(open.gpu)?;
            heaven_render::trail_dust(&mut self.frame, puffs, color);
        }
        open.weather(second, passed, &mut self.frame)?;
        if let Some(settles) = open.settles() {
            game.traces.weather = settles;
        }
        let Open { gpu, renderer, stage, .. } = &mut open;
        let size = Vec2::from(renderer.size().map(|it| it as f32));
        let faces: Vec<_> = stage.faces().collect();
        self.frame.eyes = game.draw(&stage.plan, stage.moment().view.as_ref(), &self.frame.camera, faces.into_iter(), size, real, &mut self.frame.words);
        if let Some(note) = note.filter(|_| !game.is_debug_open()) {
            game.note(note, size, &mut self.frame.words);
        }
        // Whoever plays has no use for these. They are in the log, and on the picture beside its times.
        if (game.times || self.shot.times) && !game.is_debug_open() {
            game.warn(&self.wrong, size, &mut self.frame.words);
        }
        let times = patient(renderer.draw(gpu, &self.frame).map(|it| it.1))?;
        self.drawn = true;
        Ok(times.iter().map(|it| it.ms).sum())
    }

    /// What sounds around him since the last picture, for whoever mixes it.
    pub fn sounds(&mut self, passed: f32, out: &mut Vec<Order>) -> Result<()> {
        let name = self.scene().to_owned();
        let stage = &*self.session.stage(&name)?.stage;
        let directed = self.game.is_directed(&stage.plan);
        let mut steps = self.game.roam.as_mut().map(|it| std::mem::take(&mut it.trod)).unwrap_or_default();
        let rides = self.game.ride.as_mut().map(|it| (it.hums(), it.sounds(), it.stands().is_some()));
        let (hums, mut sounds, sits) = rides.filter(|_| !directed).unwrap_or_default();
        sounds.append(&mut self.game.rustles);
        sounds.append(&mut self.game.calls);
        if directed || sits {
            steps.clear();
        }
        let second = self.game.play.second(&stage.plan);
        let place = stage.plan.place_at(second);
        let dark = 1.0 - stage.plan.dark(second);
        let loops: Vec<_> =
            stage.plan.loops().iter().enumerate().map(|(index, it)| (it.name.as_str(), Path::new(&it.file), stage.plan.hushes(index, second) * dark)).collect();
        let feet = if directed { self.frame.camera.eye - Vec3::Z * 1.5 } else { self.game.roam.as_ref().map_or(self.frame.camera.eye, |it| it.walker.feet) };
        let heard = Heard {
            ear: &self.frame.camera,
            feet,
            place,
            mood: stage.lit.nearest(),
            said: stage.plan.sounding(second).filter(|it| it.said).map(|it| (it.name.as_str(), it.take)),
            loops: &loops,
            passed,
            steps: &steps,
            shoe: stage.steps(),
            hums: &hums,
            sounds: &sounds,
            talks: self.score.talks(second),
            rain: stage.climate.as_ref().map(|it| it.now.rain),
        };
        self.world.tell(&heard, out);
        Ok(())
    }

    /// Tells a mixer what is ahead.
    pub fn hear(&mut self, mixer: &mut Mixer, now: f64) -> Result<()> {
        let name = self.scene().to_owned();
        let plan = &self.session.stage(&name)?.stage.plan;
        mixer.follow(&self.game.play.ahead(plan, now + 600.0));
        Ok(())
    }

    /// Takes over what changed on the disk. A mistake there never stops the game: it goes on as it was, and the picture says what is wrong.
    pub fn look(&mut self, clock: f64) {
        let broken = self.session.ready(&self.shot).err().map(|why| format!("{why:#}"));
        self.game.refresh(clock);
        let own = Some(self.game.wrong.clone()).filter(|it| !it.is_empty());
        let mut known = BTreeSet::new();
        let wrong: Vec<String> = self.session.wrong().into_iter().chain(broken).chain(own).filter(|it| known.insert(it.clone())).collect();
        wrong.iter().filter(|it| !self.wrong.contains(it)).for_each(|it| eprintln!("{it}"));
        self.wrong = wrong;
    }

    /// Everything there is to keep of the game that is on.
    pub fn keep(&self) -> Kept {
        Kept {
            place: spaced(self.scene()),
            played: self.game.menu.played,
            at: saves::now(),
            scene: self.scene().into(),
            saved: self.game.save(),
            ..Kept::default()
        }
    }

    /// Goes on with a game that was kept. When it fails, the one that is on goes on.
    pub fn load(&mut self, kept: &Kept, now: f64) -> Result<()> {
        self.enter(&kept.scene, kept.saved.story.clone(), now)?;
        self.game.stands_again(&kept.saved);
        self.glides = None;
        Ok(())
    }

    /// Opens the game that somebody played last and lets it wait for him, or begins with `first` and says why that did not go.
    pub fn returns(&mut self, kept: &Kept, first: &str) -> Result<()> {
        match self.load(kept, 0.0) {
            Ok(()) => self.game.menu.welcomes(kept),
            Err(why) => {
                self.enter(first, Story::default(), 0.0)?;
                self.game.menu.show(Leaf::Games);
                self.game.menu.refuses(&format!("Your last game does not open. {why:#}"));
            }
        }
        Ok(())
    }

    /// The moment that is on, without anything written over it. None before the first picture of a scene: the last one shows the scene
    /// before, and what stood there may be gone from the card.
    pub fn photo(&mut self) -> Result<Option<Photo>> {
        if !self.drawn {
            return Ok(None);
        }
        let (words, cut) = (std::mem::take(&mut self.frame.words), std::mem::take(&mut self.frame.cut));
        let (gpu, renderer) = self.session.renderer()?;
        let drawn = renderer.draw(gpu, &self.frame).map(|_| ());
        (self.frame.words, self.frame.cut) = (words, cut);
        drawn?;
        Ok(Some(Photo { size: renderer.size(), pixels: renderer.read(gpu)? }))
    }

    /// The pixels of the last picture.
    pub fn pixels(&mut self) -> Result<([u32; 2], Vec<u8>)> {
        let (gpu, renderer) = self.session.renderer().context("no card")?;
        Ok((renderer.size(), renderer.read(gpu)?))
    }
}

/// A mistake in a shader does not end the game. It goes on without that part until somebody repairs it.
fn patient(drawn: Result<Vec<Timing>>) -> Result<Vec<Timing>> {
    drawn.or_else(|error| {
        if error.is::<Mistake>() {
            eprintln!("{error:#}");
            Ok(Vec::new())
        } else {
            Err(error)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_cannot_go_on_stays_and_whoever_cannot_go_back_either_has_nothing_left() {
        let fails = |why: &'static str| {
            move |tried: &mut Vec<&str>| {
                tried.push(why);
                Err(anyhow::anyhow!(why))
            }
        };
        let mut tried = Vec::new();
        assert!(matches!(or_back(&mut tried, |_| Ok(()), fails("back")), Ok(Went::On)) && tried.is_empty(), "nobody goes back from what works");
        let went = or_back(&mut tried, fails("no shader"), |_| Ok(()));
        assert!(matches!(&went, Ok(Went::Stays(why)) if why.to_string() == "no shader"), "{went:?}");
        // This is not the same to whoever asks, and says both.
        let why = format!("{:#}", or_back(&mut tried, fails("no shader"), fails("no plan")).unwrap_err());
        assert!(why.contains("no shader") && why.contains("no plan"), "{why}");
        assert_eq!(tried, ["no shader", "no shader", "no plan"]);
    }

    #[test]
    fn a_view_that_glides_into_somebody_comes_from_outside() {
        let from = Camera { eye: Vec3::new(0.0, -2.0, 2.0), ..Camera::default() };
        let own = Vec3::new(0.0, 0.0, 1.5);
        assert_eq!(gliding(None, &from, false, own), None, "he looks through his own eyes");
        assert_eq!(gliding(None, &from, true, own), Some(from.eye), "the first picture is still where the staging had it");
        assert_eq!(gliding(None, &from, true, own + Vec3::X * 50.0), None, "a cut to somewhere else");
        let half = gliding(Some(&(from, 1.0, 0.5)), &from, false, own).unwrap();
        assert!(half.distance(own) > 0.35 && half.distance(from.eye) > 0.35, "{half}");
        assert_eq!(gliding(Some(&(from, 1.0, 1.0)), &from, false, own), Some(own));
    }
}
