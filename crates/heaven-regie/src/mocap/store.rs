//! Recordings on the disk. They show a real person, so they lie in the one private folder for that, beside those of other tools, and no
//! function here deletes one or puts it anywhere else.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_clip::Inputs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    Sample,
    body::Stance,
    livelink::{Face, Rest},
    web::Seen,
};
use crate::model::timecode;

/// Rows a second in the table of a face.
pub const RATE: u32 = 60;
/// Without a picture for longer than this, a face counts as lost.
const LOST: f64 = 0.25;
/// No packet is this much later than the quickest one.
const JUMPS: f64 = 5.0;
const ABOUT: &str = "take.json";
/// What a recording consists of, by the sum of each file. Other tools read the same list.
const SUMS: &str = "SHA256.json";
/// Whoever writes what a recording is, or its list, does that alone: a note can come while the sums of the films are made.
static WRITES: Mutex<()> = Mutex::new(());

/// Everything about one recording. Seconds count from its zero, which is `begin` on the strip of the scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Take {
    pub version: u32,
    pub id: String,
    pub game: String,
    pub scene: String,
    /// Which version of the scene it was made on.
    pub plan: String,
    /// For whom of the cast.
    pub who: Option<String>,
    /// What has to happen with it.
    pub note: String,
    pub recorded: String,
    pub fps: u32,
    /// Frames of the scene.
    pub begin: u32,
    pub end: u32,
    /// The scene played while it was recorded, so both are in time.
    pub along: bool,
    pub seconds: f64,
    pub face: Option<FaceFile>,
    pub camera: Option<CameraFile>,
    pub pose: Option<PoseFile>,
    pub phone: Option<PhoneFiles>,
    pub problems: Vec<String>,
    #[serde(skip)]
    pub folder: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FaceFile {
    pub file: String,
    pub fps: u32,
    pub frames: u32,
    /// Controls of a MetaHuman, or else the shapes of ARKit.
    pub metahuman: bool,
    /// The turn, nod and roll that counted as straight ahead, in radians. The table has them taken off already.
    pub neutral: [f32; 3],
    /// What the phone made of the face at rest. The table counts from there. Empty when nobody calibrated.
    #[serde(default)]
    pub rest: BTreeMap<String, f32>,
    /// From and until, where the phone saw no face. The table holds the last one there.
    pub lost: Vec<[f64; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraFile {
    pub file: String,
    /// The second at which the file begins, before zero as a rule.
    pub begins: f64,
    pub size: [u32; 2],
    pub device: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseFile {
    pub file: String,
    pub frames: u32,
    /// How somebody stood in it who stands upright and looks straight ahead, as a quaternion with X to her left, Y back and Z up. The points
    /// are as the camera has them.
    #[serde(default = "level")]
    pub level: [f32; 4],
    /// Where somebody stood then, in lengths of the legs from the camera, on the axes of who stands so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stood: Option<[f32; 3]>,
}

fn level() -> [f32; 4] {
    Quat::IDENTITY.to_array()
}

impl PoseFile {
    pub fn of(file: &str, frames: u32, stance: Stance) -> Self {
        Self { file: file.into(), frames, level: stance.level.to_array(), stood: stance.at.map(|it| it.to_array()) }
    }

    /// The same back again, also when a file says nothing sensible.
    pub fn stance(&self) -> Stance {
        let level = Quat::from_array(self.level);
        let fits = (1e-6..1e6).contains(&level.length_squared());
        Stance { level: if fits { level.normalize() } else { Quat::IDENTITY }, at: self.stood.map(Vec3::from).filter(|it| it.is_finite()) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PhoneFiles {
    /// What the app calls it.
    pub name: String,
    /// About when it began. Its own sound says it exactly.
    pub begins: f64,
    /// Where its files are, once all of them are here.
    pub folder: String,
    pub files: Vec<String>,
}

/// The folder of recordings of real people, and the one in it that is ours.
pub fn home() -> PathBuf {
    Inputs::default().recordings().to_owned()
}

/// Makes a folder that only its owner can look into.
pub fn private(folder: &Path) -> Result<()> {
    let mut made = fs::DirBuilder::new();
    made.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
    made.create(folder).with_context(|| format!("De map {} kan niet worden gemaakt", folder.display()))
}

/// Begins a file that only its owner can read.
pub fn fresh(path: &Path) -> Result<File> {
    let mut made = OpenOptions::new();
    made.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut made, 0o600);
    made.open(path).with_context(|| format!("{} kan niet worden geschreven", path.display()))
}

/// Writes a small file so that nobody ever sees half of it.
fn put(path: &Path, text: &[u8]) -> Result<()> {
    let half = path.with_extension("part");
    let mut out = fresh(&half)?;
    out.write_all(text)?;
    out.sync_all()?;
    drop(out);
    fs::rename(&half, path).with_context(|| path.display().to_string())
}

fn pretty(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut text = serde_json::to_vec_pretty(value)?;
    text.push(b'\n');
    Ok(text)
}

fn sum(path: &Path) -> Result<String> {
    let (mut file, mut sum, mut block) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut block)? {
            0 => return Ok(sum.finalize().iter().map(|it| format!("{it:02x}")).collect()),
            got => sum.update(&block[..got]),
        }
    }
}

/// Every file of a recording by its path from there, but for the list itself and what is still on its way.
fn files(folder: &Path, from: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        if path.is_dir() {
            files(folder, &path, out)?;
        } else if path.extension().is_none_or(|it| it != "part") && path.file_name().is_some_and(|it| it != SUMS) {
            let name = path.strip_prefix(folder)?.components().map(|it| it.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            out.push(name);
        }
    }
    Ok(())
}

impl Take {
    /// A new recording with a folder of its own.
    pub fn begin(home: &Path, mut about: Self) -> Result<Self> {
        let now = jiff::ZonedDateTime::now();
        let name = now.strftime("%Y%m%d-%H%M%S").to_string();
        let scene = home.join("Regie").join(slate(&about.scene));
        private(&scene)?;
        for count in 1.. {
            about.id = if count == 1 { name.clone() } else { format!("{name}-{count}") };
            about.folder = scene.join(&about.id);
            if !about.folder.exists() {
                break;
            }
        }
        private(&about.folder)?;
        (about.version, about.recorded) = (1, now.strftime("%Y-%m-%d %H:%M:%S").to_string());
        Ok(about)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// The body that was solved out of all films of it, once somebody did.
    pub fn solved(&self, home: &Path) -> Option<PathBuf> {
        Some(home.join("Results").join(self.folder.file_name()?).join("solved.json")).filter(|it| it.is_file())
    }

    /// Writes down what it is. Until its files are listed as well with [`Take::seal`], other tools leave it alone.
    pub fn save(&self) -> Result<()> {
        let _alone = WRITES.lock().unwrap_or_else(PoisonError::into_inner);
        put(&self.path(ABOUT), &pretty(self)?)?;
        // Another note is no damage, so the list knows the new sum.
        let list = self.path(SUMS);
        if let Ok(text) = fs::read(&list) {
            let mut sums: BTreeMap<String, String> = serde_json::from_slice(&text)?;
            sums.insert(ABOUT.into(), sum(&self.path(ABOUT))?);
            put(&list, &pretty(&sums)?)?;
        }
        Ok(())
    }

    /// Lists every file with its sum, so that later damage shows. This reads all of them.
    pub fn seal(&self) -> Result<()> {
        let mut names = Vec::new();
        files(&self.folder, &self.folder, &mut names)?;
        let mut sums: BTreeMap<String, String> =
            names.into_iter().filter(|it| it != ABOUT).map(|it| Ok((it.clone(), sum(&self.path(&it))?))).collect::<Result<_>>()?;
        let _alone = WRITES.lock().unwrap_or_else(PoisonError::into_inner);
        sums.insert(ABOUT.into(), sum(&self.path(ABOUT))?);
        put(&self.path(SUMS), &pretty(&sums)?)
    }

    /// What it has, for a list.
    pub fn parts(&self) -> String {
        let phone = self.phone.as_ref().map(|it| if it.folder.is_empty() { "iPhone (niet opgehaald)" } else { "iPhone" });
        let has = [self.face.as_ref().map(|_| "gezicht"), self.camera.as_ref().map(|_| "lichaam"), phone];
        has.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    /// Everything an agent has to know to work with it, with whole paths because recordings stay where they are.
    pub fn brief(&self, home: &Path) -> String {
        let mut out = vec![
            format!("Verwerk deze motion capture voor {}, scène {}.", self.game, self.scene),
            String::new(),
            format!("Map: {}", self.folder.display()),
            format!("Voor: {}", self.who.as_deref().unwrap_or("nog niemand gekozen")),
            format!("Duur: {:.1} seconden, opgenomen op {}", self.seconds, self.recorded),
        ];
        let when = [self.begin, self.end].map(|it| timecode(it, self.fps));
        out.push(if self.along {
            format!("Moment: {} tot {} (beeld {} tot {}, {} fps, plan {}). De scène speelde mee.", when[0], when[1], self.begin, self.end, self.fps, self.plan)
        } else {
            format!("Moment: bedoeld vanaf {} (beeld {}, {} fps, plan {}). De scène speelde niet mee.", when[0], self.begin, self.fps, self.plan)
        });
        let note = self.note.trim();
        out.push(format!("Aanwijzing: {}", if note.is_empty() { "zet deze beweging op het personage en laat het resultaat zien" } else { note }));
        out.extend([String::new(), format!("Bestanden. Seconde 0 van elk spoor is beeld {} van de scène.", self.begin)]);
        if let Some(face) = &self.face {
            let what = if face.metahuman { "MetaHuman-besturing (CTRL_expressions_*)" } else { "de 52 vormen van ARKit" };
            out.push(format!(
                "* {}: het gezicht en de draai van het hoofd, {} per seconde, {what}. Begint op 0. heaven-clip leest dit als `from` van een Recipe.",
                face.file, face.fps
            ));
            if !face.lost.is_empty() {
                let lost: Vec<String> = face.lost.iter().map(|it| format!("{:.1} tot {:.1}", it[0], it[1])).collect();
                out.push(format!("  Geen gezicht in beeld bij seconde {}. Daar staat het laatste beeld stil.", lost.join(", ")));
            }
        }
        if let Some(camera) = &self.camera {
            out.push(format!(
                "* {}: film met geluid van het lichaam, {} x {}. Het bestand begint op {:.2} s.",
                camera.file, camera.size[0], camera.size[1], camera.begins
            ));
        }
        if let Some(pose) = &self.pose {
            out.push(format!(
                "* {}: 33 punten van het lichaam per beeld uit MediaPipe Pose, in het beeld en in meters. Een ruwe schatting. Los het lichaam op uit de film.",
                pose.file
            ));
        }
        if let Some(phone) = &self.phone {
            out.push(if phone.folder.is_empty() {
                format!("* De iPhone bewaart zijn eigen opname nog onder de naam {}. Die is niet opgehaald.", phone.name)
            } else {
                format!(
                    "* {}/: eigen opname van Live Link Face ({}). Begint rond {:.1} s. Geeft een beter gezicht dan het live spoor.",
                    phone.folder,
                    phone.files.join(", "),
                    phone.begins
                )
            });
        }
        if self.camera.is_some() && self.phone.is_some() {
            out.push("De tijden zijn op ongeveer een tiende seconde juist. Leg de films precies gelijk op hun geluid.".into());
        }
        out.extend(self.problems.iter().map(|it| format!("Let op: {it}")));
        if self.camera.is_some() {
            out.push(match self.solved(home) {
                Some(file) => {
                    format!("De film is al uitgewerkt: {}. heaven-clip leest dit als `from` van een Recipe, en Bekijk in Regie speelt het af.", file.display())
                }
                None => "De film uitwerken gaat met tools/mocap/take.py in de repo van de Heaven Engine, met --also voor een film van een tweede camera. \
                         docs/mocap.md zegt hoe. Doe dat op deze computer. Daarna speelt Bekijk in Regie het af."
                    .into(),
            });
        }
        out.extend([
            String::new(),
            format!(
                "Dit is een echt persoon. Laat de opnamen in deze map en zet ze niet in Git, in een cloud, op een andere computer of bij een extern model. Wat je ervan maakt komt in {}.",
                home.join("Results").display()
            ),
            "Verander of verwijder de bestanden van de opname niet.".into(),
        ]);
        out.join("\n")
    }
}

/// The recordings of a scene, the newest first. One that cannot be read is left out.
pub fn takes(home: &Path, scene: &str) -> Vec<Take> {
    let Ok(folders) = fs::read_dir(home.join("Regie").join(slate(scene))) else { return Vec::new() };
    let read = |folder: PathBuf| -> Option<Take> {
        let take: Take = serde_json::from_slice(&fs::read(folder.join(ABOUT)).ok()?).ok()?;
        Some(Take { folder, ..take })
    };
    let mut out: Vec<Take> = folders.flatten().filter_map(|it| read(it.path())).collect();
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// A name that the phone and every disk take.
pub fn slate(name: &str) -> String {
    let out: String = name.chars().map(|it| if it.is_ascii_alphanumeric() { it } else { '_' }).collect();
    if out.is_empty() { "Opname".into() } else { out }
}

/// A face over time, one row for each sixtieth of a second.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub names: Arc<[String]>,
    pub rows: Vec<(Arc<[f32]>, [f32; 3])>,
    pub lost: Vec<[f64; 2]>,
}

impl Track {
    /// Puts what came in on even steps from `zero`. The phone counts its pictures evenly, while the network brings them when it can, so
    /// its clock decides, laid on ours by the packet that was the quickest.
    pub fn of(samples: &[Sample], zero: f64, seconds: f64, rest: &Rest) -> Option<Self> {
        let names = samples.last()?.face.names.clone();
        let mut kept: Vec<(f64, &Face)> = samples.iter().filter(|it| it.face.names == names).map(|it| (it.at, &it.face)).collect();
        let late = |it: &(f64, &Face)| it.0 - it.1.stamp;
        let quickest = kept.iter().map(late).fold(f64::INFINITY, f64::min);
        let slowest = kept.iter().map(late).fold(f64::NEG_INFINITY, f64::max);
        // A clock that somebody set, or that began a new day, is no clock.
        if slowest - quickest < JUMPS {
            kept.iter_mut().for_each(|it| it.0 = it.1.stamp + quickest);
            // The network may bring one twice, or after the next.
            kept.sort_by(|a, b| a.0.total_cmp(&b.0));
            kept.dedup_by(|a, b| a.0 == b.0);
        }
        let end = zero + seconds;
        if !kept.iter().any(|it| (zero..=end).contains(&it.0)) {
            return None;
        }
        let mut lost = Vec::new();
        let edges = std::iter::once(zero).chain(kept.iter().map(|it| it.0)).chain([end]).collect::<Vec<_>>();
        for gap in edges.windows(2).filter(|it| it[1] - it[0] > LOST && it[1] > zero && it[0] < end) {
            lost.push([(gap[0].max(zero) - zero), (gap[1].min(end) - zero)]);
        }
        let rows = (0..=(seconds * f64::from(RATE)).floor() as usize)
            .map(|row| {
                let at = zero + row as f64 / f64::from(RATE);
                let next = kept.partition_point(|it| it.0 <= at).min(kept.len() - 1);
                let (from, to) = (&kept[next.saturating_sub(1)], &kept[next]);
                let gap = to.0 - from.0;
                let share = if gap <= 0.0 || gap > LOST { f64::from(u8::from(at >= to.0)) } else { ((at - from.0) / gap).clamp(0.0, 1.0) } as f32;
                let between = |a: f32, b: f32| a + (b - a) * share;
                let values = from.1.values.iter().zip(to.1.values.iter()).map(|(a, b)| between(*a, *b)).collect();
                let head = std::array::from_fn(|it| between(from.1.head[it], to.1.head[it]));
                rest.off(&Face { stamp: 0.0, names: names.clone(), values, head })
            })
            .collect();
        Some(Self { names, rows, lost })
    }

    /// The same table that Live Link Face writes, with a column for each name.
    pub fn write(&self, path: &Path) -> Result<()> {
        let mut out = BufWriter::new(fresh(path)?);
        write!(out, "Timecode,BlendshapeCount")?;
        self.names.iter().try_for_each(|name| write!(out, ",{name}"))?;
        writeln!(out, ",HeadYaw,HeadPitch,HeadRoll")?;
        for (row, (values, head)) in self.rows.iter().enumerate() {
            let (row, rate) = (row as u32, RATE);
            let seconds = row / rate;
            write!(out, "{:02}:{:02}:{:02}:{:02}.000,{}", seconds / 3600, seconds / 60 % 60, seconds % 60, row % rate, self.names.len())?;
            values.iter().chain(head).try_for_each(|it| write!(out, ",{it:.5}"))?;
            writeln!(out)?;
        }
        out.into_inner()?.sync_all()?;
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
        let mut lines = text.lines();
        let names: Vec<&str> = lines.next().context("een lege tabel")?.split(',').skip(2).collect();
        ensure!(names.ends_with(&["HeadYaw", "HeadPitch", "HeadRoll"]), "een tabel zonder hoofd");
        let count = names.len() - 3;
        let rows = lines
            .map(|line| {
                let values: Vec<f32> = line.split(',').skip(2).map(str::parse).collect::<Result<_, _>>()?;
                ensure!(values.len() == names.len(), "een rij met een andere lengte");
                Ok((values[..count].into(), [values[count], values[count + 1], values[count + 2]]))
            })
            .collect::<Result<_>>()?;
        Ok(Self { names: names[..count].iter().map(|it| it.to_string()).collect(), rows, lost: Vec::new() })
    }
}

/// Where the body was in every picture that the browser looked at, from `zero` on.
pub fn write_pose(path: &Path, seen: &[Seen], zero: f64, seconds: f64) -> Result<u32> {
    let near = |at: f64| (-1.0..=seconds + 1.0).contains(&(at - zero));
    let rows: Vec<Value> = seen
        .iter()
        .filter(|it| near(it.at))
        .map(|it| json!({ "at": ((it.at - zero) * 1e4).round() / 1e4, "image": it.image, "world": it.world, "hands": it.hands, "wide": it.wide }))
        .collect();
    let about = "MediaPipe Pose and Hands. For each picture 33 points: image has x and y in shares of the picture from the top left and how visible it is, world has metres from the middle of the hips with y down and z away from the camera. hands has the left and the right one when they were found, each with 21 points: the wrist, and then four of each finger from the thumb on, from its root to its tip. Their world counts from the middle of the hand. wide is how wide the picture is against its height.";
    let mut out = BufWriter::new(fresh(path)?);
    serde_json::to_writer(&mut out, &json!({ "about": about, "frames": rows }))?;
    out.into_inner()?.sync_all()?;
    Ok(rows.len() as u32)
}

/// The settings that all tools for recordings share, such as the address of the phone.
fn settings(home: &Path) -> Value {
    fs::read(home.join("settings.json")).ok().and_then(|it| serde_json::from_slice(&it).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

pub fn phone(home: &Path) -> Option<String> {
    settings(home)["phone"].as_str().filter(|it| !it.is_empty()).map(str::to_owned)
}

/// Remembers another phone, and keeps a copy of the settings as they were today.
pub fn set_phone(home: &Path, address: &str) -> Result<()> {
    if phone(home).as_deref() == Some(address) {
        return Ok(());
    }
    private(home)?;
    let path = home.join("settings.json");
    let backup = home.join(format!("settings.{}.json", jiff::ZonedDateTime::now().strftime("%Y%m%d")));
    if path.exists() && !backup.exists() {
        fs::copy(&path, &backup)?;
    }
    let mut all = settings(home);
    all["phone"] = address.into();
    put(&path, &pretty(&all)?)
}

/// The part of the address of the camera page that only its owner knows. It stays the same, so that a bookmark works.
pub fn secret(home: &Path) -> Result<String> {
    private(home)?;
    let path = home.join("address.txt");
    if let Ok(known) = fs::read_to_string(&path) {
        let known = known.trim();
        if known.len() >= 12 && known.chars().all(|it| it.is_ascii_alphanumeric() || matches!(it, '-' | '_')) {
            return Ok(known.into());
        }
    }
    let made = chance()?;
    put(&path, made.as_bytes())?;
    Ok(made)
}

/// A name that nobody can guess.
pub fn chance() -> Result<String> {
    let mut made = [0; 16];
    getrandom::fill(&mut made).map_err(|why| anyhow::anyhow!("geen toeval: {why}"))?;
    Ok(made.iter().map(|it| format!("{it:02x}")).collect())
}
