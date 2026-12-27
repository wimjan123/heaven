//! What somebody hears who walks around: everything stands somewhere, and he moves and turns between it.
//!
//! The game says what sounds and where, in a list of [`Order`]s. This does the rest while it plays: the way to both ears as
//! `tools/scene/sound.py` has it for a scene, how far it carries, how much a wall takes away, and the echo of a room. It asks for no
//! memory, so everything has its place from the beginning.

use std::{f32::consts::TAU, sync::Arc};

use glam::{Quat, Vec3};

use super::{Gains, LEVELS, Part, RATE, Sample, Wave};

/// Sounds at once. More than this is a mistake, and nobody could tell them apart.
const MOST: usize = 96;
/// Samples between two looks at where everything is.
const STEP: usize = 256;
/// Samples from one ear to the other.
const EAR: f32 = 0.00066 * RATE as f32;
/// Nearer than the first a sound is all around him, and further than the second it is somewhere. In metres.
const AROUND: [f32; 2] = [0.4, 1.1];
/// High tones do not reach the ear on the other side of the head, and fewer come from behind. In hertz.
const HEAD: f32 = 2600.0;
const BEHIND: f32 = 4000.0;
/// From here on a filter takes nothing that somebody can hear.
const OPEN: f32 = 18_000.0;
/// Seconds in which loudness and tone follow what the game says.
const FOLLOWS: f32 = 0.03;

/// How something sounds now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// None is all around him or in his own head, in stereo as it was recorded.
    pub at: Option<Vec3>,
    /// Against how it was recorded.
    pub loud: f32,
    /// How fast it plays.
    pub pitch: f32,
    /// It keeps its whole strength this near, and is gone after that many metres more.
    pub near: f32,
    pub reach: f32,
    /// Tones above this get lost on the way, in hertz.
    pub dull: f32,
    /// How much of it the room gives back.
    pub echo: f32,
    pub part: Part,
}

impl Default for Tone {
    fn default() -> Self {
        Self { at: None, loud: 1.0, pitch: 1.0, near: 1.0, reach: 20.0, dull: OPEN, echo: 0.0, part: Part::Effects }
    }
}

/// What the game asks for. A key belongs to one sound, so that the game can say more about it later.
#[derive(Clone, Debug)]
pub enum Order {
    /// Where his head is and which way it looks, along its Y.
    Ear { at: Vec3, turn: Quat },
    /// It plays once, from this sample of it on, after so many samples.
    Once { key: u64, wave: Arc<Wave>, tone: Tone, from: i64, wait: u32 },
    /// It goes on and on. The first time it begins at this sample and comes up from nothing.
    Goes { key: u64, wave: Arc<Wave>, tone: Tone, from: i64 },
    /// It sounds like this from now on. Nothing happens when it is over.
    Turns { key: u64, tone: Tone },
    /// It dies away.
    Ends { key: u64 },
    /// He is in this room now.
    Room(Echo),
}

/// How a room answers, worked out before anybody plays it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Echo {
    /// Samples of each way around, what is left of low tones after it, and how much of the high ones goes on top of that.
    long: [usize; WAYS],
    keeps: [f32; WAYS],
    damps: [f32; WAYS],
    loud: f32,
}

const WAYS: usize = 8;
/// The longest way around, a power of two. No room is 60 metres across.
const LONGEST: usize = 8192;

impl Echo {
    /// `size` is from one wall to the other and how high it is, in metres. `seconds` is how long low and high tones ring, and `wet` how
    /// loud all of that is against the sound itself, in dB.
    pub fn new(size: [f32; 2], seconds: [f32; 2], wet: f32) -> Self {
        // Ways that share no rhythm. The shortest is once across the smaller side.
        const APART: [f32; WAYS] = [1.0, 1.13, 1.31, 1.47, 1.69, 1.87, 2.11, 2.33];
        let mut made = Self::default();
        let across = size[0].min(size[1] * 1.6).max(1.5) / 343.0 * RATE as f32;
        for (way, apart) in APART.into_iter().enumerate() {
            let long = ((across * apart * 1.4) as usize | 1).clamp(64, LONGEST - 1);
            let left = |seconds: f32| 10f32.powf(-3.0 * long as f32 / RATE as f32 / seconds.max(0.05));
            let (low, high) = (left(seconds[0]), left(seconds[1]).min(left(seconds[0])));
            // A filter that lets low tones through and leaves this much of the highest ones.
            made.damps[way] = ((low - high) / (low + high)).clamp(0.0, 0.98);
            (made.long[way], made.keeps[way]) = (long, low);
        }
        // As much as `wet` says of all that one click brings about.
        let mut rings = Ring::new();
        (rings.now, rings.loud) = (Self { loud: 1.0, ..made }, 1.0);
        let sum: f32 =
            (0..(seconds[0] * RATE as f32) as usize).map(|at| rings.pass(f32::from(u8::from(at == 0)))).map(|it| (it[0] * it[0] + it[1] * it[1]) / 2.0).sum();
        made.loud = 10f32.powf(wet / 20.0) / sum.max(1e-9).sqrt();
        made
    }
}

/// The echo itself: eight ways around that feed each other.
struct Ring {
    lines: Vec<[f32; WAYS]>,
    low: [f32; WAYS],
    at: usize,
    now: Echo,
    loud: f32,
}

impl Ring {
    fn new() -> Self {
        Self { lines: vec![[0.0; WAYS]; LONGEST], low: [0.0; WAYS], at: 0, now: Echo::default(), loud: 0.0 }
    }

    fn pass(&mut self, sound: f32) -> Sample {
        let now = &self.now;
        let mut back = [0.0; WAYS];
        for way in 0..WAYS {
            let old = self.lines[(self.at + LONGEST - now.long[way].max(1)) % LONGEST][way];
            self.low[way] += (old - self.low[way]) * (1.0 - now.damps[way]);
            back[way] = self.low[way] * now.keeps[way];
        }
        // Everything goes on into everything, and nothing is won or lost on the way.
        let share = back.iter().sum::<f32>() * 2.0 / WAYS as f32;
        for (to, from) in self.lines[self.at].iter_mut().zip(back) {
            *to = sound + from - share;
        }
        self.at = (self.at + 1) % LONGEST;
        let half = |first: usize| (first..WAYS).step_by(2).enumerate().map(|(index, way)| if index % 2 == 0 { back[way] } else { -back[way] }).sum::<f32>();
        self.loud += (now.loud - self.loud) * 1e-4;
        [half(0) * self.loud, half(1) * self.loud]
    }
}

/// What the way to one ear does with a sound.
#[derive(Clone, Copy, Default)]
struct Way {
    loud: f32,
    /// Samples later than at the other ear.
    late: f32,
    /// Share of the sound without its high tones.
    far: f32,
}

/// Three filters for each ear: the way there, the back of the head and the side of it.
#[derive(Clone, Copy, Default)]
struct Filters {
    dull: [f32; 2],
    behind: f32,
    far: f32,
}

/// Something that sounds now.
struct Voice {
    key: u64,
    wave: Arc<Wave>,
    goes: bool,
    /// Samples until it begins, and where in the recording it is.
    wait: u32,
    at: f64,
    tone: Tone,
    /// It dies away and is not coming back.
    ends: bool,
    /// How loud, how fast and how clear it is at the moment, on its way to what `tone` says.
    loud: f32,
    pitch: f32,
    dull: f32,
    ways: Option<[Way; 2]>,
    behind: f32,
    filters: [Filters; 2],
}

/// How much of the way a filter goes with every sample.
fn follow(hertz: f32) -> f32 {
    if hertz >= OPEN { 1.0 } else { 1.0 - (-TAU * hertz.max(10.0) / RATE as f32).exp() }
}

impl Voice {
    /// The way to both ears, and the share that comes from behind.
    fn ways(&self, ear: Vec3, turn: Quat) -> ([Way; 2], f32) {
        let Some(at) = self.tone.at else { return ([Way { loud: 1.0, ..Way::default() }; 2], 0.0) };
        let own = turn.inverse() * (at - ear);
        let away = own.length().max(1e-3);
        let carries = 1.0 - ((away - self.tone.near) / self.tone.reach.max(1e-3)).clamp(0.0, 1.0);
        let there = ((away - AROUND[0]) / (AROUND[1] - AROUND[0])).clamp(0.0, 1.0);
        let side = own.x / away * there;
        let ways = [-1.0, 1.0].map(|ear| {
            let far = (-side * ear).max(0.0);
            Way { loud: carries * (1.0 - 0.5 * far) / (1.0 + (1.0 - 0.5 * side.abs()).powi(2)).sqrt(), late: far * EAR, far: 0.75 * far }
        });
        (ways, (-own.y / away).max(0.0) * 0.6 * there)
    }

    /// The recording between two of its samples, on one of its channels or as one.
    fn read(&self, at: f64, channel: Option<usize>) -> f32 {
        let one = |it: i64| {
            let index = if self.goes { it.rem_euclid(self.wave.len()) } else { it };
            channel.map_or_else(|| self.wave.mono(index), |it| self.wave.at(index)[it])
        };
        let whole = at.floor();
        let (first, share) = (whole as i64, (at - whole) as f32);
        let a = one(first);
        if share < 1e-6 { a } else { a + (one(first + 1) - a) * share }
    }

    /// Adds the next samples to both ears and to what the room hears. False when it is over.
    fn sing(&mut self, ear: Vec3, turn: Quat, gains: [Gains; 2], out: &mut [Sample], room: &mut [f32]) -> bool {
        let quiet = (self.wait as usize).min(out.len());
        self.wait -= quiet as u32;
        let count = out.len() - quiet;
        if count == 0 {
            return true;
        }
        let share = (count as f32 / RATE as f32 / FOLLOWS).min(1.0);
        let goal = if self.ends { 0.0 } else { self.tone.loud };
        let (loud, pitch, dull) =
            (self.loud + (goal - self.loud) * share, self.pitch + (self.tone.pitch - self.pitch) * share, self.dull + (self.tone.dull - self.dull) * share);
        let (now, behind) = self.ways(ear, turn);
        let was = self.ways.unwrap_or(now);
        let (follows, head, back) = (follow((self.dull + dull) / 2.0), follow(HEAD), follow(BEHIND));
        let placed = self.tone.at.is_some();
        let gains = gains.map(|it| it.of(self.tone.part));
        for index in 0..count {
            let t = index as f32 / count as f32;
            let go = |from: f32, to: f32| from + (to - from) * t;
            let strength = go(self.loud, loud) * go(gains[0], gains[1]);
            for side in 0..2 {
                let (a, b) = (&was[side], &now[side]);
                let raw = self.read(self.at - f64::from(go(a.late, b.late)), (!placed).then_some(side));
                let own = &mut self.filters[side];
                own.dull[0] += (raw - own.dull[0]) * follows;
                own.dull[1] += (own.dull[0] - own.dull[1]) * follows;
                let mut x = own.dull[1];
                if side == 0 {
                    room[quiet + index] += x * strength * self.tone.echo;
                }
                if placed {
                    own.behind += (x - own.behind) * back;
                    x += (own.behind - x) * go(self.behind, behind);
                    own.far += (x - own.far) * head;
                    x += (own.far - x) * go(a.far, b.far);
                }
                out[quiet + index][side] += x * strength * go(a.loud, b.loud);
            }
            self.at += f64::from(go(self.pitch, pitch));
        }
        (self.loud, self.pitch, self.dull, self.ways, self.behind) = (loud, pitch, dull, Some(now), behind);
        if self.goes {
            self.at = self.at.rem_euclid(self.wave.len() as f64);
        }
        // A little longer than the recording, for the ear that hears it later.
        let over = !self.goes && self.at > self.wave.len() as f64 + f64::from(EAR);
        !(over || (goal == 0.0 && loud < 1e-4 && (self.ends || self.goes)))
    }
}

/// Everything that sounds around him.
pub struct Air {
    ear: Vec3,
    turn: Quat,
    voices: Vec<Voice>,
    ring: Ring,
    room: Vec<f32>,
    /// How loud the player wants each kind, and how loud it is on its way there.
    pub wanted: Gains,
    gains: Gains,
}

impl Default for Air {
    fn default() -> Self {
        Self {
            ear: Vec3::ZERO,
            turn: Quat::IDENTITY,
            voices: Vec::with_capacity(MOST),
            ring: Ring::new(),
            room: vec![0.0; STEP],
            wanted: Gains::default(),
            gains: Gains::default(),
        }
    }
}

impl Air {
    pub fn hear(&mut self, order: Order) {
        let find = |voices: &[Voice], key: u64| voices.iter().position(|it| it.key == key && !it.ends);
        match order {
            Order::Ear { at, turn } => (self.ear, self.turn) = (at, turn),
            // Out of a room it rings on as that room does, and dies away.
            Order::Room(echo) => {
                if self.voices.is_empty() {
                    self.ring.loud = echo.loud;
                }
                self.ring.now = if echo.loud > 0.0 { echo } else { Echo { loud: 0.0, ..self.ring.now } };
            }
            Order::Once { key, wave, tone, from, wait } => self.begin(Voice { loud: tone.loud, ..Voice::new(key, wave, tone, from, wait, false) }),
            Order::Goes { key, wave, tone, from } => match find(&self.voices, key) {
                Some(known) => self.voices[known].tone = tone,
                None if tone.loud > 0.0 => self.begin(Voice::new(key, wave, tone, from, 0, true)),
                None => {}
            },
            Order::Turns { key, tone } => {
                if let Some(known) = find(&self.voices, key) {
                    self.voices[known].tone = tone
                }
            }
            Order::Ends { key } => {
                if let Some(known) = find(&self.voices, key) {
                    self.voices[known].ends = true
                }
            }
        }
    }

    fn begin(&mut self, voice: Voice) {
        if self.voices.len() < MOST {
            self.voices.push(voice);
        }
    }

    /// Adds the next samples to what is there.
    pub fn fill(&mut self, out: &mut [Sample]) {
        for bite in out.chunks_mut(STEP) {
            let room = &mut self.room[..bite.len()];
            room.fill(0.0);
            let (ear, turn, was) = (self.ear, self.turn, self.gains);
            self.gains = was.near(&self.wanted, (bite.len() as f32 / RATE as f32 / LEVELS).min(1.0));
            let gains = [was, self.gains];
            self.voices.retain_mut(|it| it.sing(ear, turn, gains, bite, room));
            if self.ring.now.loud > 0.0 || self.ring.loud > 1e-5 {
                for (to, sound) in bite.iter_mut().zip(room) {
                    let [left, right] = self.ring.pass(*sound);
                    to[0] += left;
                    to[1] += right;
                }
            }
        }
    }

    /// Nothing sounds, and nothing rings on.
    pub fn is_silent(&self) -> bool {
        self.voices.is_empty()
    }
}

impl Voice {
    fn new(key: u64, wave: Arc<Wave>, tone: Tone, from: i64, wait: u32, goes: bool) -> Self {
        Self {
            key,
            wave,
            goes,
            wait,
            at: from as f64,
            tone,
            ends: false,
            loud: 0.0,
            pitch: tone.pitch,
            dull: tone.dull,
            ways: None,
            behind: 0.0,
            filters: Default::default(),
        }
    }
}
