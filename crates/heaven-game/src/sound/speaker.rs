//! The sound card. It can come late, go away and come back, and the game never waits for it.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use cpal::{
    BufferSize, ErrorKind, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use super::{Air, Gains, LEVELS, Limit, Mixer, Order, Part, RATE, Sample, Score, Wave, samples};
use crate::{clock::APART, play::Stretch};

/// Between two attempts to find a sound card.
const AGAIN: Duration = Duration::from_secs(1);

/// Samples for which the sound has to be far from the picture before it jumps there.
const LONG: usize = RATE as usize / 5;

/// What the game and the sound card tell each other. Neither ever waits for the other.
#[derive(Default)]
struct Mail {
    way: Option<Vec<Stretch>>,
    score: Option<Arc<Score>>,
    /// What changed around him in the world, and whether that goes on now.
    orders: Vec<Order>,
    goes: bool,
    /// Seconds in which that comes up or dies away.
    takes: f64,
    /// The second of the game at an instant. None while it stands still.
    game: Option<(Instant, f64)>,
    /// The second that sounds at an instant.
    heard: Option<(Instant, f64)>,
    gains: Gains,
    /// Something to try a loudness with, how loud it is by itself, and what kind of sound.
    sample: Option<(Arc<Wave>, f32, Part)>,
    /// How long the mixer worked, and how much sound it made in that time.
    work: Duration,
    made: Duration,
}

/// A sound card that plays as long as somebody holds on to it, and what says that it is gone.
type Card = (Box<dyn Send>, Arc<AtomicBool>);
type Open = fn(Arc<Mutex<Mail>>, Arc<Score>) -> Result<Card>;

pub struct Speaker {
    mail: Arc<Mutex<Mail>>,
    open: Open,
    state: State,
    /// What a new sound card has to hear first.
    score: Arc<Score>,
    way: Vec<Stretch>,
    /// It came since somebody last asked, so it knows nothing of the world yet.
    new: bool,
}

/// Orders that nobody took are not worth keeping: more than this and the sound card is asleep.
const ORDERS: usize = 4096;

enum State {
    /// Somebody asked for no sound.
    Off,
    Away {
        since: Instant,
    },
    Coming(Receiver<Result<Card>>),
    Here {
        _card: Box<dyn Send>,
        broken: Arc<AtomicBool>,
    },
}

impl Speaker {
    /// `HEAVEN_SOUND=off` keeps it silent.
    pub fn new(score: Arc<Score>) -> Self {
        let off = std::env::var("HEAVEN_SOUND").is_ok_and(|it| it == "off");
        let mut made = Self::on(open, score);
        if off {
            made.state = State::Off;
        }
        made
    }

    fn on(open: Open, score: Arc<Score>) -> Self {
        // A second ago, so that it looks for a card at once.
        let since = Instant::now().checked_sub(2 * AGAIN).unwrap_or_else(Instant::now);
        Self { mail: Arc::default(), open, state: State::Away { since }, score, way: Vec::new(), new: false }
    }

    /// Opening one can take a tenth of a second, so that happens beside the game.
    fn come(&self) -> State {
        let (send, news) = channel();
        let (open, mail, score) = (self.open, self.mail.clone(), self.score.clone());
        std::thread::spawn(move || send.send(open(mail, score)));
        State::Coming(news)
    }

    /// Another scene, or the same one after its plan changed.
    pub fn change(&mut self, score: Arc<Score>) {
        self.score = score.clone();
        self.mail.lock().unwrap().score = Some(score);
    }

    /// What will play from now on.
    pub fn follow(&mut self, way: Vec<Stretch>) {
        self.way.clone_from(&way);
        self.mail.lock().unwrap().way = Some(way);
    }

    /// How loud the player wants everything.
    pub fn gains(&mut self, gains: Gains) {
        self.mail.lock().unwrap().gains = gains;
    }

    /// Lets him hear how loud something is now, also while the game stands still.
    pub fn sample(&mut self, wave: Arc<Wave>, level: f32, part: Part) {
        // Nothing may come from the disk while the sound card waits for it.
        wave.fetch(0..samples(SAMPLE).min(wave.len()));
        self.mail.lock().unwrap().sample = Some((wave, level, part));
    }

    /// What sounds around him in the world from now on. It stands still when `goes` is false, after `takes` seconds. True when the sound card is new and has
    /// to hear everything again.
    pub fn world(&mut self, orders: &mut Vec<Order>, goes: bool, takes: f64) -> bool {
        let mut mail = self.mail.lock().unwrap();
        (mail.goes, mail.takes) = (goes, takes);
        if !matches!(self.state, State::Here { .. }) || mail.orders.len() > ORDERS {
            mail.orders.clear();
            orders.clear();
        } else {
            mail.orders.append(orders);
        }
        std::mem::take(&mut self.new)
    }

    /// Call this for every picture. `second` is None while the game stands still. Gives the second that sounds now.
    pub fn tick(&mut self, now: Instant, second: Option<f64>) -> Option<f64> {
        let lost = match &self.state {
            State::Off => false,
            State::Away { since } => {
                if now.saturating_duration_since(*since) > AGAIN {
                    self.state = self.come();
                }
                false
            }
            State::Coming(news) => match news.try_recv() {
                Ok(Ok((card, broken))) => {
                    self.state = State::Here { _card: card, broken };
                    self.new = true;
                    self.follow(self.way.clone());
                    false
                }
                Err(TryRecvError::Empty) => false,
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => true,
            },
            State::Here { broken, .. } => broken.load(Ordering::Relaxed),
        };
        let mut mail = self.mail.lock().unwrap();
        if lost {
            mail.heard = None;
            let old = std::mem::replace(&mut self.state, State::Away { since: now });
            // A sound card that was pulled out can take long to let go.
            std::thread::spawn(move || drop(old));
        }
        mail.game = second.map(|second| (now, second));
        let (at, heard) = mail.heard.filter(|_| second.is_some())?;
        Some(heard + now.saturating_duration_since(at).as_secs_f64() - at.saturating_duration_since(now).as_secs_f64())
    }

    /// Which share of one core the sound takes.
    pub fn load(&self) -> f64 {
        let mail = self.mail.lock().unwrap();
        mail.work.as_secs_f64() / mail.made.as_secs_f64().max(1e-9)
    }

    pub fn is_there(&self) -> bool {
        matches!(self.state, State::Here { .. })
    }
}

fn open(mail: Arc<Mutex<Mail>>, score: Arc<Score>) -> Result<Card> {
    let device = cpal::default_host().default_output_device().context("there is no sound card")?;
    let broken = Arc::new(AtomicBool::new(false));
    let config = StreamConfig { channels: 2, sample_rate: RATE, buffer_size: BufferSize::Default };
    let mut ears = Ears {
        mail,
        mixer: Mixer::new(score, 0.0),
        way: Vec::new(),
        loud: 0.0,
        lost: 0,
        air: Air::default(),
        orders: Vec::with_capacity(ORDERS),
        goes: 0.0,
        around: vec![[0.0; 2]; BITE],
        limit: Limit::default(),
        whole: 1.0,
        wanted: Gains::default(),
        sample: None,
        work: Duration::ZERO,
    };
    let wrong = broken.clone();
    let stream = device.build_output_stream(
        config,
        move |out: &mut [f32], info| {
            let stamp = info.timestamp();
            let late = stamp.playback.checked_duration_since(stamp.callback).unwrap_or_default();
            ears.fill(bytemuck::cast_slice_mut(out), Instant::now() + late);
        },
        move |error| {
            // The first three are only news, and the sound goes on by itself.
            if !matches!(error.kind(), ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                eprintln!("the sound card is gone: {error}");
                wrong.store(true, Ordering::Relaxed);
            }
        },
        None,
    )?;
    stream.play()?;
    Ok((Box::new(stream), broken))
}

/// The side of the sound card.
struct Ears {
    mail: Arc<Mutex<Mail>>,
    mixer: Mixer,
    /// Keeps its memory, so that nothing is asked for or given back while it plays.
    way: Vec<Stretch>,
    /// 0 while the game stands still.
    loud: f32,
    /// Samples for which it has been far from the picture.
    lost: usize,
    /// The world around him, and how much of it can be heard. 0 while that stands still.
    air: Air,
    orders: Vec<Order>,
    goes: f32,
    around: Vec<Sample>,
    limit: Limit,
    /// How loud everything together is on its way to what the player wants.
    whole: f32,
    wanted: Gains,
    /// What he tries a loudness with, and how far it is.
    sample: Option<(Arc<Wave>, f32, Part, i64)>,
    /// How long it worked since it last said so.
    work: Duration,
}

/// Seconds in which everything dies away when the game stands still.
pub const PAUSE: f64 = 0.03;
/// Seconds of something to try a loudness with.
const SAMPLE: f64 = 1.6;
/// The world is mixed in pieces of so many samples.
const BITE: usize = 1024;

impl Ears {
    /// `at` is when somebody hears the first of these samples.
    fn fill(&mut self, out: &mut [Sample], at: Instant) {
        let began = Instant::now();
        let (mut wanted, mut goes, mut takes) = (None, self.goes > 0.0, PAUSE);
        if let Ok(mut mail) = self.mail.try_lock() {
            if let Some(score) = mail.score.take() {
                self.mixer = Mixer { gains: self.mixer.gains, ..Mixer::new(score, self.mixer.clock()) };
            }
            if let Some(way) = &mut mail.way {
                std::mem::swap(way, &mut self.way);
                self.mixer.follow(&self.way);
            }
            mail.way = None;
            std::mem::swap(&mut mail.orders, &mut self.orders);
            (goes, takes) = (mail.goes, mail.takes.max(PAUSE));
            self.wanted = mail.gains;
            if let Some((wave, level, part)) = mail.sample.take() {
                self.sample = Some((wave, level, part, 0));
            }
            wanted = mail.game.map(|(seen, second)| second + at.saturating_duration_since(seen).as_secs_f64());
            mail.heard = Some((at, self.mixer.clock()));
            mail.work += std::mem::take(&mut self.work);
            mail.made += Duration::from_secs_f64(out.len() as f64 / f64::from(RATE));
        }
        self.orders.drain(..).for_each(|it| self.air.hear(it));
        (self.air.wanted, self.mixer.wanted) = (self.wanted, self.wanted);
        self.strip(out, wanted);
        // It fades out over the first samples of a pause, and in again after it.
        let gains = if goes { 1.0 } else { -1.0 } / samples(takes) as f32;
        if goes || self.goes > 0.0 {
            for bite in out.chunks_mut(BITE) {
                let around = &mut self.around[..bite.len()];
                around.fill([0.0; 2]);
                self.air.fill(around);
                for (to, from) in bite.iter_mut().zip(around) {
                    self.goes = (self.goes + gains).clamp(0.0, 1.0);
                    to[0] += from[0] * self.goes;
                    to[1] += from[1] * self.goes;
                }
            }
            self.limit.hold(out);
        }
        self.try_out(out);
        let step = 1.0 / samples(f64::from(LEVELS)) as f32;
        if self.whole != 1.0 || self.wanted.whole != 1.0 {
            for sample in &mut *out {
                self.whole += (self.wanted.whole - self.whole).clamp(-step, step);
                sample.iter_mut().for_each(|it| *it *= self.whole);
            }
        }
        self.work += began.elapsed();
    }

    /// Adds what he tries a loudness with.
    fn try_out(&mut self, out: &mut [Sample]) {
        let Some((wave, level, part, at)) = &mut self.sample else { return };
        let (last, soft) = (samples(SAMPLE).min(wave.len()), samples(0.15) as f32);
        let loud = *level * self.wanted.of(*part);
        for to in &mut *out {
            let [left, right] = wave.at(*at);
            let loud = loud * ((last - *at) as f32 / soft).clamp(0.0, 1.0);
            (to[0], to[1]) = (to[0] + left * loud, to[1] + right * loud);
            *at += 1;
        }
        if *at >= last {
            self.sample = None;
        }
        self.limit.hold(out);
    }

    /// The scene with a strip of its own.
    fn strip(&mut self, out: &mut [Sample], wanted: Option<f64>) {
        if wanted.is_none() && self.loud == 0.0 {
            return out.fill([0.0; 2]);
        }
        if let Some(wanted) = wanted {
            // A busy computer can report a moment wrongly once, and a jump for that would be heard.
            self.lost = if (wanted - self.mixer.clock()).abs() > APART { self.lost + out.len() } else { 0 };
            if self.lost > LONG || (self.lost > 0 && self.loud == 0.0) {
                self.mixer.jump(wanted);
                self.lost = 0;
            }
        }
        self.mixer.fill(out);
        let gains = if wanted.is_some() { 1.0 } else { -1.0 } / samples(0.01) as f32;
        for sample in out {
            self.loud = (self.loud + gains).clamp(0.0, 1.0);
            sample.iter_mut().for_each(|it| *it *= self.loud);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// How many cards were opened, and the one that is in the computer now. None is an empty socket.
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    static SOCKET: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

    /// The card of `cpal`, but played by the test.
    fn fake(_: Arc<Mutex<Mail>>, _: Arc<Score>) -> Result<Card> {
        let broken = SOCKET.lock().unwrap().clone().context("nothing is plugged in")?;
        OPENED.fetch_add(1, Ordering::SeqCst);
        Ok((Box::new(()), broken))
    }

    fn until(speaker: &mut Speaker, there: bool, now: Instant) {
        for _ in 0..200 {
            assert_eq!(speaker.tick(now, Some(3.0)), None, "nothing sounds without a card");
            if speaker.is_there() == there {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the card should be there: {there}");
    }

    #[test]
    fn a_card_can_be_pulled_out_and_come_back() {
        let begin = Instant::now();
        let mut speaker = Speaker::on(fake, Arc::new(Score::default()));
        speaker.follow(vec![Stretch { at: 0.0, strip: 0.0..9.0 }]);
        // It begins without one, and looks again after a second.
        until(&mut speaker, false, begin);
        std::thread::sleep(Duration::from_millis(20));
        let first = Arc::new(AtomicBool::new(false));
        *SOCKET.lock().unwrap() = Some(first.clone());
        speaker.tick(begin, Some(3.0));
        speaker.tick(begin + 2 * AGAIN, Some(3.0));
        until(&mut speaker, true, begin + 2 * AGAIN);
        // Somebody pulls it out, and plugs another one in.
        *SOCKET.lock().unwrap() = Some(Arc::default());
        first.store(true, Ordering::SeqCst);
        until(&mut speaker, false, begin + 2 * AGAIN);
        speaker.tick(begin + 4 * AGAIN, Some(3.0));
        until(&mut speaker, true, begin + 4 * AGAIN);
        assert_eq!(OPENED.load(Ordering::SeqCst), 2);
        // The new one hears where the scene is.
        assert_eq!(speaker.mail.lock().unwrap().way, Some(vec![Stretch { at: 0.0, strip: 0.0..9.0 }]));
    }

    /// While the game stands still nothing sounds, and the sound goes on without a click.
    #[test]
    fn a_pause_is_silent() {
        let mail = Arc::new(Mutex::new(Mail::default()));
        let mut ears = Ears {
            mail: mail.clone(),
            mixer: Mixer::new(Arc::new(Score::default()), 0.0),
            way: Vec::new(),
            loud: 1.0,
            lost: 0,
            air: Air::default(),
            orders: Vec::new(),
            goes: 0.0,
            around: vec![[0.0; 2]; BITE],
            limit: Limit::default(),
            whole: 1.0,
            wanted: Gains::default(),
            sample: None,
            work: Duration::ZERO,
        };
        let now = Instant::now();
        mail.lock().unwrap().game = Some((now, 0.0));
        let mut out = [[0.0; 2]; 480];
        ears.fill(&mut out, now);
        assert!((ears.mixer.clock() - 0.01).abs() < 1e-9);
        mail.lock().unwrap().game = None;
        (0..4).for_each(|_| ears.fill(&mut out, now));
        let stood = ears.mixer.clock();
        (0..9).for_each(|_| ears.fill(&mut out, now));
        assert_eq!((ears.loud, ears.mixer.clock()), (0.0, stood));
        // Far away from the picture it jumps, for instance after the computer slept.
        mail.lock().unwrap().game = Some((now, 60.0));
        ears.fill(&mut out, now);
        assert!((ears.mixer.clock() - 60.01).abs() < 1e-9);
        // While it sounds, one wrong report changes nothing, and one that lasts does.
        (0..3).for_each(|_| ears.fill(&mut out, now));
        mail.lock().unwrap().game = Some((now, 70.0));
        ears.fill(&mut out, now);
        assert!(ears.mixer.clock() < 61.0);
        (0..20).for_each(|_| ears.fill(&mut out, now));
        assert!(ears.mixer.clock() > 70.0);
    }

    /// He tries how loud something is while the game stands still, and turns everything off after that.
    #[test]
    fn he_hears_what_he_chooses_during_a_pause() {
        let path = std::env::temp_dir().join(format!("heaven-tries-{}.wav", std::process::id()));
        super::super::write(&path, &vec![[0.5; 2]; RATE as usize]).unwrap();
        let mail = Arc::new(Mutex::new(Mail::default()));
        let mut ears = Ears {
            mail: mail.clone(),
            mixer: Mixer::new(Arc::new(Score::default()), 0.0),
            way: Vec::new(),
            loud: 0.0,
            lost: 0,
            air: Air::default(),
            orders: Vec::new(),
            goes: 0.0,
            around: vec![[0.0; 2]; BITE],
            limit: Limit::default(),
            whole: 1.0,
            wanted: Gains::default(),
            sample: None,
            work: Duration::ZERO,
        };
        let mut hear = |gains: Gains, tries: bool| {
            mail.lock().unwrap().gains = gains;
            mail.lock().unwrap().sample = tries.then(|| (Arc::new(Wave::open(&path).unwrap()), 1.0, Part::Music));
            let mut out = [[0.0; 2]; 4800];
            ears.fill(&mut out, Instant::now());
            out[4799][0]
        };
        assert_eq!(hear(Gains::default(), true), 0.5);
        assert_eq!(hear(Gains { music: 0.25, ..Gains::default() }, true), 0.125);
        assert_eq!(hear(Gains { whole: 0.0, ..Gains::default() }, true), 0.0);
        std::fs::remove_file(path).ok();
    }
}
