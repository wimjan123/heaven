//! The games that somebody keeps. Each is one file with everything the world remembers, and beside it a picture of the moment.
//! A new file is written next to the old one and then takes its place, so a crash halfway leaves the old game whole.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use heaven_asset::Photo;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{settings, story::Story, traces::World};

/// How a game is written down now. Raise it when an older one has to be read in another way, and do that in [`read`].
pub const VERSION: u64 = 1;
/// So many games he can keep himself.
pub const SLOTS: usize = 6;
/// So many games the game keeps by itself, so that one broken file costs nobody more than what he did since the one before.
pub const AUTOS: usize = 3;
/// A picture is at most this wide, in pixels.
const WIDE: u32 = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The game keeps these by itself, each time over the oldest one. From 1.
    Auto(usize),
    /// From 1.
    Own(usize),
}

impl Slot {
    pub fn name(self) -> String {
        match self {
            Self::Auto(1) => "auto".into(),
            Self::Auto(number) => format!("auto{number}"),
            Self::Own(number) => number.to_string(),
        }
    }

    pub fn autos() -> impl Iterator<Item = Self> {
        (1..=AUTOS).map(Self::Auto)
    }
}

/// Where a player stood.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub place: String,
    pub at: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// What there is to know about a game that somebody wants to go on with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub story: Story,
    /// None while he does not walk himself.
    pub mark: Option<Mark>,
    /// What [`crate::Ride::save`] gave. Nothing in a scene without a vehicle, and in a game that was kept before this was.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub ride: Value,
    /// What [`crate::Handles::save`] gave: what is in his pockets, and what he already did.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub hands: Value,
    /// He was where the cue that is on waits for him. Whoever drives is past that spot long before the cue is over.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub came: bool,
    /// What he left in every place: tracks, open doors and things that he moved. A game from before this was kept has none of it, and one in which
    /// it is damaged is played without.
    #[serde(skip_serializing_if = "World::is_empty", deserialize_with = "or_none")]
    pub world: World,
}

fn or_none<'a, D: serde::Deserializer<'a>>(from: D) -> Result<World, D::Error> {
    let world = serde_json::from_value(Value::deserialize(from)?);
    Ok(world.unwrap_or_else(|why| {
        eprintln!("a kept game without what he left in its places: {why}");
        World::default()
    }))
}

/// A game as it is written down.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub version: u64,
    /// Where he was, as he reads it.
    pub place: String,
    /// Seconds that he played, and the second since 1970 at which he kept it.
    pub played: f64,
    pub at: u64,
    /// The name of the picture beside it.
    pub picture: String,
    /// The scene that was on with a strip of its own. Empty while he walked.
    pub scene: String,
    pub saved: Saved,
}

/// Why a file is no game that can be played. In plain words, because he reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    Newer,
    Broken,
    /// It is there, and the computer does not let the game read it.
    Denied,
}

impl Wrong {
    pub fn says(self) -> &'static str {
        match self {
            Self::Newer => "Saved by a newer version of the game. Update the game to load it.",
            Self::Broken => "This file is damaged and cannot be loaded.",
            Self::Denied => "The game has no permission to read this save. Check the rights of its folder.",
        }
    }
}

/// What lies in a slot.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Lies {
    Nothing,
    Game(Kept),
    Wrong(Wrong),
}

/// Reads a game of this version or of an older one.
pub fn read(bytes: &[u8]) -> Result<Kept, Wrong> {
    let from: Value = serde_json::from_slice(bytes).map_err(|_| Wrong::Broken)?;
    match from.get("version").map(|it| it.as_u64().unwrap_or(0)) {
        Some(version) if version > VERSION => Err(Wrong::Newer),
        Some(_) if from.get("saved").is_some() => Kept::deserialize(&from).map_err(|_| Wrong::Broken),
        _ => Err(Wrong::Broken),
    }
}

fn file(folder: &Path, slot: Slot) -> PathBuf {
    folder.join(format!("{}.json", slot.name()))
}

fn look(folder: &Path, slot: Slot) -> Lies {
    let path = file(folder, slot);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(why) if why.kind() == ErrorKind::NotFound => return Lies::Nothing,
        // Something that is there and cannot be read is neither nothing nor damaged.
        Err(_) => return Lies::Wrong(Wrong::Denied),
    };
    match read(&bytes) {
        Ok(mut kept) => {
            if kept.at == 0 {
                let written = path.metadata().and_then(|it| it.modified()).ok();
                kept.at = written.and_then(|it| it.duration_since(UNIX_EPOCH).ok()).map_or(0, |it| it.as_secs());
            }
            Lies::Game(kept)
        }
        Err(wrong) => Lies::Wrong(wrong),
    }
}

/// Where the game keeps itself now: where nothing is, then over what is damaged, and otherwise over its oldest one. What a newer version
/// of the game wrote goes last.
fn turn(folder: &Path) -> Slot {
    let old = |slot: &Slot| match look(folder, *slot) {
        Lies::Nothing => (0, 0),
        Lies::Wrong(Wrong::Broken) => (1, 0),
        Lies::Game(kept) => (2, kept.at),
        Lies::Wrong(Wrong::Newer) => (3, 0),
        Lies::Wrong(Wrong::Denied) => (4, 0),
    };
    Slot::autos().min_by_key(old).unwrap_or(Slot::Auto(1))
}

/// Everything that is kept on this computer.
pub struct Shelf {
    folder: PathBuf,
    /// Writes a game beside the one that is played.
    work: Option<JoinHandle<Result<()>>>,
    /// How that went, until somebody hears it.
    went: Option<Result<()>>,
    /// The picture that was asked for last.
    photo: Option<(PathBuf, Option<Arc<Photo>>)>,
}

impl Shelf {
    /// `home` is the folder of the player.
    pub fn new(home: &Path) -> Self {
        Self { folder: settings::games(home), work: None, went: None, photo: None }
    }

    fn file(&self, slot: Slot) -> PathBuf {
        file(&self.folder, slot)
    }

    pub fn look(&self, slot: Slot) -> Lies {
        look(&self.folder, slot)
    }

    /// The game that somebody played last, when it can be opened. The one that kept itself counts first when two are as old.
    pub fn newest(&self) -> Option<Kept> {
        let own = (1..=SLOTS).rev().map(Slot::Own);
        let games = own.chain(Slot::autos()).filter_map(|it| if let Lies::Game(kept) = self.look(it) { Some(kept) } else { None });
        games.max_by(|a, b| a.at.cmp(&b.at).then(a.played.total_cmp(&b.played)))
    }

    /// The picture of a game, or none when it is gone or damaged.
    pub fn photo(&mut self, kept: &Kept) -> Option<Arc<Photo>> {
        // A name and never a way to somewhere else, whatever somebody wrote in the file.
        let name = Path::new(&kept.picture).file_name().filter(|it| *it == kept.picture.as_str())?;
        let path = self.folder.join(name);
        if self.photo.as_ref().is_none_or(|it| it.0 != path) {
            self.photo = Some((path.clone(), open(&path).ok().map(Arc::new)));
        }
        self.photo.as_ref()?.1.clone()
    }

    /// Writes a game down. The picture goes first under a name of its own, and only then the file that names it. So at every
    /// moment there is a whole game with its own picture.
    /// Without a slot it is one of those that the game keeps by itself.
    fn write(folder: &Path, slot: Option<Slot>, mut kept: Kept, picture: Option<Photo>) -> Result<()> {
        fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
        let _alone = alone(folder);
        let name = slot.unwrap_or_else(|| turn(folder)).name();
        kept.version = VERSION;
        kept.picture.clear();
        if let Some(photo) = picture {
            let file = format!("{name}-{}.png", stamp());
            // A game without a picture is better than none.
            match pack(&small(photo)).and_then(|bytes| settings::write(&folder.join(&file), &bytes)) {
                Ok(()) => kept.picture = file,
                Err(why) => eprintln!("a game without its picture: {why:#}"),
            }
        }
        settings::save(&folder.join(format!("{name}.json")), &kept)?;
        sweep(folder, &name, &kept.picture);
        Ok(())
    }

    /// Keeps a game now.
    pub fn keep(&mut self, slot: Slot, kept: Kept, picture: Option<Photo>) -> Result<()> {
        self.wait();
        self.photo = None;
        Self::write(&self.folder, Some(slot), kept, picture)
    }

    /// The game keeps itself while it goes on. [`Self::hears`] says how it went.
    pub fn keeps_itself(&mut self, kept: Kept, picture: Option<Photo>) {
        self.wait();
        self.photo = None;
        let folder = self.folder.clone();
        self.work = Some(std::thread::spawn(move || Self::write(&folder, None, kept, picture)));
    }

    /// Until nothing is on its way to the disk any more. Call it before the game ends.
    pub fn wait(&mut self) {
        let Some(work) = self.work.take() else { return };
        let went = work.join().unwrap_or_else(|_| Err(anyhow::anyhow!("The part of the game that writes it broke.")));
        if let Err(why) = &went {
            eprintln!("the game could not keep itself: {why:#}");
        }
        self.went = Some(went);
    }

    /// How the game kept itself, once when that is known. It never waits.
    pub fn hears(&mut self) -> Option<Result<()>> {
        if self.work.as_ref().is_some_and(JoinHandle::is_finished) {
            self.wait();
        }
        self.went.take()
    }

    /// Whether a game is still on its way to the disk.
    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    /// Throws a game away.
    pub fn drop(&mut self, slot: Slot) -> Result<()> {
        self.wait();
        self.photo = None;
        {
            let _alone = alone(&self.folder);
            // First the game and then its picture, for the same reason as above.
            fs::remove_file(self.file(slot)).with_context(|| self.file(slot).display().to_string())?;
            sweep(&self.folder, &slot.name(), "");
        }
        Ok(())
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.wait();
    }
}

/// Another copy of the game waits until this is let go, so that neither throws away what the other one just wrote. A disk that knows
/// no locks goes without.
fn alone(folder: &Path) -> Option<fs::File> {
    let file = fs::OpenOptions::new().create(true).write(true).truncate(false).open(folder.join("lock")).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Pictures of a slot that its game does not name any more, and everything that a crash left. Only for whoever is [`alone`].
fn sweep(folder: &Path, slot: &str, keeps: &str) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let own = name.strip_prefix(slot).is_some_and(|it| it.starts_with('-') && it.ends_with(".png") || it.starts_with(['-', '.']) && it.ends_with(".new"));
        if own && name != keeps {
            fs::remove_file(file.path()).ok();
        }
    }
}

fn open(path: &Path) -> Result<Photo> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(fs::read(path)?)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().context("a picture without a size")?];
    let about = reader.next_frame(&mut pixels)?;
    anyhow::ensure!(
        about.color_type == png::ColorType::Rgba && about.bit_depth == png::BitDepth::Eight && about.width.max(about.height) <= 4096,
        "no picture of ours"
    );
    pixels.truncate(about.buffer_size());
    Ok(Photo { size: [about.width, about.height], pixels })
}

fn pack(photo: &Photo) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, photo.size[0], photo.size[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(&photo.pixels)?;
    Ok(out)
}

/// The same picture and never wider than a page shows it. Every new pixel is the middle of the ones it stands for.
fn small(from: Photo) -> Photo {
    let [wide, high] = from.size;
    if wide <= WIDE {
        return from;
    }
    let size = [WIDE, (high * WIDE / wide).max(1)];
    let mut pixels = Vec::with_capacity((size[0] * size[1] * 4) as usize);
    let part = |at: u32, of: u32, whole: u32| at * whole / of..((at + 1) * whole / of).max(at * whole / of + 1);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (mut sum, mut count) = ([0u32; 3], 0);
            for row in part(y, size[1], high) {
                for column in part(x, size[0], wide) {
                    let at = ((row * wide + column) * 4) as usize;
                    (0..3).for_each(|it| sum[it] += u32::from(from.pixels[at + it]));
                    count += 1;
                }
            }
            pixels.extend(sum.map(|it| (it / count) as u8).into_iter().chain([255]));
        }
    }
    Photo { size, pixels }
}

/// Seconds of play as he reads them.
pub fn lasted(seconds: f64) -> String {
    let minutes = (seconds / 60.0) as u64;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "less than a minute".into(),
        (0, 1) => "1 minute".into(),
        (0, minutes) => format!("{minutes} minutes"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// A second since 1970 as he reads it, on the clock of this computer. `now` is such a second as well.
pub fn date(at: u64, now: u64) -> String {
    let zoned = |second: u64| Some(jiff::Timestamp::from_second(second.try_into().ok()?).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system()));
    let Some((then, today)) = zoned(at).zip(zoned(now)).filter(|_| at > 0) else { return String::new() };
    let time = then.strftime("%H:%M");
    if then.date() == today.date() {
        format!("Today, {time}")
    } else if today.date().yesterday().is_ok_and(|it| it == then.date()) {
        format!("Yesterday, {time}")
    } else {
        then.strftime("%-d %B %Y, %H:%M").to_string()
    }
}

/// The second since 1970 that it is now.
pub fn now() -> u64 {
    stamp() / 1000
}

/// The same in thousandths of a second.
fn stamp() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_millis() as u64
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("heaven-saves-{}-{name}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        home
    }

    fn game(place: &str) -> Kept {
        Kept { place: place.into(), played: 4000.0, at: 1_798_000_000, ..Kept::default() }
    }

    fn photo(red: u8, size: [u32; 2]) -> Photo {
        Photo { size, pixels: [red, 0, 0, 255].repeat((size[0] * size[1]) as usize) }
    }

    /// Everything in the folder, without the file that copies of the game wait for.
    fn left(home: &Path) -> Vec<String> {
        let mut all: Vec<_> =
            fs::read_dir(settings::games(home)).unwrap().map(|it| it.unwrap().file_name().into_string().unwrap()).filter(|it| it != "lock").collect();
        all.sort();
        all
    }

    fn place(shelf: &Shelf, slot: Slot) -> String {
        match shelf.look(slot) {
            Lies::Game(kept) => kept.place,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_game_comes_back_as_it_was_with_its_picture() {
        let home = home("back");
        let mut shelf = Shelf::new(&home);
        assert_eq!(shelf.look(Slot::Own(1)), Lies::Nothing);
        shelf.keep(Slot::Own(1), game("Harbour"), Some(photo(200, [1920, 1080]))).unwrap();
        let Lies::Game(kept) = shelf.look(Slot::Own(1)) else { panic!("nothing there") };
        assert_eq!(Kept { picture: String::new(), version: 0, ..kept.clone() }, game("Harbour"));
        let there = shelf.photo(&kept).unwrap();
        assert!(there.size == [800, 450] && there.pixels[..4] == [200, 0, 0, 255]);
        // The next one in the same slot leaves nothing of it behind.
        shelf.keep(Slot::Own(1), game("Market"), Some(photo(90, [640, 360]))).unwrap();
        assert_eq!(place(&shelf, Slot::Own(1)), "Market");
        assert_eq!(left(&home).len(), 2);
        shelf.drop(Slot::Own(1)).unwrap();
        assert_eq!((shelf.look(Slot::Own(1)), left(&home)), (Lies::Nothing, vec![]));
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn the_game_keeps_its_last_three_and_never_the_last_one_over_a_good_one() {
        let home = home("three");
        let mut shelf = Shelf::new(&home);
        let mut keeps = |name: &str, at: u64| {
            shelf.keeps_itself(Kept { at, ..game(name) }, Some(photo(9, [32, 18])));
            shelf.wait();
            let mut there: Vec<_> = Slot::autos().map(|it| place(&shelf, it)).filter(|it| it != "Nothing").collect();
            there.sort();
            (there.join(" "), shelf.newest().unwrap().place, left(&home).len())
        };
        assert_eq!(keeps("A", 10), ("A".into(), "A".into(), 2));
        keeps("B", 20);
        assert_eq!(keeps("C", 30), ("A B C".into(), "C".into(), 6));
        assert_eq!(keeps("D", 40), ("B C D".into(), "D".into(), 6), "the oldest one goes, with its picture");
        // The newest one breaks. The one before it is there, and the next one takes the place of what is broken.
        fs::write(settings::games(&home).join("auto.json"), "half").unwrap();
        assert_eq!(Shelf::new(&home).newest().unwrap().place, "C");
        assert_eq!(keeps("E", 50), ("B C E".into(), "E".into(), 6));
        fs::remove_dir_all(home).ok();
    }

    /// The power goes at any byte of the new file, or between the picture and the game.
    #[test]
    fn a_save_that_is_cut_off_leaves_the_old_game_whole() {
        let home = home("cut");
        let mut shelf = Shelf::new(&home);
        shelf.keep(Slot::Auto(1), game("Harbour"), Some(photo(200, [320, 180]))).unwrap();
        let folder = settings::games(&home);
        let whole = serde_json::to_vec_pretty(&game("Market")).unwrap();
        for cut in [0, 1, whole.len() / 2, whole.len() - 1] {
            fs::write(folder.join("auto-99.png"), &whole[..cut]).unwrap();
            for rest in ["auto.new", "auto.json.7-0.new", "auto-99.png.7-1.new"] {
                fs::write(folder.join(rest), &whole[..cut]).unwrap();
            }
            let mut again = Shelf::new(&home);
            let Lies::Game(kept) = again.look(Slot::Auto(1)) else { panic!("{cut} bytes broke it") };
            assert!(kept.place == "Harbour" && again.photo(&kept).is_some());
        }
        // And the next one that works sweeps up what was left.
        shelf.keep(Slot::Auto(1), game("Market"), None).unwrap();
        assert_eq!((place(&shelf, Slot::Auto(1)).as_str(), left(&home)), ("Market", vec!["auto.json".to_owned()]));
        // So does throwing it away, also when it was the last thing that happened.
        fs::write(folder.join("auto.new"), "half").unwrap();
        fs::write(folder.join("auto.json.7-2.new"), "half").unwrap();
        shelf.drop(Slot::Auto(1)).unwrap();
        assert_eq!(left(&home), Vec::<String>::new());
        fs::remove_dir_all(home).ok();
    }

    /// Both keep the same slot. Whichever is last, its picture is there.
    #[test]
    fn two_copies_of_the_game_keep_a_whole_one() {
        let home = home("copies");
        std::thread::scope(|scope| {
            for (place, red) in [("Harbour", 200), ("Market", 90)] {
                let home = &home;
                scope.spawn(move || (0..25).for_each(|_| Shelf::new(home).keep(Slot::Auto(1), game(place), Some(photo(red, [64, 36]))).unwrap()));
            }
        });
        let mut shelf = Shelf::new(&home);
        let Lies::Game(kept) = shelf.look(Slot::Auto(1)) else { panic!("broken") };
        let red = shelf.photo(&kept).expect("its own picture").pixels[0];
        assert_eq!((red == 200, red == 90), (kept.place == "Harbour", kept.place == "Market"));
        // A dash comes before a dot.
        assert_eq!(left(&home), [kept.picture, "auto.json".to_owned()]);
        fs::remove_dir_all(home).ok();
    }

    #[test]
    #[cfg(unix)]
    fn a_save_that_the_game_may_not_read_is_neither_empty_nor_damaged() {
        use std::os::unix::fs::PermissionsExt;
        let home = home("denied");
        let mut shelf = Shelf::new(&home);
        shelf.keep(Slot::Own(1), game("Harbour"), None).unwrap();
        let folder = settings::games(&home);
        for path in [folder.clone(), folder.join("1.json")] {
            let was = fs::metadata(&path).unwrap().permissions();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o0)).unwrap();
            // Whoever is allowed everything, as on Colab, cannot try this.
            let denied = fs::read(folder.join("1.json")).is_err();
            let seen = shelf.look(Slot::Own(1));
            fs::set_permissions(&path, was).unwrap();
            assert!(!denied || seen == Lies::Wrong(Wrong::Denied), "{path:?}: {seen:?}");
        }
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_game_without_its_picture_is_still_a_game() {
        let home = home("picture");
        let mut shelf = Shelf::new(&home);
        shelf.keep(Slot::Own(2), game("Harbour"), Some(photo(1, [64, 36]))).unwrap();
        let Lies::Game(mut kept) = shelf.look(Slot::Own(2)) else { panic!() };
        fs::write(settings::games(&home).join(&kept.picture), "no picture").unwrap();
        assert!(shelf.photo(&kept).is_none());
        fs::remove_file(settings::games(&home).join(&kept.picture)).unwrap();
        assert!(Shelf::new(&home).photo(&kept).is_none() && place(&shelf, Slot::Own(2)) == "Harbour");
        // A file that names something outside of its folder gets nothing.
        for name in ["../../settings.json", "/etc/passwd", "", ".."] {
            kept.picture = name.into();
            assert!(shelf.photo(&kept).is_none(), "{name}");
        }
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_game_of_another_version_is_played_or_says_why_not() {
        // One of ours in which something is missing that this version knows.
        assert_eq!(read(json!({ "version": 1, "place": "Harbour", "saved": {} }).to_string().as_bytes()).unwrap().place, "Harbour");
        assert_eq!(read(json!({ "version": VERSION + 1, "saved": { "shape": "of the future" } }).to_string().as_bytes()), Err(Wrong::Newer));
        for broken in ["", "{", "[]", "null", "{\"version\": 1}", "{\"version\": \"x\"}", "{\"version\": 1, \"saved\": 3}"] {
            assert_eq!(read(broken.as_bytes()), Err(Wrong::Broken), "{broken}");
        }
    }

    #[test]
    fn a_world_is_kept_and_an_old_or_damaged_one_costs_nobody_his_game() {
        let old = json!({ "version": 1, "place": "Harbour", "saved": { "story": { "finished": ["First"] }, "mark": { "place": "Box", "at": [1, 2, 0] } } });
        let saved = read(old.to_string().as_bytes()).unwrap().saved;
        assert!(saved.world.is_empty() && saved.mark.is_some());
        assert!(!serde_json::to_string(&saved).unwrap().contains("world"), "a game in which nothing is other says nothing about it");
        let place = json!({ "visit": 3, "marks": "0 1 100 200 0 1571 0 0 500 0 0", "moved": [{ "name": "Crate", "from": [0, 0, 0], "to": [1, 0, 0, 0, 1, 0, 0, 0, 1, 4, 0, 0] }] });
        let mut new = old.clone();
        new["saved"]["world"] = json!({ "sky": { "fresh": 0.02 }, "places": { "Hill": place }, "of a later version": 1 });
        let kept = read(new.to_string().as_bytes()).unwrap();
        let world = &kept.saved.world;
        assert_eq!((world.sky.fresh, world.places["Hill"].marks.len(), world.places["Hill"].moved[0].place().translation.x), (0.02, 1, 4.0));
        assert_eq!(read(&serde_json::to_vec_pretty(&kept).unwrap()).unwrap(), kept);
        for broken in [json!(3), json!({ "places": [] }), json!({ "places": { "Hill": { "marks": 7 } } }), json!(null)] {
            new["saved"]["world"] = broken;
            let kept = read(new.to_string().as_bytes()).unwrap();
            assert!(kept.saved.world.is_empty() && kept.saved.story.finished.contains("First"));
        }
    }

    #[test]
    fn he_reads_how_long_and_when() {
        assert_eq!([5.0, 61.0, 1500.0, 8040.0].map(lasted), ["less than a minute", "1 minute", "25 minutes", "2 h 14 min"]);
        let now = 1_798_200_000;
        assert!(date(now, now).starts_with("Today, ") && date(now - 86_400, now).starts_with("Yesterday, "));
        assert!(date(now - 40 * 86_400, now).contains(" 2026, "), "{}", date(now - 40 * 86_400, now));
        assert_eq!(date(0, now), "");
    }
}
