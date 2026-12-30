//! A camera in a browser: that of a laptop, a phone or this computer. The page sends small pictures to look at, where it sees the body, and
//! the film itself while a recording runs. It only answers on this computer. `tailscale serve` offers it to the other devices of its owner,
//! because a browser only gives its camera to a page that comes over a safe connection.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use heaven_scene::Watched;
use rune::native_surface::{ByteFrame, ColorInfo, Format, NativeSurface};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use super::{
    Event, Shared,
    body::{Stance, Steady},
    store,
    store::CameraFile,
};

const PORT: u16 = 7413;
const PAGE: &str = include_str!("camera.html");
/// A film comes in parts of about a second.
const LARGEST: usize = 64 << 20;
const PICTURE: usize = 2 << 20;
/// 300 bodies with their hands, and everything else that is only a few words.
const BODIES: usize = 8 << 20;
const WORDS: usize = 64 << 10;
/// So many lines at once. A page has about six.
const LINES: u64 = 64;
/// How long a page waits for something new before it asks again.
const WAITS: Duration = Duration::from_secs(15);
/// A camera that sent nothing for so long is gone.
const GONE: f64 = 3.0;
/// Where the body was so many seconds ago still counts as now. A slow laptop needs most of that to find it.
const SLOW: f64 = 1.5;
/// The page runs nothing and talks to nobody but us.
const RULES: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; worker-src 'self' blob:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// What the page needs to find a body in a picture, by where it comes from and the sum of what we looked at. The browser gets them from
/// us, so it never asks anybody else for anything while it has the camera.
const FINDER: [(&str, &str, &str); 5] = [
    (
        "vision_bundle.mjs",
        "https://cdn.jsdelivr.net/npm/@mediapipe/tasks-vision@1.5.0/vision_bundle.mjs",
        "841243fae6e875aabc14ee1578edb8ca3eb718aaa2914685dedb9ad198a5e43e",
    ),
    (
        "vision_wasm_internal.js",
        "https://cdn.jsdelivr.net/npm/@mediapipe/tasks-vision@1.5.0/wasm/vision_wasm_internal.js",
        "67b4ad679449712b3711f2979a580f893980e05e6ccec74c89149094387ed8b4",
    ),
    (
        "vision_wasm_internal.wasm",
        "https://cdn.jsdelivr.net/npm/@mediapipe/tasks-vision@1.5.0/wasm/vision_wasm_internal.wasm",
        "19a52123f13011bc106556d5c40f5deda922e01220ebb9acca9b2c7292bd0122",
    ),
    (
        "pose_landmarker_full.task",
        "https://storage.googleapis.com/mediapipe-models/pose_landmarker/pose_landmarker_full/float16/1/pose_landmarker_full.task",
        "5134a3aad27a58b93da0088d431f366da362b44e3ccfbe3462b3827a839011b1",
    ),
    (
        "hand_landmarker.task",
        "https://storage.googleapis.com/mediapipe-models/hand_landmarker/hand_landmarker/float16/1/hand_landmarker.task",
        "fbc2a30080c3c557093b5ddfc334698132eb341044ccee322ccf8bcf3607cde1",
    ),
];

/// A body in one picture. Each point has three numbers.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Seen {
    /// Seconds on our clock.
    pub at: f64,
    /// Across and down in shares of the picture, and how visible it is.
    pub image: Vec<[f32; 3]>,
    /// Metres from the middle of the hips.
    #[serde(default)]
    pub world: Vec<[f32; 3]>,
    /// The left hand and the right one, each only when it was found.
    #[serde(default)]
    pub hands: Vec<Option<SeenHand>>,
    /// How wide the picture is against its height.
    #[serde(default = "wide")]
    pub wide: f32,
}

fn wide() -> f32 {
    16.0 / 9.0
}

impl Default for Seen {
    fn default() -> Self {
        Self { at: 0.0, image: Vec::new(), world: Vec::new(), hands: Vec::new(), wide: wide() }
    }
}

impl Seen {
    fn is_whole(&self) -> bool {
        let hands = self.hands.iter().flatten().all(|it| it.image.len() <= 32 && it.world.len() <= 32);
        self.at.is_finite() && self.image.len() <= 64 && self.world.len() <= 64 && self.hands.len() <= 2 && hands && (0.1..10.0).contains(&self.wide)
    }
}

/// 21 points of a hand.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SeenHand {
    pub image: Vec<[f32; 2]>,
    /// Metres from the middle of the hand.
    pub world: Vec<[f32; 3]>,
}

/// Where the page is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Address {
    #[default]
    Seeks,
    /// For every device in the network of its owner.
    Shared(String),
    /// Only on this computer, and why.
    Here(String, String),
}

impl Address {
    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Seeks => None,
            Self::Shared(url) | Self::Here(url, _) => Some(url),
        }
    }
}

#[derive(Default)]
struct Upload {
    run: String,
    folder: PathBuf,
    file: Option<(File, PathBuf)>,
    next: u64,
    /// The page was told to film this.
    given: bool,
    /// It films.
    rolls: bool,
    /// When something of it came in, on our clock.
    last: f64,
}

#[derive(Default)]
struct State {
    /// Goes up with everything that the page has to know.
    version: u64,
    /// The page that is the camera now. Another one that opens takes over.
    camera: String,
    /// The recording that runs.
    run: Option<String>,
    uploads: Vec<Upload>,
    /// Films that are whole, for a page that did not hear so.
    done: Vec<String>,
    /// Whether the files to find a body are here.
    finder: bool,
    last: Option<f64>,
    size: [u32; 2],
    pose: Option<(f64, Seen)>,
    /// The same body, calm enough to put on somebody.
    body: Option<(f64, Watched)>,
    steady: Steady,
    /// Everything that was seen during a recording.
    kept: Option<Vec<Seen>>,
    address: Address,
}

pub struct Web {
    state: Arc<Desk>,
    line: Arc<Mutex<Line>>,
}

/// The process that offers our page to other devices. It ends when we do.
#[derive(Default)]
struct Line {
    child: Option<Child>,
    closed: bool,
}

struct Desk {
    shared: Arc<Shared>,
    state: Mutex<State>,
    news: Condvar,
    surface: NativeSurface,
    count: AtomicU64,
    /// How many are being answered now.
    lines: AtomicU64,
    key: String,
    /// Another one for every start, for a page that stays open longer than we do.
    start: String,
}

impl Desk {
    fn with<T>(&self, act: impl FnOnce(&mut State) -> T) -> T {
        act(&mut self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    fn change(&self, act: impl FnOnce(&mut State)) {
        self.with(|it| {
            act(it);
            it.version += 1;
        });
        self.news.notify_all();
        self.shared.wake();
    }
}

impl Web {
    /// `share` offers the page to the other devices as well.
    pub(super) fn open(shared: Arc<Shared>, home: &Path, port: Option<u16>, share: bool) -> Result<Self> {
        let (key, start) = (store::secret(home)?, store::chance()?);
        // The same port every time keeps a bookmark and the permission for the camera.
        let port = port.unwrap_or(PORT);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).with_context(|| format!("poort {port} is bezet"))?;
        let port = listener.local_addr()?.port();
        let desk = Arc::new(Desk {
            shared,
            state: Mutex::default(),
            news: Condvar::new(),
            surface: NativeSurface::new(),
            count: AtomicU64::new(1),
            lines: AtomicU64::new(0),
            key: key.clone(),
            start,
        });
        let serves = desk.clone();
        thread::Builder::new().name("regie-camera".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let desk = serves.clone();
                if desk.lines.fetch_add(1, Ordering::Relaxed) >= LINES {
                    desk.lines.fetch_sub(1, Ordering::Relaxed);
                    continue;
                }
                let made = thread::Builder::new().name("regie-camera-line".into()).spawn(move || {
                    serve(&desk, stream);
                    desk.lines.fetch_sub(1, Ordering::Relaxed);
                });
                if made.is_err() {
                    serves.lines.fetch_sub(1, Ordering::Relaxed);
                }
            }
        })?;
        let line = Arc::new(Mutex::new(Line::default()));
        let here = format!("http://127.0.0.1:{port}/{key}/");
        if share {
            let (tells, holds) = (desk.clone(), line.clone());
            thread::spawn(move || {
                let address = match offer(port, &holds) {
                    Ok(name) => Address::Shared(format!("https://{name}:{port}/{key}/")),
                    Err(why) => Address::Here(here, format!("{why:#}")),
                };
                tells.change(|it| it.address = address);
            });
            let gets = desk.clone();
            thread::spawn(move || match finder() {
                Ok(_) => gets.change(|it| it.finder = true),
                Err(why) => gets.shared.tell(Event::NoFinder(format!("{why:#}"))),
            });
        } else {
            desk.change(|it| it.address = Address::Here(here, String::new()));
        }
        Ok(Self { state: desk, line })
    }

    pub fn address(&self) -> Address {
        self.state.with(|it| it.address.clone())
    }

    pub fn set_waker(&self, waker: rune::Waker) {
        self.state.surface.set_waker(waker);
    }

    pub fn surface(&self) -> &NativeSurface {
        &self.state.surface
    }

    /// The size of its picture, as long as the camera is there.
    pub fn size(&self) -> Option<[u32; 2]> {
        let now = self.state.shared.now();
        self.state.with(|it| it.last.filter(|last| now - last < GONE).map(|_| it.size))
    }

    /// Where the body is now.
    pub fn pose(&self) -> Option<Seen> {
        let now = self.state.shared.now();
        self.state.with(|it| it.pose.as_ref().filter(|it| now - it.0 < SLOW).map(|it| it.1.clone()))
    }

    /// The body as it is now, and when it came in.
    pub fn body(&self) -> Option<(f64, Watched)> {
        let now = self.state.shared.now();
        self.state.with(|it| it.body.filter(|it| now - it.0 < SLOW))
    }

    /// The body as it is now stands upright, looks straight ahead and is where she was staged. Says whether there was anybody.
    pub fn straighten(&self) -> bool {
        let now = self.state.shared.now();
        self.state.with(|it| {
            if !it.body.is_some_and(|it| now - it.0 < SLOW) {
                return false;
            }
            let body = it.steady.straighten();
            it.body = body.map(|body| (now, body)).or(it.body);
            body.is_some()
        })
    }

    pub fn stance(&self) -> Stance {
        self.state.with(|it| it.steady.stance)
    }

    /// Lets the page film into this folder until [`Web::stop`].
    pub fn start(&self, run: &str, folder: &Path) {
        self.state.change(|it| {
            it.uploads.push(Upload { run: run.into(), folder: folder.into(), ..Upload::default() });
            (it.run, it.kept) = (Some(run.into()), Some(Vec::new()));
        });
    }

    /// Whether the camera still has to begin with this film.
    pub fn starts(&self, run: &str) -> bool {
        self.state.with(|it| it.uploads.iter().any(|it| it.run == run && !it.rolls))
    }

    /// When something of this film came in last.
    pub fn heard(&self, run: &str) -> f64 {
        self.state.with(|it| it.uploads.iter().find(|it| it.run == run).map_or(0.0, |it| it.last))
    }

    /// Nobody waits for this film any longer. What there is of it stays as it is.
    pub fn forget(&self, run: &str) {
        self.state.with(|it| it.uploads.retain(|it| it.run != run));
    }

    /// Ends the film. Says whether it still has to come, and where the body was. A page that never heard of it does not hear of it any more.
    pub fn stop(&self, run: &str) -> (bool, Vec<Seen>) {
        let mut out = (false, Vec::new());
        self.state.change(|it| {
            it.run = None;
            it.uploads.retain(|it| it.given);
            out = (it.uploads.iter().any(|it| it.run == run), it.kept.take().unwrap_or_default());
        });
        out
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let mut line = self.line.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        line.closed = true;
        if let Some(mut child) = line.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Offers our port to the devices of the same owner, and gives the name of this computer. That ends with the process it holds.
fn offer(port: u16, holds: &Mutex<Line>) -> Result<String> {
    let told = Command::new("tailscale").args(["status", "--json"]).output().context("Tailscale staat niet op deze computer")?;
    ensure!(told.status.success(), "Tailscale staat uit");
    let told: Value = serde_json::from_slice(&told.stdout)?;
    let name = told["Self"]["DNSName"].as_str().map(|it| it.trim_end_matches('.')).filter(|it| !it.is_empty()).context("Tailscale geeft geen naam")?.to_owned();
    let line = || holds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut open = line();
    ensure!(!open.closed, "Regie sluit");
    let child = Command::new("tailscale")
        .args(["serve", "--yes", &format!("--https={port}"), &format!("http://127.0.0.1:{port}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    open.child = Some(child);
    drop(open);
    let until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < until {
        let mut open = line();
        let child = open.child.as_mut().context("Regie sluit")?;
        if child.try_wait()?.is_some() {
            let mut why = String::new();
            child.stderr.take().map(|mut it| it.read_to_string(&mut why)).transpose()?;
            // Regie that was cut off leaves its offer behind, and that one leads to the same place.
            let told = Command::new("tailscale").args(["serve", "status", "--json"]).output()?;
            if serde_json::from_slice(&told.stdout).is_ok_and(|it: Value| offers(&it, port)) {
                return Ok(name);
            }
            bail!("Tailscale deelt de pagina niet: {}", why.trim());
        }
        drop(open);
        thread::sleep(Duration::from_millis(50));
    }
    Ok(name)
}

/// Whether something in here already leads from this port to the same one on this computer, and not to the whole world.
fn offers(told: &Value, port: u16) -> bool {
    let end = format!(":{port}");
    let open = |key: &str| told[key].as_object().into_iter().flatten().filter(|it| it.0.ends_with(&end)).map(|it| it.1).collect::<Vec<_>>();
    let leads = open("Web").iter().any(|it| it["Handlers"]["/"]["Proxy"] == format!("http://127.0.0.1:{port}"));
    leads && !open("AllowFunnel").iter().any(|it| **it == true) || told["Foreground"].as_object().into_iter().flatten().any(|it| offers(it.1, port))
}

fn finder_folder() -> PathBuf {
    heaven_asset::home().join("mocap/tasks-vision-1.5.0")
}

/// Fetches what is missing, once, and keeps only what has the right sum.
fn finder() -> Result<()> {
    let folder = finder_folder();
    std::fs::create_dir_all(&folder)?;
    for (name, from, sum) in FINDER {
        let is = |path: &Path| std::fs::read(path).is_ok_and(|it| Sha256::digest(it).iter().map(|it| format!("{it:02x}")).collect::<String>() == sum);
        let path = folder.join(name);
        if is(&path) {
            continue;
        }
        let half = folder.join(format!("{name}.{}.part", std::process::id()));
        let got =
            Command::new("curl").args(["-fsSL", "--proto", "=https", "--max-time", "300", "-o"]).arg(&half).arg(from).status().context("curl ontbreekt")?;
        if !got.success() || !is(&half) {
            let _ = std::fs::remove_file(&half);
            bail!("{name} kon niet worden opgehaald");
        }
        std::fs::rename(&half, &path)?;
    }
    Ok(())
}

struct Request {
    post: bool,
    path: Vec<String>,
    query: String,
    body: Vec<u8>,
    closes: bool,
}

impl Request {
    /// None when the other side is done.
    fn read(from: &mut BufReader<TcpStream>, key: &str) -> Result<Option<Self>> {
        let mut head = Vec::new();
        loop {
            let before = head.len();
            if from.by_ref().take(16 << 10).read_until(b'\n', &mut head)? == 0 {
                return Ok(None);
            }
            ensure!(head.len() < 32 << 10, "te lange kop");
            if head.len() > 2 && matches!(&head[before..], b"\r\n" | b"\n") {
                break;
            }
        }
        let head = String::from_utf8(head)?;
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let (mut long, mut closes) = (0, false);
        for (name, value) in lines.filter_map(|it| it.split_once(':')) {
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                long = value.parse()?;
            } else if name.eq_ignore_ascii_case("connection") {
                closes = value.eq_ignore_ascii_case("close");
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                bail!("een bericht zonder lengte");
            }
        }
        let mut path = path.trim_start_matches('/').split('/').map(str::to_owned);
        // Nobody without the key gets us to keep anything in memory.
        ensure!(same(path.next().unwrap_or_default().as_bytes(), key.as_bytes()), "hier niet");
        let path: Vec<String> = path.collect();
        let most = match path.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["picture"] => PICTURE,
            ["pose"] => BODIES,
            ["take", _, part] if !part.is_empty() && part.bytes().all(|it| it.is_ascii_digit()) => LARGEST,
            _ => WORDS,
        };
        ensure!(long <= most, "te groot");
        let mut body = vec![0; long];
        from.read_exact(&mut body)?;
        Ok(Some(Self { post: method == "POST", path, query: query.into(), body, closes }))
    }

    fn asked(&self, name: &str) -> Option<&str> {
        self.query.split('&').filter_map(|it| it.split_once('=')).find(|it| it.0 == name).map(|it| it.1)
    }
}

/// Takes as long for a wrong key as for the right one.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |sum, (a, b)| sum | (a ^ b)) == 0
}

struct Answer {
    status: u16,
    kind: &'static str,
    body: Vec<u8>,
}

impl Answer {
    fn json(value: &Value) -> Self {
        Self { status: 200, kind: "application/json", body: value.to_string().into_bytes() }
    }

    fn wrong(status: u16, why: &str) -> Self {
        Self { status, ..Self::json(&json!({ "wrong": why })) }
    }
}

fn serve(desk: &Desk, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_nodelay(true);
    let Ok(mut out) = stream.try_clone() else { return };
    let mut from = BufReader::new(stream);
    loop {
        let (answer, closes) = match Request::read(&mut from, &desk.key) {
            Ok(None) => return,
            Ok(Some(asked)) => (answer(desk, &asked).unwrap_or_else(|why| Answer::wrong(400, &format!("{why:#}"))), asked.closes),
            Err(_) => (Answer::wrong(404, "hier niet"), true),
        };
        let head = format!(
            "HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {RULES}\r\n{}\r\n",
            answer.status,
            answer.kind,
            answer.body.len(),
            if closes { "Connection: close\r\n" } else { "" }
        );
        if out.write_all(head.as_bytes()).and_then(|()| out.write_all(&answer.body)).is_err() || closes {
            return;
        }
    }
}

fn answer(desk: &Desk, asked: &Request) -> Result<Answer> {
    let me = asked.asked("me").unwrap_or_default();
    let path: Vec<&str> = asked.path.iter().map(String::as_str).collect();
    let mine = || desk.with(|it| it.camera == me);
    Ok(match (asked.post, &path[..]) {
        (false, [] | [""]) => Answer { status: 200, kind: "text/html; charset=utf-8", body: PAGE.into() },
        (false, ["clock"]) => Answer::json(&json!({ "now": desk.shared.now() })),
        (false, ["finder", name]) => {
            let (name, ..) = FINDER.iter().find(|it| it.0 == *name).context("dat bestand is er niet")?;
            let kind = match name.rsplit('.').next() {
                Some("mjs" | "js") => "text/javascript",
                Some("wasm") => "application/wasm",
                _ => "application/octet-stream",
            };
            Answer { status: 200, kind, body: std::fs::read(finder_folder().join(name))? }
        }
        (false, ["state"]) => {
            let known: u64 = asked.asked("version").and_then(|it| it.parse().ok()).unwrap_or(0);
            let state = desk.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (mut state, _) = desk.news.wait_timeout_while(state, WAITS, |it| it.version == known).unwrap_or_else(std::sync::PoisonError::into_inner);
            let mine = state.camera == me && !me.is_empty();
            let run = state.run.clone().filter(|_| mine);
            state.uploads.iter_mut().filter(|it| run.as_ref() == Some(&it.run)).for_each(|it| it.given = true);
            Answer::json(
                &json!({ "version": state.version, "run": run, "finder": state.finder, "mine": mine, "taken": !state.camera.is_empty(), "regie": desk.start }),
            )
        }
        (true, ["hello"]) => {
            ensure!(!me.is_empty(), "wie is dat?");
            desk.change(|it| (it.camera, it.pose) = (me.into(), None));
            Answer::json(&json!({}))
        }
        // The rest of a film still comes in after another camera took over.
        (true, ["take", run, "end"]) => {
            let told: CameraFile = serde_json::from_slice(&asked.body)?;
            if desk.with(|it| it.done.iter().any(|it| it == run)) {
                return Ok(Answer::json(&json!({})));
            }
            let taken = desk.with(|it| it.uploads.iter_mut().find(|it| it.run == *run).map(|it| it.file.take()));
            let (file, half) = taken.context("deze opname loopt niet")?.context("de film is leeg")?;
            file.sync_all()?;
            drop(file);
            let whole = half.with_extension("");
            std::fs::rename(&half, &whole)?;
            let name = whole.file_name().unwrap_or_default().to_string_lossy().into_owned();
            // Whoever does not find it among the films that still have to come finds it told.
            desk.with(|it| {
                it.uploads.retain(|it| it.run != *run);
                it.done.push((*run).into());
                desk.shared.note(Event::Filmed { run: (*run).into(), made: Ok(CameraFile { file: name, ..told }) });
            });
            desk.shared.wake();
            Answer::json(&json!({}))
        }
        (true, ["take", run, "fails"]) => {
            let why = String::from_utf8_lossy(&asked.body).chars().take(300).collect();
            desk.with(|it| {
                if it.uploads.iter().any(|it| it.run == *run) {
                    it.uploads.retain(|it| it.run != *run);
                    desk.shared.note(Event::Filmed { run: (*run).into(), made: Err(why) });
                }
            });
            desk.shared.wake();
            Answer::json(&json!({}))
        }
        (true, ["take", run, "rolls"]) => {
            desk.with(|it| it.uploads.iter_mut().filter(|it| it.run == *run).for_each(|it| (it.given, it.rolls) = (true, true)));
            desk.shared.wake();
            Answer::json(&json!({}))
        }
        (true, ["take", run, part]) => {
            let part: u64 = part.parse()?;
            let now = desk.shared.now();
            desk.with(|it| {
                let upload = it.uploads.iter_mut().find(|it| it.run == *run).context("deze opname loopt niet")?;
                ensure!(part <= upload.next, "deel {} ontbreekt", upload.next);
                (upload.given, upload.last) = (true, now);
                // The same part comes again when the network dropped our answer.
                if part == upload.next {
                    if upload.file.is_none() {
                        let kind = if asked.asked("kind") == Some("mp4") { "mp4" } else { "webm" };
                        let path = upload.folder.join(format!("body.{kind}.part"));
                        upload.file = Some((store::fresh(&path)?, path));
                    }
                    let (file, _) = upload.file.as_mut().context("geen bestand")?;
                    file.write_all(&asked.body)?;
                    upload.next += 1;
                }
                anyhow::Ok(())
            })?;
            Answer::json(&json!({}))
        }
        (true, _) if !mine() => Answer::wrong(409, "Een andere camera is nu in gebruik"),
        (true, ["picture"]) => {
            let (size, pixels) = decode(&asked.body)?;
            let count = desk.count.fetch_add(1, Ordering::Relaxed);
            let frame = ByteFrame { width: size[0], height: size[1], format: Format::Rgbx, color: ColorInfo::default(), planes: [pixels, Vec::new()] };
            let _ = desk.surface.push_bytes(frame, count);
            let now = desk.shared.now();
            desk.with(|it| (it.last, it.size) = (Some(now), size));
            desk.shared.wake();
            Answer::json(&json!({}))
        }
        (true, ["pose"]) => {
            let seen: Vec<Seen> = serde_json::from_slice(&asked.body)?;
            ensure!(seen.iter().all(Seen::is_whole), "geen lichaam");
            // What the page says about the time is wrong for a moment after either computer slept, so what is live goes by when it came in.
            let now = desk.shared.now();
            desk.with(|it| {
                for one in &seen {
                    it.body = one.watched().map(|body| (now, it.steady.step(one.at, body)));
                }
                it.pose = seen.last().map(|it| (now, it.clone()));
                if let Some(kept) = &mut it.kept {
                    kept.extend(seen);
                }
            });
            Answer::json(&json!({}))
        }
        _ => Answer::wrong(404, "hier niet"),
    })
}

fn decode(jpeg: &[u8]) -> Result<([u32; 2], Vec<u8>)> {
    let options = DecoderOptions::default().set_max_width(1920).set_max_height(1920).jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut from = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let pixels = from.decode().map_err(|why| anyhow::anyhow!("geen beeld: {why:?}"))?;
    let (width, height) = from.dimensions().context("een beeld zonder maat")?;
    ensure!(pixels.len() == width * height * 4, "een beeld met een andere maat");
    Ok(([width as u32, height as u32], pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_that_was_left_behind_is_found() {
        let web = |port: u16, to: &str| json!({ "Web": { format!("host.example.ts.net:{port}"): { "Handlers": { "/": { "Proxy": to } } } } });
        let ours = web(7413, "http://127.0.0.1:7413");
        assert!(offers(&ours, 7413) && offers(&json!({ "Foreground": { "one": ours } }), 7413));
        assert!(!offers(&ours, 413) && !offers(&json!({}), 7413) && !offers(&web(7413, "http://127.0.0.1:80"), 7413));
        // One that everybody can reach is not ours.
        let mut funnel = ours.clone();
        funnel["AllowFunnel"] = json!({ "host.example.ts.net:7413": true });
        assert!(!offers(&funnel, 7413));
    }
}
