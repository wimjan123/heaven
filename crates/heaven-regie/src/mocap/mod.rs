//! Motion capture in Regie: a face from an iPhone with Live Link Face and a body from any camera that a browser has, both live, recorded
//! together on the time of the scene, and handed over to an agent as a folder with a description.

pub mod body;
pub mod livelink;
pub mod phone;
pub mod store;
pub mod web;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use glam::Quat;
use heaven_scene::Watched;
use rune::Waker;

use livelink::{Face, Rest};
use phone::{Link, Phone, Status};
use store::{CameraFile, FaceFile, PhoneFiles, PoseFile, Take, Track};
use web::Web;

/// Seconds to count down. Everything records before they are over.
pub const COUNT: f64 = 3.0;
/// Seconds before zero at which everything starts to record. The phone takes the longest.
const EARLY: f64 = 1.5;
/// Seconds that zero waits at most for a camera that does not film yet.
const HOLDS: f64 = 5.0;
/// Seconds to wait for the end of a film and for the phone after somebody stopped.
const LATE: f64 = 30.0;
/// A face that is older than this is not live any more.
const STALE: f64 = 0.5;

/// What the threads tell. Each belongs to a recording by the name of its folder.
#[derive(Debug)]
pub(crate) enum Event {
    PhoneRolls { run: String, at: f64 },
    PhoneStops { run: String, name: String },
    PhoneFails { run: String, why: String },
    PhoneFetched { run: String, made: Result<Vec<String>, String> },
    Filmed { run: String, made: Result<CameraFile, String> },
    Sealed { why: Option<String> },
    NoFinder(String),
    PhoneFound(String),
}

/// How a face came in. Whoever asked the phone for it gets more, so that one counts when both come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Asked,
    Target,
}

/// A face and when it came in, in seconds on our clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub at: f64,
    pub face: Face,
}

#[derive(Default)]
struct Faces {
    last: Option<Sample>,
    /// When one came in that we asked for.
    asked: f64,
    /// When the last ones came in, to count them.
    times: VecDeque<f64>,
    kept: Option<Vec<Sample>>,
}

pub(crate) struct Shared {
    began: Instant,
    events: Mutex<Vec<Event>>,
    waker: Mutex<Option<Waker>>,
    faces: Mutex<Faces>,
    phone: Mutex<Status>,
    /// Regie closes, so nobody begins or goes on with anything long.
    quits: AtomicBool,
}

fn open<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            began: Instant::now(),
            events: Mutex::default(),
            waker: Mutex::default(),
            faces: Mutex::new(Faces { asked: f64::NEG_INFINITY, ..Faces::default() }),
            phone: Mutex::default(),
            quits: AtomicBool::new(false),
        })
    }

    /// Seconds on the clock that everything here is put on.
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }

    fn wake(&self) {
        let waker = open(&self.waker).clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    fn tell(&self, event: Event) {
        self.note(event);
        self.wake();
    }

    /// For whoever holds something locked, and wakes later.
    fn note(&self, event: Event) {
        open(&self.events).push(event);
    }

    fn phone(&self, change: impl FnOnce(&mut Status)) {
        change(&mut open(&self.phone));
        self.wake();
    }

    fn sees(&self, face: Face, from: Source) {
        let at = self.now();
        {
            let mut faces = open(&self.faces);
            match from {
                Source::Asked => faces.asked = at,
                Source::Target if at - faces.asked < 1.0 => return,
                Source::Target => {}
            }
            faces.times.push_back(at);
            while faces.times.front().is_some_and(|it| at - it > 1.0) {
                faces.times.pop_front();
            }
            let sample = Sample { at, face };
            if let Some(kept) = &mut faces.kept {
                kept.push(sample.clone());
            }
            faces.last = Some(sample);
        }
        self.wake();
    }
}

/// Which part of the scene is recorded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub game: String,
    pub scene: String,
    pub plan: String,
    pub fps: u32,
    pub begin: u32,
    /// The last frame, when the scene plays along to one.
    pub end: Option<u32>,
    pub along: bool,
    pub who: Option<String>,
}

#[derive(Debug, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// Counts down to zero. `rolls` once everything records already.
    Counts {
        zero: f64,
        piece: Piece,
        rolls: Option<Box<Take>>,
    },
    Rolls {
        zero: f64,
        take: Box<Take>,
    },
}

/// A recording that stopped, while some of it is still on its way.
struct Closing {
    take: Take,
    /// When it stopped, or none when nobody waits for anything any longer.
    since: Option<f64>,
    /// The film and the phone that still have to say that they are done.
    film: bool,
    phone: bool,
}

/// What changed, for whoever shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// Zero: now the scene has to play.
    Begins,
    /// Another recording is there, or one changed.
    Takes,
    /// It found a phone by itself.
    Phone,
    Says(String),
}

pub struct Mocap {
    home: PathBuf,
    shared: Arc<Shared>,
    phone: Option<Phone>,
    web: Option<Web>,
    /// Why there is no page for a camera.
    pub no_camera: Option<String>,
    pub address: Option<String>,
    /// Whether the phone keeps a recording of its own as well.
    pub phone_films: bool,
    /// How the performer looks at rest. None before the first face.
    pub rest: Option<Rest>,
    /// How whoever looked straight ahead stood before the camera of the body.
    level: Quat,
    pub phase: Phase,
    closing: Vec<Closing>,
    /// When each recording of this session had its zero.
    zeros: Vec<(String, f64)>,
    /// Recordings that the phone still copies its files for.
    fetching: Vec<Take>,
    /// Folders whose sums are being made.
    sealing: u32,
    waker: Option<Waker>,
}

impl Mocap {
    /// Nothing listens and nobody is asked for anything until [`Mocap::open`].
    pub fn new(home: PathBuf) -> Self {
        Self {
            address: store::phone(&home),
            home,
            shared: Shared::new(),
            phone: None,
            web: None,
            no_camera: None,
            phone_films: true,
            rest: None,
            level: Quat::IDENTITY,
            phase: Phase::Idle,
            closing: Vec::new(),
            zeros: Vec::new(),
            fetching: Vec::new(),
            sealing: 0,
            waker: None,
        }
    }

    pub fn set_waker(&mut self, waker: Waker) {
        *open(&self.shared.waker) = Some(waker.clone());
        if let Some(web) = &self.web {
            web.set_waker(waker.clone());
        }
        self.waker = Some(waker);
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Looks for the phone and offers the page for a camera.
    pub fn open(&mut self) {
        self.begin(None, true);
    }

    fn begin(&mut self, port: Option<u16>, share: bool) {
        if self.phone.is_none() {
            let phone = Phone::open(self.shared.clone());
            phone.connect(self.address.as_deref());
            self.phone = Some(phone);
            if share && self.address.is_none() {
                let shared = self.shared.clone();
                thread::spawn(move || {
                    if let Some(address) = phone::find() {
                        shared.tell(Event::PhoneFound(address));
                    }
                });
            }
        }
        if self.web.is_none() {
            match Web::open(self.shared.clone(), &self.home, port, share) {
                Ok(web) => {
                    if let Some(waker) = &self.waker {
                        web.set_waker(waker.clone());
                    }
                    (self.web, self.no_camera) = (Some(web), None);
                }
                Err(why) => self.no_camera = Some(format!("{why:#}")),
            }
        }
    }

    /// Asks nobody in the network, for tests of the window.
    #[cfg(test)]
    pub(crate) fn open_here(&mut self) {
        self.begin(Some(0), false);
    }

    #[cfg(test)]
    pub(crate) fn sees(&self, face: Face) {
        self.shared.sees(face, Source::Asked);
    }

    pub fn is_open(&self) -> bool {
        self.phone.is_some()
    }

    pub fn web(&self) -> Option<&Web> {
        self.web.as_ref()
    }

    /// To the phone at this address from now on. Empty lets go of it.
    pub fn connect(&mut self, address: &str) -> anyhow::Result<()> {
        let address = address.trim();
        self.address = (!address.is_empty()).then(|| address.to_owned());
        self.rest = None;
        if let Some(phone) = &self.phone {
            phone.connect(self.address.as_deref());
        }
        store::set_phone(&self.home, address)
    }

    pub fn status(&self) -> Status {
        open(&self.shared.phone).clone()
    }

    /// The face as it is now, when there is one.
    pub fn face(&self) -> Option<Sample> {
        let now = self.shared.now();
        open(&self.shared.faces).last.clone().filter(|it| now - it.at < STALE)
    }

    /// How many faces came in during the last second.
    pub fn rate(&self) -> usize {
        let now = self.shared.now();
        open(&self.shared.faces).times.iter().filter(|it| now - **it <= 1.0).count()
    }

    /// The face as it is now is at rest, and whoever performs stands upright and looks straight ahead. Says whether there was anybody.
    pub fn calibrate(&mut self) -> bool {
        let stance = self.web.as_ref().and_then(|it| it.body()?.1.stance());
        self.level = stance.unwrap_or(self.level);
        if let Some(Sample { face, .. }) = self.face() {
            self.rest = Some(Rest { head: face.head, face: Some(face) });
            return true;
        }
        stance.is_some()
    }

    /// The body as it is now, against how it stood straight.
    pub fn body(&self) -> Option<Watched> {
        Some(self.web.as_ref()?.body()?.1.turned(self.level.conjugate()))
    }

    /// When the last face or body was there.
    pub fn newest(&self) -> f64 {
        let body = self.web.as_ref().and_then(|it| it.body()).map_or(0.0, |it| it.0);
        self.face().map_or(0.0, |it| it.at).max(body)
    }

    /// The numbers of a face and the turn of its head, against the rest of whoever performs.
    pub fn off(&self, face: &Face) -> (Arc<[f32]>, [f32; 3]) {
        self.rest.clone().unwrap_or_default().off(face)
    }

    /// Whether there is anything to record.
    pub fn can_record(&self) -> bool {
        self.face().is_some() || self.status().link == Link::On || self.web.as_ref().is_some_and(|it| it.size().is_some())
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    /// Something of a recording is still on its way.
    pub fn is_saving(&self) -> bool {
        !self.closing.is_empty() || self.sealing > 0
    }

    /// Whole seconds until zero, or none when nobody counts.
    pub fn counts(&self) -> Option<u32> {
        match &self.phase {
            Phase::Counts { zero, .. } => Some((zero - self.shared.now()).ceil().max(1.0) as u32),
            _ => None,
        }
    }

    /// Seconds since zero, while it records.
    pub fn rolling(&self) -> Option<f64> {
        match &self.phase {
            Phase::Rolls { zero, .. } => Some(self.shared.now() - zero),
            _ => None,
        }
    }

    /// Counts down to a recording of this piece.
    pub fn record(&mut self, piece: Piece) {
        if !self.is_busy() {
            self.phase = Phase::Counts { zero: self.shared.now() + COUNT, piece, rolls: None };
        }
    }

    /// Stops, and keeps what there is. `end` is the frame that the scene is at. Before zero there is nothing to keep.
    pub fn stop(&mut self, end: u32) -> Vec<News> {
        match std::mem::take(&mut self.phase) {
            Phase::Idle => Vec::new(),
            Phase::Counts { rolls: None, .. } => vec![News::Says("Opname afgebroken".into())],
            Phase::Counts { rolls: Some(mut take), zero, .. } => {
                take.problems.push("Afgebroken voor het begin".into());
                take.end = take.begin;
                self.close(*take, zero, 0.0)
            }
            Phase::Rolls { zero, mut take } => {
                take.end = end.max(take.begin);
                let seconds = self.shared.now() - zero;
                self.close(*take, zero, seconds)
            }
        }
    }

    fn roll(&mut self, piece: &Piece) -> anyhow::Result<Box<Take>> {
        let films = self.phone_films && self.status().link == Link::On;
        let take = Take::begin(
            &self.home,
            Take {
                game: piece.game.clone(),
                scene: piece.scene.clone(),
                plan: piece.plan.clone(),
                who: piece.who.clone(),
                fps: piece.fps,
                begin: piece.begin,
                end: piece.end.unwrap_or(piece.begin),
                along: piece.along,
                ..Take::default()
            },
        )?;
        take.save()?;
        open(&self.shared.faces).kept = Some(Vec::new());
        if let Some(web) = self.web.as_ref().filter(|it| it.size().is_some()) {
            web.start(&take.id, &take.folder);
        }
        if let Some(phone) = self.phone.as_ref().filter(|_| films) {
            let count = u32::try_from(store::takes(&self.home, &piece.scene).len()).unwrap_or(1);
            phone.start(&take.id, &store::slate(&piece.scene), count);
        }
        Ok(Box::new(Take { phone: films.then(PhoneFiles::default), camera: None, ..take }))
    }

    fn close(&mut self, mut take: Take, zero: f64, seconds: f64) -> Vec<News> {
        let samples = open(&self.shared.faces).kept.take().unwrap_or_default();
        let (filmed, seen) = self.web.as_ref().map(|it| it.stop(&take.id)).unwrap_or_default();
        take.seconds = (seconds * 1000.0).round() / 1000.0;
        let rest = self.rest.clone().unwrap_or_default();
        if let Some(track) = Track::of(&samples, zero, seconds, &rest) {
            let about = FaceFile {
                file: "face.csv".into(),
                fps: store::RATE,
                frames: track.rows.len() as u32,
                metahuman: samples.last().is_some_and(|it| it.face.is_metahuman()),
                neutral: rest.head,
                rest: rest.of(&track.names).counts().filter(|it| it.1 > 0.005).map(|(name, value)| (name.to_owned(), value)).collect(),
                lost: track.lost.clone(),
            };
            match track.write(&take.path(&about.file)) {
                Ok(()) => take.face = Some(about),
                Err(why) => take.problems.push(format!("Het gezicht is niet bewaard: {why:#}")),
            }
        }
        if !seen.is_empty() {
            match store::write_pose(&take.path("pose.json"), &seen, zero, seconds) {
                Ok(0) => {}
                Ok(frames) => take.pose = Some(PoseFile { file: "pose.json".into(), frames, level: self.level.to_array() }),
                Err(why) => take.problems.push(format!("Het skelet is niet bewaard: {why:#}")),
            }
        }
        let films = take.phone.is_some();
        if let Some(own) = &mut take.phone {
            // Until now it was the time on our clock.
            own.begins = if own.begins == 0.0 { 0.0 } else { own.begins - zero };
            if let Some(phone) = &self.phone {
                phone.stop(&take.id);
            }
        }
        if let Some(camera) = take.camera.take() {
            filmed_from(&mut take, camera, zero);
        }
        self.zeros.push((take.id.clone(), zero));
        self.closing.push(Closing { take, since: Some(self.shared.now()), film: filmed, phone: films });
        // A film that was done just now does not have to come any more, but it was told.
        let mut out = Vec::new();
        self.listen(&mut out);
        out.extend(self.settle());
        out
    }

    fn listen(&mut self, out: &mut Vec<News>) {
        let events = std::mem::take(&mut *open(&self.shared.events));
        for event in events {
            self.hear(event, out);
        }
    }

    /// Writes down every recording that is complete, or that nobody can wait for any longer.
    fn settle(&mut self) -> Vec<News> {
        let now = self.shared.now();
        let mut out = Vec::new();
        for closing in std::mem::take(&mut self.closing) {
            // A long film over a slow network goes on for as long as something of it comes in.
            let heard = self.web.as_ref().filter(|_| closing.film).map_or(0.0, |it| it.heard(&closing.take.id));
            let late = closing.since.is_none_or(|it| now - it.max(heard) > LATE);
            if (closing.film || closing.phone) && !late {
                self.closing.push(closing);
                continue;
            }
            let mut take = closing.take;
            if closing.film {
                self.web.iter().for_each(|it| it.forget(&take.id));
                take.problems.push("De film van de camera kwam niet af. Wat er is, staat in de map als .part".into());
            }
            if closing.phone {
                take.phone = None;
                take.problems.push("De iPhone antwoordde niet bij het stoppen. Kijk of de opname in de app staat".into());
            }
            out.push(News::Says(match (take.problems.first(), take.parts()) {
                (Some(wrong), _) => wrong.clone(),
                (None, parts) if parts.is_empty() => "Er is niets opgenomen".into(),
                (None, parts) => format!("Bewaard: {parts}"),
            }));
            if let Err(why) = take.save() {
                out.push(News::Says(format!("De opname is niet beschreven: {why:#}")));
            }
            let fetches = take.phone.as_ref().filter(|it| it.folder.is_empty()).map(|it| it.name.clone());
            match (&self.phone, fetches) {
                (Some(phone), Some(name)) => {
                    phone.fetch(&take.id, &name, &take.folder.join("iphone"));
                    self.fetching.push(take);
                }
                _ => self.seal(&take),
            }
            out.push(News::Takes);
        }
        out
    }

    /// The sums of a long film take a while.
    fn seal(&mut self, take: &Take) {
        self.sealing += 1;
        let (take, shared) = (take.clone(), self.shared.clone());
        thread::spawn(move || shared.tell(Event::Sealed { why: take.seal().err().map(|why| format!("{why:#}")) }));
    }

    pub fn fetches(&self, take: &Take) -> bool {
        self.fetching.iter().any(|it| it.id == take.id)
    }

    /// Copies what the phone still has of a recording once more.
    pub fn fetch(&mut self, take: &Take) {
        if let (Some(phone), Some(own)) = (&self.phone, &take.phone)
            && !self.fetches(take)
        {
            phone.fetch(&take.id, &own.name, &take.folder.join("iphone"));
            self.fetching.push(take.clone());
        }
    }

    /// Lets time pass: begins what is due and takes in what the threads told.
    pub fn poll(&mut self) -> Vec<News> {
        let mut out = Vec::new();
        let now = self.shared.now();
        if self.rest.is_none() {
            // Until somebody says otherwise, the first face looks straight ahead. Whether it is at rest nobody knows.
            self.rest = self.face().map(|it| Rest { head: it.face.head, face: None });
        }
        if let Phase::Counts { zero, piece, rolls } = &self.phase {
            let (zero, piece) = (*zero, piece.clone());
            if rolls.is_none() && now >= zero - EARLY {
                match self.roll(&piece) {
                    Ok(take) => self.phase = Phase::Counts { zero, piece, rolls: Some(take) },
                    Err(why) => {
                        self.phase = Phase::Idle;
                        out.push(News::Says(format!("Opnemen lukt niet: {why:#}")));
                    }
                }
            }
        }
        if let Phase::Counts { zero, rolls: Some(take), .. } = &self.phase
            && now >= *zero
            && (now >= zero + HOLDS || !self.web.as_ref().is_some_and(|it| it.starts(&take.id)))
            && let Phase::Counts { rolls: Some(take), .. } = std::mem::take(&mut self.phase)
        {
            // From here on the scene plays, and that begins right now.
            self.phase = Phase::Rolls { zero: now, take };
            out.push(News::Begins);
        }
        self.listen(&mut out);
        out.extend(self.settle());
        out
    }

    /// A recording that runs or is about to be written down.
    fn running(&mut self, run: &str) -> Option<&mut Take> {
        let now = match &mut self.phase {
            Phase::Rolls { take, .. } | Phase::Counts { rolls: Some(take), .. } => Some(&mut **take),
            _ => None,
        };
        now.into_iter().chain(self.closing.iter_mut().map(|it| &mut it.take)).find(|it| it.id == run)
    }

    fn zero(&self, run: &str) -> f64 {
        self.zeros.iter().rev().find(|it| it.0 == run).map_or(0.0, |it| it.1)
    }

    fn hear(&mut self, event: Event, out: &mut Vec<News>) {
        match event {
            Event::PhoneRolls { run, at } => {
                let zero = self.zero(&run);
                if let Some(own) = self.running(&run).and_then(|it| it.phone.as_mut()) {
                    own.begins = at - zero;
                }
            }
            Event::PhoneStops { run, name } => {
                if let Some(it) = self.closing.iter_mut().find(|it| it.take.id == run) {
                    it.phone = false;
                    if let Some(own) = &mut it.take.phone {
                        own.name = name;
                    }
                }
            }
            Event::PhoneFails { run, why } => {
                if let Some(take) = self.running(&run) {
                    take.phone = None;
                    take.problems.push(format!("iPhone: {why}"));
                }
                self.closing.iter_mut().filter(|it| it.take.id == run).for_each(|it| it.phone = false);
                out.push(News::Says(why));
            }
            Event::Filmed { run, made } => {
                let zero = self.zero(&run);
                let Some(closing) = self.closing.iter_mut().find(|it| it.take.id == run) else {
                    // The browser went away while it recorded.
                    if let Some(take) = self.running(&run) {
                        match made {
                            Ok(camera) => take.camera = Some(camera),
                            Err(why) => take.problems.push(format!("Camera: {why}")),
                        }
                    }
                    return;
                };
                closing.film = false;
                match made {
                    Ok(camera) => filmed_from(&mut closing.take, camera, zero),
                    Err(why) => closing.take.problems.push(format!("Camera: {why}")),
                }
            }
            Event::PhoneFetched { run, made } => {
                let Some(mut take) = self.fetching.iter().position(|it| it.id == run).map(|it| self.fetching.swap_remove(it)) else { return };
                // Somebody may have written a note since.
                if let Some(now) = store::takes(&self.home, &take.scene).into_iter().find(|it| it.id == run) {
                    take = now;
                }
                match (made, &mut take.phone) {
                    (Ok(files), Some(own)) => {
                        (own.folder, own.files) = ("iphone".into(), files);
                        out.push(News::Says("De opname van de iPhone is binnen".into()));
                    }
                    (Err(why), _) => out.push(News::Says(format!("iPhone niet opgehaald: {why}"))),
                    _ => {}
                }
                if let Err(why) = take.save() {
                    out.push(News::Says(format!("De opname is niet beschreven: {why:#}")));
                }
                self.seal(&take);
                out.push(News::Takes);
            }
            Event::Sealed { why } => {
                self.sealing = self.sealing.saturating_sub(1);
                out.extend(why.map(|why| News::Says(format!("De lijst van bestanden is niet gemaakt: {why}"))));
            }
            Event::PhoneFound(address) => {
                if self.address.is_none() && self.connect(&address).is_ok() {
                    out.push(News::Phone);
                }
            }
            Event::NoFinder(why) => out.push(News::Says(format!("Geen live skelet: {why}"))),
        }
    }

    /// Ends everything. A recording that runs is kept as far as it is.
    pub fn quit(&mut self, end: u32) {
        self.stop(end);
        let until = Instant::now() + Duration::from_secs(4);
        while !self.closing.is_empty() && Instant::now() < until {
            self.poll();
            thread::sleep(Duration::from_millis(20));
        }
        // What nobody waits for any longer is written down as it is.
        self.closing.iter_mut().for_each(|it| it.since = None);
        self.shared.quits.store(true, Ordering::Relaxed);
        if let Some(phone) = self.phone.take() {
            phone.quit(Duration::from_secs(2));
        }
        // What came in meanwhile still counts.
        self.listen(&mut Vec::new());
        self.settle();
        // The phone keeps what it did not send yet, and somebody can fetch it another time. A copy that runs stops first.
        let until = Instant::now() + Duration::from_secs(3);
        while !self.fetching.is_empty() && Instant::now() < until {
            self.poll();
            thread::sleep(Duration::from_millis(20));
        }
        for take in std::mem::take(&mut self.fetching) {
            self.seal(&take);
        }
        let until = Instant::now() + Duration::from_secs(10);
        while self.sealing > 0 && Instant::now() < until {
            self.poll();
            thread::sleep(Duration::from_millis(20));
        }
        self.web = None;
    }
}

/// A film that is whole, whose beginning was on our clock.
fn filmed_from(take: &mut Take, camera: CameraFile, zero: f64) {
    let begins = ((camera.begins - zero) * 1000.0).round() / 1000.0;
    if begins > 0.1 {
        take.problems.push(format!("De camera begon pas {begins:.1} seconden na het begin"));
    }
    take.camera = Some(CameraFile { begins, ..camera });
}

#[cfg(test)]
mod tests;
