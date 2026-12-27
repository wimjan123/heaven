//! Who there is, for motion that has to fit somebody: bones, heels and the clips Unreal had.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use glam::Vec2;
use heaven_anim::{Take, walk::Eyes};
use heaven_asset::{blob::Blobs, pack, raw, trail};
use heaven_bake::{Store, axes};
use heaven_clip::{Inputs, People};
use serde_json::Value;

use crate::Dresser;

/// Where the export of somebody lies: in a folder of its own, or beside those of all others.
pub fn blueprint(store: &Store, who: &str) -> String {
    let own = format!("/Game/Cast/{who}/BP_{who}");
    if trail::exists(store.raw_path(&own)) { own } else { format!("/Game/Cast/BP_{who}") }
}

pub struct Cast {
    store: Store,
    /// The folder BuildData.
    data: PathBuf,
    inputs: Inputs,
}

impl Cast {
    pub fn new(store: Store, data: &Path) -> Self {
        Self { store, data: data.into(), inputs: Inputs::default() }
    }

    /// What Unreal or Blender gave us. A pack follows from it, so only this one counts as an input.
    fn raw(&self, name: &str) -> Result<Blobs> {
        self.inputs.note(&self.store.raw_path(name));
        self.store.raw(name)
    }

    fn json(&self, name: &str) -> Option<Value> {
        serde_json::from_slice(&self.inputs.read(&self.data.join(name)).ok()?).ok()
    }
}

fn bone(name: String, parent: i32, rest: &raw::Place) -> pack::Bone {
    let (at, turn, scale) = axes::place(rest);
    pack::Bone { name, parent: u16::try_from(parent).ok(), rest: pack::Place { at: at.to_array(), turn: turn.to_array(), scale: scale.to_array() } }
}

impl People for Cast {
    fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    fn bones(&self, who: &str) -> Result<Vec<pack::Bone>> {
        let about: raw::Person = self.raw(&crate::cast::blueprint(&self.store, who)).with_context(|| format!("there is no {who}"))?.header()?;
        let body =
            about.parts.iter().find(|part| part.class == "SkeletalMeshComponent" && part.name != "Face").with_context(|| format!("{who} has no body"))?;
        self.inputs.note(&self.store.raw_path(&body.asset));
        Ok(self.store.rig(&body.asset)?.skeleton.bones)
    }

    fn lift(&self, who: &str) -> f32 {
        // Shoes of the library say it themselves, because nobody ever exported her in them.
        if let Some(lift) = Dresser::new(&self.data).lift(who) {
            return lift;
        }
        // Her skeleton stands with bare soles at zero, so whatever reaches below that is shoe.
        let Ok(about) = self.raw(&crate::cast::blueprint(&self.store, who)).and_then(|blobs| blobs.header::<raw::Person>()) else { return 0.0 };
        let worn = about.parts.iter().filter(|part| part.visible && ["SkeletalMeshComponent", "ChaosClothComponent"].contains(&part.class.as_str()));
        worn.inspect(|part| self.inputs.note(&self.store.raw_path(&part.asset)))
            .filter_map(|part| self.store.mesh(&part.asset).ok()?.header::<pack::Mesh>().ok())
            .map(|mesh| -mesh.min[2])
            .fold(0.0, f32::max)
    }

    fn trunk(&self, who: &str) -> Option<heaven_anim::repair::Trunk> {
        if let Some(known) = self.json(&format!("Motion/Bodies/{who}.json")) {
            return serde_json::from_value(known["trunk"].clone()).ok();
        }
        // Whoever wears pieces of the library is as wide as her body with something on.
        let about = self.json(&format!("Characters/{who}.json"))?;
        let wears = about["wardrobe"].as_array()?.iter().filter_map(Value::as_str).any(|it| self.data.join(format!("Pieces/{it}.json")).exists());
        let body = about["body_mesh"].as_str().filter(|_| wears)?;
        self.inputs.note(&self.store.raw_path(body));
        self.store.trunk(body).ok()
    }

    fn eyes(&self, who: &str) -> Eyes {
        let about: Option<raw::Object> = self.raw(&format!("/Game/Scenes/Gait/{who}")).and_then(|blobs| blobs.header()).ok();
        let Some(about) = about.map(|it| it.properties) else { return Eyes::default() };
        let number = |of: &Value, name: &str| of[name].as_f64().map(|it| it as f32);
        let own = Eyes::default();
        let middle = || Some(axes::point([number(&about["Eyes"], "X")?, number(&about["Eyes"], "Y")?, number(&about["Eyes"], "Z")?]));
        let pupil = |name: &str| Vec2::new(number(&about[name], "X").unwrap_or(0.0), number(&about[name], "Y").unwrap_or(0.0));
        let reach = &about["EyeReach"];
        Eyes {
            middle: middle().unwrap_or(own.middle),
            pupils: [pupil("PupilLeft"), pupil("PupilRight")],
            reach: std::array::from_fn(|at| number(reach, ["X", "Y", "Z", "W"][at]).unwrap_or(own.reach[at])),
            ..own
        }
    }

    fn unreal(&self, name: &str) -> Result<Take> {
        let about: raw::Clip = self.raw(name)?.header()?;
        let skeleton: raw::Skeleton = self.raw(&about.skeleton)?.header()?;
        // A clip counts from the rest pose of whoever it was made on, and not from that of the skeleton.
        let poses: Vec<raw::Place> = serde_json::from_value(about.settings["RetargetSourceAssetReferencePose"].clone()).unwrap_or_default();
        let own = |index: usize, rest: &raw::Place| poses.get(index).filter(|_| poses.len() == skeleton.bones.len()).copied().unwrap_or(*rest);
        let bones: Vec<_> = skeleton.bones.iter().enumerate().map(|(index, it)| bone(it.name.clone(), it.parent, &own(index, &it.rest))).collect();
        let mut take = heaven_clip::take(&self.store.clip(name)?, Some(&bones))?;
        // Unreal lets a limb keep its own length, and only the root and the hips move.
        let still = take.skeleton.rest();
        let free: Vec<bool> =
            (0..take.skeleton.len() as u16).map(|bone| take.skeleton.parent(bone).is_none_or(|parent| take.skeleton.parent(parent).is_none())).collect();
        for pose in &mut take.poses {
            for (bone, _) in free.iter().enumerate().filter(|(_, free)| !**free) {
                pose.bone(bone as u16).at = still.bones()[bone].at;
            }
        }
        Ok(take)
    }
}
