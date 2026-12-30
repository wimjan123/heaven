//! What somebody hears: the voices and sounds of a plan, with the place around them.
//!
//! The planner has already put every sound in the room, with its distance, a way to both ears and the echo of the place, as
//! it has to sound. What is left is to play the right piece at the right sample. The mixer gets the way through the strip
//! ahead of time and nothing else, so a film and a game sound the same, and a jump falls between two samples.

mod air;
pub mod hum;
mod speaker;
mod wave;
mod world;

use std::{collections::HashMap, ops::Range, path::Path, sync::Arc};

use anyhow::{Context, Result};
use heaven_scene::plan::Plan;

pub use air::{Air, Echo, Order, Tone};
pub use speaker::{PAUSE, Speaker};
pub use wave::{Wave, write};
pub use world::{Heard, World};

use crate::{
    play::Stretch,
    settings::{Levels, STEPS},
};

pub const RATE: u32 = 48_000;

/// Left and right.
pub type Sample = [f32; 2];

/// What kind of sound something is, for whoever wants some of them softer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Voices,
    Music,
    #[default]
    Effects,
    /// Everything of a scene in one recording. Only the whole sound can be turned down there.
    Mix,
}

/// How loud the player wants it, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gains {
    pub whole: f32,
    pub voices: f32,
    pub music: f32,
    pub effects: f32,
}

impl Default for Gains {
    fn default() -> Self {
        Self { whole: 1.0, voices: 1.0, music: 1.0, effects: 1.0 }
    }
}

impl From<Levels> for Gains {
    /// An ear hears steps of the same size this way. The highest one is exactly as it was recorded.
    fn from(from: Levels) -> Self {
        let gain = |step: u8| (f32::from(step.min(STEPS)) / f32::from(STEPS)).powi(2);
        Self { whole: gain(from.whole), voices: gain(from.voices), music: gain(from.music), effects: gain(from.effects) }
    }
}

impl Gains {
    pub fn of(&self, part: Part) -> f32 {
        match part {
            Part::Voices => self.voices,
            Part::Music => self.music,
            Part::Effects => self.effects,
            Part::Mix => 1.0,
        }
    }

    /// A part of the way there, so that nothing clicks while somebody turns it down.
    pub fn near(&self, to: &Self, share: f32) -> Self {
        let go = |from: f32, to: f32| if (to - from).abs() < 1e-4 { to } else { from + (to - from) * share };
        Self { whole: go(self.whole, to.whole), voices: go(self.voices, to.voices), music: go(self.music, to.music), effects: go(self.effects, to.effects) }
    }
}

/// Samples in which something that is cut off dies away, and in which something that begins in its middle comes up.
const SOFT: f32 = 1440.0;
const QUICK: f32 = 240.0;
/// Samples between two looks at how loud everything has to be.
const STEP: usize = 256;
/// How fast the background follows its level, each second, when nothing says how long it takes.
const FOLLOWS: f32 = 2.5;
/// No line and no step is this long, in seconds. It is a scene that was mixed as one recording.
const WHOLE: f64 = 45.0;
/// Seconds in which another loudness is there.
const LEVELS: f32 = 0.05;
/// A strip that is this many seconds sooner or later than it was said goes at another speed, and did not go elsewhere.
const DRIFTS: f64 = 0.3;
/// Nothing gets louder than this.
const CEILING: f32 = 0.97;

fn samples(seconds: f64) -> i64 {
    (seconds * f64::from(RATE)).round() as i64
}

/// Everything a scene can sound like. The files are only mapped, so it takes no memory and no time to open.
#[derive(Default)]
pub struct Score {
    /// In the order in which they begin on the strip.
    sounds: Vec<Sound>,
    longest: i64,
    /// The loops of all places. Empty in a game, where [`World`] picks them by the room that he is in.
    backgrounds: Vec<Background>,
}

#[derive(Clone)]
struct Sound {
    /// Its name in the plan.
    asset: String,
    at: i64,
    wave: Arc<Wave>,
    part: Part,
}

struct Background {
    wave: Arc<Wave>,
    /// How loud it is at each step of the strip, black at the end already taken off.
    levels: Vec<f32>,
}

impl Score {
    pub fn open(plan: &Plan) -> Result<Self> {
        let mut waves: HashMap<&str, Arc<Wave>> = HashMap::new();
        let mut wave = |file| -> Result<Arc<Wave>> {
            Ok(match waves.get(file) {
                Some(known) => known.clone(),
                None => waves.entry(file).or_insert(Arc::new(Wave::open(Path::new(file))?)).clone(),
            })
        };
        let whole = 0.0..f64::from(plan.frames()) / plan.fps() + 1.0;
        let mut sounds = Vec::new();
        for sound in plan.sounds(whole.clone()).iter().filter(|it| !it.file.is_empty()) {
            let part = if !sound.speaker.is_empty() {
                Part::Voices
            } else if sound.seconds > WHOLE {
                Part::Mix
            } else {
                Part::Effects
            };
            sounds.push(Sound {
                asset: sound.asset.clone(),
                at: samples(sound.at),
                wave: wave(&sound.file).with_context(|| format!("the sound of {}", sound.asset))?,
                part,
            });
        }
        Ok(Self { longest: sounds.iter().map(|it| it.wave.len()).max().unwrap_or(0), sounds, backgrounds: Vec::new() })
    }

    /// Only this one sound of the plan, by its name, for whoever listens to a line by itself.
    pub fn only(&self, asset: &str) -> Self {
        let sounds: Vec<_> = self.sounds.iter().filter(|it| it.asset == asset).cloned().collect();
        Self { longest: sounds.iter().map(|it| it.wave.len()).max().unwrap_or(0), sounds, backgrounds: Vec::new() }
    }

    /// With the place around it, as the strip has it, for a film without a player.
    pub fn with_places(mut self, plan: &Plan) -> Result<Self> {
        let end = f64::from(plan.frames()) / plan.fps() + 1.0;
        for (index, around) in plan.loops().iter().enumerate() {
            let level = |step: usize| {
                let second = step as f64 * STEP as f64 / f64::from(RATE);
                let here = plan.sounding(second).is_some_and(|it| it.name == around.name);
                if here { plan.hushes(index, second) * (1.0 - plan.dark(second)) } else { 0.0 }
            };
            let levels: Vec<f32> = (0..samples(end) as usize / STEP).map(level).collect();
            if levels.iter().any(|it| *it > 0.0) {
                self.backgrounds.push(Background { wave: Arc::new(Wave::open(Path::new(&around.file))?), levels });
            }
        }
        Ok(self)
    }

    /// Opens all sound and place loops of a plan for full-scene film mixing.
    pub fn open_film(plan: &Plan) -> Result<Self> {
        Self::open(plan)?.with_places(plan)
    }

    /// The numbers of the sounds that begin in this part of the strip.
    fn begins(&self, strip: Range<i64>) -> Range<usize> {
        let first = self.sounds.partition_point(|it| it.at < strip.start);
        first..first + self.sounds[first..].partition_point(|it| it.at < strip.end)
    }

    /// Whether a sound begins in this part of the strip.
    pub fn speaks(&self, strip: Range<f64>) -> bool {
        !self.begins(samples(strip.start)..samples(strip.end)).is_empty()
    }

    /// Whether somebody is talking at this second of the strip.
    pub fn talks(&self, second: f64) -> bool {
        let now = samples(second);
        self.sounds[self.begins(now - self.longest..now + 1)].iter().any(|it| it.part == Part::Voices && now < it.at + it.wave.len())
    }

    /// Something of this kind to try a loudness with: the one that began last before this second, or else the first after it.
    pub fn sample(&self, part: Part, second: f64) -> Option<Arc<Wave>> {
        let here = self.sounds.partition_point(|it| it.at <= samples(second));
        let fits = |it: &&Sound| it.part == part;
        self.sounds[..here].iter().rev().find(fits).or(self.sounds[here..].iter().find(fits)).map(|it| it.wave.clone())
    }

    /// Makes sure that nothing in this part of the strip still has to come from the disk.
    pub fn fetch(&self, strip: Range<f64>) {
        for sound in &self.sounds[self.begins(samples(strip.start) - self.longest..samples(strip.end))] {
            sound.wave.fetch(0..sound.wave.len());
        }
    }
}

/// A stretch in samples: when it begins, and which part of the strip it is.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    at: i64,
    strip: Range<i64>,
}

impl Piece {
    /// Whether the strip simply goes on. Two stretches that meet can lie a sample apart by rounding.
    fn runs_into(&self, next: &Self) -> bool {
        (self.strip.end - next.strip.start).abs() <= 2
    }
}

/// A sound that plays now.
struct Voice {
    sound: usize,
    from: i64,
    loud: f32,
    /// What `loud` gains with every sample.
    gains: f32,
}

/// Mixes everything into two ears. It asks for no memory while it plays.
pub struct Mixer {
    score: Arc<Score>,
    way: Vec<Piece>,
    here: Option<Piece>,
    /// Every sound of it before this sample of the strip has begun already.
    begun: i64,
    voices: Vec<Voice>,
    /// The sample of the clock that comes next.
    clock: i64,
    /// How loud each background is now.
    around: Vec<f32>,
    limit: Limit,
    /// How loud the player wants each kind, and how loud it is on its way there.
    pub wanted: Gains,
    gains: Gains,
}

/// How far everything is turned down so that it does not clip.
pub struct Limit(f32);

impl Default for Limit {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Limit {
    /// Turn down what would be too loud, at once, and let go of it slowly.
    pub fn hold(&mut self, out: &mut [Sample]) {
        for out in out.chunks_mut(STEP) {
            let peak = out.iter().flatten().fold(0.0f32, |peak, it| peak.max(it.abs()));
            let wanted = if peak > CEILING { CEILING / peak } else { 1.0 };
            let from = self.0.min(wanted);
            let until = if wanted < from { wanted } else { (from + 0.004).min(wanted) };
            for (index, to) in out.iter_mut().enumerate() {
                let gain = from + (until - from) * index as f32 / STEP as f32;
                to[0] *= gain;
                to[1] *= gain;
            }
            self.0 = until;
        }
    }
}

impl Mixer {
    /// Begins to play at this second of the clock.
    pub fn new(score: Arc<Score>, at: f64) -> Self {
        Self {
            around: vec![0.0; score.backgrounds.len()],
            score,
            way: Vec::with_capacity(64),
            here: None,
            begun: 0,
            voices: Vec::with_capacity(64),
            clock: samples(at),
            limit: Limit::default(),
            wanted: Gains::default(),
            gains: Gains::default(),
        }
    }

    /// The second of the clock that comes next.
    pub fn clock(&self) -> f64 {
        self.clock as f64 / f64::from(RATE)
    }

    /// What will play from now on. Everything that was said before about the time to come no longer counts.
    pub fn follow(&mut self, way: &[Stretch]) {
        self.way.clear();
        self.way.extend(way.iter().map(|it| {
            let from = samples(it.strip.start);
            // The length comes from the clock, so that no sample falls between two stretches.
            Piece { at: samples(it.at), strip: from..from + samples(it.at + it.strip.end - it.strip.start) - samples(it.at) }
        }));
        // The same stretch a little sooner or later goes on as it was: what sounds sounds on, and nothing begins twice or not at all.
        let next = self.way.partition_point(|it| it.at <= self.clock).checked_sub(1).map(|it| &self.way[it]);
        if let Some((here, next)) = self.here.as_mut().zip(next) {
            let off = (next.at - next.strip.start) - (here.at - here.strip.start);
            if off != 0 && off.abs() <= samples(DRIFTS) && (next.strip.end - here.strip.end).abs() <= 2 {
                here.clone_from(next);
            }
        }
    }

    /// Go to another second of the clock, for a sound card that was away for a while. What plays there begins again from there.
    pub fn jump(&mut self, at: f64) {
        self.clock = samples(at);
        self.here = None;
        self.hush();
    }

    /// Everything that plays now dies out.
    fn hush(&mut self) {
        self.voices.iter_mut().for_each(|voice| voice.gains = -1.0 / SOFT);
    }

    /// The next samples.
    pub fn fill(&mut self, out: &mut [Sample]) {
        let mut done = 0;
        while done < out.len() {
            let index = self.way.partition_point(|it| it.at <= self.clock);
            let piece = index.checked_sub(1).map(|index| self.way[index].clone());
            // Up to where the way turns, and never far, because the background has to follow.
            let turn = self.way.get(index).map_or(i64::MAX, |next| next.at - self.clock);
            let count = turn.min(STEP as i64).min((out.len() - done) as i64) as usize;
            self.enter(piece);
            self.mix(&mut out[done..done + count]);
            self.clock += count as i64;
            done += count;
        }
    }

    /// Take over the stretch that is on now.
    fn enter(&mut self, piece: Option<Piece>) {
        if piece == self.here {
            return;
        }
        if let Some(next) = &piece {
            // The same stretch can come again from another start, as when somebody asks what is ahead halfway.
            self.begun = next.strip.start + self.clock - next.at;
            let same = self.here.as_ref().is_some_and(|was| was.runs_into(next) || was.at - was.strip.start == next.at - next.strip.start);
            if !same {
                self.hush();
                let now = next.strip.start + self.clock - next.at;
                let score = self.score.clone();
                for sound in score.begins(now - score.longest..now) {
                    let from = now - score.sounds[sound].at;
                    if from < score.sounds[sound].wave.len() {
                        self.sing(Voice { sound, from, loud: 0.0, gains: 1.0 / QUICK });
                    }
                }
            }
        } else {
            self.hush();
        }
        self.here = piece;
    }

    fn sing(&mut self, voice: Voice) {
        // More than this at once is a mistake in the staging, and asking for memory here could be heard.
        if self.voices.len() < self.voices.capacity() {
            self.voices.push(voice);
        }
    }

    fn mix(&mut self, out: &mut [Sample]) {
        out.fill([0.0; 2]);
        let score = self.score.clone();
        let strip = self.here.as_ref().map(|it| it.strip.start + self.clock - it.at..it.strip.end);
        if let Some(now) = strip.clone().filter(|now| now.start < now.end) {
            let until = now.end.min(now.start + out.len() as i64);
            for sound in score.begins(self.begun..until.max(self.begun)) {
                // One that a strip in a hurry went past begins now, and from its beginning.
                self.sing(Voice { sound, from: (now.start - score.sounds[sound].at).min(0), loud: 1.0, gains: 0.0 });
            }
            self.begun = self.begun.max(until);
        }
        let was = self.gains;
        self.gains = was.near(&self.wanted, (out.len() as f32 / RATE as f32 / LEVELS).min(1.0));
        let count = out.len() as f32;
        // The same loudness for all of it, or a little more or less with every sample.
        let gain = |part: Part, index: usize| was.of(part) + (self.gains.of(part) - was.of(part)) * index as f32 / count;
        for voice in &mut self.voices {
            let Sound { wave, part, .. } = &score.sounds[voice.sound];
            for (index, to) in out.iter_mut().enumerate().skip((-voice.from).max(0) as usize) {
                let [left, right] = wave.at(voice.from + index as i64);
                let loud = voice.loud * gain(*part, index);
                to[0] += left * loud;
                to[1] += right * loud;
                voice.loud = (voice.loud + voice.gains).clamp(0.0, 1.0);
            }
            voice.from += out.len() as i64;
        }
        self.voices.retain(|voice| voice.from < score.sounds[voice.sound].wave.len() && (voice.loud > 0.0 || voice.gains > 0.0));

        for (around, is) in score.backgrounds.iter().zip(&mut self.around) {
            let level = strip.clone().and_then(|now| around.levels.get(now.start.min(now.end).max(0) as usize / STEP)).copied().unwrap_or(0.0);
            let next = *is + (level - *is) * (FOLLOWS * out.len() as f32 / RATE as f32).min(1.0);
            let gains = (next - *is) / out.len() as f32;
            for (index, to) in out.iter_mut().enumerate() {
                let [left, right] = around.wave.at((self.clock + index as i64).rem_euclid(around.wave.len()));
                *is += gains;
                let loud = *is * gain(Part::Effects, index);
                to[0] += left * loud;
                to[1] += right * loud;
            }
        }
        self.limit.hold(out);
    }
}

/// What somebody hears on a way through the strip, from the first stretch to the end of the last one. A film that begins in the
/// middle of a line has a first stretch that began before the clock did, and starts at 0 all the same.
pub fn render(score: &Arc<Score>, way: &[Stretch]) -> Vec<Sample> {
    let (Some(first), Some(last)) = (way.first(), way.last()) else { return Vec::new() };
    let begin = first.at.max(0.0);
    let from = first.strip.start + begin - first.at;
    let mut mixer = Mixer::new(score.clone(), begin);
    mixer.follow(way);
    let mut out = vec![[0.0; 2]; samples(last.at + last.strip.end - last.strip.start - begin).max(0) as usize];
    // A film that begins halfway is in the rain already. At the start of a scene the rain comes up.
    if from > 0.0 {
        let step = samples(from).max(0) as usize / STEP;
        mixer.around = score.backgrounds.iter().map(|it| it.levels.get(step).copied().unwrap_or(0.0)).collect();
    }
    mixer.fill(&mut out);
    out
}

/// Mixes a pre-opened [`Score`] over `strip` into stereo PCM samples.
pub fn mix_film(score: &Arc<Score>, strip: Range<f64>) -> Vec<Sample> {
    render(score, &[Stretch { at: 0.0, strip }])
}

/// The sound under a stretch of the strip, for a film from one second until another.
pub fn film(plan: &Plan, strip: Range<f64>) -> Result<Vec<Sample>> {
    Ok(mix_film(&Arc::new(Score::open_film(plan)?), strip))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two clicks on the strip, at half a second and at one second, each a hundred samples long.
    fn clicks() -> Arc<Score> {
        let wave = Arc::new(Wave::made(&[0.5; 100]).unwrap());
        let sound = |at: f64| Sound { asset: String::new(), at: samples(at), wave: wave.clone(), part: Part::Effects };
        Arc::new(Score { sounds: vec![sound(0.5), sound(1.0)], longest: 100, backgrounds: Vec::new() })
    }

    /// Plays two seconds in pictures of a sixtieth, with the strip as far behind the clock as `late` says at each second, and gives when
    /// each sound began.
    fn begins(late: impl Fn(f64) -> f64) -> Vec<f64> {
        let (mut mixer, mut out) = (Mixer::new(clicks(), 0.0), Vec::new());
        for picture in 0..120 {
            let at = late(f64::from(picture) / 60.0);
            mixer.follow(&[Stretch { at, strip: 0.0..9.0 }]);
            let mut heard = [[0.0; 2]; RATE as usize / 60];
            mixer.fill(&mut heard);
            out.extend(heard.map(|it| it[0] != 0.0));
        }
        assert_eq!(out.iter().filter(|it| **it).count(), 200, "each of them sounds once, and whole");
        (1..out.len()).filter(|it| out[*it] && !out[it - 1]).map(|it| it as f64 / f64::from(RATE)).collect()
    }

    #[test]
    fn a_strip_that_waits_or_hurries_has_every_sound_once() {
        assert_eq!(begins(|_| 0.0), [0.5, 1.0]);
        // It stands still for half a second, right after the first click began.
        let waited = begins(|now| (now - 0.51).clamp(0.0, 0.5));
        assert!((waited[0] - 0.5).abs() < 0.02 && (waited[1] - 1.5).abs() < 0.02, "{waited:?}");
        let hurried = begins(|now| -0.1 * now);
        assert!((hurried[0] - 0.5 / 1.1).abs() < 0.02 && (hurried[1] - 1.0 / 1.1).abs() < 0.02, "{hurried:?}");
    }
}
