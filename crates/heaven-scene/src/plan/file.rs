//! The plan as it lies on disk.

use std::{fs::File, path::Path};

use anyhow::{Context, Result, ensure};
use glam::Vec3;
use heaven_anim::between;
use memmap2::Mmap;
use serde::Deserialize;

/// A spot at the height of his eyes, and which way he looks.
#[derive(Deserialize)]
pub struct Mark {
    pub at: [f32; 3],
    pub yaw: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub scene: String,
    pub key: String,
    pub fps: u32,
    pub frames: u32,
    pub place: String,
    pub origin: [f32; 3],
    /// Where the scene expects a player who walks by himself.
    #[serde(default)]
    pub player: Option<Mark>,
    pub yaw: f32,
    pub beats: Vec<Beat>,
    #[serde(default)]
    pub bridges: Vec<Bridge>,
    #[serde(default)]
    pub cues: Vec<Cue>,
    pub cast: Vec<Cast>,
    pub sounds: Vec<Sound>,
    pub around: Option<Surroundings>,
    pub lamps: Vec<Lamp>,
    pub camera: Option<Camera>,
    /// Stretches in which the camera has a player who walks in the rest of the scene. None when nothing says so.
    #[serde(default)]
    pub directs: Option<Vec<[f64; 2]>>,
    #[serde(default)]
    pub drops: Vec<Drop>,
    #[serde(default)]
    pub props: Vec<Prop>,
    #[serde(default)]
    pub wears: Vec<Wears>,
    /// The second at which each word of a long line begins, from the beginning of its voice.
    #[serde(default)]
    pub words: std::collections::BTreeMap<String, Vec<f32>>,
    #[serde(default)]
    pub ends_black: f64,
    #[serde(default)]
    pub glide: f32,
    #[serde(default)]
    pub goes: Vec<Goes>,
    #[serde(default)]
    pub outside: Vec<[f64; 2]>,
    #[serde(default)]
    pub titles: Vec<Title>,
    #[serde(default)]
    pub reaches: Vec<Reach>,
    #[serde(default)]
    pub touches: Vec<Touch>,
    #[serde(default)]
    pub low: Vec<Low>,
    /// Lower than this, in centimetres, is a thing that is not there yet. A place that goes far down says so itself.
    #[serde(default = "below")]
    pub below: f32,
}

fn below() -> f32 {
    -2500.0
}

/// Frames of a free-control scene during which his eyes are lowered (e.g. pushed to the ground).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Low {
    #[serde(rename = "in")]
    pub from: f64,
    #[serde(rename = "out")]
    pub until: f64,
    pub eye: f32,
    pub take: f32,
    pub rise: f32,
}

/// What a part of a body does on top of its motion, in frames of the strip and metres on the axes of the scene.
#[derive(Clone, Debug, Deserialize)]
pub struct Reach {
    pub who: String,
    pub part: String,
    pub to: Target,
    /// Added to where that is. For a thing on its own axes.
    pub off: Vec3,
    pub at: f64,
    pub until: f64,
    /// Frames to get there and to go back.
    pub take: f64,
    pub leave: f64,
    pub grip: Option<String>,
    pub fingers: Option<Vec3>,
    pub palm: Option<Vec3>,
    pub against: Option<Vec3>,
    pub gives: Option<f32>,
}

/// The motion itself already has a hand against something, such as a table, from one frame to another. Nothing moves that hand any more.
#[derive(Clone, Debug, Deserialize)]
pub struct Touch {
    pub who: String,
    /// `hand_l` or `hand_r`.
    pub part: String,
    pub at: f64,
    pub until: f64,
}

/// A point, a thing of the scene, or a part of somebody such as `Someone.hand_l`.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Point(Vec3),
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Kind {
    Line,
    Choice,
    Cue,
    #[serde(other)]
    Other,
}

/// A stretch of the strip with its own step of the story. All times are frames.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub id: String,
    pub kind: Kind,
    #[serde(rename = "in")]
    pub from: u32,
    #[serde(rename = "out")]
    pub until: u32,
    /// When the voice begins and ends.
    pub speak: u32,
    pub hush: u32,
    /// Where it starts again while it waits for an answer.
    #[serde(rename = "loop", deserialize_with = "index")]
    pub again: Option<u32>,
    /// The strip goes on with the only thing that can follow.
    pub runs_on: bool,
    /// Nothing follows in the story.
    pub ends: bool,
    /// The beat it was staged after.
    #[serde(deserialize_with = "index")]
    pub before: Option<u32>,
}

/// The planner writes -1 for none.
fn index<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<u32>, D::Error> {
    Ok(u32::try_from(i64::deserialize(from)?).ok())
}

/// A short way from the end of one branch into a part that was staged after another. `from` and `to` count beats.
#[derive(Clone, Debug, Deserialize)]
pub struct Bridge {
    pub from: usize,
    pub to: usize,
    #[serde(rename = "in")]
    pub start: u32,
    #[serde(rename = "out")]
    pub end: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Cue {
    pub name: String,
    /// A frame of the strip.
    pub at: u32,
}

#[derive(Deserialize)]
pub struct Cast {
    pub name: String,
    pub class: String,
    pub present: [f64; 2],
    pub viewer: bool,
    pub stays: bool,
    #[serde(default)]
    pub looks: String,
    pub clips: Vec<Piece>,
    pub gaze: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Part {
    Body,
    Face,
}

/// Ten seconds of a body or a face.
#[derive(Deserialize)]
pub struct Piece {
    pub asset: String,
    pub part: Part,
    pub file: String,
    /// On the strip.
    pub start: u32,
    /// Of its own, at `fps`.
    pub frames: u32,
    pub fps: u32,
    pub names: Vec<String>,
    #[serde(default)]
    pub offsets: Vec<[f32; 3]>,
    #[serde(default)]
    pub takes: Vec<Take>,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    pub mute: Vec<String>,
    #[serde(default)]
    pub quiet: std::collections::BTreeMap<String, f32>,
}

/// A recorded clip over some of the bones or over a face, in seconds of the strip. Two are the same only when all of this is:
/// one recording can move the left arm in one take and the right one in another.
#[derive(Clone, PartialEq, Deserialize)]
pub struct Take {
    pub asset: String,
    /// The clip beside the plan, on the bones of this performer. Without it `asset` is one out of Unreal.
    #[serde(default)]
    pub file: Option<String>,
    pub bones: Vec<String>,
    pub at: f64,
    pub until: f64,
    pub from: f64,
    pub blend: f64,
    #[serde(rename = "loop")]
    pub again: bool,
}

impl Take {
    /// Where the clip is at a second of the strip, and how far it has taken over. None while it does not play.
    pub(super) fn at_second(&self, second: f64, length: f64) -> Option<(f64, f32)> {
        if second < self.at || second > self.until {
            return None;
        }
        let here = self.from + second - self.at;
        let here = if self.again && length > 0.0 { here % length } else { here.min(length) };
        // Without a blend it is there at once, also in its first and its last frame.
        let share = if self.blend > 0.0 { smooth(((second - self.at) / self.blend).min((self.until - second) / self.blend)) } else { 1.0 };
        Some((here, share as f32))
    }
}

#[derive(Clone, Deserialize)]
pub struct Line {
    pub asset: String,
    pub at: f64,
    /// The clip beside the plan. Without it `asset` is one out of Unreal.
    #[serde(default)]
    pub file: Option<String>,
}

/// Something to hear that begins at second `at`.
#[derive(Clone, Debug, Deserialize)]
pub struct Sound {
    pub asset: String,
    /// The recording itself, or empty for a sound that only exists as an asset.
    #[serde(default)]
    pub file: String,
    pub at: f64,
    pub seconds: f64,
    /// From whose mouth it comes. Empty for a mix that already has the room in it.
    #[serde(default)]
    pub who: String,
    #[serde(default)]
    pub speaker: String,
}

/// What the places of a scene themselves sound like: long loops that run on through every choice.
#[derive(Clone, Debug, Deserialize)]
pub struct Surroundings {
    pub loops: Vec<Loop>,
    /// Frames between two values of how loud a loop is.
    pub(super) step: u32,
    /// Which one is on when, in order.
    pub rows: Vec<Sounding>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Loop {
    /// Its name in BuildData/Acoustics.
    pub name: String,
    pub file: String,
    pub(super) levels: String,
}

/// From this second on it sounds like this place.
#[derive(Clone, Debug, Deserialize)]
pub struct Sounding {
    pub at: f64,
    /// Seconds in which it goes over from the one before.
    pub take: f32,
    pub name: String,
    /// The staging says so itself, whatever room somebody walks into.
    pub said: bool,
}

#[derive(Deserialize)]
pub struct Lamp {
    pub name: String,
    pub file: String,
    pub color: [f32; 3],
    pub lumens: f32,
    /// Half angles from the beam axis in degrees, from full strength to darkness.
    pub cone: Option<[f32; 2]>,
    pub size: f32,
    pub reach: f32,
    pub shadow: bool,
    pub people: bool,
    pub viewer: bool,
}

#[derive(Deserialize)]
pub struct Camera {
    pub file: String,
    pub channels: Vec<String>,
}

#[derive(Deserialize)]
pub struct Drop {
    pub size: f32,
    #[serde(rename = "in")]
    pub from_frame: f64,
    #[serde(rename = "out")]
    pub until_frame: f64,
    pub from: [f32; 3],
    pub to: [f32; 3],
}

#[derive(Deserialize)]
pub struct Prop {
    pub name: String,
    pub mesh: String,
    pub material: String,
    pub size: [f32; 3],
    pub file: String,
    /// It is only there on routes where somebody put it there.
    #[serde(default)]
    pub waits: bool,
}

#[derive(Deserialize)]
pub struct Wears {
    pub who: String,
    pub switch: String,
    pub state: String,
    pub beat: String,
    pub at: f64,
}

#[derive(Deserialize)]
pub struct Goes {
    pub at: f64,
    pub to: String,
}

/// Words in the picture. Sizes are shares of its height, and `middle` counts from the left and the top.
#[derive(Clone, Debug, Deserialize)]
pub struct Title {
    pub text: String,
    #[serde(rename = "in")]
    from: f64,
    #[serde(rename = "out")]
    until: f64,
    fade: [f64; 2],
    pub size: f32,
    pub apart: f32,
    pub middle: [f32; 2],
    pub color: [f32; 3],
    pub font: String,
}

impl Title {
    pub(super) fn shown(&self, second: f64, fps: f64) -> f32 {
        let frame = second * fps;
        if frame < self.from || frame >= self.until {
            return 0.0;
        }
        let share = |frames: f64, fade: f64| if fade > 0.0 { frames / fps / fade } else { 1.0 };
        smooth(share(frame - self.from, self.fade[0]).min(share(self.until - frame, self.fade[1]))) as f32
    }
}

/// From 0 to 1 without a jump in speed at either end.
pub fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn map(path: &Path) -> Result<Mmap> {
    heaven_asset::trail::note(path);
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    // SAFETY: the planner writes a file once under the hash of what is in it and never changes it.
    unsafe { Mmap::map(&file) }.with_context(|| format!("mapping {}", path.display()))
}

/// Rows of numbers in a file.
pub struct Floats {
    map: Mmap,
    width: usize,
}

impl Floats {
    pub fn open(path: &Path, width: usize) -> Result<Self> {
        let map = map(path)?;
        let row = width * size_of::<f32>();
        ensure!(!map.is_empty() && map.len() % row == 0, "{} does not hold rows of {width} numbers", path.display());
        Ok(Self { map, width })
    }

    pub fn rows(&self) -> usize {
        self.numbers().len() / self.width
    }

    pub fn numbers(&self) -> &[f32] {
        bytemuck::cast_slice(&self.map)
    }

    pub fn slice(&self, row: usize) -> &[f32] {
        &self.numbers()[row * self.width..][..self.width]
    }
}

/// Reads whole rows, and between two frames goes from one to the next.
pub trait Numbers {
    fn row<const N: usize>(&self, row: usize) -> [f32; N];
    fn at<const N: usize>(&self, frame: f64) -> [f32; N];
}

impl Numbers for Floats {
    fn row<const N: usize>(&self, row: usize) -> [f32; N] {
        let row = self.slice(row);
        std::array::from_fn(|i| row[i])
    }

    fn at<const N: usize>(&self, frame: f64) -> [f32; N] {
        let (first, next, share) = between(frame, self.rows());
        let (a, b) = (self.slice(first), self.slice(next));
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share)
    }
}

/// One byte for each frame.
pub struct Bytes(Mmap);

impl Bytes {
    pub fn open(path: &Path) -> Result<Self> {
        let map = map(path)?;
        ensure!(!map.is_empty(), "{} is empty", path.display());
        Ok(Self(map))
    }

    pub fn at(&self, frame: f64) -> f32 {
        f32::from(self.0[(frame.round() as usize).min(self.0.len() - 1)]) / 255.0
    }
}
