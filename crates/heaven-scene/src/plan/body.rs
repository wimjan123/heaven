use std::{collections::HashMap, path::Path, sync::Arc};

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{Limb, Motion, Place, Skeleton, between};
use heaven_asset::pack::Clip;
use heaven_bake::axes;

use super::file::{Cast, Floats, Part, Piece, Take};

/// The motion of one body over the whole strip, in pieces of ten seconds.
pub struct Body {
    names: Vec<String>,
    /// Where each bone hangs on its parent. Only the first two move: the root and the hips.
    offsets: Vec<Vec3>,
    pieces: Vec<Stretch>,
    takes: Vec<Overlay>,
    fps: f64,
}

struct Stretch {
    start: u32,
    rows: Floats,
}

/// A captured clip that takes over some of the bones for a while.
struct Overlay {
    take: Take,
    clip: Arc<Clip>,
    /// The bone of the body, that of the clip, and whether it also moves. Limbs keep the length of this body, and only the hips
    /// take the height of the take.
    bones: Vec<(usize, usize, bool)>,
    /// Root, hips, thigh, calf and foot of each leg that this take puts on the ground.
    legs: Vec<[usize; 5]>,
}

/// Numbers for the places of the root and the hips in front of the turns of a row.
const PLACES: usize = 6;

impl Body {
    pub fn open(
        row: &Cast,
        folder: &Path,
        fps: f64,
        voice: &mut impl FnMut(&str) -> Result<Arc<Clip>>,
        known: &mut HashMap<String, Arc<Clip>>,
    ) -> Result<Self> {
        let mut out = Self { names: Vec::new(), offsets: Vec::new(), pieces: Vec::new(), takes: Vec::new(), fps };
        for piece in row.clips.iter().filter(|piece| piece.part == Part::Body) {
            if out.pieces.is_empty() {
                out.names.clone_from(&piece.names);
                out.offsets = piece.offsets.iter().map(|at| axes::point(*at)).collect();
            }
            out.add(piece, folder)?;
            for take in &piece.takes {
                if !out.takes.iter().any(|other| other.take == *take) {
                    out.takes.push(Overlay::new(take, super::face::take(take, folder, voice, known)?, &out.names));
                }
            }
        }
        ensure!(!out.pieces.is_empty(), "{} has no motion", row.name);
        Ok(out)
    }

    fn add(&mut self, piece: &Piece, folder: &Path) -> Result<()> {
        ensure!(
            piece.names == self.names && piece.offsets.len() == self.names.len() && self.names.len() > 1,
            "{} has other bones than the piece before it",
            piece.asset
        );
        ensure!(f64::from(piece.fps) == self.fps, "{} has a rate of its own", piece.asset);
        // A plan of one moment, as a measurement makes it, begins in the middle.
        let end = self.pieces.last().map_or(piece.start as usize, |last| last.start as usize + last.rows.rows() - 1);
        ensure!(piece.start as usize == end, "{} does not begin where the piece before it ends", piece.asset);
        let rows = Floats::open(&folder.join(&piece.file), PLACES + 4 * self.names.len())?;
        ensure!(rows.rows() == piece.frames as usize + 1, "{} has another length than its plan", piece.file);
        self.pieces.push(Stretch { start: piece.start, rows });
        Ok(())
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Every bone against its parent, and the root on the axes of the scene.
    pub fn fill(&self, frame: f64, out: &mut Vec<Place>) {
        let piece = self.pieces.partition_point(|piece| f64::from(piece.start) <= frame).max(1) - 1;
        let Stretch { start, rows } = &self.pieces[piece];
        let (first, next, share) = between(frame - f64::from(*start), rows.rows());
        let (a, b) = (rows.slice(first), rows.slice(next));
        out.clear();
        out.extend((0..self.names.len()).map(|bone| {
            let part = |row: &[f32]| {
                let turn = &row[PLACES + 4 * bone..][..4];
                let at = if bone < 2 { axes::point([row[3 * bone], row[3 * bone + 1], row[3 * bone + 2]]) } else { self.offsets[bone] };
                Place::new(at, axes::turn([turn[0], turn[1], turn[2], turn[3]]).normalize())
            };
            if share == 0.0 { part(a) } else { part(a).blend(&part(b), share) }
        }));
        for over in &self.takes {
            over.lay(frame / self.fps, out);
        }
    }

    /// The left and the right ankle of a row that [`Self::fill`] made, on the axes of its root. None for somebody without legs.
    pub fn ankles(&self, row: &[Place]) -> Option<[Vec3; 2]> {
        let find = |name: &str| self.names.iter().position(|it| it == name);
        let leg = |side: &str| Some([0, 1, find(&format!("thigh_{side}"))?, find(&format!("calf_{side}"))?, find(&format!("foot_{side}"))?]);
        Some([ankle(&leg("l")?, row).at, ankle(&leg("r")?, row).at])
    }
}

impl Overlay {
    fn new(take: &Take, clip: Arc<Clip>, names: &[String]) -> Self {
        // A clip out of Unreal knows nothing of this scene, so its root stays out of it. Ours was laid on the way of the staging.
        let own = take.file.is_some();
        let find = |bone: &str| Some((names.iter().position(|name| name == bone)?, clip.track.bones.iter().position(|name| name == bone)?));
        let bones: Vec<_> = take
            .bones
            .iter()
            .filter(|bone| own || *bone != "root")
            .filter_map(|bone| find(bone).map(|(mine, other)| (mine, other, bone == "pelvis" || bone == "root")))
            .collect();
        let has = |bone: &str| bones.iter().any(|(mine, ..)| names[*mine] == bone);
        let leg = |side: &str| {
            let [thigh, calf, foot] = ["thigh", "calf", "foot"].map(|bone| names.iter().position(|name| *name == format!("{bone}_{side}")));
            Some([0, 1, thigh?, calf?, foot?])
        };
        let legs = if own && has("root") && has("foot_l") && has("foot_r") { [leg("l"), leg("r")].into_iter().flatten().collect() } else { Vec::new() };
        Self { bones, legs, take: take.clone(), clip }
    }

    fn lay(&self, second: f64, out: &mut [Place]) {
        let (track, length) = (&self.clip.track, self.clip.seconds());
        let Some((here, share)) = self.take.at_second(second, length) else { return };
        let motion = Motion { fps: track.fps, frames: track.frames as usize, places: self.clip.places(), turns: self.clip.turns(), scales: self.clip.scales() };
        let blends = share < 1.0;
        let feet: Vec<Place> = if blends { self.legs.iter().map(|leg| ankle(leg, out)).collect() } else { Vec::new() };
        for &(mine, other, moves) in &self.bones {
            let to = motion.at(other, here as f32);
            let bone = &mut out[mine];
            if blends {
                bone.turn = slerp(bone.turn, to.turn, share);
                if moves {
                    bone.at = bone.at.lerp(to.at, share);
                }
            } else {
                bone.turn = to.turn;
                if moves {
                    bone.at = to.at;
                }
            }
        }
        // Half way between two poses a leg is not half way between its feet. A foot that stands in both has to stay.
        for (leg, before) in self.legs.iter().zip(feet) {
            let mut whole = *out.first().expect("somebody has a root");
            for bone in &leg[1..] {
                let (_, other, moves) = self.bones.iter().find(|(mine, ..)| mine == bone).copied().expect("legs have all of these");
                let to = motion.at(other, here as f32);
                let at = if moves { to.at } else { out[*bone].at };
                if *bone == 1 {
                    let root = self.bones.iter().find(|(mine, ..)| *mine == 0).map_or(whole, |(_, other, _)| motion.at(*other, here as f32));
                    whole = Place::new(at, to.turn).within(&root);
                } else {
                    whole = Place::new(at, to.turn).within(&whole);
                }
            }
            step(leg, before.at.lerp(whole.at, share), slerp(before.turn, whole.turn, share), out);
        }
    }
}

/// Where the last bone of a row is that hang on each other.
fn ankle(leg: &[usize; 5], out: &[Place]) -> Place {
    leg[1..].iter().fold(out[leg[0]], |parent, bone| out[*bone].within(&parent))
}

/// Brings a foot to a place by its thigh and calf.
fn step(leg: &[usize; 5], goal: Vec3, turn: Quat, out: &mut [Place]) {
    let [root, hips, thigh, calf, foot] = *leg;
    let parent = out[hips].within(&out[root]);
    let row = [out[thigh], out[calf], out[foot]];
    let skeleton =
        Skeleton::new(["thigh", "calf", "foot"].map(String::from).to_vec(), vec![None, Some(0), Some(1)], row.to_vec()).expect("three bones in a row");
    let mut pose = skeleton.rest();
    let mut posed = pose.placed(&skeleton);
    // The knee points where the bend of this very pose has it.
    let [a, b, c] = [0, 1, 2].map(|bone| posed.bone(bone).at);
    let pole = row[0].turn.conjugate() * ((b - a) - (c - a).normalize_or_zero() * (b - a).dot((c - a).normalize_or_zero())).normalize_or(Vec3::X);
    let back = parent.turn.conjugate();
    Limb { root: 0, middle: 1, end: 2, pole, hinge: false }.reach(&skeleton, &mut pose, &mut posed, back * (goal - parent.at), back * turn);
    for (bone, place) in [thigh, calf, foot].into_iter().zip(pose.bones()) {
        out[bone].turn = place.turn;
    }
}

/// Two takes can be far apart, so here the speed of the turn matters.
fn slerp(from: Quat, to: Quat, share: f32) -> Quat {
    from.slerp(to, share).normalize()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use heaven_anim::Pose;
    use serde_json::json;

    use super::*;
    use crate::plan::face::{Face, Names};

    const BONES: [&str; 4] = ["root", "pelvis", "upperarm_l", "upperarm_r"];

    /// Ten frames in which both arms are lifted and the jaw is as open as `jaw`.
    fn clip(path: &Path, jaw: f32) {
        let skeleton = Skeleton::new(BONES.map(String::from).to_vec(), vec![None, Some(0), Some(1), Some(1)], vec![Place::HERE; 4]).unwrap();
        let lifted = Place::new(Vec3::ZERO, Quat::from_rotation_x(FRAC_PI_2));
        let mut take = heaven_anim::Take::new(Arc::new(skeleton), 30.0, vec![Pose::new(vec![Place::HERE, Place::HERE, lifted, lifted]); 10]);
        take.curves.insert("CTRL_expressions_jawOpen".into(), vec![jaw; 10]);
        heaven_clip::save(&take, "test", path).unwrap();
    }

    fn cast(part: &str, names: &[&str], takes: serde_json::Value) -> Cast {
        let piece = json!({"asset": "A", "part": part, "file": format!("{part}.bin"), "start": 0, "frames": 9, "fps": 30, "names": names, "offsets": vec![[0.0; 3]; names.len()], "takes": takes});
        serde_json::from_value(json!({"name": "Anna", "class": "", "present": [0, 10], "viewer": false, "stays": false, "clips": [piece], "gaze": null}))
            .unwrap()
    }

    #[test]
    fn two_takes_of_one_recording_each_move_their_own_part() {
        let folder = std::env::temp_dir().join(format!("heaven-takes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        clip(&folder.join("both.heav"), 0.0);
        let row: Vec<f32> = [0.0; PLACES].into_iter().chain(BONES.iter().flat_map(|_| [0.0, 0.0, 0.0, 1.0])).collect();
        std::fs::write(folder.join("Body.bin"), bytemuck::cast_slice::<f32, u8>(&row.repeat(10))).unwrap();
        let take = |bone: &str| json!({"asset": "Both", "file": "both.heav", "bones": [bone], "at": 0, "until": 0.3, "from": 0, "blend": 0, "loop": false});
        let row = cast("Body", &BONES, json!([take("upperarm_l"), take("upperarm_r"), take("upperarm_r")]));
        let body = Body::open(&row, &folder, 30.0, &mut |_| anyhow::bail!("no voice"), &mut HashMap::new()).unwrap();
        assert_eq!(body.takes.len(), 2, "the same take in two pieces of the strip counts once");
        let mut out = Vec::new();
        body.fill(3.0, &mut out);
        for arm in [2, 3] {
            assert!((out[arm].turn.angle_between(Quat::IDENTITY) - FRAC_PI_2).abs() < 1e-3, "{}", BONES[arm]);
        }

        // Two expressions out of Unreal have no file, so only their names differ.
        std::fs::write(folder.join("Face.bin"), [0; 40]).unwrap();
        let take = |name: &str| json!({"asset": name, "bones": [], "at": 0, "until": 0.3, "from": 0, "blend": 0, "loop": false});
        let row = cast("Face", &["CTRL_expressions_jawOpen"], json!([take("Shut"), take("Open")]));
        let mut voice = |name: &str| {
            let path = folder.join(format!("{name}.heav"));
            clip(&path, if name == "Open" { 0.5 } else { 0.0 });
            Clip::open(&path).map(Arc::new)
        };
        let face = Face::open(&row, &folder, 30.0, &mut Names::default(), &mut voice, &mut HashMap::new()).unwrap();
        let mut jaw = [0.0];
        face.fill(0.1, &mut jaw);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!((jaw[0] - 0.5).abs() < 1e-3, "the last one lies on top");
    }
}
