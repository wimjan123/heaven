//! What there is to look at: a scene of this crate that somebody works out, or one that was worked out before and saved.
//!
//! A saved one is JSON with the bones, the motion and the things in it, so whoever has only that file sees and measures the same.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Place, Pose, Skeleton, Take, Touch,
    anatomy::Limits,
    clasp::{Between, Clasped, Spot, Worn},
    handling::{Grasped, HandlingReport, Moments, Scene as Measured, Sheathed, World, measure_between},
    hinge::{Click, Event},
    hold::Grip,
    mannequin,
    prop::{Mark, Marks, Parent, PropTrack, Props, Span},
};
use heaven_asset::{Contact, Ground, Grounds, Prop, prop::Sheet};
use heaven_clip::scene::{Acted, Bodies, Budget, Played, Scene, Snapped, play};
use serde::{Deserialize, Serialize};

/// A scene that was worked out.
pub struct Case {
    pub name: String,
    pub played: Played,
}

pub fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes")
}

/// The names of all scenes of this crate.
pub fn names() -> Result<Vec<String>> {
    let mut all = Vec::new();
    for file in std::fs::read_dir(folder())? {
        let path = file?.path();
        if path.extension().is_some_and(|it| it == "json") {
            all.extend(path.file_stem().map(|it| it.to_string_lossy().into_owned()));
        }
    }
    all.sort();
    Ok(all)
}

/// Everybody is the same mannequin, unless her name begins with one of these: so many metres tall, and with hands that are this many times
/// as large as they would be for that.
const SIZES: [(&str, f32, f32); 2] = [("small", 1.52, 0.95), ("large", 1.88, 1.06)];

struct Mannequins;

impl Bodies for Mannequins {
    fn human(&self, who: &str) -> Result<Human> {
        let size = SIZES.iter().find(|it| who.starts_with(it.0));
        Ok(size.map_or_else(mannequin::human, |(_, tall, hands)| mannequin::sized(*tall, *hands)))
    }
}

/// Works a scene out. This is the only place that knows the solver. A draft, because the gate judges the faults itself.
fn work_out(scene: &Scene) -> Result<Played> {
    play(scene, &Mannequins, &Budget::draft())
}

impl Case {
    pub fn open(name: &str) -> Result<Self> {
        let path = folder().join(format!("{name}.json"));
        ensure!(path.is_file(), "there is no scene {name}, but {}", names()?.join(", "));
        let played = work_out(&Scene::open(&path)?).with_context(|| format!("working out {name}"))?;
        played.check()?;
        Ok(Self { name: name.into(), played })
    }

    /// The name of a place on a prop.
    pub fn anchor(&self, grasp: &Grasped) -> &str {
        self.played.props.sheet(grasp.prop).name_of_anchor(grasp.anchor)
    }

    /// What the ground is made of, when it gives way.
    pub fn gives(&self) -> Result<Option<Ground>> {
        let find = |name: &String| Grounds::open(&heaven_render::engine_assets_dir().join("grounds.json"))?.find(name);
        self.played.ground.as_ref().map(find).transpose()
    }

    /// Every number, also for things that lie, slide or fall by themselves.
    pub fn measure(&self) -> Result<(HandlingReport, Moments)> {
        let it = &self.played;
        let people: Vec<_> = it.people.iter().map(|it| (&it.human, &it.take, it.marks)).collect();
        let limits: Vec<_> = it.people.iter().map(|it| it.limits).collect();
        let gives = self.gives()?;
        let scene = Measured { people: &people, props: &it.props, grasps: &it.grasps, sheathed: &it.sheathed, limits: &limits };
        let between = Between { clasps: &it.clasps, worn: &it.worn };
        Ok(measure_between(&scene, Some(&World { ground: it.height, under: None, gives, contacts: &it.contacts }), &between))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_vec(&Saved::of(self)?)?).with_context(|| format!("writing {}", path.display()))
    }

    pub fn read(path: &Path) -> Result<Self> {
        let read = || -> Result<Self> { serde_json::from_str::<Saved>(&std::fs::read_to_string(path)?)?.into_case(path) };
        read().with_context(|| format!("reading {}", path.display()))
    }
}

type Seven = [f32; 7];

fn seven(it: &Place) -> Seven {
    let ([x, y, z], [a, b, c, w]) = (it.at.to_array(), it.turn.to_array());
    [x, y, z, a, b, c, w]
}

fn placed([x, y, z, a, b, c, w]: Seven) -> Place {
    Place::new(Vec3::new(x, y, z), Quat::from_xyzw(a, b, c, w))
}

#[derive(Serialize, Deserialize)]
struct Saved {
    about: String,
    fps: f32,
    seconds: f32,
    ground: Option<String>,
    #[serde(default)]
    height: f32,
    #[serde(default)]
    faults: Vec<String>,
    people: Vec<SavedPerson>,
    props: Vec<SavedProp>,
    grasps: Vec<SavedGrasp>,
    #[serde(default)]
    clasps: Vec<SavedClasp>,
    sheathed: Vec<SavedSheath>,
    contacts: Vec<Contact>,
    snaps: Vec<SavedSnap>,
}

#[derive(Serialize, Deserialize)]
struct SavedPerson {
    name: String,
    bones: Vec<(String, Option<u16>, Seven)>,
    mouth: Vec3,
    limits: Limits,
    poses: Vec<Vec<Seven>>,
    /// What of her rests on the ground in each frame, as [`Touch`] has it.
    #[serde(default)]
    touches: Vec<u8>,
    #[serde(default)]
    worn: Worn,
}

#[derive(Serialize, Deserialize)]
struct SavedProp {
    name: String,
    is: Sheet,
    spans: Vec<(SavedParent, usize, Vec<Seven>)>,
    joints: Vec<Vec<f32>>,
    pieces: Vec<Vec<Seven>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedParent {
    World,
    Prop(usize, Option<String>),
    Hand(usize, usize),
    Mouth(usize),
    Head(usize),
    Chest(usize),
    Hips(usize),
    Foot(usize, usize),
}

#[derive(Serialize, Deserialize)]
struct SavedGrasp {
    who: usize,
    side: usize,
    prop: usize,
    anchor: String,
    grip: Grip,
    from: f32,
    until: f32,
    rolls: bool,
}

#[derive(Serialize, Deserialize)]
struct SavedClasp {
    who: usize,
    side: usize,
    whose: usize,
    spot: Spot,
    grip: Grip,
    from: f32,
    until: f32,
}

#[derive(Serialize, Deserialize)]
struct SavedSheath {
    prop: usize,
    tail: String,
    carrier: usize,
    slot: String,
    until: f32,
}

#[derive(Serialize, Deserialize)]
struct SavedSnap {
    prop: usize,
    joint: usize,
    second: f32,
    speed: f32,
    what: String,
}

const EVENTS: [(Event, &str); 3] = [(Event::Over, "over"), (Event::End, "end"), (Event::Bounce, "bounce")];

impl Saved {
    fn of(case: &Case) -> Result<Self> {
        let it = &case.played;
        let people = it
            .people
            .iter()
            .enumerate()
            .map(|(who, it)| {
                let skeleton = &it.human.skeleton;
                let rest = skeleton.rest();
                let bones =
                    (0..skeleton.len()).map(|bone| (skeleton.names()[bone].clone(), skeleton.parent(bone as u16), seven(&rest.bones()[bone]))).collect();
                SavedPerson {
                    name: it.name.clone(),
                    bones,
                    mouth: it.marks.mouth,
                    limits: it.limits,
                    poses: it.take.poses.iter().map(|pose| pose.bones().iter().map(seven).collect()).collect(),
                    touches: it.take.touches.iter().map(|it| it.0).collect(),
                    worn: case.played.worn.get(who).copied().unwrap_or_default(),
                }
            })
            .collect();
        let mut props = Vec::new();
        for (index, name) in it.names.iter().enumerate() {
            let (prop, track) = (it.props.sheet(index), it.props.track(index));
            let part = |id: usize, of: &Prop| of.joints().iter().find(|it| it.index() == id).map(|it| of.name_of(*it).to_owned());
            let parent = |parent: Parent| match parent {
                Parent::World => SavedParent::World,
                Parent::Prop(other, joint) => SavedParent::Prop(other, joint.and_then(|joint| part(joint.index(), it.props.sheet(other)))),
                Parent::Hand(who, side) => SavedParent::Hand(who, side),
                Parent::Mark(who, Mark::Mouth) => SavedParent::Mouth(who),
                Parent::Mark(who, Mark::Head) => SavedParent::Head(who),
                Parent::Mark(who, Mark::Chest) => SavedParent::Chest(who),
                Parent::Mark(who, Mark::Hips) => SavedParent::Hips(who),
                Parent::Mark(who, Mark::Foot(side)) => SavedParent::Foot(who, side),
            };
            let (mut joints, mut pieces) = (Vec::new(), Vec::new());
            // A track keeps its rows to itself, so they come out of how the thing is in each frame.
            for frame in (0..track.frames()).filter(|_| !prop.joints().is_empty() || prop.is_limp()) {
                let pose = &it.at(frame as f32 / track.fps()).props[index];
                if !prop.joints().is_empty() {
                    joints.push(pose.joints.clone());
                }
                if prop.is_limp() && !pose.pieces.is_empty() {
                    pieces.push(pose.pieces.iter().map(|it| seven(&it.against(&pose.place))).collect());
                }
            }
            props.push(SavedProp {
                name: name.clone(),
                is: prop.sheet().clone(),
                spans: track.spans().iter().map(|it| (parent(it.parent), it.first, it.places.iter().map(seven).collect())).collect(),
                joints,
                pieces,
            });
        }
        let grasps = it
            .grasps
            .iter()
            .map(|g| {
                let anchor = case.anchor(g).to_owned();
                SavedGrasp { who: g.who, side: g.side, prop: g.prop, anchor, grip: g.grip, from: g.from, until: g.until, rolls: g.rolls }
            })
            .collect();
        let clasps = it.clasps.iter();
        let clasps =
            clasps.map(|c| SavedClasp { who: c.who, side: c.side, whose: c.whose, spot: c.spot, grip: c.grip, from: c.from, until: c.until }).collect();
        let sheathed = it
            .sheathed
            .iter()
            .map(|s| {
                let (tail, slot) = (it.props.sheet(s.prop).name_of_anchor(s.tail), it.props.sheet(s.carrier).name_of_slot(s.slot));
                SavedSheath { prop: s.prop, tail: tail.into(), carrier: s.carrier, slot: slot.into(), until: s.until }
            })
            .collect();
        let what = |event: Event| EVENTS.iter().find(|it| it.0 == event).map_or("end", |it| it.1).to_owned();
        let snaps = it
            .snaps
            .iter()
            .map(|s| SavedSnap { prop: s.prop, joint: s.joint, second: s.click.second, speed: s.click.speed, what: what(s.click.what) })
            .collect();
        Ok(Self {
            about: it.about.clone(),
            fps: it.fps,
            seconds: it.seconds,
            ground: it.ground.clone(),
            height: it.height,
            faults: it.faults.clone(),
            people,
            props,
            grasps,
            clasps,
            sheathed,
            contacts: it.contacts.clone(),
            snaps,
        })
    }

    fn into_case(self, path: &Path) -> Result<Case> {
        let mut people = Vec::new();
        let worn = self.people.iter().map(|it| it.worn).collect();
        for it in self.people {
            let names = it.bones.iter().map(|it| it.0.clone()).collect();
            let skeleton = Skeleton::new(names, it.bones.iter().map(|it| it.1).collect(), it.bones.iter().map(|it| placed(it.2)).collect())?;
            let human = Human::of(&skeleton)?;
            ensure!(!it.poses.is_empty() && it.poses.iter().all(|pose| pose.len() == human.skeleton.len()), "a pose of {} misses bones", it.name);
            let poses = it.poses.into_iter().map(|pose| Pose::new(pose.into_iter().map(placed).collect())).collect();
            let mut take = Take::new(human.skeleton.clone(), self.fps, poses);
            ensure!(it.touches.is_empty() || it.touches.len() == take.poses.len(), "{} does not say in every frame what touches the ground", it.name);
            take.touches = it.touches.into_iter().map(Touch).collect();
            people.push(Acted { name: it.name, report: heaven_anim::measure(&take, &human), take, human, marks: Marks { mouth: it.mouth }, limits: it.limits });
        }
        let props: Vec<Arc<Prop>> = self.props.iter().map(|it| Ok(Arc::new(Prop::try_from(it.is.clone())?))).collect::<Result<_>>()?;
        let person = |who: usize| if who < people.len() { Ok(who) } else { bail!("there is no person {who}") };
        let mut tracks = Vec::new();
        let mut names = Vec::new();
        for it in self.props {
            let mut spans = Vec::new();
            for (parent, first, places) in it.spans {
                let parent = match parent {
                    SavedParent::World => Parent::World,
                    SavedParent::Prop(other, part) => {
                        let prop = props.get(other).with_context(|| format!("there is no thing {other}"))?;
                        Parent::Prop(other, part.map(|part| prop.joint(&part)).transpose()?)
                    }
                    SavedParent::Hand(who, side) => Parent::Hand(person(who)?, side.min(1)),
                    SavedParent::Mouth(who) => Parent::Mark(person(who)?, Mark::Mouth),
                    SavedParent::Head(who) => Parent::Mark(person(who)?, Mark::Head),
                    SavedParent::Chest(who) => Parent::Mark(person(who)?, Mark::Chest),
                    SavedParent::Hips(who) => Parent::Mark(person(who)?, Mark::Hips),
                    SavedParent::Foot(who, side) => Parent::Mark(person(who)?, Mark::Foot(side.min(1))),
                };
                spans.push(Span { parent, first, places: places.into_iter().map(placed).collect() });
            }
            let pieces = it.pieces.into_iter().map(|row| row.into_iter().map(placed).collect()).collect();
            tracks.push(PropTrack::new(self.fps, spans, it.joints, pieces).with_context(|| it.name.clone())?);
            names.push(it.name);
        }
        let prop = |index: usize| props.get(index).with_context(|| format!("there is no thing {index}"));
        let grasps = self
            .grasps
            .into_iter()
            .map(|g| {
                let anchor = prop(g.prop)?.anchor(&g.anchor)?;
                Ok(Grasped { who: person(g.who)?, side: g.side.min(1), prop: g.prop, anchor, grip: g.grip, from: g.from, until: g.until, rolls: g.rolls })
            })
            .collect::<Result<_>>()?;
        let clasps = self
            .clasps
            .into_iter()
            .map(|c| {
                let (who, whose) = (person(c.who)?, person(c.whose)?);
                ensure!(c.spot.arm().is_none_or(|it| it < 2), "nobody has a third arm");
                Ok(Clasped { who, side: c.side.min(1), whose, spot: c.spot, grip: c.grip, from: c.from, until: c.until })
            })
            .collect::<Result<_>>()?;
        let sheathed = self
            .sheathed
            .into_iter()
            .map(|s| {
                let (tail, slot) = (prop(s.prop)?.anchor(&s.tail)?, prop(s.carrier)?.slot(&s.slot)?);
                Ok(Sheathed { prop: s.prop, tail, carrier: s.carrier, slot, until: s.until })
            })
            .collect::<Result<_>>()?;
        let what = |name: &str| EVENTS.iter().find(|it| it.1 == name).map(|it| it.0).with_context(|| format!("nothing that snaps is called {name}"));
        let snaps = self
            .snaps
            .into_iter()
            .map(|s| Ok(Snapped { prop: s.prop, joint: s.joint, click: Click { second: s.second, what: what(&s.what)?, speed: s.speed } }))
            .collect::<Result<_>>()?;
        let played = Played {
            about: self.about,
            fps: self.fps,
            seconds: self.seconds,
            people,
            names,
            props: Props::new(props.clone().into_iter().zip(tracks).collect())?,
            grasps,
            clasps,
            worn,
            sheathed,
            contacts: self.contacts,
            snaps,
            ground: self.ground,
            height: self.height,
            faults: self.faults,
        };
        played.check()?;
        Ok(Case { name: path.file_stem().map_or_else(|| "played".into(), |it| it.to_string_lossy().into_owned()), played })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_saved_is_the_same_when_somebody_reads_it() {
        let case = Case::open("pinch_from_box").unwrap();
        let path = std::env::temp_dir().join(format!("heaven-bench-{}.json", std::process::id()));
        case.save(&path).unwrap();
        let again = Case::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((&again.played.names, again.anchor(&again.played.grasps[1])), (&case.played.names, "neck"));
        let (one, other) = (case.measure().unwrap().0, again.measure().unwrap().0);
        assert_eq!(one, other);
        let [a, b] = [&case, &again].map(|it| &it.played.people[0]);
        assert_eq!((&a.take.touches, a.report.slide), (&b.take.touches, b.report.slide));
    }
}
