//! Read solved motion from `body.json` with its accompanying data, from `solved.json`, or from `face.json`.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{Human, Take, Touch};
use heaven_bake::axes;
use serde::Deserialize;
use serde_json::Value;

use super::{People, Source};

#[derive(Deserialize)]
struct Body {
    file: String,
    fps: f32,
    frames: usize,
    bones: Vec<String>,
    /// On whose bones it was solved.
    #[serde(default)]
    who: String,
    #[serde(default)]
    contacts: BTreeMap<String, Vec<Contact>>,
}

#[derive(Deserialize)]
struct Contact {
    heel: Option<[f32; 2]>,
    toe: Option<[f32; 2]>,
}

#[derive(Deserialize)]
struct Face {
    fps: f32,
    #[serde(default)]
    expression: BTreeMap<String, Vec<f32>>,
    #[serde(default)]
    corners: BTreeMap<String, Vec<f32>>,
    #[serde(default)]
    look: BTreeMap<String, Vec<f32>>,
    /// How far the head turned from its rest, as a rotation vector in degrees: X nods, Y tilts, Z looks to the side.
    #[serde(default)]
    head: Value,
}

/// `made` says on whose bones it was solved, for a file that does not say so itself.
pub fn read(path: &Path, mut about: Value, made: Option<&str>, people: &dyn People) -> Result<Source> {
    if let Some(who) = made {
        about["who"] = who.into();
    }
    if super::seen::is(&about) {
        let who = made.unwrap_or(people.default_person());
        let human = Human::of(&super::skeleton(&people.bones(who)?)?)?;
        return Ok(Source::Seen(super::Seen::of(about)?.take(&human)));
    }
    if about.get("bones").is_some() { body(path, serde_json::from_value(about)?, people).map(Source::Body) } else { face(serde_json::from_value(about)?) }
}

fn body(path: &Path, about: Body, people: &dyn People) -> Result<Take> {
    ensure!(!about.who.is_empty(), "set the recipe field `made` to the name of the skeleton used to solve the capture");
    let bytes = people.inputs().read(&path.with_file_name(&about.file)).with_context(|| format!("opening {} beside it", about.file))?;
    let values: Vec<f32> = bytes.chunks_exact(4).map(|it| f32::from_le_bytes([it[0], it[1], it[2], it[3]])).collect();
    let wide = 6 + 4 * about.bones.len();
    ensure!(about.frames > 0 && values.len() == wide * about.frames, "{} has another length than it says", about.file);
    let skeleton = Arc::new(super::skeleton(&people.bones(&about.who)?)?);
    let lift = people.lift(&about.who);
    let bones: Vec<Option<u16>> = about.bones.iter().map(|name| skeleton.find(name)).collect();
    let (root, hips) = (skeleton.find("root").context("no root")?, skeleton.find("pelvis").context("no hips")?);
    let poses = values
        .chunks_exact(wide)
        .map(|row| {
            let mut pose = skeleton.rest();
            for (bone, turn) in bones.iter().zip(row[6..].chunks_exact(4)) {
                if let Some(bone) = bone {
                    pose.bone(*bone).turn = axes::turn([turn[0], turn[1], turn[2], turn[3]]).normalize();
                }
            }
            // The height of her heels is in it, and everybody has their own.
            pose.bone(hips).at = axes::point([row[0], row[1], row[2]]) - Vec3::Z * lift;
            pose.bone(root).at = axes::point([row[3], row[4], row[5]]);
            pose
        })
        .collect();
    let mut take = Take::new(skeleton, about.fps, poses);
    take.touches = vec![Touch::NONE; about.frames];
    for (side, name) in ["l", "r"].into_iter().enumerate() {
        for contact in about.contacts.get(name).into_iter().flatten() {
            for (span, what) in [(contact.heel, Touch::HEEL[side]), (contact.toe, Touch::BALL[side])] {
                let Some([from, until]) = span else { continue };
                let frame = |second: f32| ((second * about.fps).round().max(0.0) as usize).min(about.frames);
                for touch in &mut take.touches[frame(from)..frame(until)] {
                    *touch = touch.with(what);
                }
            }
        }
    }
    if about.contacts.is_empty() {
        take.touches.clear();
    }
    Ok(take)
}

fn face(about: Face) -> Result<Source> {
    let mut curves: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    for (name, values) in [about.expression, about.corners, about.look].into_iter().flatten() {
        curves.insert(format!("CTRL_expressions_{name}"), values);
    }
    // An older solver wrote three angles by name, on the axes of one certain head.
    let head: Vec<[f32; 3]> = serde_json::from_value(about.head).unwrap_or_default();
    ensure!(!curves.is_empty() || !head.is_empty(), "no face in it");
    // It counts on Unreal's axes, where X points to her left, Y ahead and Z up.
    let head = head.iter().map(|turn| axes::turn(Quat::from_scaled_axis(Vec3::from(*turn) * std::f32::consts::PI / 180.0).to_array())).collect();
    Ok(Source::Face { fps: about.fps, curves, head })
}
