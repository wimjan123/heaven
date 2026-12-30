//! Who there is, for motion that has to fit somebody: bones, heels and the clips Unreal had.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use glam::{Affine3A, Quat, Vec2, Vec3};
use heaven_anim::{Boots, Human, LEFT, RIGHT, Shell, Take, walk::Eyes};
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

/// Resolved raw paths and stamps of a character blueprint and its body rig mesh used by [`People::bones`].
pub(crate) type RigOrigin = (PathBuf, Option<String>, Option<(String, PathBuf, String)>);

impl Cast {
    pub fn new(store: Store, data: &Path) -> Self {
        Self { store, data: data.into(), inputs: Inputs::default() }
    }

    /// Raw file paths and stamps of both the character blueprint and the body rig mesh used by [`People::bones`].
    pub(crate) fn rig_origins(&self, who: &str) -> RigOrigin {
        let bp = blueprint(&self.store, who);
        let bp_path = self.store.raw_path(&bp);
        let bp_stamp = self.store.stamp(&bp).ok();
        let body_origin = self
            .store
            .raw(&bp)
            .and_then(|blobs| blobs.header::<raw::Person>())
            .ok()
            .and_then(|about| about.parts.into_iter().find(|part| part.class == "SkeletalMeshComponent" && part.name != "Face"))
            .and_then(|body| Some((body.asset.clone(), self.store.raw_path(&body.asset), self.store.stamp(&body.asset).ok()?)));
        (bp_path, bp_stamp, body_origin)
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

impl Cast {
    /// The outside of somebody at rest in what she has on now, by the names of those files, and in what is `hard` and hangs from a bone of her
    /// trunk: the file, its bone and how it lies on that one. A piece that is not here leaves her thinner there.
    pub fn shell(&self, human: &Human, worn: &[(String, bool)], hard: &[(String, String, Affine3A)]) -> Shell {
        let mut points = Vec::new();
        for (asset, head) in worn {
            if let Err(why) = self.store.mesh(asset).and_then(|blobs| outside(human, &blobs, *head, &mut points)) {
                trail::lost(format!("arms can go through {asset}: {why:#}"));
            }
        }
        for (asset, name, lies) in hard {
            // What she holds is not a part of her. A hat gives way under a hand, and a head that is wider for it lifts hands off it.
            let Some(bone) = known(human, name).filter(|bone| *bone == human.pelvis || human.spine.contains(bone)) else { continue };
            let to = human.still.bone(bone).matrix() * *lies;
            match self.store.mesh(asset).and_then(|blobs| Ok(blobs.get::<[f32; 3]>("points")?.to_vec())) {
                Ok(all) => points.extend(all.into_iter().map(|it| (bone, to.transform_point3(it.into())))),
                Err(why) => trail::lost(format!("arms can go through {asset}: {why:#}")),
            }
        }
        Shell::of(human, points)
    }
}

/// A bone of a mesh, or the large one that it is named after when her skeleton leaves it out: `thigh_twistCor_02_l` goes along with `thigh_l`.
fn known(human: &Human, name: &str) -> Option<u16> {
    let parts: Vec<&str> = name.split('_').collect();
    let side = parts.last().filter(|it| ["l", "r"].contains(it));
    human.skeleton.find(name).or_else(|| {
        (1..parts.len()).rev().find_map(|many| {
            let short = parts[..many].join("_");
            side.and_then(|side| human.skeleton.find(&format!("{short}_{side}"))).or_else(|| human.skeleton.find(&short))
        })
    })
}

/// Numbers that lie as 4, 8 or 12 in a row.
fn rows<'a>(blobs: &'a Blobs, name: &str) -> Result<&'a [u16]> {
    bytemuck::try_cast_slice(blobs.bytes(name)?).map_err(|why| anyhow!("{name}: {why}"))
}

impl Cast {
    /// The soles of what hangs hard from her feet, such as the shell of a hard boot: the file, its bone and how it lies on that one.
    pub fn boots(&self, human: &Human, hard: &[(String, String, Affine3A)]) -> Boots {
        let mut out = Boots::default();
        for (asset, name, lies) in hard {
            let Some(bone) = known(human, name) else { continue };
            let Some(side) = [LEFT, RIGHT].into_iter().find(|side| [human.leg[*side].end, human.ball[*side]].contains(&bone)) else { continue };
            let points = self.store.mesh(asset).and_then(|blobs| Ok(blobs.get::<[f32; 3]>("points")?.to_vec()));
            match points {
                Ok(points) => {
                    let to = human.still.bone(bone).matrix() * *lies;
                    out[side].extend(sole(points.into_iter().map(|it| to.transform_point3(it.into()))).into_iter().map(|it| (bone, it)));
                }
                Err(why) => trail::lost(format!("{asset} can go through the ground: {why:#}")),
            }
        }
        out
    }
}

/// The points of a sole that can be the first on the ground, whichever way it tilts.
fn sole(points: impl Iterator<Item = Vec3>) -> Vec<Vec3> {
    let points: Vec<Vec3> = points.collect();
    let ways = (0..24).flat_map(|it| {
        let around = Quat::from_rotation_z(it as f32 / 24.0 * std::f32::consts::TAU);
        [0.05, 0.4, 0.9].map(|tilts| around * Vec3::new(tilts, 0.0, -1.0))
    });
    let mut out: Vec<Vec3> = Vec::new();
    for way in ways {
        if let Some(at) = points.iter().copied().max_by(|a, b| a.dot(way).total_cmp(&b.dot(way))).filter(|it| !out.contains(it)) {
            out.push(at);
        }
    }
    out
}

/// The points of something that somebody wears, each with the large bone that it goes along with the most.
fn outside(human: &Human, blobs: &Blobs, head: bool, out: &mut Vec<(u16, Vec3)>) -> Result<()> {
    let about: pack::Mesh = blobs.header()?;
    let many = about.influences as usize;
    if many == 0 {
        return Ok(());
    }
    // Small bones in between, such as those of a muscle, go along with the first large one above them.
    let trunk = |bone: u16| bone == human.pelvis || human.spine.contains(&bone);
    let counts = |bone: u16| trunk(bone) || human.neck.contains(&bone) || human.leg.iter().any(|it| [it.root, it.middle].contains(&bone));
    let ends = |bone: u16| counts(bone) || human.clavicle.contains(&bone) || human.arm.iter().any(|it| it.root == bone);
    let large: Vec<Option<u16>> = about
        .bones
        .iter()
        .map(|name| {
            let mut bone = known(human, name)?;
            while !ends(bone) {
                bone = human.skeleton.parent(bone)?;
            }
            counts(bone).then_some(bone)
        })
        .collect();
    let chin = human.still.bone(human.head()).at.z - 0.03;
    let (points, joints, weights) = (blobs.get::<[f32; 3]>("points")?, rows(blobs, "joints")?, rows(blobs, "weights")?);
    ensure!(joints.len() == points.len() * many && weights.len() == joints.len(), "its weights do not fit its points");
    for ((at, joints), weights) in points.iter().zip(joints.chunks_exact(many)).zip(weights.chunks_exact(many)) {
        let at = Vec3::from(*at);
        let most = joints.iter().zip(weights).max_by_key(|it| it.1).and_then(|it| *large.get(usize::from(*it.0))?);
        // A face has bones of its own that her body does not know.
        if head && at.z > chin {
            out.push((human.head(), at));
        } else if let Some(bone) = most {
            out.push((bone, at));
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use heaven_anim::{AHEAD, Rests, Spot, mannequin};
    use heaven_asset::blob::Writer;

    use super::*;

    #[test]
    fn a_sole_is_what_can_touch_the_ground() {
        // A box of a boot with a buckle on it and a point inside.
        let corners = (0..8).map(|it| Vec3::new((it & 1) as f32 * 0.1, (it >> 1 & 1) as f32 * 0.3, (it >> 2) as f32 * 0.4));
        let found = sole(corners.chain([Vec3::new(0.05, 0.1, 0.45), Vec3::new(0.05, 0.1, 0.1)]));
        assert!(found.len() >= 4 && found.iter().all(|it| it.z == 0.0), "{found:?}");
    }

    #[test]
    fn small_bones_go_along_with_the_large_one_that_they_are_named_after() {
        let human = mannequin::human();
        let find = |name: &str| known(&human, name).map(|it| human.skeleton.names()[usize::from(it)].as_str());
        assert_eq!(
            ["thigh_l", "thigh_twistCor_02_l", "thigh_out_r", "spine_02_latissimus_l", "FACIAL_C_Jaw"].map(find),
            [Some("thigh_l"), Some("thigh_l"), Some("thigh_r"), Some("spine_02"), None]
        );
    }

    /// A coat as the store packs it, with 8 weights for each point and a bone in it that hangs on a large one.
    #[test]
    fn a_coat_out_of_the_store_keeps_a_hand_out() {
        let human = mannequin::human();
        let name = |bone: u16| human.skeleton.names()[usize::from(bone)].clone();
        let bones = vec![name(human.arm[LEFT].middle), name(human.spine[1]), "nobody".into()];
        let belly = human.still.bone(human.spine[1]).at;
        let (mut points, mut joints, mut weights) = (Vec::new(), Vec::new(), Vec::new());
        for step in 0..30 {
            for way in 0..60 {
                let (sin, cos) = (way as f32 / 60.0 * std::f32::consts::TAU).sin_cos();
                points.push([cos * 0.2, belly.y + sin * 0.18, belly.z - 0.2 + step as f32 * 0.015]);
                joints.push([1_u16, 0, 0, 0, 0, 0, 0, 0]);
                weights.push([60000_u16, 5535, 0, 0, 0, 0, 0, 0]);
            }
        }
        let mut file = Writer::default();
        file.put("points", "f32x3", &points).put("joints", "u16x8", &joints).put("weights", "u16x8", &weights);
        let about = pack::Mesh { stamp: String::new(), parts: Vec::new(), min: [0.0; 3], max: [0.0; 3], influences: 8, bones };
        let blobs = file.memory("mesh", &about).unwrap();
        let mut out = Vec::new();
        outside(&human, &blobs, false, &mut out).unwrap();
        assert_eq!((out.len(), out[0].0), (points.len(), human.spine[1]));

        let shell = Shell::of(&human, out);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let (limb, turn) = (human.arm[LEFT], posed.bone(human.arm[LEFT].end).turn);
        limb.reach(&human.skeleton, &mut pose, &mut posed, belly + AHEAD * 0.05, turn);
        shell.clear(&human, &mut pose, &mut posed, &[Rests { palm: Spot { trunk: Some((0.4, Vec2::Y, 0.0)), head: None }, ..Rests::default() }; 2]);
        assert!((posed.bone(limb.end).at - belly).dot(AHEAD) > 0.17, "before the coat and not in it: {}", posed.bone(limb.end).at - belly);
    }
}
