//! What has to happen to a recording before somebody can play it, as numbers in a file. Without a file the defaults count.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, ensure};
use heaven_anim::{BodyMass, Human, MuscleProfile, Report, Roles, Take, measure, physicalize, repair, retarget};
use serde::Deserialize;

use crate::{Controls, Inputs, People, Source, read};

/// An optional JSON recipe for fitting and joining motion clips.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recipe {
    pub about: String,
    /// A file, beside the recipe, below the project or whole, or a clip out of Unreal such as `/Game/Clips/A_Walk`.
    pub from: String,
    /// Which animation of a glTF with several. Without it the longest.
    pub animation: Option<String>,
    /// On whose bones a capture was solved, when the file does not say.
    pub made: Option<String>,
    /// Whose body it is fitted to. Everybody else can play it too.
    pub on: Option<String>,
    /// Seconds of the source.
    pub trim: Option<[f32; 2]>,
    /// 2 is twice as fast.
    pub speed: Option<f32>,
    pub mirror: bool,
    /// How many times a walk cycle repeats.
    pub rounds: Option<usize>,
    /// Degrees that the face comes up.
    pub head: Option<f32>,
    /// Seconds over which tremble goes away. A sharp stop stays sharp.
    pub calm: Option<f32>,
    /// Whether soles that stand are held in their place, and knees and hands above the ground.
    pub plant: Option<bool>,
    /// Whether the root goes along with somebody who walks. Without it a walk of more than a metre does.
    pub goes: Option<bool>,
    /// Experimental active muscle pass preset (`neutral`, `heavy_tired`, `light_tense`, `athletic`, `yielding`) run before foot planting.
    /// Well-suited to stance, lift, and upper-body motions; fast-travelling locomotion clips can lag behind horizontal root travel on softer presets.
    pub physicalize: Option<String>,
    /// The end runs into the beginning over this many seconds.
    #[serde(rename = "loop")]
    pub again: Option<f32>,
    /// What comes behind it, each with its own `blend` in seconds.
    pub then: Vec<Recipe>,
    pub blend: Option<f32>,
}

/// A clip with what was found while it was made.
pub struct Made {
    pub take: Take,
    pub human: Human,
    pub report: Option<Report>,
    /// How far each hand and foot is from where it was on the source, at worst, in metres.
    pub error: Option<[f32; 4]>,
    /// Degrees that the face points up in the middle of the take.
    pub head: f32,
}

/// The solver for bodies out of plain video lets every head hang this many degrees too low, all through a film.
const HANGS: f32 = 17.0;
/// Nobody holds the head like this through a whole take, in degrees.
const ODD: f32 = 22.0;
/// The solver for bodies also trembles.
const TREMBLE: f32 = 0.1;
/// No picture shows more than this.
const MOST: f32 = 60.0;

/// Default target skeleton name when neither [`Recipe::on`] nor [`People::default_person`] overrides it.
pub const ANYBODY: &str = "default";

/// Where a source is that a recipe names. A file that comes to lie in an earlier place later on makes the clip old too.
fn find(name: &str, beside: &Path, root: &Path, inputs: &Inputs) -> PathBuf {
    if let Some(rest) = name.strip_prefix("~/") {
        return PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest);
    }
    [beside.join(name), root.join(name)].into_iter().inspect(|path| inputs.note(path)).find(|path| path.exists()).unwrap_or_else(|| PathBuf::from(name))
}

impl Recipe {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_slice(&crate::inputs::bytes(path).with_context(|| format!("opening {}", path.display()))?)
            .with_context(|| format!("reading {}", path.display()))
    }

    /// Reads, fits and repairs it.
    pub fn make(&self, beside: &Path, root: &Path, controls: &Controls, people: &dyn People) -> Result<Made> {
        let who = self.on.as_deref().unwrap_or_else(|| people.default_person());
        let human = Human::of(&crate::skeleton(&people.bones(who)?)?)?;
        let (mut take, error) = self.part(&human, beside, root, controls, people)?;
        if !self.then.is_empty() {
            ensure!(take.poses.len() > 1, "part 1, {}, is a single picture, so nothing can come behind it. Look at its trim", self.from);
        }
        for (index, then) in self.then.iter().enumerate() {
            let named = |error| anyhow!("part {}, {}: {error}. Look at its trim", index + 2, then.from);
            let (next, _) = then.part(&human, beside, root, controls, people)?;
            repair::join(&mut take, &next, &human, then.blend.unwrap_or(0.3)).map_err(named)?;
        }
        // Only now is it known what was recorded, and feet have to stand through the joins too. So all of this comes behind them.
        let body = take.moved[usize::from(human.pelvis)];
        if body && let Some(preset) = self.physicalize.as_deref() {
            let profile = muscle_profile(preset)?;
            let mass = BodyMass::standard(&human);
            take = physicalize(&take, &human, &mass, profile);
        }
        if body && self.plant.unwrap_or(true) {
            repair::plant(&mut take, &human);
        }
        if let Some(blend) = self.again {
            repair::close(&mut take, &human, blend).map_err(|error| anyhow!("{}: {error}. Look at its trim", self.from))?;
        }
        if !body {
            return Ok(Made { head: 0.0, take, human, report: None, error: None });
        }
        Ok(Made { head: repair::head_pitch(&take, &human), report: Some(measure(&take, &human)), take, human, error })
    }

    /// One recording, before anything is joined to it.
    fn part(&self, human: &Human, beside: &Path, root: &Path, controls: &Controls, people: &dyn People) -> Result<(Take, Option<[f32; 4]>)> {
        ensure!(!self.from.is_empty(), "\"from\" says which file it comes from");
        let path = find(&self.from, beside, root, people.inputs());
        let source = if self.from.starts_with('/') && !path.exists() {
            exported(people.unreal(&self.from)?)
        } else {
            read(&path, self.animation.as_deref(), self.made.as_deref(), controls, people)?
        };
        // What a solver for one plain film gets wrong.
        let captured = matches!(source, Source::Body(_)) && path.extension().is_some_and(|it| it == "json");
        let (source, recorded) = match source {
            Source::Body(take) | Source::Seen(take) => (take, true),
            Source::Walk(stroll) => (stroll.take(human, self.rounds.unwrap_or(4), MOST), false),
            Source::Face { fps, curves, head } => {
                let take = self.cut(&face(human, fps, curves, &head));
                return Ok((if self.mirror { take.mirrored(&human.mirror, human.still.bones()) } else { take }, None));
            }
        };
        let mut source = self.cut(&source);
        let roles = Roles::of(&source.skeleton)?;
        if recorded {
            retarget::stand_up(&mut source, &roles)?;
        }
        let mut take = if recorded { retarget::retarget(&source, &roles, human) } else { source.clone() };
        let error = recorded.then(|| retarget::error(&source, &roles, human, &take));
        if self.mirror {
            take = take.mirrored(&human.mirror, human.still.bones());
        }
        if self.plant.unwrap_or(true) && recorded {
            repair::travel(&mut take, human);
            repair::ground(&mut take, human);
        }
        repair::calm(&mut take, self.calm.unwrap_or(if captured && recorded { TREMBLE } else { 0.0 }));
        let head = self.head.unwrap_or_else(|| match repair::head_pitch(&take, human) {
            _ if captured && recorded => HANGS,
            // Some skeletons rest with the face up, and then a whole recording looks at the floor.
            pitch if recorded && pitch.abs() > ODD => -pitch,
            _ => 0.0,
        });
        if head != 0.0 {
            repair::raise_head(&mut take, human, head);
        }
        if take.touches.is_empty() {
            repair::find_touches(&mut take, human);
        }
        let goes = self.goes.unwrap_or_else(|| repair::goes(&take, human));
        repair::root(&mut take, human, goes);
        Ok((take, error))
    }

    fn cut(&self, take: &Take) -> Take {
        let [from, until] = self.trim.unwrap_or_else(|| [repair::beginning(take), take.seconds()]);
        take.cut(from, until, self.speed.unwrap_or(1.0).max(0.01), take.fps.min(MOST))
    }
}

/// Resolve a named [`MuscleProfile`] preset for [`Recipe::physicalize`].
fn muscle_profile(name: &str) -> Result<MuscleProfile> {
    match name.to_ascii_lowercase().as_str() {
        "neutral" => Ok(MuscleProfile::neutral()),
        "heavy_tired" => Ok(MuscleProfile::heavy_tired()),
        "light_tense" => Ok(MuscleProfile::light_tense()),
        "athletic" => Ok(MuscleProfile::athletic()),
        "yielding" => Ok(MuscleProfile::yielding()),
        other => anyhow::bail!("unknown physicalize preset `{other}` (expected neutral, heavy_tired, light_tense, athletic or yielding)"),
    }
}

/// A face on a body that stands still.
/// A line that somebody speaks comes out of Unreal without a single bone, and then it is a face like that of a phone.
fn exported(take: Take) -> Source {
    if take.moved.contains(&true) || take.curves.is_empty() {
        Source::Body(take)
    } else {
        Source::Face { fps: take.fps, curves: take.curves, head: Vec::new() }
    }
}

fn face(human: &Human, fps: f32, curves: std::collections::BTreeMap<String, Vec<f32>>, head: &[glam::Quat]) -> Take {
    let frames = curves.values().map(Vec::len).max().unwrap_or(0).max(head.len()).max(1);
    let still = human.skeleton.rest();
    let poses = (0..frames)
        .map(|frame| {
            let mut pose = still.clone();
            let turn = head.get(frame).copied().unwrap_or(glam::Quat::IDENTITY);
            for (index, bone) in human.neck.iter().enumerate() {
                // Each bone carries on what the ones below it began.
                let posed = human.place(&pose);
                let share = glam::Quat::IDENTITY.slerp(turn, (index + 1) as f32 / human.neck.len() as f32);
                human.stand(&mut pose, &posed, *bone, share * human.still.bone(*bone).turn);
            }
            pose
        })
        .collect();
    let mut out = Take::new(Arc::clone(&human.skeleton), fps, poses);
    out.curves = curves;
    out.curves.values_mut().for_each(|values| values.resize(frames, 0.0));
    out.moved = (0..human.skeleton.len() as u16).map(|bone| !head.is_empty() && human.neck.contains(&bone)).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_that_moves_no_bone_is_a_face() {
        let bones = [("root", None), ("pelvis", Some(0))].map(|(name, parent)| heaven_asset::pack::Bone {
            name: name.into(),
            parent,
            rest: heaven_asset::pack::Place { at: [0.0; 3], turn: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] },
        });
        let skeleton = Arc::new(crate::skeleton(&bones).unwrap());
        let rest = skeleton.rest();
        let mut take = Take::new(skeleton, 30.0, vec![rest.clone(), rest]);
        take.moved = vec![false; 2];
        assert!(matches!(exported(take.clone()), Source::Body(_)), "nothing moves at all");
        take.curves.insert("CTRL_expressions_jawOpen".into(), vec![0.0, 1.0]);
        assert!(matches!(exported(take.clone()), Source::Face { fps: 30.0, .. }));
        take.moved[1] = true;
        assert!(matches!(exported(take), Source::Body(_)), "a body that also speaks stays a body");
    }
}
