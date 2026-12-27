//! Read jump, fall and landing clips from `Motion/leaps.json`.

use std::path::Path;

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_anim::{
    Human, Place, Take, grasp, repair, retarget,
    walk::{Eases, Leaps, Low, Round, Vaults},
};
use serde::Deserialize;

use crate::People;

#[derive(Deserialize)]
struct File {
    clips: Clips,
    pose: Shape,
}

#[derive(Deserialize)]
struct Clips {
    jump: Clip,
    fall: Clip,
    land: Clip,
    climb: Vault,
    low: Under,
}

/// Somebody who gets onto an edge: how far ahead of the middle of the recording that is, and how high.
#[derive(Deserialize)]
struct Vault {
    from: String,
    edge: f32,
    high: f32,
    on: f32,
    until: f32,
}

/// Crouching: how he waits, and one recording for each way he can go.
#[derive(Deserialize)]
struct Under {
    idle: String,
    ahead: String,
    left: String,
    back: String,
    right: String,
    up: f32,
}

#[derive(Deserialize)]
struct Clip {
    from: String,
    /// A second at which a foot is on the ground.
    stands: Option<f32>,
    leaves: Option<f32>,
}

#[derive(Deserialize)]
struct Shape {
    hands: f32,
    winds: f32,
    reaches: f32,
    melts: f32,
    eases: [f32; 2],
    deepest: f32,
}

fn hips(take: &Take, human: &Human, frame: usize) -> f32 {
    human.hips(&human.place(&take.poses[frame])).z
}

/// Fit the clips to a skeleton. `data` is the directory containing `Motion/`.
pub(crate) fn read(data: &Path, human: &Human, people: &dyn People, trunk: Option<&repair::Trunk>) -> Result<(Leaps, Low)> {
    let path = data.join("Motion/leaps.json");
    let File { clips, pose } = serde_json::from_slice(&crate::inputs::bytes(&path)?).with_context(|| path.display().to_string())?;
    let source = |clip: &Clip| -> Result<Take> {
        let mut take = retarget::onto(&people.unreal(&clip.from)?, human)?;
        // His root stays on the ground below where the recording has its own.
        for pose in &mut take.poses {
            let root = pose.bones()[usize::from(human.root)];
            let hips = pose.bones()[usize::from(human.pelvis)].within(&root);
            *pose.bone(human.root) = Place::HERE;
            *pose.bone(human.pelvis) = hips;
        }
        if let Some(second) = clip.stands {
            let frame = ((second * take.fps).round() as usize).min(take.poses.len() - 1);
            let posed = human.place(&take.poses[frame]);
            let low = [0, 1].iter().flat_map(|side| human.sole(&posed, *side)).map(|it| it.z).fold(f32::MAX, f32::min);
            take.poses.iter_mut().for_each(|pose| human.shift(pose, Vec3::NEG_Z * low));
        }
        grasp::curl(human, &mut take.poses, pose.hands);
        if let Some(trunk) = trunk {
            repair::clear_trunk(&mut take.poses, human, trunk);
        }
        Ok(take)
    };
    let both = |take: Take| {
        let other = take.mirrored(&human.mirror, human.still.bones());
        [take, other]
    };
    let (jump, mut fall, land) = (source(&clips.jump)?, source(&clips.fall)?, source(&clips.land)?);
    let up = hips(&jump, human, jump.poses.len() - 1) - hips(&fall, human, 0);
    fall.poses.iter_mut().for_each(|pose| human.shift(pose, Vec3::Z * up));
    let climb = source(&Clip { from: clips.climb.from.clone(), stands: Some(0.0), leaves: None })?;
    let vaults = Vaults { take: both(climb), edge: clips.climb.edge, high: clips.climb.high, on: clips.climb.on, until: clips.climb.until };
    let Shape { winds, reaches, melts, eases, deepest, .. } = pose;
    let under = |name: &str| -> Result<Take> {
        let mut take = retarget::onto(&people.unreal(name)?, human)?;
        repair::travel(&mut take, human);
        repair::ground(&mut take, human);
        grasp::curl(human, &mut take.poses, pose.hands);
        if let Some(trunk) = trunk {
            repair::clear_trunk(&mut take.poses, human, trunk);
        }
        Ok(take)
    };
    let round = |name: &str| Round::of(&under(name)?, human).with_context(|| format!("a round of steps out of {name}"));
    let mut idle = under(&clips.low.idle)?;
    // Below him, and not below his hips, which are behind his feet.
    for pose in &mut idle.poses {
        let hips = pose.bones()[usize::from(human.pelvis)].within(&pose.bones()[usize::from(human.root)]);
        *pose.bone(human.root) = Place::HERE;
        *pose.bone(human.pelvis) = hips;
    }
    repair::close(&mut idle, human, 0.4)?;
    let low = Low::new(human, idle, [round(&clips.low.ahead)?, round(&clips.low.left)?, round(&clips.low.back)?, round(&clips.low.right)?], clips.low.up);
    Ok((
        Leaps {
            jump: both(jump),
            fall: both(fall),
            land: both(land),
            vaults,
            leaves: clips.jump.leaves.unwrap_or(0.0),
            eases: Eases { winds, reaches, melts, eases, deepest },
        },
        low,
    ))
}
