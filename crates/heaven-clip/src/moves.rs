//! Load locomotion from `Motion/moves.json`, with optional movement styles and test courses.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use heaven_anim::{
    Human, Place, Pose, Stroll, Take, Touch, grasp, repair, retarget,
    walk::{Melt, Moves, Now, Round, Walker},
    whole::{self, Goal},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{Controls, Grips, People, Reach, Source, read, skeleton};

#[derive(Deserialize)]
struct File {
    /// Degrees that the arms of these recordings come closer to her sides.
    arms_in: f32,
    idle: String,
    walk: Ways,
    run: Ways,
    /// Whoever has another walk while a player steers him.
    #[serde(default)]
    own: BTreeMap<String, Own>,
}

#[derive(Deserialize)]
struct Own {
    walk: String,
    /// How far the hands are closed while walking and running, from 0 to 1.
    hands: [f32; 2],
}

/// One recording for each way somebody can go while she looks ahead.
#[derive(Deserialize)]
struct Ways {
    ahead: String,
    left: String,
    back: String,
    right: String,
}

fn json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&crate::inputs::bytes(path).with_context(|| format!("opening {}", path.display()))?)
        .with_context(|| format!("reading {}", path.display()))
}

/// The walk of her manner, mixed out of the recorded styles.
fn manner(who: &str, data: &Path) -> Result<Option<Stroll>> {
    let about: Value = json(&data.join(format!("Characters/{who}.json"))).unwrap_or_default();
    let manners: Value = json(&data.join("Motion/manners.json"))?;
    let like = |name: &str| manners[name]["walk"].get("like").cloned();
    let Some(like) = about["manner"].as_str().and_then(like).or_else(|| like("neutral")) else { return Ok(None) };
    let shares: BTreeMap<String, f32> = match like {
        Value::String(name) => [(name, 1.0)].into(),
        other => serde_json::from_value(other)?,
    };
    let parts = shares
        .iter()
        .map(|(style, share)| Ok((crate::walk::read(json(&data.join(format!("Motion/Walks/{style}.json")))?)?, *share)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Stroll::mixed(&parts))
}

/// Fit locomotion to a character. `data` is the directory containing `Motion/`.
pub fn moves(who: &str, data: &Path, people: &dyn People) -> Result<Moves> {
    let human = Human::of(&skeleton(&people.bones(who)?)?)?;
    let file: File = json(&data.join("Motion/moves.json"))?;
    let controls = Controls::default();
    let source = |name: &str| -> Result<Take> {
        let take = if name.starts_with('/') {
            people.unreal(name)?
        } else {
            match read(&data.join(name), None, None, &controls, people)? {
                Source::Body(take) | Source::Seen(take) => take,
                _ => anyhow::bail!("{name} has no body"),
            }
        };
        let mut take = retarget::onto(&take, &human)?;
        repair::travel(&mut take, &human);
        repair::ground(&mut take, &human);
        repair::arms_in(&mut take, &human, file.arms_in);
        Ok(take)
    };
    let round = |name: &str| Round::of(&source(name)?, &human).with_context(|| format!("a round of steps out of {name}"));
    let ways = |ways: &Ways| -> Result<[Round; 4]> { Ok([round(&ways.ahead)?, round(&ways.left)?, round(&ways.back)?, round(&ways.right)?]) };
    let (mut walk, mut run) = (ways(&file.walk)?, ways(&file.run)?);
    let mut keen = match file.own.get(who) {
        Some(own) => {
            let mut both = [walk.clone(), run.clone()];
            both[0][0] = round(&own.walk)?;
            for (rounds, hands) in both.iter_mut().zip(own.hands) {
                rounds.iter_mut().for_each(|it| grasp::curl(&human, &mut it.poses, hands));
            }
            Some(Box::new(both))
        }
        None => None,
    };
    if let Some(stroll) = manner(who, data)? {
        walk[0] = Round::of(&stroll.take(&human, 3, 60.0), &human).context("the walk of her manner")?;
    }
    let mut idle = source(&file.idle)?;
    repair::find_touches(&mut idle, &human);
    repair::root(&mut idle, &human, false);
    repair::plant(&mut idle, &human);
    repair::close(&mut idle, &human, 0.5)?;
    if let Some(trunk) = people.trunk(who) {
        repair::clear_trunk(&mut idle.poses, &human, &trunk);
        walk.iter_mut()
            .chain(&mut run)
            .chain(keen.iter_mut().flat_map(|it| it.iter_mut().flatten()))
            .for_each(|round| repair::clear_trunk(&mut round.poses, &human, &trunk));
    }
    let (leaps, low) = if keen.is_some() {
        crate::leaps::read(data, &human, people, people.trunk(who).as_ref()).map(|(leaps, low)| (Some(Box::new(leaps)), Some(Box::new(low))))?
    } else {
        (None, None)
    };
    Ok(Moves { keen, leaps, low, ..Moves::new(human, idle, walk, run, people.eyes(who)) })
}

/// Something to walk, step by step, so that a machine can measure it and somebody can look at it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Course {
    pub about: String,
    legs: Vec<Leg>,
    /// Boxes on the ground: a middle, a size and how high they are.
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub at: Vec2,
    pub size: Vec2,
    pub high: f32,
    /// How much higher it is at the end of its Y, for a slope.
    #[serde(default)]
    pub slope: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Leg {
    seconds: f32,
    /// Metres a second to the left and ahead of where she faces.
    #[serde(default)]
    speed: Vec2,
    /// Degrees to the left that she faces, and how fast that changes. Without a number she goes on facing as before.
    faces: Option<f32>,
    #[serde(default)]
    turns: f32,
    /// A point in the world she looks at.
    looks: Option<Vec3>,
    /// What she reaches for during this leg, on the axes of the world. It comes in over the first half second and goes again at the end.
    #[serde(default)]
    reaches: Vec<Reach>,
    /// A clip that takes her over for this leg, as a scene does. Afterwards she goes on by herself.
    scene: Option<String>,
}

/// Seconds in which somebody reaches for something and lets go of it.
const REACHES: f32 = 0.5;
/// Seconds in which a scene takes somebody over or lets her go.
const MELTS: f32 = 0.6;

impl Course {
    pub fn read(name: &str, data: &Path) -> Result<Self> {
        let mut all: BTreeMap<String, Value> = json(&data.join("Motion/courses.json"))?;
        let names = all.keys().filter(|it| *it != "about").cloned().collect::<Vec<_>>().join(", ");
        serde_json::from_value(all.remove(name).with_context(|| format!("there is no course {name}, but {names}"))?)
            .with_context(|| format!("the course {name}"))
    }

    pub fn ground(&self, at: Vec2) -> f32 {
        let on = |step: &Step| ((at - step.at).abs() - step.size / 2.0).max_element() <= 0.0;
        self.steps.iter().filter(|step| on(step)).map(|step| step.high + step.slope * ((at.y - step.at.y) / step.size.y + 0.5)).fold(0.0, f32::max)
    }

    /// Walks it at `fps` pictures a second. The root of every pose is in the world, and `gaze` has the numbers of her eyes.
    pub fn walk(&self, walker: &mut Walker, fps: f32, who: &str, data: &Path, people: &dyn People) -> Result<Take> {
        let trunk = &people.trunk(who);
        ensure!(!self.legs.is_empty(), "a course without legs");
        let (mut at, mut speed, mut faces) = (Vec2::ZERO, Vec2::ZERO, 0.0f32);
        let skeleton = walker.moves().human.skeleton.clone();
        let mut out = Take::new(skeleton.clone(), fps, Vec::new());
        let mut gaze: Vec<[f32; 8]> = Vec::new();
        let mut melt = Melt::default();
        let grips = if self.legs.iter().any(|leg| !leg.reaches.is_empty()) { Grips::open(data)? } else { Grips::default() };
        for leg in &self.legs {
            let goals = leg.reaches.iter().map(|it| it.goal(&grips)).collect::<Result<Vec<_>>>()?;
            if let Some(clip) = &leg.scene {
                let human = walker.moves().human.clone();
                let mut scene = retarget::onto(&people.unreal(clip)?, &human)?;
                repair::ground(&mut scene, &human);
                repair::find_touches(&mut scene, &human);
                repair::root(&mut scene, &human, false);
                if let Some(trunk) = trunk {
                    repair::clear_trunk(&mut scene.poses, &human, trunk);
                }
                repair::plant(&mut scene, &human);
                let stands = Place::new(at.extend(self.ground(at)), glam::Quat::from_rotation_z(faces));
                melt.begin(MELTS);
                for frame in 0..(leg.seconds * fps).round() as usize {
                    let mut pose = Pose::default();
                    scene.fill(frame as f32 / fps, &mut pose);
                    *pose.bone(human.root) = pose.bones()[usize::from(human.root)].within(&stands);
                    melt.pass(&human, 1.0 / fps, &mut pose);
                    gaze.push([0.0; 8]);
                    out.touches.push(if (frame as f32) < MELTS * fps { Touch::NONE } else { scene.touch(frame as f32 / fps) });
                    out.poses.push(pose);
                }
                // She goes on from where the scene left her, on the feet she has there.
                let last = out.poses.last().context("a scene without a frame")?;
                let stands = human.footing(&human.place(last));
                (at, speed) = (stands.at.truncate(), Vec2::ZERO);
                faces = heaven_anim::heading(stands.turn * heaven_anim::AHEAD);
                walker.take_over(last, &Now { at, speed, faces, looks: None }, &|at| self.ground(at));
                melt.begin(MELTS);
                continue;
            }
            faces = leg.faces.map_or(faces, |degrees| {
                // The short way around from where she faces now.
                let full = std::f32::consts::TAU;
                let off = (degrees.to_radians() - faces + full / 2.0).rem_euclid(full) - full / 2.0;
                faces + off
            });
            for frame in 0..(leg.seconds * fps).round() as usize {
                faces += leg.turns.to_radians() / fps;
                let wanted = glam::Mat2::from_angle(faces) * Vec2::new(leg.speed.x, -leg.speed.y);
                // Legs and shoes give nobody more than this. The controls of a game should not either.
                let most = if wanted.length() > 2.0 || speed.length() > 2.0 { 6.5 } else { 4.5 } / fps;
                speed += (wanted - speed).clamp_length_max(most);
                at += speed / fps;
                let now = Now { at, speed, faces, looks: leg.looks.map(|at| (at, 1.0)) };
                let mut pose = Pose::default();
                walker.step(&now, &|at| self.ground(at), 1.0 / fps, &mut pose);
                if !goals.is_empty() {
                    let second = frame as f32 / fps;
                    let much = (second / REACHES).min((leg.seconds - second) / REACHES).clamp(0.0, 1.0);
                    let much = much * much * (3.0 - 2.0 * much);
                    let now: Vec<Goal> = goals.iter().map(|goal| Goal { much, ..*goal }).collect();
                    let human = &walker.moves().human;
                    let mut posed = human.place(&pose);
                    whole::meet(human, &mut pose, &mut posed, &now);
                }
                let melts = melt.melts();
                melt.pass(&walker.moves().human, 1.0 / fps, &mut pose);
                let moves = walker.moves();
                gaze.push(leg.looks.map_or([0.0; 8], |at| moves.eyes.aim(&moves.human, walker.posed(), at)));
                out.poses.push(pose);
                out.touches.push(if melts { Touch::NONE } else { walker.touch() });
            }
        }
        for (index, name) in heaven_anim::walk::AIMS.iter().enumerate() {
            out.curves.insert((*name).to_owned(), gaze.iter().map(|row| row[index]).collect());
        }
        Ok(out)
    }
}
