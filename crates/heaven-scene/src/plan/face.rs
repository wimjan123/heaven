use std::{collections::HashMap, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use heaven_anim::between;
use heaven_asset::pack::Clip;

use super::file::{Cast, Floats, Part, Take};

/// Seconds that a recorded face goes before its voice.
const EARLY: f64 = 0.025;
/// Seconds in which the staging makes room for the voice at both ends of a line.
const FADE: f64 = 0.15;

/// The curves of one face over the whole strip: what the staging wants, with the voice laid over it.
pub struct Face {
    pieces: Vec<Stretch>,
    takes: Vec<Played>,
    lines: Vec<Spoken>,
    /// How much of a staged curve is left while somebody speaks. The mouth belongs to the voice then.
    quiet: Vec<(u16, f32)>,
}

struct Stretch {
    /// In seconds.
    start: f64,
    fps: f64,
    frames: usize,
    /// All frames of one curve in a row.
    curves: Floats,
    controls: Vec<u16>,
}

struct Spoken {
    at: f64,
    clip: Arc<Clip>,
    /// The curve of the clip and the control it adds to.
    curves: Vec<(usize, u16)>,
}

/// A recorded expression, which replaces that of the staging. The voice still comes on top.
struct Played {
    take: Take,
    clip: Arc<Clip>,
    curves: Vec<(usize, u16)>,
}

/// One list of controls for everybody in the scene.
#[derive(Default)]
pub struct Names {
    pub list: Vec<String>,
    known: HashMap<String, u16>,
}

impl Names {
    fn of(&mut self, name: &str) -> u16 {
        if let Some(known) = self.known.get(name) {
            return *known;
        }
        let made = self.list.len() as u16;
        self.list.push(name.into());
        self.known.insert(name.into(), made);
        made
    }
}

/// The clip of a take: a file beside the plan, or one out of Unreal.
pub fn take(take: &Take, folder: &Path, voice: &mut impl FnMut(&str) -> Result<Arc<Clip>>, known: &mut HashMap<String, Arc<Clip>>) -> Result<Arc<Clip>> {
    beside(&take.asset, take.file.as_deref(), folder, voice, known)
}

/// A clip that lies beside the plan when it has a file, or else one out of Unreal.
fn beside(
    asset: &str,
    file: Option<&str>,
    folder: &Path,
    voice: &mut impl FnMut(&str) -> Result<Arc<Clip>>,
    known: &mut HashMap<String, Arc<Clip>>,
) -> Result<Arc<Clip>> {
    match file {
        Some(file) => clip(file, &mut |file| Clip::open(&folder.join(file)).map(Arc::new), known).context("plan the scene again"),
        None => clip(asset, voice, known),
    }
}

/// Asks for a clip once and remembers it, because a line often lies in two pieces.
pub fn clip(asset: &str, voice: &mut impl FnMut(&str) -> Result<Arc<Clip>>, known: &mut HashMap<String, Arc<Clip>>) -> Result<Arc<Clip>> {
    if let Some(clip) = known.get(asset) {
        return Ok(clip.clone());
    }
    let clip = voice(asset).with_context(|| format!("no clip {asset}"))?;
    known.insert(asset.into(), clip.clone());
    Ok(clip)
}

impl Face {
    pub fn open(
        row: &Cast,
        folder: &Path,
        fps: f64,
        names: &mut Names,
        voice: &mut impl FnMut(&str) -> Result<Arc<Clip>>,
        known: &mut HashMap<String, Arc<Clip>>,
    ) -> Result<Self> {
        let mut out = Self { pieces: Vec::new(), takes: Vec::new(), lines: Vec::new(), quiet: Vec::new() };
        for piece in row.clips.iter().filter(|piece| piece.part == Part::Face) {
            let frames = piece.frames as usize + 1;
            let curves = Floats::open(&folder.join(&piece.file), frames)?;
            ensure!(curves.rows() == piece.names.len(), "{} has other curves than its plan", piece.file);
            out.pieces.push(Stretch {
                start: f64::from(piece.start) / fps,
                fps: f64::from(piece.fps),
                frames,
                curves,
                controls: piece.names.iter().map(|name| names.of(name)).collect(),
            });
            if out.quiet.is_empty() {
                out.quiet = piece.quiet.iter().map(|(name, share)| (names.of(name), *share)).collect();
            }
            for row in &piece.takes {
                if out.takes.iter().any(|other| other.take == *row) {
                    continue;
                }
                let clip = take(row, folder, voice, known)?;
                // The staging says where she looks, because everybody stands somewhere else than in the recording.
                let mine = clip.track.curves.iter().enumerate().filter(|(_, name)| name.starts_with("CTRL_") && !name.contains("eyeLook"));
                out.takes.push(Played { curves: mine.map(|(curve, name)| (curve, names.of(name))).collect(), take: row.clone(), clip });
            }
            for line in &piece.lines {
                if out.lines.iter().any(|other| other.at == line.at) {
                    continue;
                }
                let clip = beside(&line.asset, line.file.as_deref(), folder, voice, known)?;
                // The head turns with the bones, so its angles are no expression. And a blink belongs to the staging alone.
                let mine = clip.track.curves.iter().enumerate().filter(|(_, name)| name.starts_with("CTRL_") && !piece.mute.contains(name));
                out.lines.push(Spoken { at: line.at, curves: mine.map(|(curve, name)| (curve, names.of(name))).collect(), clip });
            }
        }
        Ok(out)
    }

    pub fn fill(&self, second: f64, out: &mut [f32]) {
        out.fill(0.0);
        let piece = self.pieces.partition_point(|piece| piece.start <= second).max(1) - 1;
        let Some(piece) = self.pieces.get(piece) else { return };
        let (first, next, share) = between(nearly((second - piece.start) * piece.fps), piece.frames);
        for (curve, control) in piece.controls.iter().enumerate() {
            let row = piece.curves.slice(curve);
            out[usize::from(*control)] = row[first] + (row[next] - row[first]) * share;
        }
        for played in &self.takes {
            let Some((here, share)) = played.take.at_second(second, played.clip.seconds()) else { continue };
            let track = &played.clip.track;
            let (first, next, between) = between(nearly(here * f64::from(track.fps)), track.frames as usize);
            for (curve, control) in &played.curves {
                let row = played.clip.curve(*curve);
                let value = &mut out[usize::from(*control)];
                *value += (row[first] + (row[next] - row[first]) * between - *value) * share;
            }
        }
        // A picture stands there for a while after its moment, and ears forgive a mouth that is early sooner than one that is late.
        let said = second + EARLY;
        let speaks = |line: &&Spoken| (line.at..=line.at + line.clip.seconds()).contains(&said);
        let busy = self
            .lines
            .iter()
            .filter(speaks)
            .map(|line| ((said - line.at).min(line.at + line.clip.seconds() - said) / FADE).min(1.0) as f32)
            .fold(0.0, f32::max);
        if busy > 0.0 {
            for (control, share) in &self.quiet {
                out[usize::from(*control)] *= 1.0 - busy * (1.0 - share);
            }
        }
        for line in self.lines.iter().filter(speaks) {
            let track = &line.clip.track;
            let (first, next, share) = between(nearly((said - line.at) * f64::from(track.fps)), track.frames as usize);
            for (curve, control) in &line.curves {
                let row = line.clip.curve(*curve);
                out[usize::from(*control)] += row[first] + (row[next] - row[first]) * share;
            }
        }
        for value in out {
            *value = value.clamp(0.0, 1.0);
        }
    }
}

/// Seconds of the plan are rounded, and that may not put us a frame earlier.
fn nearly(frame: f64) -> f64 {
    if (frame - frame.round()).abs() < 1e-6 { frame.round() } else { frame }
}
