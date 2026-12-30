//! Motion out of any tool, put on somebody and repaired, in one kind of file.
//!
//! The readers put everything on our axes but keep the skeleton and the proportions of the source. A [`Recipe`] then says on
//! whom it goes and what has to be repaired, and `heaven_anim` does that. A [`People`] knows everybody's bones.

#![forbid(unsafe_code)]

mod bvh;
mod capture;
pub mod continuity;
mod face;
mod gltf;
mod inputs;
mod laid;
mod leaps;
mod moves;
mod reach;
mod recipe;
pub mod release;
pub mod scene;
pub mod score;
mod seen;
pub mod sheet;
mod shelf;
pub mod solve;
pub mod studio;
mod walk;

use std::{collections::BTreeMap, path::Path, process::Command, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{Place, Skeleton, Stroll, Take, Touch};
use heaven_asset::{blob::Writer, pack};

pub use face::Controls;
pub use inputs::{Files, Inputs, State};
pub use laid::Laid;
pub use moves::{Course, Step, moves};
pub use reach::{Grip, Grips, Reach, part};
pub use recipe::{ANYBODY, Made, Recipe};
pub use score::{Beat, Carry, CompiledScore, Contact, FramePlan, Prop, Score, StyleProfile};
pub use seen::Seen;
pub use shelf::{Kept, Lying, Named, Shelf};
pub use solve::{Solved, solve_score};

/// What a file held.
pub enum Source {
    Body(Take),
    /// A body out of the films of a recording, which is right about the head and about which foot stands.
    Seen(Take),
    /// A walk cycle that can be fitted to any body.
    Walk(Stroll),
    /// Only the numbers of a face. Its body stays as it is.
    Face {
        fps: f32,
        curves: BTreeMap<String, Vec<f32>>,
        head: Vec<Quat>,
    },
}

/// Who there is.
pub trait People {
    /// Everything that was opened, here and by the readers of recordings.
    fn inputs(&self) -> &Inputs;
    /// The bones of somebody at rest.
    fn bones(&self, who: &str) -> Result<Vec<pack::Bone>>;
    /// How many metres the heels of somebody lift the feet, which stay flat in the skeleton.
    fn lift(&self, who: &str) -> f32;
    /// Where the eyes of somebody are and how far they go, when that was measured.
    fn eyes(&self, who: &str) -> heaven_anim::walk::Eyes;
    /// Half of how wide and deep her trunk is, when that was measured.
    fn trunk(&self, who: &str) -> Option<heaven_anim::repair::Trunk>;
    /// Default character name used when a recipe omits `on`.
    fn default_person(&self) -> &str {
        ANYBODY
    }
    /// A clip out of Unreal with the skeleton it was made on, by its name such as `/Game/Clips/A_Walk`.
    fn unreal(&self, name: &str) -> Result<Take>;
}

/// Most tools have X to the left, Y up and Z ahead. We have X to the left, Z up and look along minus Y.
fn upright(at: Vec3) -> Vec3 {
    Vec3::new(at.x, -at.z, at.y)
}

fn upright_turn(turn: Quat) -> Quat {
    Quat::from_xyzw(turn.x, -turn.z, turn.y, turn.w)
}

/// A skeleton whose parents may come after their children, in the order we need. Also says where each bone went.
fn sorted(names: &[String], parents: &[Option<usize>], rest: &[Place]) -> Result<(Skeleton, Vec<usize>)> {
    let mut order: Vec<usize> = Vec::with_capacity(names.len());
    let mut placed = vec![None; names.len()];
    while order.len() < names.len() {
        let before = order.len();
        for bone in 0..names.len() {
            if placed[bone].is_none() && parents[bone].is_none_or(|parent| placed[parent].is_some()) {
                placed[bone] = Some(order.len() as u16);
                order.push(bone);
            }
        }
        ensure!(order.len() > before, "the bones hang on each other in a circle");
    }
    let skeleton = Skeleton::new(
        order.iter().map(|bone| names[*bone].clone()).collect(),
        order.iter().map(|bone| parents[*bone].and_then(|parent| placed[parent])).collect(),
        order.iter().map(|bone| rest[*bone]).collect(),
    )?;
    Ok((skeleton, order))
}

/// Read BVH, glTF, FBX, a solved capture, a phone recording or a baked clip.
/// `wanted` selects an animation. `made` identifies the skeleton used to solve the capture.
pub fn read(path: &Path, wanted: Option<&str>, made: Option<&str>, controls: &Controls, people: &dyn People) -> Result<Source> {
    let kind = path.extension().and_then(|it| it.to_str()).unwrap_or_default().to_ascii_lowercase();
    people.inputs().note(path);
    match kind.as_str() {
        "bvh" => Ok(Source::Body(bvh::read(&std::fs::read_to_string(path).with_context(|| format!("opening {}", path.display()))?)?)),
        "glb" | "gltf" => gltf::read(path, wanted, controls, people.inputs()),
        "fbx" => fbx(path, controls, people.inputs()),
        "csv" => face::phone(&std::fs::read_to_string(path)?, controls),
        "json" => {
            let text = std::fs::read(path).with_context(|| format!("opening {}", path.display()))?;
            let about: serde_json::Value = serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))?;
            if about.get("stride").is_some() { walk::read(about).map(Source::Walk) } else { capture::read(path, about, made, people) }
        }
        "heav" => Ok(Source::Body(open(path)?)),
        _ => bail!("{} is no motion we know: BVH, glTF, FBX, a capture (body.json or face.json), a CSV of Live Link Face or a clip", path.display()),
    }
    .with_context(|| format!("reading {}", path.display()))
}

/// Blender knows every kind of FBX. It writes the same motion as glTF.
fn fbx(path: &Path, controls: &Controls, inputs: &Inputs) -> Result<Source> {
    const SCRIPT: &str = "import bpy, sys\n\
        source, target = sys.argv[sys.argv.index('--') + 1:]\n\
        bpy.ops.wm.read_factory_settings(use_empty=True)\n\
        bpy.ops.import_scene.fbx(filepath=source, automatic_bone_orientation=False)\n\
        action = max(bpy.data.actions, key=lambda it: it.frame_range[1] - it.frame_range[0])\n\
        scene = bpy.context.scene\n\
        scene.frame_start, scene.frame_end = int(action.frame_range[0]), int(action.frame_range[1] + .999)\n\
        bpy.ops.export_scene.gltf(filepath=target, export_format='GLB', export_yup=True, export_animations=True, export_animation_mode='SCENE', export_force_sampling=True, export_materials='NONE', export_morph_animation=True, export_optimize_animation_size=False)\n";
    // What is on its way to a clip of a real person stays with the recordings as well.
    let work = if inputs.private(path) { inputs.results().join("Work") } else { std::env::temp_dir() };
    std::fs::create_dir_all(&work)?;
    let target = work.join(format!("heaven-fbx-{}.glb", std::process::id()));
    let out = Command::new("blender")
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python-expr", SCRIPT, "--"])
        .args([path, target.as_path()])
        .output()
        .context("FBX needs Blender")?;
    // It is gone again before anybody asks, so it is not one of the inputs.
    let made = if out.status.success() {
        gltf::read(&target, None, controls, &Inputs::default())
    } else {
        Err(anyhow::anyhow!("Blender could not read it: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or_default()))
    };
    let _ = std::fs::remove_file(&target);
    made
}

/// A skeleton as it lies in a file.
pub fn skeleton(bones: &[pack::Bone]) -> Result<Skeleton> {
    Skeleton::new(
        bones.iter().map(|bone| bone.name.clone()).collect(),
        bones.iter().map(|bone| bone.parent).collect(),
        bones.iter().map(|bone| from_pack(&bone.rest)).collect(),
    )
}

fn from_pack(place: &pack::Place) -> Place {
    Place { at: Vec3::from(place.at), turn: Quat::from_array(place.turn), scale: Vec3::from(place.scale) }
}

/// A clip as somebody plays it. `bones` is the skeleton for a clip that does not bring its own, such as one out of Unreal.
pub fn take(clip: &pack::Clip, bones: Option<&[pack::Bone]>) -> Result<Take> {
    let track = &clip.track;
    let rest = if track.rest.is_empty() { bones.with_context(|| format!("{} does not say on which skeleton it was made", track.source))? } else { &track.rest };
    let skeleton = Arc::new(skeleton(rest)?);
    let frames = track.frames as usize;
    let rows: Vec<(u16, usize)> = track.bones.iter().enumerate().filter_map(|(row, name)| Some((skeleton.find(name)?, row * frames))).collect();
    let (places, turns) = (clip.places(), clip.turns());
    let poses = (0..frames)
        .map(|frame| {
            let mut pose = skeleton.rest();
            for (bone, row) in &rows {
                *pose.bone(*bone) = Place::new(Vec3::from(places[row + frame]), Quat::from_array(turns[row + frame]).normalize());
            }
            pose
        })
        .collect();
    let mut out = Take::new(skeleton, track.fps, poses);
    out.curves = track.curves.iter().enumerate().map(|(index, name)| (name.clone(), clip.curve(index).to_vec())).collect();
    out.moved = (0..out.skeleton.len() as u16).map(|bone| rows.iter().any(|(row, _)| *row == bone)).collect();
    out.touches = clip.touches().iter().map(|touch| Touch(*touch)).collect();
    Ok(out)
}

/// Opens a clip that was saved with its own skeleton.
pub fn open(path: &Path) -> Result<Take> {
    take(&pack::Clip::open(path)?, None)
}

/// Writes motion with the skeleton it was made on, so that it can go onto anybody later.
pub fn save(take: &Take, source: &str, path: &Path) -> Result<()> {
    write(take, source, path, None)
}

/// The header of a clip, and what it was made from when somebody wants to use it again.
#[derive(serde::Serialize)]
struct Head<'a> {
    #[serde(flatten)]
    track: pack::Track,
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<&'a shelf::About>,
}

fn write(take: &Take, source: &str, path: &Path, made: Option<&shelf::About>) -> Result<()> {
    let to = |place: &Place| pack::Place { at: place.at.to_array(), turn: place.turn.to_array(), scale: place.scale.to_array() };
    let (skeleton, still) = (&take.skeleton, take.skeleton.rest());
    let rest = still
        .bones()
        .iter()
        .enumerate()
        .map(|(bone, place)| pack::Bone { name: skeleton.names()[bone].clone(), parent: skeleton.parent(bone as u16), rest: to(place) })
        .collect();
    let moved: Vec<usize> = (0..skeleton.len()).filter(|bone| take.moved[*bone]).collect();
    let track = pack::Track {
        source: source.into(),
        fps: take.fps,
        frames: take.poses.len() as u32,
        bones: moved.iter().map(|bone| skeleton.names()[*bone].clone()).collect(),
        curves: take.curves.keys().cloned().collect(),
        rest,
    };
    let every =
        |value: fn(&Place) -> Vec<f32>| moved.iter().flat_map(|bone| take.poses.iter().flat_map(|pose| value(&pose.bones()[*bone]))).collect::<Vec<f32>>();
    let (places, turns, scales) = (every(|it| it.at.to_array().into()), every(|it| it.turn.to_array().into()), every(|it| it.scale.to_array().into()));
    let mut out = Writer::default();
    out.put("places", "f32x3", bytemuck::cast_slice::<_, [f32; 3]>(&places)).put("turns", "f32x4", bytemuck::cast_slice::<_, [f32; 4]>(&turns)).put(
        "scales",
        "f32x3",
        bytemuck::cast_slice::<_, [f32; 3]>(&scales),
    );
    out.put("curves", "f32", &take.curves.values().flatten().copied().collect::<Vec<f32>>());
    out.put("touches", "u8", &take.touches.iter().map(|touch| touch.0).collect::<Vec<u8>>());
    out.save(path, pack::Clip::KIND, &Head { track, made })
}
