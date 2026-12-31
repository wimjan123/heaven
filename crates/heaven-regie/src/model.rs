//! Data models, camera math, note persistence, PNG annotation, and portable feedback bundles.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use glam::{Mat3, Quat, Vec3};
use heaven_render::{Camera, Lens, Quality, Settle};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Scene metadata provided by a game launcher.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneInfo {
    pub name: String,
    /// Optional dialogue lookup (`step_id -> "Speaker   Line text"`).
    #[serde(default)]
    pub lines: BTreeMap<String, String>,
}

/// Top-level configuration passed by a game when launching Regie.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub game: String,
    pub film_command: String,
    #[serde(default)]
    pub scenes: Vec<SceneInfo>,
    #[serde(default)]
    pub initial: Option<String>,
    /// Optional command (program + args; scene name is appended) run before opening a scene.
    #[serde(default)]
    pub prepare_scene: Vec<String>,
    /// Optional Rune CLI arguments (e.g. `--snap out.png --settle`); empty inherits `std::env::args()`.
    #[serde(default)]
    pub rune_args: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preview {
    #[default]
    Fast,
    Normal,
    High,
    Ultra,
}

impl Preview {
    pub const ALL: [Self; 4] = [Self::Fast, Self::Normal, Self::High, Self::Ultra];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "Snel (540p)",
            Self::Normal => "Normaal (720p)",
            Self::High => "Hoog (1080p)",
            Self::Ultra => "Ultra (native)",
        }
    }

    pub fn settings(self) -> ([u32; 2], Settle) {
        match self {
            Self::Fast => ([960, 540], Settle::Network(Quality::Balanced)),
            Self::Normal => ([1280, 720], Settle::Network(Quality::Balanced)),
            Self::High => ([1920, 1080], Settle::Network(Quality::Quality)),
            Self::Ultra => ([1920, 1080], Settle::Network(Quality::Whole)),
        }
    }
}

/// Aperture and metres to what is sharp, for a shot that has no lens of its own.
const PLAIN_LENS: Lens = Lens { fstop: 2.8, focus: 3.0 };
/// How near and how far a lens can be sharp, in metres.
const FOCUS: std::ops::RangeInclusive<f32> = 0.1..=1000.0;
const FSTOP: std::ops::RangeInclusive<f32> = 0.7..=32.0;

/// Camera offset relative to the original shot's axes (metres and degrees, pan right, tilt up).
/// As a step on top of another one, `focus` counts in tenths of the distance and `fstop` in thirds of a stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjustment {
    #[serde(skip_serializing_if = "is_zero")]
    pub right: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub forward: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub up: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub pan: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub tilt: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub roll: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub fov: f32,
    /// Metres from this camera to what is sharp. 0 keeps sharp what the shot has sharp, also from another spot.
    #[serde(skip_serializing_if = "is_zero")]
    pub focus: f32,
    /// 0 keeps the aperture of the shot.
    #[serde(skip_serializing_if = "is_zero")]
    pub fstop: f32,
    /// The camera stands still, and everything above counts from here. None moves along with the shot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub still: Option<Stand>,
}

/// Where the camera of a shot was in one of its frames.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stand {
    pub frame: u32,
    pub pose: CameraPose,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// The number as it is written, without the digits that only a wider float has.
fn exact(v: f32) -> Value {
    json!(v.to_string().parse::<f64>().unwrap_or(f64::from(v)))
}

/// To one part in `parts`, and never to minus zero.
fn round(v: f32, parts: f32) -> f32 {
    let n = (v * parts).round() / parts;
    if n == 0.0 { 0.0 } else { n }
}

impl Adjustment {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn offset(&self) -> Vec3 {
        Vec3::new(self.right, self.forward, self.up)
    }

    pub fn apply(&self, original: Camera) -> Camera {
        // Translation stays relative to the original shot, even after turning the lens.
        let eye = original.eye + original.turn * self.offset();
        Camera {
            eye,
            turn: original.turn
                * Quat::from_rotation_z(-self.pan.to_radians())
                * Quat::from_rotation_x(self.tilt.to_radians())
                * Quat::from_rotation_y(self.roll.to_radians()),
            width: if self.fov == 0.0 { original.width } else { self.fov.clamp(10.0, 130.0).to_radians() },
            lens: self.lens(original, eye),
        }
    }

    fn lens(&self, original: Camera, eye: Vec3) -> Option<Lens> {
        if original.lens.is_none() && self.focus == 0.0 && self.fstop == 0.0 {
            return None;
        }
        let own = original.lens.unwrap_or(PLAIN_LENS);
        let focus = if self.focus != 0.0 {
            self.focus
        } else if eye == original.eye {
            own.focus
        } else {
            // What the shot looks at stays sharp when the camera goes somewhere else.
            (original.eye + original.turn * Vec3::Y * own.focus).distance(eye).max(*FOCUS.start())
        };
        Some(Lens { fstop: if self.fstop == 0.0 { own.fstop } else { self.fstop }, focus })
    }

    /// This with a step on top. What still follows the shot goes on from what the camera has now, when it counts from `base`.
    pub fn moved(&self, step: &Self, base: &CameraPose) -> Self {
        let mut to = *self;
        to.right += step.right;
        to.forward += step.forward;
        to.up += step.up;
        to.pan += step.pan;
        to.tilt += step.tilt;
        to.roll += step.roll;
        if step.fov != 0.0 {
            to.fov = if self.fov == 0.0 { base.fov } else { self.fov } + step.fov;
        }
        let lens = self.apply(base.camera()).lens.unwrap_or(PLAIN_LENS);
        if step.focus != 0.0 {
            let from = if self.focus == 0.0 { lens.focus } else { self.focus };
            to.focus = round(from * 1.1_f32.powf(step.focus), 100.0);
        }
        if step.fstop != 0.0 {
            let from = if self.fstop == 0.0 { lens.fstop } else { self.fstop };
            to.fstop = round(from * 2.0_f32.powf(step.fstop / 3.0), 10.0);
        }
        to.clamp();
        to
    }

    /// Rotate a local camera-frame motion vector into the original shot's translation axes.
    pub fn local_motion(&self, right: f32, forward: f32, up: f32) -> Vec3 {
        let turn =
            Quat::from_rotation_z(-self.pan.to_radians()) * Quat::from_rotation_x(self.tilt.to_radians()) * Quat::from_rotation_y(self.roll.to_radians());
        turn * Vec3::new(right, forward, up)
    }

    pub fn clamp(&mut self) {
        self.right = self.right.clamp(-5000.0, 5000.0);
        self.forward = self.forward.clamp(-5000.0, 5000.0);
        self.up = self.up.clamp(-5000.0, 5000.0);
        self.pan = (self.pan + 180.0).rem_euclid(360.0) - 180.0;
        self.tilt = self.tilt.clamp(-180.0, 180.0);
        self.roll = self.roll.clamp(-180.0, 180.0);
        if self.fov != 0.0 {
            self.fov = self.fov.clamp(10.0, 130.0);
        }
        if self.focus != 0.0 {
            self.focus = self.focus.clamp(*FOCUS.start(), *FOCUS.end());
        }
        if self.fstop != 0.0 {
            self.fstop = self.fstop.clamp(*FSTOP.start(), *FSTOP.end());
        }
    }

    /// Rounded display/export copy matching the precision used in saved notes.
    pub fn rounded(&self) -> Self {
        let r3 = |v: f32| round(v, 1000.0);
        let r1 = |v: f32| round(v, 10.0);
        Self {
            right: r3(self.right),
            forward: r3(self.forward),
            up: r3(self.up),
            pan: r1(self.pan),
            tilt: r1(self.tilt),
            roll: r1(self.roll),
            fov: if self.fov == 0.0 { 0.0 } else { self.fov.round().clamp(10.0, 130.0) },
            focus: round(self.focus, 100.0),
            fstop: r1(self.fstop),
            still: self.still,
        }
    }

    pub fn to_json_object(&self) -> Value {
        let r = self.rounded();
        let mut map = Map::new();
        if r.right != 0.0 {
            map.insert("right".into(), exact(r.right));
        }
        if r.forward != 0.0 {
            map.insert("forward".into(), exact(r.forward));
        }
        if r.up != 0.0 {
            map.insert("up".into(), exact(r.up));
        }
        if r.pan != 0.0 {
            map.insert("pan".into(), exact(r.pan));
        }
        if r.tilt != 0.0 {
            map.insert("tilt".into(), exact(r.tilt));
        }
        if r.roll != 0.0 {
            map.insert("roll".into(), exact(r.roll));
        }
        if r.fov != 0.0 {
            map.insert("fov".into(), exact(r.fov));
        }
        if r.focus != 0.0 {
            map.insert("focus".into(), exact(r.focus));
        }
        if r.fstop != 0.0 {
            map.insert("fstop".into(), exact(r.fstop));
        }
        Value::Object(map)
    }
}

/// World Z-up expressed in the original shot's local translation axes.
pub fn world_up(shot: &CameraPose) -> Vec3 {
    let forward = Vec3::from(shot.forward);
    let up = Vec3::from(shot.up);
    Vec3::new(forward.cross(up).z, forward.z, up.z)
}

pub fn camera_jumped(before: Option<Camera>, after: Camera) -> bool {
    before.is_none_or(|before| {
        before.eye.distance_squared(after.eye) > 9.0
            || before.turn.angle_between(after.turn) > 35.0_f32.to_radians()
            || (before.width - after.width).abs() > 10.0_f32.to_radians()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LensPose {
    pub fstop: f32,
    /// Metres to what is sharp.
    pub focus: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub fov: f32,
    /// None has everything sharp. Notes from before this was kept have none either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<LensPose>,
}

impl CameraPose {
    pub fn from_camera(camera: Camera) -> Self {
        Self {
            eye: camera.eye.to_array(),
            forward: (camera.turn * Vec3::Y).to_array(),
            up: (camera.turn * Vec3::Z).to_array(),
            fov: camera.width.to_degrees(),
            lens: camera.lens.map(|it| LensPose { fstop: it.fstop, focus: it.focus }),
        }
    }

    pub fn camera(&self) -> Camera {
        let (forward, up) = (Vec3::from(self.forward), Vec3::from(self.up));
        Camera {
            eye: self.eye.into(),
            turn: Quat::from_mat3(&Mat3::from_cols(forward.cross(up), forward, up)).normalize(),
            width: self.fov.to_radians(),
            lens: self.lens.map(|it| Lens { fstop: it.fstop, focus: it.focus }),
        }
    }

    pub fn describe(&self) -> String {
        let fmt = |v: [f32; 3]| format!("[{:.5}, {:.5}, {:.5}]", v[0], v[1], v[2]);
        let lens = self.lens.map(|it| format!(", scherp op {:.2} m, diafragma f/{:.1}", it.focus, it.fstop)).unwrap_or_default();
        format!("positie {} m, vooruit {}, omhoog {}, horizontale beeldhoek {:.2}°{lens}", fmt(self.eye), fmt(self.forward), fmt(self.up), self.fov)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotInfo {
    pub frame: u32,
    pub size: [u32; 2],
    pub place: String,
    /// What the adjustment counts from: the shot itself in this frame, or in the one from which the camera stands still.
    pub original: CameraPose,
    pub view: CameraPose,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeatSummary {
    pub id: String,
    #[serde(rename = "in")]
    pub start: u32,
    #[serde(rename = "out")]
    pub end: u32,
    #[serde(default = "default_beat_kind")]
    pub kind: String,
}

fn default_beat_kind() -> String {
    "Cue".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeSummary {
    pub from: usize,
    pub to: usize,
    #[serde(rename = "in")]
    pub start: u32,
    #[serde(rename = "out")]
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutSummary {
    pub frame: u32,
    pub directed: bool,
    pub fov: f32,
    /// Seen through the eyes of somebody who stays about where she is. A camera that is taken out of them had better not turn with her head.
    #[serde(default)]
    pub eyes: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanSummary {
    pub scene: String,
    pub key: String,
    pub fps: u32,
    pub frames: u32,
    pub beats: Vec<BeatSummary>,
    #[serde(default)]
    pub bridges: Vec<BridgeSummary>,
    #[serde(default)]
    pub cuts: Vec<CutSummary>,
    /// Everybody in the scene. The file has more about each, so whoever opens the scene fills this in.
    #[serde(skip)]
    pub people: Vec<String>,
}

impl PlanSummary {
    /// The first frame of the shot that this frame is in.
    pub fn shot_start(&self, frame: u32) -> u32 {
        self.cuts.iter().rev().map(|it| it.frame).find(|start| *start <= frame).unwrap_or(0)
    }

    pub fn read_file(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
        let plan: Self = serde_json::from_str(&text).with_context(|| format!("invalid plan in {}", path.display()))?;
        ensure!(plan.frames > 0 && plan.fps > 0, "empty plan in {}", path.display());
        Ok(plan)
    }
}

/// Context linking a follow-up note to an earlier fix the director is reacting to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixReply {
    pub fix_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub scene: String,
    pub plan: String,
    pub fps: u32,
    pub start: u32,
    pub end: u32,
    pub at: String,
    pub until: String,
    pub camera: Adjustment,
    pub shot: ShotInfo,
    pub area: Option<[f32; 4]>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<FixReply>,
}

#[derive(Serialize, Deserialize)]
struct BookFile<T> {
    version: u32,
    notes: T,
}

pub fn timecode(frame: u32, fps: u32) -> String {
    let fps = fps.max(1);
    let total_seconds = frame / fps;
    let picture = frame % fps;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes:02}:{seconds:02}:{picture:02}")
}

pub fn span(note: &Note) -> String {
    let start = timecode(note.start, note.fps);
    let end = timecode(note.end, note.fps);
    if start == end { start } else { format!("{start} tot {end}") }
}

pub fn anchor(plan: &PlanSummary, frame: u32) -> String {
    for beat in &plan.beats {
        if beat.start <= frame && frame < beat.end {
            return format!("{} +{}f", beat.id, frame - beat.start);
        }
    }
    for bridge in &plan.bridges {
        if bridge.start <= frame && frame < bridge.end {
            let from = plan.beats.get(bridge.from).map_or("?", |b| b.id.as_str());
            let to = plan.beats.get(bridge.to).map_or("?", |b| b.id.as_str());
            return format!("overgang {from} naar {to}");
        }
    }
    "tussen twee fragmenten".into()
}

fn next_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let seq = u128::from(COUNTER.fetch_add(1, Ordering::Relaxed));
    let pid = u128::from(std::process::id());
    format!("{:032x}", (nanos << 32) ^ (pid << 16) ^ seq)
}

pub fn make_note(plan: &PlanSummary, start: u32, end: u32, shot: ShotInfo, camera: Adjustment, area: Option<[f32; 4]>) -> Note {
    Note {
        id: next_id(),
        scene: plan.scene.clone(),
        plan: plan.key.clone(),
        fps: plan.fps,
        start,
        end,
        at: anchor(plan, start),
        until: anchor(plan, end),
        camera: camera.rounded(),
        shot,
        area,
        text: String::new(),
        reply_to: None,
    }
}

pub fn read_notes(path: &Path) -> Result<Vec<Note>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let file: BookFile<Vec<Note>> = serde_json::from_str(&text).with_context(|| format!("invalid notes in {}", path.display()))?;
    ensure!(file.version == 1, "Onbekend formaat in {}", path.display());
    Ok(file.notes)
}

pub fn save_notes(path: &Path, notes: &[Note]) -> Result<()> {
    save_json(path, &BookFile { version: 1, notes })
}

pub(crate) fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let body = serde_json::to_string_pretty(value)? + "\n";
    fs::write(&tmp, body).with_context(|| format!("could not write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("could not replace {}", path.display()))?;
    Ok(())
}

/// Feedback written out as files that make sense on any machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundle {
    pub dir: PathBuf,
    /// The instructions first, then the pictures in the order in which the text names them.
    pub files: Vec<PathBuf>,
    pub text: String,
    /// Notes whose picture is no longer on disk.
    pub missing: usize,
}

/// `path` as other programs take it from the clipboard: absolute, and without the `\\?\` that
/// `canonicalize` puts before a drive on Windows.
fn shareable(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path).with_context(|| format!("no absolute path for {}", path.display()))?;
    let plain = path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|text| text.as_bytes().get(1) == Some(&b':'));
    Ok(plain.map_or_else(|| path.clone(), PathBuf::from))
}

/// Write the instructions and a numbered picture per note to a new folder under `folder/Kopie`.
/// Every copy gets its own folder, so an app that still has to read an earlier one can do so.
pub fn export_bundle(folder: &Path, notes: &[Note], game: &str, film_command: &str) -> Result<Bundle> {
    let dir = shareable(&folder.join("Kopie").join(next_id()))?;
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let instructions = dir.join("regieaanwijzingen.md");
    let mut files = vec![instructions.clone()];
    let mut pictures = Vec::with_capacity(notes.len());
    for (index, note) in notes.iter().enumerate() {
        let source = folder.join(format!("{}.png", note.id));
        if !source.is_file() {
            pictures.push(None);
            continue;
        }
        let name = format!("{:02}-{}.png", index + 1, note.scene);
        let target = dir.join(&name);
        // Saved pictures are replaced, never rewritten in place, so a hard link is a safe copy.
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(&source, &target).with_context(|| format!("could not copy {}", source.display()))?;
        }
        files.push(target);
        pictures.push(Some(name));
    }
    let missing = pictures.iter().filter(|name| name.is_none()).count();
    let text = feedback(notes, &pictures, game, film_command);
    fs::write(&instructions, format!("{text}\n")).with_context(|| format!("could not write {}", instructions.display()))?;
    Ok(Bundle { dir, files, text, missing })
}

/// The instructions for `notes`, with the file name of the picture of each note.
fn feedback(notes: &[Note], pictures: &[Option<String>], game: &str, film_command: &str) -> String {
    let mut lines = vec![
        format!("Verwerk deze regieaanwijzingen in {game}. Gebruik de tijden op de montagetijdlijn van {film_command}."),
        "Beeldnummers beginnen bij 0. Tijden staan in minuten, seconden en beeldnummer. Het laatste beeld telt mee.".into(),
        "Controleer de beweging en overgangen in de game. Voorkom verspringingen.".into(),
        "Bij elke aanwijzing hoort een beeld. De bestandsnaam staat erbij, het bestand is meegestuurd.".into(),
        "Vermeld elke opgeloste aanwijzing onderaan je commitbericht als:".into(),
        "Regie-Fix: <Scène> | <beat +offsetf of beeld nr> | <korte uitleg wat er gefixed is> [note:<notitie-id>]".into(),
    ];
    let mut previous: Option<&str> = None;
    for (note, picture) in notes.iter().zip(pictures) {
        if previous != Some(note.scene.as_str()) {
            lines.push(String::new());
            lines.push(format!("## {}", note.scene));
            lines.push(format!("BuildData/Story/{0}/montage.json en BuildData/Story/{0}/{0}.yarn", note.scene));
            previous = Some(&note.scene);
        }
        let mut frames = note.start.to_string();
        let mut where_at = note.at.clone();
        if note.end != note.start {
            frames.push_str(&format!(" t/m {}", note.end));
            where_at.push_str(&format!(" tot {}", note.until));
        }
        lines.push(String::new());
        lines.push(format!("{} ({} fps, beeld {frames}, plan {}) · {where_at} [notitie-id: {}]", span(note), note.fps, note.plan, note.id));
        if let Some(reply) = &note.reply_to {
            let commit_note = match reply.commit.as_deref() {
                Some(sha) => format!(" (commit {})", sha.get(..7).unwrap_or(sha)),
                None => String::new(),
            };
            lines.push(format!("Reactie op eerdere fix{commit_note}: \"{}\"", reply.summary));
            if let Some(orig) = reply.original_note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(format!("Oorspronkelijke notitie: \"{orig}\""));
            }
        }
        let trimmed = note.text.trim();
        let body = if !trimmed.is_empty() {
            trimmed
        } else if !note.camera.is_empty() {
            "Gebruik dit cameravoorstel."
        } else {
            "Bekijk dit moment."
        };
        lines.push(body.into());
        if let Some(area) = note.area {
            lines.push(format!(
                "Arcering vanaf linksboven in procenten (x, y, breedte, hoogte) {:.2}, {:.2}, {:.2}, {:.2}",
                area[0] * 100.0,
                area[1] * 100.0,
                area[2] * 100.0,
                area[3] * 100.0,
            ));
        }
        if !note.camera.is_empty() {
            lines.push(format!("Camera in {}, wereldassen met Z omhoog, op het eerste beeld.", note.shot.place));
            lines.push(format!("Origineel {}", note.shot.original.describe()));
            lines.push(format!("Voorstel {}", note.shot.view.describe()));
            lines.push(format!(
                "Aanpassing in de assen van het originele shot (m en graden, pan naar rechts, tilt omhoog, focus in m) {}",
                note.camera.to_json_object()
            ));
            lines.push(match note.camera.still {
                Some(from) => format!("De camera staat het hele shot stil. Origineel is het standpunt van het shot op beeld {}.", from.frame),
                None => "De camera beweegt mee met het originele shot.".into(),
            });
            lines.push("Dit voorstel geldt alleen voor dit shot, tot de volgende cut.".into());
        }
        lines.push(picture.as_ref().map_or_else(|| "Beeld ontbreekt".into(), |name| format!("Beeld {name}")));
    }
    lines.join("\n")
}

/// Save an RGBA8 image as PNG, drawing a gold hatched highlight box if `area` is present.
pub fn save_annotated_png(path: &Path, size: [u32; 2], pixels: &[u8], area: Option<[f32; 4]>) -> Result<()> {
    let [w, h] = size;
    let expected = (w as usize) * (h as usize) * 4;
    ensure!(pixels.len() >= expected, "incomplete pixel buffer for PNG export");
    let mut out = pixels[..expected].to_vec();
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    if let Some([ax, ay, aw, ah]) = area {
        let x0 = ((ax * w as f32).round() as i32).clamp(0, w as i32);
        let y0 = ((ay * h as f32).round() as i32).clamp(0, h as i32);
        let x1 = (((ax + aw) * w as f32).round() as i32).clamp(x0, w as i32);
        let y1 = (((ay + ah) * h as f32).round() as i32).clamp(y0, h as i32);
        let gold = [255u8, 188u8, 112u8];
        for y in y0..y1 {
            for x in x0..x1 {
                let border = x < x0 + 2 || x >= x1 - 2 || y < y0 + 2 || y >= y1 - 2;
                let stripe = (x + y).rem_euclid(12) < 2;
                let alpha = if border {
                    1.0_f32
                } else if stripe {
                    0.55
                } else {
                    0.18
                };
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                for c in 0..3 {
                    out[idx + c] = (out[idx + c] as f32 * (1.0 - alpha) + gold[c] as f32 * alpha).round() as u8;
                }
            }
        }
    }
    let tmp = path.with_extension("png.tmp");
    let file = File::create(&tmp).with_context(|| format!("could not create {}", tmp.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&out)?;
    writer.finish()?;
    fs::rename(&tmp, path).with_context(|| format!("could not move {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_plan() -> PlanSummary {
        PlanSummary {
            scene: "Take".into(),
            key: "version".into(),
            fps: 30,
            frames: 130,
            beats: vec![
                BeatSummary { id: "hello".into(), start: 0, end: 30, kind: "Line".into() },
                BeatSummary { id: "door".into(), start: 32, end: 116, kind: "Cue".into() },
            ],
            bridges: vec![BridgeSummary { from: 1, to: 0, start: 118, end: 130 }],
            people: Vec::new(),
            cuts: vec![CutSummary { frame: 0, directed: true, fov: 75.0, eyes: false }, CutSummary { frame: 45, directed: true, fov: 50.0, eyes: false }],
        }
    }

    fn sample_shot() -> ShotInfo {
        let base = CameraPose { eye: [1.0, 2.0, 3.0], forward: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 75.0, lens: None };
        ShotInfo { frame: 29, size: [160, 90], place: "Studio".into(), original: base, view: CameraPose { eye: [1.25, 2.0, 3.0], ..base } }
    }

    #[test]
    fn strip_timecodes_and_anchors() {
        let plan = sample_plan();
        assert_eq!(timecode(30 * 60 + 17, 30), "01:00:17");
        assert_eq!(anchor(&plan, 29), "hello +29f");
        assert_eq!(anchor(&plan, 30), "tussen twee fragmenten");
        assert_eq!(anchor(&plan, 32), "door +0f");
        assert_eq!(anchor(&plan, 118), "overgang door naar hello");
    }

    #[test]
    fn local_motion_and_world_up_match_shot_axes() {
        let adj = Adjustment { pan: 90.0, ..Adjustment::default() };
        let turned = adj.local_motion(0.0, 1.0, 0.0);
        assert!(turned.abs_diff_eq(Vec3::X, 1e-5));

        let pitch = 30.0_f32.to_radians();
        let pitched = CameraPose { eye: [0.0; 3], forward: [0.0, pitch.cos(), pitch.sin()], up: [0.0, -pitch.sin(), pitch.cos()], fov: 75.0, lens: None };
        let up = world_up(&pitched);
        assert!(up.abs_diff_eq(Vec3::new(0.0, 0.5, pitch.cos()), 1e-5));
    }

    #[test]
    fn offsets_follow_shot_and_jumps_trigger_cut() {
        let base = Camera { eye: Vec3::Z, turn: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), ..Camera::default() };
        assert_eq!(CameraPose::from_camera(Adjustment::default().apply(base)), CameraPose::from_camera(base));
        let changed = Adjustment { right: 2.0, up: 1.0, forward: 3.0, pan: 90.0, fov: 50.0, ..Adjustment::default() }.apply(base);
        assert!(changed.eye.abs_diff_eq(Vec3::new(-3.0, 2.0, 2.0), 1e-5));
        assert!((changed.turn * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-5));
        assert!((changed.width.to_degrees() - 50.0).abs() < 1e-3);

        let origin = Camera { eye: Vec3::ZERO, turn: Quat::IDENTITY, width: 75.0_f32.to_radians(), ..Camera::default() };
        assert!(camera_jumped(None, origin));
        let nudged = Adjustment { right: 0.2, forward: 0.2, pan: 5.0, ..Adjustment::default() }.apply(origin);
        assert!(!camera_jumped(Some(origin), nudged));
        assert!(camera_jumped(Some(origin), Adjustment { forward: 4.0, ..Adjustment::default() }.apply(origin)));
        assert!(camera_jumped(Some(origin), Adjustment { pan: 45.0, ..Adjustment::default() }.apply(origin)));
        assert!(camera_jumped(Some(origin), Adjustment { fov: 50.0, ..Adjustment::default() }.apply(origin)));
    }

    #[test]
    fn what_the_shot_looks_at_stays_sharp_until_the_focus_is_set() {
        let own = Lens { fstop: 8.0, focus: 0.4 };
        let base = Camera { eye: Vec3::Z, turn: Quat::IDENTITY, lens: Some(own), ..Camera::default() };
        let lens = |it: Adjustment| it.apply(base).lens.unwrap();
        // Turning on the spot leaves the lens alone, and going back takes the focus along.
        assert_eq!(lens(Adjustment { pan: 60.0, ..Adjustment::default() }), own);
        let back = lens(Adjustment { forward: -10.0, ..Adjustment::default() });
        assert!((back.focus - 10.4).abs() < 1e-4 && back.fstop == 8.0);
        assert_eq!(lens(Adjustment { forward: -10.0, focus: 3.0, fstop: 1.4, ..Adjustment::default() }), Lens { fstop: 1.4, focus: 3.0 });

        // A shot without a lens only gets one when somebody asks.
        let plain = Camera { lens: None, ..base };
        assert_eq!(Adjustment { forward: -10.0, ..Adjustment::default() }.apply(plain).lens, None);
        assert_eq!(Adjustment { focus: 5.0, ..Adjustment::default() }.apply(plain).lens, Some(Lens { focus: 5.0, ..PLAIN_LENS }));
    }

    #[test]
    fn a_pose_gives_its_camera_back() {
        let turn = Quat::from_euler(glam::EulerRot::ZXY, 2.0, 0.6, -0.3);
        let camera = Camera { eye: Vec3::new(1.0, -2.0, 3.0), turn, width: 1.1, lens: Some(Lens { fstop: 4.0, focus: 2.5 }) };
        let back = CameraPose::from_camera(camera).camera();
        assert_eq!((back.eye, back.lens), (camera.eye, camera.lens));
        assert!(back.turn.angle_between(turn) < 1e-3 && (back.width - 1.1).abs() < 1e-6);
    }

    #[test]
    fn steps_of_the_lens_go_on_from_what_is_shown() {
        let base = CameraPose { lens: Some(LensPose { fstop: 4.0, focus: 2.0 }), ..sample_shot().original };
        // From 8 m further back the shot looks at something 10 m away.
        let back = Adjustment { forward: -8.0, ..Adjustment::default() };
        let nearer = back.moved(&Adjustment { focus: -1.0, ..Adjustment::default() }, &base);
        assert_eq!(nearer.focus, 9.09);
        assert_eq!(nearer.fstop, 0.0);
        let open = nearer.moved(&Adjustment { fstop: -3.0, ..Adjustment::default() }, &base);
        assert_eq!((open.focus, open.fstop), (9.09, 2.0));
        // It never sticks at the near end, and never goes past it.
        let near = Adjustment { focus: 0.1, ..Adjustment::default() };
        assert!(near.moved(&Adjustment { focus: 1.0, ..Adjustment::default() }, &base).focus > 0.1);
        assert_eq!(near.moved(&Adjustment { focus: -1.0, ..Adjustment::default() }, &base).focus, 0.1);
    }

    #[test]
    fn notes_from_before_the_lens_still_open() {
        let old = r#"{"eye":[1.0,2.0,3.0],"forward":[0.0,1.0,0.0],"up":[0.0,0.0,1.0],"fov":75.0}"#;
        assert_eq!(serde_json::from_str::<CameraPose>(old).unwrap().lens, None);
        let camera: Adjustment = serde_json::from_str(r#"{"right":0.25}"#).unwrap();
        assert_eq!(camera, Adjustment { right: 0.25, ..Adjustment::default() });
    }

    #[test]
    fn notes_round_trip_feedback_and_png() {
        let plan = sample_plan();
        let mut note = make_note(
            &plan,
            29,
            100,
            sample_shot(),
            Adjustment { right: 0.25, focus: 4.2, still: Some(Stand { frame: 12, pose: sample_shot().original }), ..Adjustment::default() },
            Some([0.1, 0.2, 0.3, 0.4]),
        );
        note.text = "Draai iets voor de deur.".into();
        let dir = std::env::temp_dir().join(format!("heaven-regie-model-test-{}", next_id()));
        fs::create_dir_all(&dir).unwrap();
        let json_path = dir.join("Take.json");
        assert!(read_notes(&json_path).unwrap().is_empty());
        save_notes(&json_path, std::slice::from_ref(&note)).unwrap();
        assert_eq!(read_notes(&json_path).unwrap(), vec![note.clone()]);

        let png_path = dir.join(format!("{}.png", note.id));
        let pixels = vec![40u8; 64 * 36 * 4];
        save_annotated_png(&png_path, [64, 36], &pixels, note.area).unwrap();
        let picture = fs::read(&png_path).unwrap();
        assert!(picture.len() > 64);

        // The second note lost its picture and replies to an earlier fix.
        let mut lost = Note { id: next_id(), ..note.clone() };
        lost.reply_to = Some(FixReply {
            fix_id: "git:deadbeef:0".into(),
            commit: Some("deadbeef1234".into()),
            summary: "Camera 20 cm naar rechts gezet.".into(),
            original_note: Some("Ze staat achter het kozijn.".into()),
        });
        let bundle = export_bundle(&dir, &[note.clone(), lost.clone()], "Sample Game", "sample film").unwrap();
        let text = &bundle.text;
        for expected in [
            "Sample Game",
            "sample film",
            "Regie-Fix: <Scène>",
            &format!("[notitie-id: {}]", note.id),
            "Reactie op eerdere fix (commit deadbee): \"Camera 20 cm naar rechts gezet.\"",
            "Oorspronkelijke notitie: \"Ze staat achter het kozijn.\"",
            "00:00:29 tot 00:03:10",
            "hello +29f tot door +68f",
            "10.00, 20.00, 30.00, 40.00",
            "1.25000",
            "Studio",
            "Draai iets voor de deur.",
            "BuildData/Story/Take/montage.json",
            "\"focus\":4.2",
            "op beeld 12",
            "Beeld 01-Take.png",
            "Beeld ontbreekt",
        ] {
            assert!(text.contains(expected), "missing {expected} in:\n{text}");
        }

        assert!(!text.contains(dir.to_str().unwrap()), "a path of this machine in:\n{text}");
        assert_eq!(bundle.missing, 1);
        assert_eq!(bundle.files, [bundle.dir.join("regieaanwijzingen.md"), bundle.dir.join("01-Take.png")]);
        assert_eq!(fs::read_to_string(&bundle.files[0]).unwrap(), format!("{text}\n"));
        assert_eq!(fs::read(&bundle.files[1]).unwrap(), picture);

        // A folder relative to the working directory still gives paths that work everywhere.
        #[cfg(unix)]
        {
            let up = "../".repeat(std::env::current_dir().unwrap().components().count() - 1);
            let relative = Path::new(&up).join(dir.strip_prefix("/").unwrap());
            let bundle = export_bundle(&relative, std::slice::from_ref(&note), "Sample Game", "sample film").unwrap();
            assert_eq!(bundle.missing, 0);
            assert!(bundle.files.iter().all(|file| file.is_absolute() && file.is_file()));
        }

        // A later copy leaves the files of an earlier one alone.
        let again = export_bundle(&dir, std::slice::from_ref(&note), "Sample Game", "sample film").unwrap();
        assert_ne!(again.dir, bundle.dir);
        assert!(bundle.files.iter().all(|file| file.is_file()));
        let _ = fs::remove_dir_all(&dir);
    }
}
