//! Reads a plan of `tools/scene` and answers what stands where at a moment of it.
//!
//! A plan is a strip of frames at 30 a second with every branch of a scene behind the one before. The planner writes it in
//! Unreal's centimetres on the axes of the scene. What comes out of here is in metres on the axes of the place, like `BuildData`.
//!
//! The files stay on disk and are only mapped, and a moment is worked out from the frames around it. So any second costs the
//! same, whichever way somebody got there.

mod body;
mod face;
mod file;
mod hang;
pub(crate) mod reach;
mod route;
mod tread;

use std::{collections::HashMap, ops::Range, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{Place, between};
use heaven_asset::pack::Clip;
use heaven_bake::axes;

use crate::Lies;
pub use file::{Beat, Bridge, Cue, Kind, Loop, Low, Sound, Sounding, Title};
pub use route::Leg;
pub use tread::Tread;

use body::Body;
use face::Face;
use file::{Floats, Numbers};

/// A scene that is ready to play.
pub struct Plan {
    file: file::Plan,
    origin: Place,
    people: Vec<Performer>,
    controls: Vec<String>,
    props: Vec<Prop>,
    lamps: Vec<Shade>,
    view: Option<Camera>,
    /// For each loop around, how loud it is along the strip.
    levels: Vec<Floats>,
    /// What bodies do on top of their motion, once somebody said how they are built.
    reaches: Option<reach::Reaches>,
    /// What hangs on somebody, once somebody said so.
    hangs: Vec<hang::Hang>,
    /// When each hand is at something.
    taken: Vec<hang::Taken>,
    /// Content/input hash of the consumed `plan.json` bytes and pre-read local motion/prop binary files.
    motion_sig: u64,
    /// External Unreal clip asset paths referenced by body overlay takes (retained before `file.cast` is drained).
    external_body_clips: Vec<String>,
}

struct Performer {
    who: Who,
    present: Option<Range<f64>>,
    body: Option<Body>,
    face: Face,
    gaze: Option<Floats>,
    looks: Option<file::Bytes>,
}

/// Somebody who plays in the scene. Does not change while it plays.
#[derive(Clone, Debug)]
pub struct Who {
    pub name: String,
    /// The dressed character, such as `/Game/Cast/BP_Someone`.
    pub character: String,
    /// The one we look through.
    pub viewer: bool,
    /// Only her face and her voice belong to this scene. Her body goes on with what it was doing.
    pub stays: bool,
    /// The bones that the scene moves, in the order of [`Person::body`].
    pub bones: Vec<String>,
}

struct Prop {
    row: file::Prop,
    path: Floats,
}

struct Shade {
    row: file::Lamp,
    path: Floats,
}

struct Camera {
    path: Floats,
    width: usize,
    /// Where [`View`] finds each of its values.
    columns: [usize; 7],
}

/// Everything that stands somewhere at one moment. Keep one and fill it again: then a frame asks for no memory.
#[derive(Clone, Debug, Default)]
pub struct Moment {
    /// In the order of [`Plan::cast`]. Nobody is left out, so look at `present`.
    pub people: Vec<Person>,
    /// In the order of [`Plan::things`].
    pub things: Vec<Thing>,
    /// In the order of [`Plan::lamps`].
    pub lamps: Vec<Lamp>,
    pub drops: Vec<Drop>,
    pub view: Option<View>,
}

#[derive(Clone, Debug, Default)]
pub struct Person {
    pub present: bool,
    /// Whether the picture shows the head. Nobody sees the inside of the one he looks through.
    pub head: bool,
    /// Each bone against its parent, and the first one on the axes of the place. Empty for somebody who `stays`.
    pub body: Vec<Place>,
    /// From 0 to 1, in the order of [`Plan::controls`], with the voice already laid over the staging.
    pub face: Vec<f32>,
    pub gaze: Option<Gaze>,
    /// How far she looks at a player who walks himself, from 0 to 1.
    pub looks: f32,
    /// How far her left and her right hand are at something that they hold, touch or reach for, from 0 to 1. Such a hand stays where it is.
    pub busy: [f32; 2],
}

impl Moment {
    /// The same on the axes of another place, which lies so in this one.
    pub fn go(&mut self, axes: &Place) {
        for person in &mut self.people {
            person.body.iter_mut().take(1).for_each(|root| *root = root.within(axes));
            person.gaze.iter_mut().for_each(|it| (it.at, it.focus) = (axes.point(it.at), axes.point(it.focus)));
        }
        self.things.iter_mut().for_each(|it| it.place = Place { scale: it.place.scale, ..it.place.within(axes) });
        self.lamps.iter_mut().for_each(|it| it.place = it.place.within(axes));
        self.drops.iter_mut().for_each(|it| (it.at, it.turn) = (axes.point(it.at), axes.turn * it.turn));
        if let Some(view) = &mut self.view {
            (view.at, view.turn) = (axes.point(view.at), axes.turn * view.turn);
        }
    }

    /// Part of the way to another moment of the same plan, for an answer that comes in the middle of a loop.
    pub fn melt(&mut self, from: &Self, share: f32) {
        for (to, from) in self.people.iter_mut().zip(&from.people).filter(|(to, from)| to.present && from.present) {
            to.body.iter_mut().zip(&from.body).for_each(|(to, from)| *to = to.blend(from, share));
            to.face.iter_mut().zip(&from.face).for_each(|(to, from)| *to += (from - *to) * share);
            to.busy.iter_mut().zip(&from.busy).for_each(|(to, from)| *to = to.max(*from));
        }
        for (to, from) in self.things.iter_mut().zip(&from.things).filter(|(to, from)| to.visible && from.visible) {
            to.place = to.place.blend(&from.place, share);
        }
        if let (Some(to), Some(from)) = (&mut self.view, &from.view) {
            let place = Place::new(to.at, to.turn).blend(&Place::new(from.at, from.turn), share);
            (to.at, to.turn) = (place.at, place.turn);
            to.fov += (from.fov - to.fov) * share;
            to.focus += (from.focus - to.focus) * share;
        }
    }
}

/// What somebody looks at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaze {
    pub at: Vec3,
    /// Where both eyes meet.
    pub focus: Vec3,
    /// How far she has it in her eyes, from 0 to 1.
    pub holds: f32,
    /// How far her lids are closed, from 0 to 1.
    pub shut: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    pub place: Place,
    pub visible: bool,
}

/// A square lamp or a spot that shines from `place` along its X.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub place: Place,
    pub lumens: f32,
    pub color: Vec3,
    /// Half angles from the beam axis in radians. A lamp without a cone is a panel.
    pub cone: Option<[f32; 2]>,
    /// The length of a side or the diameter of a spot.
    pub size: f32,
    /// Further away than this it gives no light.
    pub reach: f32,
    pub shadow: bool,
    /// It only shines on the performers and on what they carry, and leaves the place alone.
    pub people_only: bool,
    /// It shines on the one we look through as well.
    pub viewer: bool,
}

/// Spit in flight, as an ellipsoid with these half axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    pub at: Vec3,
    pub turn: Quat,
    pub radii: Vec3,
}

/// The directed view. It looks along the X of `turn` with Z up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub at: Vec3,
    pub turn: Quat,
    /// Across the picture, in degrees.
    pub fov: f32,
    pub fstop: f32,
    /// In metres.
    pub focus: f32,
    /// Eyes that cannot focus yet, from 0 to 1.
    pub blur: f32,
    pub light: f32,
    /// 0 is closed.
    pub lids: f32,
    /// What lies on the eye, from 0 to 1.
    pub smear: f32,
}

impl View {
    /// Aperture and distance of the lens. Eyes that cannot focus yet focus far too close, with a wide open pupil.
    pub fn lens(&self) -> (f32, f32) {
        let go = |from: f32, to: f32| from + (to - from) * self.blur;
        (go(self.fstop, 0.8), go(self.focus, self.focus.min(0.1)))
    }

    /// Whether this one after that one is another shot, and no camera that moved a little. Whoever goes from one to the other in a few
    /// pictures flies through walls.
    pub fn cuts(&self, from: &Self) -> bool {
        self.at.distance(from.at) > 0.4 || self.turn.angle_between(from.turn) > 0.35 || (self.fov - from.fov).abs() > 8.0
    }
}

/// The switch of a row that changes everything somebody wears. Its state names the files of `BuildData/Wardrobe` with spaces between.
pub const OUTFIT: &str = "outfit";

/// A piece of clothing in a state, or a thing that lies where somebody put it (`switch` is `there`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Worn<'a> {
    pub who: &'a str,
    pub switch: &'a str,
    /// None is the state she comes in.
    pub state: Option<&'a str>,
}

impl Plan {
    /// Opens a plan and maps the files beside it. `voice` gives the clip of a spoken line by its name in the plan, such as
    /// `/Game/Speech/Hall/A_hall_57cd_022d1b32`. It is asked once for each line.
    pub fn open(path: &Path, mut voice: impl FnMut(&str) -> Result<Arc<Clip>>) -> Result<Self> {
        let text = heaven_asset::trail::read(path).with_context(|| format!("opening {}", path.display()))?;
        let mut file: file::Plan = serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))?;
        let folder = path.parent().unwrap_or(Path::new("."));
        let floats = |name: &str, width: usize| Floats::open(&folder.join(name), width).context("plan the scene again");
        let origin = Place::new(axes::point(file.origin), Quat::from_rotation_z(-file.yaw.to_radians()));
        let (fps, frames) = (f64::from(file.fps), file.frames as usize);
        ensure!(file.fps > 0, "{} has no frames", path.display());

        // Capture exact consumed plan.json bytes and pre-read stamps for all local body/prop motion
        // files plus external body overlay clip names BEFORE draining `file.cast` and `file.props`.
        let mut external_body_clips: Vec<String> = Vec::new();
        let motion_sig = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            text.hash(&mut h);
            for cast in &file.cast {
                if cast.stays {
                    continue;
                }
                for piece in cast.clips.iter().filter(|p| p.part == file::Part::Body) {
                    piece.file.hash(&mut h);
                    heaven_asset::seen::About::of(&folder.join(&piece.file)).hash(&mut h);
                    for take in &piece.takes {
                        match take.file.as_deref() {
                            Some(rel) => {
                                rel.hash(&mut h);
                                heaven_asset::seen::About::of(&folder.join(rel)).hash(&mut h);
                            }
                            None => {
                                take.asset.hash(&mut h);
                                if !external_body_clips.contains(&take.asset) {
                                    external_body_clips.push(take.asset.clone());
                                }
                            }
                        }
                    }
                }
            }
            for prop in &file.props {
                prop.file.hash(&mut h);
                heaven_asset::seen::About::of(&folder.join(&prop.file)).hash(&mut h);
            }
            h.finish()
        };

        let (mut lines, mut controls) = (HashMap::new(), face::Names::default());
        let mut people = Vec::new();
        for row in std::mem::take(&mut file.cast) {
            let body = if row.stays { None } else { Some(Body::open(&row, folder, fps, &mut voice, &mut lines)?) };
            let looks = if row.looks.is_empty() { None } else { Some(file::Bytes::open(&folder.join(&row.looks))?) };
            let [from, to] = row.present;
            let whole = from <= 0.0 && to >= f64::from(file.frames);
            people.push(Performer {
                present: (!whole).then_some(from..to),
                face: Face::open(&row, folder, fps, &mut controls, &mut voice, &mut lines)?,
                gaze: row.gaze.as_deref().map(|name| floats(name, 8)).transpose()?,
                looks,
                who: Who {
                    character: row.class.split('.').next().unwrap_or_default().into(),
                    name: row.name,
                    viewer: row.viewer,
                    stays: row.stays,
                    bones: body.as_ref().map(|body| body.names().to_vec()).unwrap_or_default(),
                },
                body,
            });
        }
        let props = std::mem::take(&mut file.props).into_iter().map(|row| Ok(Prop { path: floats(&row.file, 7)?, row })).collect::<Result<_>>()?;
        let lamps = std::mem::take(&mut file.lamps)
            .into_iter()
            .map(|row| {
                if let Some([inner, outer]) = row.cone {
                    ensure!(0.0 <= inner && inner < outer && outer <= 90.0, "lamp {} needs cone angles in degrees with 0 <= inner < outer <= 90", row.name);
                }
                Ok(Shade { path: floats(&row.file, 7)?, row })
            })
            .collect::<Result<_>>()?;
        let view = file.camera.take().map(|row| -> Result<Camera> {
            let width = 7 + row.channels.len();
            let column =
                |name: &str| row.channels.iter().position(|channel| channel == name).map(|at| 7 + at).with_context(|| format!("the view has no {name}"));
            let columns = [column("fov")?, column("fstop")?, column("focus")?, column("blur")?, column("light")?, column("lids")?, column("smear")?];
            let path = floats(&row.file, width)?;
            ensure!(path.rows() == frames + 1, "{} has another length than its plan", row.file);
            Ok(Camera { path, width, columns })
        });
        let levels = file.around.iter().flat_map(|it| &it.loops).map(|it| floats(&it.levels, 1)).collect::<Result<_>>()?;
        // Beside the plan in a packed game, and wherever the planner put them else.
        for sound in file.sounds.iter_mut().filter(|it| !it.file.is_empty()) {
            sound.file = folder.join(&sound.file).to_string_lossy().into_owned();
        }
        for around in file.around.iter_mut().flat_map(|it| &mut it.loops) {
            around.file = folder.join(&around.file).to_string_lossy().into_owned();
        }
        file.sounds.sort_by(|a, b| a.at.total_cmp(&b.at));
        // A bridge lies behind all beats, where the staging says nothing about the camera. What counts on both sides counts on it too.
        for Bridge { from, to, start, end } in &file.bridges {
            let (Some(before), Some(after)) = (file.beats.get(*from), file.beats.get(*to)) else { continue };
            let sides = [f64::from(before.until) - 1.0, f64::from(after.from)];
            for all in file.directs.iter_mut().chain([&mut file.outside]) {
                if sides.iter().all(|at| all.iter().any(|[from, to]| (*from..*to).contains(at))) {
                    all.push([f64::from(*start), f64::from(*end)]);
                }
            }
        }
        Ok(Self {
            origin,
            people,
            controls: controls.list,
            props,
            lamps,
            view: view.transpose()?,
            levels,
            reaches: None,
            hangs: Vec::new(),
            taken: Vec::new(),
            motion_sig,
            external_body_clips,
            file,
        })
    }

    /// Lets bodies reach for what the staging says. For that it needs to know how they are built, and a plan without reaches asks for
    /// nothing. `data` is the folder BuildData.
    pub fn equip(&mut self, people: &dyn heaven_clip::People, data: &Path) -> Result<()> {
        if !self.file.reaches.is_empty() {
            self.reaches =
                Some(reach::Reaches::open(&self.file.reaches, self, people, data).with_context(|| format!("what bodies reach for in {}", self.file.scene))?);
        }
        Ok(())
    }

    /// Tells which things hang on somebody. `on` gives for the name of a thing whose and which bone that is, such as `Anna.hand_r`.
    pub fn hang<'a>(&mut self, on: impl Fn(&str) -> Option<&'a str>) -> Result<()> {
        self.taken = self.touches()?;
        self.hangs.clear();
        for (thing, prop) in self.props.iter().enumerate() {
            let Some((who, bone)) = on(&prop.row.name).and_then(|it| it.split_once('.')) else { continue };
            let Some(who) = self.people.iter().position(|it| it.who.name == who) else { continue };
            let there = hang::stretches((0..prop.path.rows()).map(|row| self.is_there(&prop.path.row(row))));
            self.taken.extend(hang::Taken::new(who, bone, there));
            self.hangs.push(hang::Hang { thing, who, bone: bone.into() });
        }
        Ok(())
    }

    /// The hands that the staging puts against something.
    fn touches(&self) -> Result<Vec<hang::Taken>> {
        let made = self.file.touches.iter().map(|row| {
            let who =
                self.people.iter().position(|it| it.who.name == row.who).with_context(|| format!("{} touches something and is not in the cast", row.who))?;
            hang::Taken::new(who, &row.part, vec![row.at..row.until])
                .with_context(|| format!("{} touches something with {}, which is no hand", row.who, row.part))
        });
        made.collect()
    }

    /// The planner puts what is not there yet far below the ground.
    fn is_there(&self, row: &[f32; 7]) -> bool {
        row[2] >= self.file.below
    }

    pub fn fps(&self) -> f64 {
        f64::from(self.file.fps)
    }

    pub fn frames(&self) -> u32 {
        self.file.frames
    }

    pub fn name(&self) -> &str {
        &self.file.scene
    }

    /// The key of the plan. Another one means that something changed.
    pub fn key(&self) -> &str {
        &self.file.key
    }

    /// Signature of the exact `plan.json` bytes consumed by [`Self::open`] and pre-read local body/prop binary stamps.
    pub(crate) fn motion_sig(&self) -> u64 {
        self.motion_sig
    }

    /// External Unreal clip asset paths referenced by body overlay takes in this plan.
    pub(crate) fn external_body_clips(&self) -> &[String] {
        &self.external_body_clips
    }

    /// Where the mark of the scene lies in its place.
    /// Where the eyes are of a player who walks by himself, as the scene expects him. It looks along X, like the view.
    pub fn mark(&self) -> Option<Place> {
        let mark = self.file.player.as_ref()?;
        Some(Place::new(axes::point(mark.at), Quat::from_rotation_z(-mark.yaw.to_radians())).within(&self.origin))
    }

    pub fn origin(&self) -> Place {
        self.origin
    }

    pub fn cast(&self) -> impl ExactSizeIterator<Item = &Who> {
        self.people.iter().map(|person| &person.who)
    }

    /// The names behind [`Person::face`], the same for everybody.
    pub fn controls(&self) -> &[String] {
        &self.controls
    }

    /// Makes room for controls that nothing of the plan moves, such as those of somebody who performs live. Says whether any was new.
    pub(crate) fn learn<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> bool {
        let before = self.controls.len();
        for name in names {
            if !self.controls.iter().any(|it| it == name) {
                self.controls.push(name.to_owned());
            }
        }
        self.controls.len() > before
    }

    /// Name, shape and material of each thing. The material is empty when the shape brings its own.
    pub fn things(&self) -> impl ExactSizeIterator<Item = (&str, &str, &str)> {
        self.props.iter().map(|prop| (prop.row.name.as_str(), prop.row.mesh.as_str(), prop.row.material.as_str()))
    }

    pub fn lamps(&self) -> impl ExactSizeIterator<Item = &str> {
        self.lamps.iter().map(|lamp| lamp.row.name.as_str())
    }

    /// What stands where at a second of the strip.
    pub fn at(&self, second: f64) -> Moment {
        let mut out = Moment::default();
        self.fill(second, &mut out);
        out
    }

    /// The frame of a second, with what is between two frames behind the comma.
    fn frame_at(&self, second: f64) -> f64 {
        // A hair past a frame is that frame. Otherwise a second that cannot be written exactly shows the one before.
        let frame = (second * self.fps()).clamp(0.0, f64::from(self.file.frames));
        if (frame - frame.round()).abs() < 1e-6 { frame.round() } else { frame }
    }

    /// The camera view at `second` and whether it sits in the viewer's eyes (no head shown),
    /// without evaluating bodies, faces, props, reaches, or lamps.
    pub fn view_and_eyes(&self, second: f64) -> (Option<View>, bool) {
        let frame = self.frame_at(second);
        let view = self.view.as_ref().map(|v| self.look(v, frame));
        let eyes = view.is_some() && !self.is_outside(frame) && self.people.iter().any(|p| p.who.viewer);
        (view, eyes)
    }

    /// Fill only body poses, props, and reaches needed by soft-ground footprint analysis
    /// (skips face curves, gaze, looks, lamps, drops, and camera).
    pub(crate) fn fill_for_prints(&self, second: f64, out: &mut Moment) {
        let frame = self.frame_at(second);
        let outside = self.is_outside(frame);
        out.people.resize_with(self.people.len(), Person::default);
        for (person, to) in self.people.iter().zip(&mut out.people) {
            to.present = person.present.as_ref().is_none_or(|present| present.contains(&frame));
            to.head = !person.who.viewer || self.view.is_none() || outside;
            match &person.body {
                Some(body) => {
                    body.fill(frame, &mut to.body);
                    if let Some(root) = to.body.first_mut() {
                        *root = root.within(&self.origin);
                    }
                }
                None => to.body.clear(),
            }
            to.busy = [0.0; 2];
        }
        out.things.clear();
        out.things.extend(self.props.iter().map(|prop| self.thing(prop, frame)));
        for taken in &self.taken {
            let busy = &mut out.people[taken.who].busy[taken.side];
            *busy = busy.max(taken.much(frame, self.fps()));
        }
        if let Some(reaches) = &self.reaches {
            reaches.lay(frame, &self.origin, &self.hangs, out);
        }
    }

    /// The same in a moment you already have.
    pub fn fill(&self, second: f64, out: &mut Moment) {
        let frame = self.frame_at(second);
        let outside = self.is_outside(frame);
        out.people.resize_with(self.people.len(), Person::default);
        for (person, to) in self.people.iter().zip(&mut out.people) {
            to.present = person.present.as_ref().is_none_or(|present| present.contains(&frame));
            to.head = !person.who.viewer || self.view.is_none() || outside;
            match &person.body {
                Some(body) => {
                    body.fill(frame, &mut to.body);
                    if let Some(root) = to.body.first_mut() {
                        *root = root.within(&self.origin);
                    }
                }
                None => to.body.clear(),
            }
            to.face.resize(self.controls.len(), 0.0);
            person.face.fill(frame / self.fps(), &mut to.face);
            to.gaze = person.gaze.as_ref().map(|rows| {
                let row: [f32; 8] = rows.at(frame);
                Gaze { at: self.point([row[0], row[1], row[2]]), focus: self.point([row[3], row[4], row[5]]), holds: row[6], shut: row[7] }
            });
            to.looks = person.looks.as_ref().map_or(0.0, |looks| looks.at(frame));
            to.busy = [0.0; 2];
        }
        out.things.clear();
        out.things.extend(self.props.iter().map(|prop| self.thing(prop, frame)));
        for taken in &self.taken {
            let busy = &mut out.people[taken.who].busy[taken.side];
            *busy = busy.max(taken.much(frame, self.fps()));
        }
        if let Some(reaches) = &self.reaches {
            reaches.lay(frame, &self.origin, &self.hangs, out);
        }
        out.lamps.clear();
        out.lamps.extend(self.lamps.iter().map(|lamp| self.lamp(lamp, frame)));
        out.drops.clear();
        out.drops.extend(self.file.drops.iter().filter(|drop| (drop.from_frame..drop.until_frame).contains(&frame)).map(|drop| self.drop(drop, frame)));
        out.view = self.view.as_ref().map(|view| self.look(view, frame));
    }

    fn point(&self, at: [f32; 3]) -> Vec3 {
        self.origin.point(axes::point(at))
    }

    fn path(&self, [x, y, z, a, b, c, d]: [f32; 7]) -> Place {
        Place::new(axes::point([x, y, z]), axes::turn([a, b, c, d]).normalize()).within(&self.origin)
    }

    fn thing(&self, prop: &Prop, frame: f64) -> Thing {
        // Nothing travels on the way from where it is not there yet.
        let there = |row: &[f32; 7]| self.is_there(row);
        let (first, next, share) = between(frame, prop.path.rows());
        let (a, b): ([f32; 7], [f32; 7]) = (prop.path.row(first), prop.path.row(next));
        let place = if there(&a) == there(&b) { self.path(a).blend(&self.path(b), share) } else { self.path(a) };
        Thing { place: Place { scale: Vec3::from(prop.row.size), ..place }, visible: there(&a) }
    }

    fn lamp(&self, lamp: &Shade, frame: f64) -> Lamp {
        let row: [f32; 7] = lamp.path.at(frame);
        // Straight up or down it has no way of its own, so it keeps the way of the scene. That is why the origin comes after.
        let (at, to) = (axes::point([row[0], row[1], row[2]]), axes::point([row[3], row[4], row[5]]));
        let spec = &lamp.row;
        Lamp {
            place: Place::new(at, toward(to - at)).within(&self.origin),
            lumens: spec.lumens * row[6],
            cone: spec.cone.map(|angles| angles.map(f32::to_radians)),
            color: Vec3::from(spec.color),
            size: spec.size * axes::UNIT,
            reach: spec.reach * axes::UNIT,
            shadow: spec.shadow,
            people_only: spec.people,
            viewer: spec.viewer,
        }
    }

    fn drop(&self, drop: &file::Drop, frame: f64) -> Drop {
        let share = (frame - drop.from_frame) / (drop.until_frame - drop.from_frame);
        let (from, to) = (self.point(drop.from), self.point(drop.to));
        // It stretches in flight.
        Drop { at: from.lerp(to, share as f32), turn: toward(to - from), radii: Vec3::new(2.4, 0.8, 0.8) * drop.size * axes::UNIT }
    }

    fn look(&self, view: &Camera, frame: f64) -> View {
        let (first, next, share) = between(frame, view.path.rows());
        let (a, b) = (view.path.slice(first), view.path.slice(next));
        debug_assert_eq!(a.len(), view.width);
        let place = |row: &[f32]| self.path(std::array::from_fn(|i| row[i]));
        // Half way between two shots there is no picture, so the first one stays until the next begins.
        let share = if share > 0.0 && self.is_cut(view, first) { 0.0 } else { share };
        let Place { at, turn, .. } = place(a).blend(&place(b), share);
        let [fov, fstop, focus, blur, light, lids, smear] = view.columns.map(|column| a[column] + (b[column] - a[column]) * share);
        View { at, turn, fov, fstop, focus, blur, light, lids, smear }
    }

    /// Whether another shot begins after this row. A camera that rides along is as fast before and after it, and a cut is not.
    fn is_cut(&self, view: &Camera, row: usize) -> bool {
        let fov = view.columns[0];
        let step = |from: usize| -> [f32; 3] {
            let next = (from + 1).min(view.path.rows() - 1);
            let [a, b] = [from, next].map(|it| (self.path(std::array::from_fn(|i| view.path.slice(it)[i])), view.path.slice(it)[fov]));
            [a.0.at.distance(b.0.at) / 0.4, a.0.turn.angle_between(b.0.turn) / 0.35, (a.1 - b.1).abs() / 8.0]
        };
        let (here, before, after) = (step(row), step(row.saturating_sub(1)), step((row + 1).min(view.path.rows() - 1)));
        // The first row has nothing before it, and what comes before it would be the cut itself.
        let before = if row == 0 { [0.0; 3] } else { before };
        (0..3).any(|it| here[it] > 1.0 && here[it] > 3.0 * before[it].max(after[it]))
    }

    /// Whether one of [`Self::things`] is there at a second.
    pub(crate) fn shows(&self, thing: usize, second: f64) -> bool {
        self.props.get(thing).is_some_and(|it| self.thing(it, self.frame_at(second)).visible)
    }

    /// The sounds that begin from one second up to another.
    pub fn sounds(&self, seconds: Range<f64>) -> &[Sound] {
        let sounds = &self.file.sounds;
        let first = sounds.partition_point(|sound| sound.at < seconds.start);
        let end = sounds.partition_point(|sound| sound.at < seconds.end);
        &sounds[first..end.max(first)]
    }

    /// Every place that can be heard in the scene.
    pub fn loops(&self) -> &[Loop] {
        self.file.around.as_ref().map_or(&[], |it| &it.loops)
    }

    /// How loud one of the loops may be at a second, because somebody speaks close to the ear.
    pub fn hushes(&self, index: usize, second: f64) -> f32 {
        let step = f64::from(self.file.around.as_ref().map_or(1, |it| it.step.max(1)));
        self.levels.get(index).map_or(1.0, |it| it.at::<1>(second * self.fps() / step)[0])
    }

    /// Which place it sounds like at a second of the strip.
    pub fn sounding(&self, second: f64) -> Option<&Sounding> {
        let rows = &self.file.around.as_ref()?.rows;
        rows.iter().rev().find(|it| it.at <= second).or(rows.first())
    }

    /// Words in the picture, and how far each is there.
    pub fn titles(&self, second: f64) -> impl Iterator<Item = (&Title, f32)> {
        self.file.titles.iter().map(move |title| (title, title.shown(second, self.fps()))).filter(|(_, much)| *much > 0.0)
    }

    /// Where a directed scene leaves the one we look through at this second, on the axes of [`Self::place_at`] its beginning. His feet
    /// are a little below his eyes, unless the camera has left him.
    pub fn leaves(&self, second: f64) -> Option<Lies> {
        let moment = self.at(second);
        let view = moment.view?;
        let himself = self.people.iter().zip(&moment.people).find(|(it, _)| it.who.viewer).and_then(|(_, it)| it.body.first().copied());
        if let Some(root) = himself.filter(|_| self.is_outside(second * self.fps())) {
            return Some(Lies::new(root.at, crate::gait::faces(root.turn)));
        }
        let way = view.turn * Vec3::X;
        Some(Lies::new(view.at - Vec3::Z * 1.6, (-way.x).atan2(way.y)))
    }

    /// Where everybody else stands at a second, for whoever goes on with them.
    pub fn stands(&self, second: f64) -> Vec<(String, Lies)> {
        let moment = self.at(second);
        self.cast()
            .zip(&moment.people)
            .filter(|(who, it)| !who.viewer && it.present)
            .filter_map(|(who, it)| Some((who.name.clone(), it.body.first().map(|root| Lies::new(root.at, crate::gait::faces(root.turn)))?)))
            .collect()
    }

    /// Seconds in which a view that began while he walked comes out of his own eyes, and goes back into them.
    pub fn glide(&self) -> f32 {
        self.file.glide
    }

    /// Whether the end of the story is black.
    pub fn ends_black(&self) -> bool {
        self.file.ends_black > 0.0
    }

    /// Whether its camera has the player at a second, in a scene in which he walks.
    pub fn directs(&self, second: f64) -> bool {
        let frame = second * self.fps();
        self.view.is_some() && self.file.directs.as_ref().is_none_or(|all| all.iter().any(|[from, to]| (*from..*to).contains(&frame)))
    }

    /// The camera is not in anybody's eyes.
    fn is_outside(&self, frame: f64) -> bool {
        self.file.outside.iter().any(|[from, to]| (*from..*to).contains(&frame))
    }

    /// Whether a free-control scene lowers his eyes at this frame.
    pub fn low(&self, frame: f64) -> Option<Low> {
        self.file.low.iter().copied().find(|it| (it.from..it.until).contains(&frame))
    }
}

/// A turn that points X that way and keeps Z up.
fn toward(way: Vec3) -> Quat {
    let flat = way.x.hypot(way.y);
    Quat::from_rotation_z(way.y.atan2(way.x)) * Quat::from_rotation_y(-way.z.atan2(flat))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lamp_points_along_x_and_stands_upright() {
        for way in [Vec3::new(1.0, 2.0, -0.5), Vec3::new(-3.0, 0.1, 4.0)] {
            let turn = toward(way);
            assert!((turn * Vec3::X).distance(way.normalize()) < 1e-6);
            assert!((turn * Vec3::Y).z.abs() < 1e-6 && (turn * Vec3::Z).z > 0.0);
        }
    }

    #[test]
    fn a_scene_lamp_can_have_a_cone() {
        let folder = std::env::temp_dir().join(format!("heaven-cone-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let row: [f32; 7] = [0.0, 0.0, 100.0, 100.0, 0.0, 100.0, 0.5];
        std::fs::write(folder.join("Light.bin"), row.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let open = |cone: Option<[f32; 2]>| {
            let mut lamp = serde_json::json!({"name": "Beam", "file": "Light.bin", "color": [1,1,1], "lumens": 8, "size": 2, "reach": 400,
                                              "shadow": true, "people": false, "viewer": true});
            if let Some(angles) = cone {
                lamp["cone"] = serde_json::json!(angles);
            }
            let plan = serde_json::json!({
                "scene": "Room", "key": "", "fps": 30, "frames": 1, "place": "Room", "origin": [0,0,0], "yaw": 0, "beats": [],
                "cast": [], "sounds": [], "lamps": [lamp], "props": []
            });
            std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
            Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).map(|plan| plan.at(0.0).lamps[0])
        };
        let panel = open(None).unwrap();
        let spot = open(Some([8.0, 24.0])).unwrap();
        assert_eq!(spot.cone, Some([8.0_f32.to_radians(), 24.0_f32.to_radians()]));
        assert_eq!(spot.lumens, 4.0);
        assert_eq!(Lamp { cone: None, ..spot }, panel);
        for bad in [[-1.0, 10.0], [20.0, 20.0], [24.0, 8.0], [5.0, 91.0]] {
            assert!(open(Some(bad)).is_err_and(|e| e.to_string().contains("Beam")));
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_thing_at_the_foot_of_a_slope_is_there() {
        let folder = std::env::temp_dir().join(format!("heaven-below-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // One picture in which it waits, and one in which it lies 38 metres down.
        let rows: [[f32; 7]; 2] = [[0.0, 0.0, -13800.0, 0.0, 0.0, 0.0, 1.0], [0.0, 0.0, -3800.0, 0.0, 0.0, 0.0, 1.0]];
        std::fs::write(folder.join("Prop.bin"), rows.as_flattened().iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let seen = |below: serde_json::Value| {
            let mut plan = serde_json::json!({
                "scene": "Slope", "key": "", "fps": 30, "frames": 1, "place": "Slope", "origin": [0, 0, 0], "yaw": 0, "beats": [], "cast": [], "sounds": [],
                "lamps": [], "props": [{"name": "Stick_0", "mesh": "Cube", "material": "", "size": [1, 1, 1], "file": "Prop.bin", "frames": 2}]
            });
            if !below.is_null() {
                plan["below"] = below;
            }
            std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
            let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
            [0.0, 1.0 / 30.0].map(|second| plan.at(second).things[0].visible)
        };
        assert_eq!(seen((-5000).into()), [false, true]);
        assert_eq!(seen(serde_json::Value::Null), [false, false], "a plan that says nothing keeps the usual depth");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn one_frame_on_is_the_next_frame_also_for_seconds_that_do_not_come_out_even() {
        let folder = std::env::temp_dir().join(format!("heaven-frames-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // There in every even frame.
        let rows: Vec<[f32; 7]> = (0..=200).map(|it| [0.0, 0.0, if it % 2 == 0 { 0.0 } else { -90000.0 }, 0.0, 0.0, 0.0, 1.0]).collect();
        std::fs::write(folder.join("Prop.bin"), rows.as_flattened().iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let plan = serde_json::json!({
            "scene": "Room", "key": "", "fps": 30, "frames": 200, "place": "Room", "origin": [0, 0, 0], "yaw": 0, "beats": [], "cast": [], "sounds": [],
            "lamps": [], "props": [{"name": "Rod_0", "mesh": "Cube", "material": "", "size": [1, 1, 1], "file": "Prop.bin", "frames": 201}]
        });
        std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
        let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
        for frame in 1..200 {
            let here = f64::from(frame) / 30.0;
            assert_eq!(plan.frame_at(here), f64::from(frame), "nothing of the next one is in it");
            assert_eq!(plan.at(here).things[0].visible, frame % 2 == 0, "frame {frame}");
            for beside in [-1.0, 1.0] {
                assert_eq!(plan.shows(0, here + beside / 30.0), frame % 2 != 0, "{beside} from frame {frame}");
            }
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_hand_against_a_table_stays_there() {
        let folder = std::env::temp_dir().join(format!("heaven-touch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let open = |who: &str, part: &str| {
            let plan = serde_json::json!({
                "scene": "Desk", "key": "", "fps": 30, "frames": 90, "place": "Desk", "origin": [0, 0, 0], "yaw": 0, "beats": [], "sounds": [], "lamps": [], "props": [],
                "cast": [{"name": "Anna", "class": "Anna.Anna_C", "present": [0, 90], "viewer": false, "stays": true, "clips": []}],
                "touches": [{"who": who, "part": part, "at": 30, "until": 60}]
            });
            std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
            let mut plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
            plan.hang(|_| None).map(|()| plan)
        };
        let plan = open("Anna", "hand_l").unwrap();
        assert_eq!([0.0, 1.5, 3.0].map(|second| plan.at(second).people[0].busy), [[0.0, 0.0], [1.0, 0.0], [0.0, 0.0]]);
        assert!(open("Berta", "hand_l").is_err_and(|it| it.to_string().contains("Berta")), "a slip in a name is said");
        assert!(open("Anna", "foot_l").is_err_and(|it| it.to_string().contains("foot_l")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_cut_has_no_picture_half_way_and_a_fast_camera_has() {
        let folder = std::env::temp_dir().join(format!("heaven-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // It stands still, is three metres further at once, and rides off from there with half a metre for each frame.
        let away = |frame: usize| if frame < 10 { 0.0 } else { 300.0 + 50.0 * frame.saturating_sub(20) as f32 };
        let rows = (0..=40).flat_map(|frame| [away(frame), 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 50.0, 4.0, 100.0, 0.0, 1.0, 1.0, 0.0]);
        std::fs::write(folder.join("Camera.bin"), rows.flat_map(f32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let plan = serde_json::json!({
            "scene": "Room", "key": "", "fps": 30, "frames": 40, "place": "Room", "origin": [0, 0, 0], "yaw": 0, "cast": [], "sounds": [], "lamps": [], "props": [], "beats": [],
            "camera": {"file": "Camera.bin", "channels": ["fov", "fstop", "focus", "blur", "light", "lids", "smear"]}
        });
        std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
        let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
        let far = |frame: f64| (plan.at(frame / 30.0).view.unwrap().at.length() * 100.0).round() / 100.0;
        assert_eq!([9.0, 9.5, 9.9, 10.0].map(far), [0.0, 0.0, 0.0, 3.0], "nobody flies from one shot to the next");
        assert_eq!([30.0, 30.5].map(far), [8.0, 8.25], "a camera that rides goes on between two frames");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn another_shot_needs_no_bridge_and_the_same_one_stays_on_it() {
        let folder = std::env::temp_dir().join(format!("heaven-bridge-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // Three beats of ten pictures and two bridges of five behind them. The third beat has its camera ten metres away.
        let away = |frame: usize| if (20..30).contains(&frame) || frame > 35 { 1000.0 } else { 0.0 };
        let rows = (0..=40).flat_map(|frame| [away(frame), 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 50.0, 4.0, 100.0, 0.0, 1.0, 1.0, 0.0]);
        std::fs::write(folder.join("Camera.bin"), rows.flat_map(f32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let beat = |id: &str, from: u32| serde_json::json!({"id": id, "kind": "Line", "in": from, "out": from + 10, "speak": from, "hush": from, "loop": -1, "runsOn": false, "ends": false, "before": -1});
        let open = |directs: serde_json::Value| {
            let plan = serde_json::json!({
                "scene": "Room", "key": "", "fps": 30, "frames": 40, "place": "Room", "origin": [0, 0, 0], "yaw": 0, "cast": [], "sounds": [], "lamps": [], "props": [],
                "beats": [beat("a", 0), beat("b", 10), beat("c", 20)], "directs": directs, "outside": [[0, 30]], "goes": [{"at": 20, "to": "Hall"}],
                "bridges": [{"from": 0, "to": 1, "in": 30, "out": 35}, {"from": 0, "to": 2, "in": 35, "out": 40}],
                "camera": {"file": "Camera.bin", "channels": ["fov", "fstop", "focus", "blur", "light", "lids", "smear"]}
            });
            std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
            Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap()
        };
        let legs = |plan: &Plan, to: usize| plan.legs(Some(0), &[to]).iter().map(|it| it.frames.start).collect::<Vec<_>>();
        let directed = open(serde_json::json!([[0, 30]]));
        assert_eq!(legs(&directed, 1), [30, 10], "bodies go from one pose to the other in the same shot");
        assert!(directed.directs(31.0 / 30.0), "and the camera stays while they do");
        assert_eq!(legs(&directed, 2), [20], "a cut hides the difference, and nobody flies ten metres");
        let half = open(serde_json::json!([[0, 10]]));
        assert_eq!(legs(&half, 2), [35, 20], "he looks himself after it");
        assert!(!half.directs(31.0 / 30.0));
        assert_eq!([5, 25, 31, 36].map(|frame| half.place_at(f64::from(frame) / 30.0)), ["Room", "Hall", "Room", "Hall"], "a bridge is where it leads to");
        assert_eq!([5, 25, 31].map(|frame| half.behind(f64::from(frame) / 30.0)), [Some(0.0), Some(20.0 / 30.0), None], "nobody comes back to a bridge");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn plan_motion_sig_and_external_clips_track_actual_inputs() {
        let folder = std::env::temp_dir().join(format!("heaven-motion-deps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        // 2 bones => 6 + 4*2 = 14 floats per frame, 2 frames (0..=1).
        let body_rows: Vec<f32> = (0..2).flat_map(|_| [0.0f32; 14]).collect();
        std::fs::write(folder.join("Body.bin"), body_rows.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let prop_rows: Vec<f32> = (0..2).flat_map(|_| [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]).collect();
        std::fs::write(folder.join("Prop.bin"), prop_rows.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();

        let clip_path = folder.join("wave.heav");
        let mut w = heaven_asset::blob::Writer::default();
        w.put("places", "f32x3", &[[0.0f32, 0.0, 0.0]])
            .put("turns", "f32x4", &[[0.0f32, 0.0, 0.0, 1.0]])
            .put("scales", "f32x3", &[[1.0f32, 1.0, 1.0]])
            .put::<f32>("curves", "f32", &[]);
        w.save(
            &clip_path,
            Clip::KIND,
            &heaven_asset::pack::Track { source: String::new(), fps: 30.0, frames: 1, bones: vec!["root".into()], curves: Vec::new(), rest: Vec::new() },
        )
        .unwrap();
        let empty_clip = Arc::new(Clip::open(&clip_path).unwrap());

        let write_plan = |origin_x: f32| {
            let plan = serde_json::json!({
                "scene": "Yard", "key": "same-key", "fps": 30, "frames": 1, "place": "Yard", "origin": [origin_x, 0, 0], "yaw": 0,
                "beats": [], "sounds": [], "lamps": [],
                "props": [{"name": "Box_0", "mesh": "Cube", "material": "", "size": [1, 1, 1], "file": "Prop.bin", "frames": 2}],
                "cast": [{
                    "name": "Anna", "class": "Anna.Anna_C", "present": [0, 1], "viewer": false, "stays": false,
                    "clips": [{
                        "asset": "Walk", "part": "Body", "file": "Body.bin", "start": 0, "frames": 1, "fps": 30,
                        "names": ["root", "pelvis"], "offsets": [[0, 0, 0], [0, 0, 100]],
                        "takes": [{"asset": "/Game/Motion/Wave", "bones": ["pelvis"], "at": 0.0, "until": 1.0, "from": 0.0, "blend": 0.0, "loop": false}]
                    }]
                }]
            });
            std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
        };

        write_plan(0.0);
        let p1 = Plan::open(&folder.join("plan.json"), |_| Ok(Arc::clone(&empty_clip))).unwrap();
        assert_eq!(p1.external_body_clips(), ["/Game/Motion/Wave"]);

        // Same key with a changed origin must produce a different motion_sig.
        write_plan(100.0);
        let p2 = Plan::open(&folder.join("plan.json"), |_| Ok(Arc::clone(&empty_clip))).unwrap();
        assert_ne!(p1.motion_sig(), p2.motion_sig());

        // Modifying a local motion binary beside the plan must also change motion_sig.
        let mut altered = body_rows;
        altered.push(1.0);
        std::fs::write(folder.join("Body.bin"), altered.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        // Wait until reopening succeeds with matching length (same size rewrite with modified mtime).
        let body_rows_2: Vec<f32> = (0..2).flat_map(|_| [1.0f32; 14]).collect();
        std::fs::write(folder.join("Body.bin"), body_rows_2.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
        std::fs::File::options().write(true).open(folder.join("Body.bin")).unwrap().set_modified(future).unwrap();
        let p3 = Plan::open(&folder.join("plan.json"), |_| Ok(Arc::clone(&empty_clip))).unwrap();
        assert_ne!(p2.motion_sig(), p3.motion_sig());

        let _ = std::fs::remove_dir_all(&folder);
    }
}
