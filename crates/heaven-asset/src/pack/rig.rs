//! What moves a person: a skeleton, the rules that move its helper bones, and recorded clips.

use std::path::Path;

use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::blob::Blobs;

/// Position, rotation as a quaternion (x, y, z, w) and scale.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct Place {
    pub at: [f32; 3],
    pub turn: [f32; 4],
    pub scale: [f32; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bone {
    pub name: String,
    /// Always a bone earlier in the list.
    pub parent: Option<u16>,
    pub rest: Place,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Socket {
    pub name: String,
    pub bone: u16,
    pub place: Place,
}

/// Something that turns a skeleton: rules out of the DNA of a MetaHuman. All rules count their controls in one list: the raw
/// controls by name, then the products, then what the solvers write.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rules {
    /// The controls somebody sets from outside, such as `CTRL_expressions_jawOpen`, and four for each driver.
    pub controls: Vec<String>,
    /// How many controls there are with those that the rules make themselves.
    pub total: u32,
    /// Bones whose turn drives others.
    pub drivers: Vec<Driver>,
    pub solvers: Vec<Solver>,
    pub products: Vec<Product>,
    /// The bones that the rules place, with their rest pose out of the DNA. `Push::bone` counts in this list.
    pub moved: Vec<Moved>,
    /// Where the pushes of each control begin, with one more at the end.
    pub pushes_from: Vec<u32>,
    pub swings: Vec<Spread>,
    pub twists: Vec<Spread>,
    /// Shapes of the skin, and the control that is their weight.
    pub shapes: Vec<Shape>,
    /// Masks that blend wrinkles in, such as `head_wm1_normal_head_wm1_browsRaiseInner_L`.
    pub masks: Vec<String>,
    pub mask_rows: Vec<MaskRow>,
}

/// The turn of `bone` against its rest pose goes into four controls from `control` on.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Driver {
    pub bone: u16,
    pub control: u16,
    pub rest: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
    /// The whole turn.
    Turn,
    /// Where the axis points.
    Swing(u8),
    /// How far it turned around the axis.
    Twist(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kernel {
    Gaussian,
    Exponential,
    Linear,
    Cubic,
    Quintic,
}

/// Weighs known poses by how close the drivers are to each of them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Solver {
    /// Four for each quaternion it looks at.
    pub inputs: Vec<u16>,
    pub metric: Metric,
    pub kernel: Kernel,
    /// In radians.
    pub radius: f32,
    pub threshold: f32,
    /// Weights always add up to one, instead of only when they are more than that.
    pub always_whole: bool,
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    /// As many numbers as the solver has inputs.
    pub turns: Vec<f32>,
    pub scale: f32,
    /// Controls that have to be on as well.
    pub needs: Vec<u16>,
    pub gives: Vec<(u16, f32)>,
}

/// A control that is on when all of its inputs are, for a correction where expressions meet.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Product {
    pub output: u16,
    pub weight: f32,
    pub inputs: Vec<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turns {
    /// Angles add up and become one turn at the end.
    Angles,
    /// Each control has a turn of its own, one after the other.
    Quaternions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Moved {
    pub bone: u16,
    pub rest: Place,
    pub turns: Turns,
}

/// Turns helper bones along with a driver, each by its own share.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Spread {
    pub axis: u8,
    /// The first of four controls.
    pub input: u16,
    /// Rows of [`Rules::moved`].
    pub gives: Vec<(u16, f32)>,
    /// The driver itself also swings, so the bones have to turn back.
    pub back: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shape {
    pub name: String,
    pub control: u16,
}

/// Between `from` and `to` the mask gets `slope * control + cut`. Of a run of rows with the same control and mask only the
/// first that fits counts.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MaskRow {
    pub control: u16,
    pub mask: u16,
    pub from: f32,
    pub to: f32,
    pub slope: f32,
    pub cut: f32,
}

/// What one control at full strength does to one bone. `turn` holds three angles in radians or a quaternion. The spare number
/// behind `at` and `scale` lets the processor add four at a time.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Push {
    pub at: [f32; 4],
    pub turn: [f32; 4],
    pub scale: [f32; 4],
}

/// `kind: "rig"`. Blobs: `push` f32x12, sorted by control, and `push_bone` u16 for each of them. For the shapes `shape_point` u32
/// and `shape_move` f32x3, and `shape_from` u32 says where each shape begins, with one more at the end. The points are those of
/// the raw skin.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Skeleton {
    pub source: String,
    pub bones: Vec<Bone>,
    pub sockets: Vec<Socket>,
    pub rules: Rules,
}

/// An open rig. The large table of pushes stays in the file, which everybody who has it open shares.
pub struct Rig {
    pub skeleton: Skeleton,
    file: Blobs,
}

impl Rig {
    pub const KIND: &str = "rig";

    pub fn open(path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        ensure!(file.kind() == Self::KIND, "{} is a {}, not a rig", path.display(), file.kind());
        let skeleton: Skeleton = file.header()?;
        let rules = &skeleton.rules;
        let (push, bone) = (file.get::<Push>("push")?, file.get::<u16>("push_bone")?);
        let from = &rules.pushes_from;
        ensure!(
            push.len() == bone.len() && from.len() == rules.total as usize + 1 && from.is_sorted() && from.last() == Some(&(push.len() as u32)),
            "the pushes of {} do not fit its controls",
            path.display()
        );
        let (from, points) = (file.get::<u32>("shape_from")?, file.get::<u32>("shape_point")?);
        ensure!(
            from.len() == rules.shapes.len() + 1
                && from.is_sorted()
                && from.last() == Some(&(points.len() as u32))
                && file.get::<[f32; 3]>("shape_move")?.len() == points.len(),
            "the shapes of {} do not fit their points",
            path.display()
        );
        ensure!(bone.iter().all(|bone| usize::from(*bone) < rules.moved.len()), "{} pushes a bone it does not have", path.display());
        Ok(Self { skeleton, file })
    }

    pub fn pushes(&self) -> (&[Push], &[u16]) {
        (self.file.get("push").expect("checked when it was opened"), self.file.get("push_bone").expect("checked when it was opened"))
    }
}

impl Rig {
    /// The points that a shape moves at full strength, and how far.
    pub fn shape(&self, index: usize) -> (&[u32], &[[f32; 3]]) {
        let get = "checked when it was opened";
        let from = self.file.get::<u32>("shape_from").expect(get);
        let range = from[index] as usize..from[index + 1] as usize;
        (&self.file.get::<u32>("shape_point").expect(get)[range.clone()], &self.file.get::<[f32; 3]>("shape_move").expect(get)[range])
    }
}

/// `kind: "clip"`. Blobs: `turns` f32x4, `places` f32x3 and `scales` f32x3, all frames of bone 0 first, and `curves` f32, all
/// frames of curve 0 first. `touches` u8 has bits for each frame: the left and right heel, then the left and right ball that stand.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Track {
    pub source: String,
    pub fps: f32,
    pub frames: u32,
    pub bones: Vec<String>,
    pub curves: Vec<String>,
    /// The skeleton it was made on. Empty for a clip out of Unreal, which only names it.
    #[serde(default)]
    pub rest: Vec<Bone>,
}

/// An open clip, such as the face of a spoken line.
pub struct Clip {
    pub track: Track,
    file: Blobs,
}

impl Clip {
    pub const KIND: &str = "clip";

    pub fn open(path: &Path) -> Result<Self> {
        let file = Blobs::open(path)?;
        ensure!(file.kind() == Self::KIND, "{} is a {}, not a clip", path.display(), file.kind());
        let made = Self { track: file.header()?, file };
        let (frames, track) = (made.track.frames as usize, &made.track);
        let rows = frames * track.bones.len();
        ensure!(frames > 0 && track.fps > 0.0, "{} is empty", path.display());
        ensure!(
            made.file.get::<[f32; 3]>("places")?.len() == rows
                && made.file.get::<[f32; 4]>("turns")?.len() == rows
                && made.file.get::<[f32; 3]>("scales")?.len() == rows
                && made.file.get::<f32>("curves")?.len() == frames * track.curves.len(),
            "{} has another length than it says",
            path.display()
        );
        ensure!([0, frames].contains(&made.touches().len()), "the touches of {} do not fit its frames", path.display());
        Ok(made)
    }

    pub fn seconds(&self) -> f64 {
        f64::from(self.track.frames - 1) / f64::from(self.track.fps)
    }

    /// Every frame of one curve.
    pub fn curve(&self, index: usize) -> &[f32] {
        let frames = self.track.frames as usize;
        &self.file.get::<f32>("curves").expect("checked when it was opened")[index * frames..][..frames]
    }

    /// Empty when nobody looked for them.
    pub fn touches(&self) -> &[u8] {
        self.file.get("touches").unwrap_or_default()
    }

    pub fn places(&self) -> &[[f32; 3]] {
        self.file.get("places").expect("checked when it was opened")
    }

    pub fn turns(&self) -> &[[f32; 4]] {
        self.file.get("turns").expect("checked when it was opened")
    }

    pub fn scales(&self) -> &[[f32; 3]] {
        self.file.get("scales").expect("checked when it was opened")
    }
}
