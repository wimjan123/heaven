//! The iPhone with Live Link Face. The app answers on one connection, where one asks for its live face, starts and stops a recording, and
//! learns which files that gave. The files themselves come over a second one. Nothing here can delete a recording from the phone.

use std::{
    fs,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use md5::{Digest, Md5};
use serde_json::{Value, json};

use super::{
    Event, Shared, Source,
    livelink::{self, Subject},
};

const PORT: u16 = 14785;
const CONTROL: &[u8] = b"CPSCONTROL\0\x01\0";
const EXPORT: &[u8] = b"CPSEXPORT\0\x01\0";
/// The longest answer that we listen to.
const LONGEST: u32 = 16 << 20;
const PATIENCE: Duration = Duration::from_secs(5);
/// How often the phone hears from us. It hangs up on whoever is silent.
const ASKS: Duration = Duration::from_secs(2);
const TRIES_AGAIN: Duration = Duration::from_secs(3);
/// The app needs a moment before it knows the files of what it just recorded.
const FILES: u32 = 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Link {
    #[default]
    Off,
    Seeks,
    /// Why there is no connection. It goes on trying.
    Fails(String),
    On,
}

/// What the phone says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub link: Link,
    pub battery: Option<f32>,
    /// The phone is so hot that it leaves out pictures.
    pub hot: bool,
    pub records: bool,
    /// How much of the files of a recording is here.
    pub fetched: Option<f32>,
}

#[derive(Debug)]
enum Order {
    Connect(Option<String>),
    Start { run: String, slate: String, take: u32 },
    Stop { run: String },
    Fetch { run: String, name: String, folder: PathBuf },
    Quit(Sender<()>),
}

pub struct Phone {
    orders: Sender<Order>,
}

impl Phone {
    pub(super) fn open(shared: Arc<Shared>) -> Self {
        let (orders, taken) = channel();
        let typed = shared.clone();
        let _ = thread::Builder::new().name("regie-livelink".into()).spawn(move || targets(&typed));
        let _ = thread::Builder::new().name("regie-phone".into()).spawn(move || work(&shared, &taken));
        Self { orders }
    }

    /// To the phone at this address, or to none.
    pub fn connect(&self, address: Option<&str>) {
        let _ = self.orders.send(Order::Connect(address.map(str::to_owned)));
    }

    pub fn start(&self, run: &str, slate: &str, take: u32) {
        let _ = self.orders.send(Order::Start { run: run.into(), slate: slate.into(), take });
    }

    pub fn stop(&self, run: &str) {
        let _ = self.orders.send(Order::Stop { run: run.into() });
    }

    /// Copies everything the phone recorded under this name into a folder.
    pub fn fetch(&self, run: &str, name: &str, folder: &Path) {
        let _ = self.orders.send(Order::Fetch { run: run.into(), name: name.into(), folder: folder.into() });
    }

    /// Does what was asked before, for as long as that takes and no longer than `patience`.
    pub fn quit(&self, patience: Duration) {
        let (done, waits) = channel();
        if self.orders.send(Order::Quit(done)).is_ok() {
            let _ = waits.recv_timeout(patience);
        }
    }
}

/// The only iPhone or iPad in the network of whoever sits here. With two of them somebody has to say which.
pub(super) fn find() -> Option<String> {
    let told = std::process::Command::new("tailscale").args(["status", "--json"]).output().ok()?;
    let told: Value = serde_json::from_slice(&told.stdout).ok()?;
    let mut phones = told["Peer"].as_object()?.values().filter(|it| it["OS"] == "iOS").filter_map(|it| it["TailscaleIPs"][0].as_str());
    phones.next().filter(|_| phones.next().is_none()).map(str::to_owned)
}

/// Listens where the app sends to when somebody typed this computer into it. Unreal wants the same port, and then it goes without.
fn targets(shared: &Shared) {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, livelink::TARGET)) else { return };
    let mut packet = [0; 2048];
    loop {
        match socket.recv(&mut packet) {
            Ok(long) => {
                if let Some(face) = livelink::sent(&packet[..long]) {
                    shared.sees(face, Source::Target);
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Whoever loses the place in a conversation cannot go on with it.
fn sound(is: bool) -> std::io::Result<()> {
    if is { Ok(()) } else { Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "onbekend antwoord van de iPhone")) }
}

/// One conversation with the app.
struct Talk {
    stream: TcpStream,
    session: String,
    count: u32,
}

impl Talk {
    fn open(address: SocketAddr) -> Result<Self> {
        let stream = TcpStream::connect_timeout(&address, PATIENCE)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        stream.set_nodelay(true)?;
        let mut out = Self { stream, session: "handshake".into(), count: 0 };
        out.session = out.ask("/session/start", None)?["sessionId"].as_str().context("geen sessie")?.to_owned();
        Ok(out)
    }

    fn ask(&mut self, path: &str, body: Option<Value>) -> Result<Value> {
        self.count += 1;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let mut message = json!({ "sessionId": self.session, "transactionId": self.count, "addressPath": path, "type": "request", "timestamp": now });
        if let Some(body) = body {
            message["body"] = body;
        }
        let text = serde_json::to_vec(&message)?;
        let mut packet = CONTROL.to_vec();
        packet.extend((text.len() as u32).to_le_bytes());
        packet.extend(text);
        self.stream.write_all(&packet)?;
        loop {
            let mut head = [0; CONTROL.len()];
            self.stream.read_exact(&mut head)?;
            sound(head == CONTROL)?;
            let mut long = [0; 4];
            self.stream.read_exact(&mut long)?;
            let long = u32::from_le_bytes(long);
            sound(long <= LONGEST)?;
            let mut text = vec![0; long as usize];
            self.stream.read_exact(&mut text)?;
            let answer: Value = serde_json::from_slice(&text)?;
            // It also tells things by itself, such as that there is another recording.
            if answer["type"] != "response" || answer["transactionId"] != self.count {
                continue;
            }
            if let Some(wrong) = answer["error"].as_str() {
                bail!("Live Link Face weigert {path}: {}", answer["description"].as_str().unwrap_or(wrong));
            }
            return Ok(answer["body"].clone());
        }
    }
}

/// The live face, which comes in on a thread of its own until this goes.
struct Stream {
    ends: Arc<AtomicBool>,
}

impl Stream {
    fn open(shared: &Arc<Shared>, talk: &mut Talk, from: IpAddr) -> Result<Self> {
        let told = talk.ask("/stream/subjects", None)?;
        let subject = told["subjects"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|it| {
                let names = it["animationMetadata"]["controls"].as_array()?;
                Some(Subject {
                    id: it["id"].as_str()?.into(),
                    name: it["name"].as_str()?.into(),
                    names: names.iter().map(|it| it.as_str().unwrap_or_default().to_owned()).collect(),
                })
            })
            .context("Live Link Face heeft geen gezicht om te sturen")?;
        let any = if from.is_ipv4() { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V6(Ipv6Addr::UNSPECIFIED) };
        let socket = UdpSocket::bind((any, 0))?;
        socket.set_read_timeout(Some(Duration::from_millis(250)))?;
        talk.ask("/stream/start", Some(json!({ "streamPort": socket.local_addr()?.port(), "subjects": [{ "id": subject.id, "name": subject.name }] })))?;
        let ends = Arc::new(AtomicBool::new(false));
        let (shared, over) = (shared.clone(), ends.clone());
        thread::Builder::new().name("regie-face".into()).spawn(move || {
            let mut packet = [0; 4096];
            while !over.load(Ordering::Relaxed) {
                if let Ok((long, who)) = socket.recv_from(&mut packet)
                    && who.ip() == from
                    && let Some(face) = livelink::asked(&packet[..long], &subject)
                {
                    shared.sees(face, Source::Asked);
                }
            }
        })?;
        Ok(Self { ends })
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
    }
}

struct Line {
    talk: Talk,
    _stream: Stream,
    /// Where files come from.
    export: SocketAddr,
}

impl Line {
    fn open(shared: &Arc<Shared>, address: &str) -> Result<Self> {
        let address = resolve(address)?;
        let mut talk = Talk::open(address)?;
        let port = talk.ask("/information", None)?["exportPort"].as_u64().and_then(|it| u16::try_from(it).ok()).context("geen poort voor bestanden")?;
        let stream = Stream::open(shared, &mut talk, address.ip())?;
        Ok(Self { talk, _stream: stream, export: SocketAddr::new(address.ip(), port) })
    }
}

/// An address with or without a port.
fn resolve(address: &str) -> Result<SocketAddr> {
    let address = address.trim();
    let found = address.to_socket_addrs().or_else(|_| (address, PORT).to_socket_addrs());
    found.ok().and_then(|mut it| it.next()).with_context(|| format!("{address} is geen adres"))
}

/// What to say to somebody who looks at a phone that does not answer.
fn explain(why: &anyhow::Error) -> String {
    let refused = why.downcast_ref::<std::io::Error>().map(std::io::Error::kind);
    match refused {
        Some(std::io::ErrorKind::ConnectionRefused) => "Open Live Link Face op de iPhone en houd de app in beeld.".into(),
        Some(std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable) => {
            "De iPhone antwoordt niet. Ontgrendel hem en zet Tailscale aan.".into()
        }
        _ => format!("{why:#}"),
    }
}

/// Files that the phone still has to tell about.
struct Wanted {
    run: String,
    name: String,
    folder: PathBuf,
    tries: u32,
    next: Instant,
}

/// The connection is of no use any more. After half an answer the next one would begin in the middle.
fn broken(why: &anyhow::Error) -> bool {
    why.downcast_ref::<std::io::Error>().is_some() || why.downcast_ref::<serde_json::Error>().is_some()
}

fn work(shared: &Arc<Shared>, orders: &Receiver<Order>) {
    let mut address: Option<String> = None;
    let mut line: Option<Line> = None;
    let mut wanted: Vec<Wanted> = Vec::new();
    // The recording that we began, because one that somebody began on the phone is not ours to stop.
    let mut ours: Option<String> = None;
    let copies = Arc::new(AtomicBool::new(false));
    let (mut tries, mut asks) = (Instant::now(), Instant::now());
    loop {
        match orders.recv_timeout(Duration::from_millis(100)) {
            Ok(Order::Connect(to)) => {
                line = None;
                if let Some(run) = ours.take() {
                    shared.tell(Event::PhoneFails { run, why: "de verbinding is tijdens de opname opnieuw gemaakt. Kijk of de opname in de app staat".into() });
                }
                tries = Instant::now();
                if to != address {
                    for one in wanted.drain(..) {
                        shared.tell(Event::PhoneFetched { run: one.run, made: Err("er is een andere iPhone gekozen".into()) });
                    }
                }
                shared.phone(|it| *it = Status { link: if to.is_some() { Link::Seeks } else { Link::Off }, fetched: it.fetched, ..Status::default() });
                address = to;
            }
            Ok(Order::Start { run, slate, take }) => {
                let made = line.as_mut().context("De iPhone is niet verbonden").and_then(|line| {
                    ensure!(line.talk.ask("/state", None)?["isRecording"] != true, "De iPhone was al aan het opnemen");
                    line.talk.ask("/take/record/start", Some(json!({ "slateName": slate, "takeNumber": take })))
                });
                let at = shared.now();
                match made {
                    Ok(_) => {
                        ours = Some(run.clone());
                        shared.phone(|it| it.records = true);
                        shared.tell(Event::PhoneRolls { run, at });
                    }
                    Err(why) => {
                        line = line.filter(|_| !broken(&why));
                        shared.tell(Event::PhoneFails { run, why: format!("{why:#}") });
                    }
                }
            }
            Ok(Order::Stop { run }) => {
                // Whoever could not begin it said so already.
                if ours.take_if(|it| *it == run).is_none() {
                    continue;
                }
                let made = line.as_mut().context("De iPhone is niet verbonden").and_then(|line| line.talk.ask("/take/record/stop", None));
                match made.and_then(|it| Ok(it["name"].as_str().context("De iPhone zegt niet hoe de opname heet")?.to_owned())) {
                    Ok(name) => {
                        shared.phone(|it| it.records = false);
                        shared.tell(Event::PhoneStops { run, name });
                    }
                    Err(why) => {
                        line = line.filter(|_| !broken(&why));
                        shared.tell(Event::PhoneFails { run, why: format!("{why:#}") });
                    }
                }
            }
            Ok(Order::Fetch { run, name, folder }) => wanted.push(Wanted { run, name, folder, tries: 0, next: Instant::now() }),
            Ok(Order::Quit(done)) => {
                if let Some(line) = &mut line {
                    let _ = line.talk.ask("/session/stop", None);
                }
                for one in wanted.drain(..) {
                    shared.tell(Event::PhoneFetched { run: one.run, made: Err("Regie sluit".into()) });
                }
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        if line.is_none()
            && let Some(to) = &address
            && Instant::now() >= tries
        {
            match Line::open(shared, to) {
                Ok(made) => {
                    (line, asks) = (Some(made), Instant::now());
                    shared.phone(|it| it.link = Link::On);
                }
                Err(why) => {
                    tries = Instant::now() + TRIES_AGAIN;
                    shared.phone(|it| it.link = Link::Fails(explain(&why)));
                }
            }
        }
        if Instant::now() >= asks
            && let Some(open) = &mut line
        {
            asks = Instant::now() + ASKS;
            match open.talk.ask("/state", None) {
                Ok(state) => {
                    let own = &state["platformState"];
                    shared.phone(|it| {
                        it.battery = own["batteryLevel"].as_f64().map(|it| it as f32);
                        it.hot = matches!(own["thermalState"].as_str(), Some("serious" | "critical"));
                        it.records = state["isRecording"] == true;
                    });
                }
                Err(why) => {
                    line = None;
                    tries = Instant::now() + TRIES_AGAIN;
                    shared.phone(|it| *it = Status { link: Link::Fails(explain(&why)), fetched: it.fetched, ..Status::default() });
                }
            }
        }
        // One after the other, and each only for so long as the phone may still come back.
        if !copies.load(Ordering::Relaxed)
            && let Some(index) = wanted.iter().position(|it| Instant::now() >= it.next)
        {
            let mut one = wanted.swap_remove(index);
            let told = line.as_mut().context("De iPhone is niet verbonden").and_then(|line| Ok((line.export, files(&mut line.talk, &one.name)?)));
            line = line.filter(|_| !told.as_ref().is_err_and(broken));
            match told {
                Ok((export, files)) => {
                    let (shared, over) = (shared.clone(), copies.clone());
                    copies.store(true, Ordering::Relaxed);
                    let _ = thread::Builder::new().name("regie-fetch".into()).spawn(move || {
                        let part = |share| {
                            shared.phone(|it| it.fetched = Some(share));
                            !shared.quits.load(Ordering::Relaxed)
                        };
                        let made = copy(export, &one.name, &files, &one.folder, part).map_err(|why| format!("{why:#}"));
                        over.store(false, Ordering::Relaxed);
                        shared.phone(|it| it.fetched = None);
                        shared.tell(Event::PhoneFetched { run: one.run, made });
                    });
                }
                Err(_) if one.tries < FILES => {
                    (one.tries, one.next) = (one.tries + 1, Instant::now() + Duration::from_secs(1));
                    wanted.push(one);
                }
                Err(why) => shared.tell(Event::PhoneFetched { run: one.run, made: Err(format!("{why:#}")) }),
            }
        }
    }
}

/// The files of a recording and how long each one is.
fn files(talk: &mut Talk, name: &str) -> Result<Vec<(String, u64)>> {
    let told = talk.ask("/take/metadata", Some(json!({ "names": [name] })))?;
    let take = told["takes"].as_array().into_iter().flatten().find(|it| it["name"] == name).with_context(|| format!("De iPhone kent {name} niet"))?;
    let files: Vec<(String, u64)> = take["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|it| {
            let name = it["name"].as_str().filter(|it| plain(it)).context("een bestand zonder gewone naam")?;
            // Some versions write a length as text.
            let long = it["length"].as_u64().or_else(|| it["length"].as_str()?.parse().ok()).context("een bestand zonder lengte")?;
            Ok((name.to_owned(), long))
        })
        .collect::<Result<_>>()?;
    ensure!(!files.is_empty(), "De iPhone heeft nog geen bestanden van {name}");
    Ok(files)
}

/// A name that stays in the folder it is meant for.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0', ':'])
}

/// Copies files into a folder, for as long as `part` wants to go on. Each only gets its name after its length and the sum of the phone agree.
fn copy(from: SocketAddr, take: &str, files: &[(String, u64)], folder: &Path, part: impl Fn(f32) -> bool) -> Result<Vec<String>> {
    super::store::private(folder)?;
    let total = files.iter().map(|it| it.1).sum::<u64>().max(1);
    let mut done = 0;
    for (number, (name, long)) in files.iter().enumerate() {
        let target = folder.join(name);
        if target.metadata().is_ok_and(|it| it.len() == *long) {
            done += long;
            continue;
        }
        let mut stream = TcpStream::connect_timeout(&from, PATIENCE)?;
        stream.set_read_timeout(Some(Duration::from_secs(20)))?;
        let mut asks = EXPORT.to_vec();
        asks.extend((number as u32 + 1).to_le_bytes());
        for text in [take, name] {
            asks.extend(u16::try_from(text.len())?.to_le_bytes());
            asks.extend(text.as_bytes());
        }
        asks.extend(0u64.to_le_bytes());
        stream.write_all(&asks)?;
        let mut head = [0; EXPORT.len() + 4 + 1 + 8];
        stream.read_exact(&mut head[..EXPORT.len() + 5])?;
        ensure!(head.starts_with(EXPORT), "onbekend antwoord");
        ensure!(head[EXPORT.len() + 4] == 0, "de iPhone geeft {name} niet, fout {}", head[EXPORT.len() + 4]);
        stream.read_exact(&mut head[EXPORT.len() + 5..])?;
        let told = u64::from_le_bytes(head[EXPORT.len() + 5..].try_into()?);
        ensure!(told == *long, "{name} heeft een andere lengte dan de iPhone zei");
        let half = folder.join(format!(".{name}.part"));
        let mut out = super::store::fresh(&half)?;
        let (mut sum, mut left, mut block) = (Md5::new(), *long, vec![0; 1 << 20]);
        while left > 0 {
            let most = block.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let got = stream.read(&mut block[..most])?;
            ensure!(got > 0, "de verbinding viel weg bij {name}");
            out.write_all(&block[..got])?;
            sum.update(&block[..got]);
            left -= got as u64;
            done += got as u64;
            ensure!(part(done as f32 / total as f32), "Regie sluit");
        }
        let mut wanted = [0; 16];
        stream.read_exact(&mut wanted)?;
        ensure!(sum.finalize().as_slice() == wanted, "{name} kwam beschadigd aan");
        out.sync_all()?;
        drop(out);
        fs::rename(&half, &target)?;
    }
    Ok(files.iter().map(|it| it.0.clone()).collect())
}
