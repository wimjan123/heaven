//! What the player chose for himself, on this computer.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result};
use glam::{Vec2, vec2};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::keys::Keys;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Captions {
    Off,
    Small,
    #[default]
    Normal,
    Large,
}

impl Captions {
    /// The height of a line as a share of the height of the picture.
    pub fn line(self) -> f32 {
        match self {
            Self::Small => 0.034,
            Self::Off | Self::Normal => 0.045,
            Self::Large => 0.058,
        }
    }
}

/// How much work the card does for a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Picture {
    Low,
    #[default]
    Normal,
    High,
}

/// Who takes the noise out of a picture and makes it as large as the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Smooth {
    /// The network of NVIDIA, on a card that has it.
    #[default]
    Best,
    /// The way of the game itself, which every card can do.
    Own,
}

/// Everything about the picture that has to be tried before it is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looks {
    pub picture: Picture,
    pub smooth: Smooth,
    /// Over the whole screen, without a border.
    pub full: bool,
    /// How large the window is, in pixels.
    pub window: [u32; 2],
    /// How large the picture is on a whole screen, as a percentage of its width.
    pub inside: u32,
    /// Every picture waits until the screen is ready for it.
    pub steady: bool,
}

impl Default for Looks {
    fn default() -> Self {
        Self { picture: Picture::default(), smooth: Smooth::default(), full: false, window: [1920, 1080], inside: 100, steady: true }
    }
}

/// Smaller than this nobody can read a caption.
pub const LEAST: [u32; 2] = [640, 360];

impl Looks {
    /// How large the window can be on a screen of this size. One that was chosen for a larger screen gets smaller and keeps its shape.
    pub fn window_on(&self, screen: [u32; 2]) -> [u32; 2] {
        // Nobody knows how large the screen is, so nothing beyond the largest that people have.
        let screen = if screen.contains(&0) { [3840, 2160] } else { screen };
        let share = (0..2).map(|it| f64::from(screen[it]) / f64::from(self.window[it].max(1))).fold(1.0, f64::min);
        if share >= 1.0 { self.window } else { [0, 1].map(|it| ((f64::from(self.window[it]) * share) as u32 / 2 * 2).max(LEAST[it].min(screen[it]))) }
    }

    /// The size of the picture in a window or on a screen of this size.
    pub fn inside(&self, of: [u32; 2]) -> [u32; 2] {
        // An even number, because the picture is worked out at half its size as well.
        let share = |of: u32, least: u32| (of * self.inside.clamp(25, 100) / 100 / 2 * 2).max(least.min(of));
        if self.full && self.inside < 100 { [share(of[0], LEAST[0]), share(of[1], LEAST[1])] } else { of }
    }
}

/// Steps of loudness from 0 to 10, for everything and for each kind of sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub whole: u8,
    pub voices: u8,
    pub music: u8,
    pub effects: u8,
}

/// The highest step of anything with steps.
pub const STEPS: u8 = 10;

impl Default for Levels {
    fn default() -> Self {
        Self { whole: STEPS, voices: STEPS, music: STEPS, effects: STEPS }
    }
}

/// How fast something turns his view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Turns {
    /// From 0 to 10. 5 is as it was made.
    pub speed: u8,
    /// Up looks down.
    pub over: bool,
}

impl Default for Turns {
    fn default() -> Self {
        Self { speed: STEPS / 2, over: false }
    }
}

impl Turns {
    /// How much faster than the standard. Two steps are twice as fast.
    pub fn factor(self) -> f32 {
        ((f32::from(self.speed) - f32::from(STEPS / 2)) / 2.0).exp2()
    }

    /// A movement to the right and up as he wants it.
    pub fn turn(self, by: Vec2) -> Vec2 {
        by * self.factor() * vec2(1.0, if self.over { -1.0 } else { 1.0 })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Settings {
    pub captions: Captions,
    /// He finds his way alone: no thoughts that tell him where to go, and no glances there.
    pub alone: bool,
    #[serde(flatten)]
    pub looks: Looks,
    pub sound: Levels,
    pub mouse: Turns,
    pub stick: Turns,
    pub keys: Keys,
}

/// What the player chose, beside his other things.
const CHOSEN: &str = "settings.json";

impl Settings {
    /// What he chose before. Whatever another version of the game wrote and nobody understands here is as standard, and the rest stays.
    pub fn open(home: &Path) -> Self {
        load::<Value>(&home.join(CHOSEN)).map_or_else(Self::default, |it| Self::read(&it))
    }

    fn read(from: &Value) -> Self {
        fn part<T: DeserializeOwned>(from: &Value, name: &str, otherwise: T) -> T {
            from.get(name).and_then(|it| T::deserialize(it).ok()).unwrap_or(otherwise)
        }
        // Each number by itself, so that a wrong one takes none of the others along.
        fn step(from: &Value, name: &str, otherwise: u8) -> u8 {
            from.get(name).and_then(Value::as_f64).map_or(otherwise, |it| it.clamp(0.0, f64::from(STEPS)) as u8)
        }
        let none = Value::Null;
        let (looks, levels) = (Looks::default(), Levels::default());
        let (sound, turns) = (from.get("sound").unwrap_or(&none), |name: &str| {
            let (from, usual) = (from.get(name).unwrap_or(&Value::Null), Turns::default());
            Turns { speed: step(from, "speed", usual.speed), over: part(from, "over", usual.over) }
        });
        let window: [u32; 2] = part(from, "window", looks.window);
        Self {
            captions: part(from, "captions", Captions::default()),
            alone: part(from, "alone", false),
            looks: Looks {
                picture: part(from, "picture", looks.picture),
                smooth: part(from, "smooth", looks.smooth),
                full: part(from, "full", looks.full),
                window: if (0..2).all(|it| (LEAST[it]..=16384).contains(&window[it])) { window } else { looks.window },
                inside: from.get("inside").and_then(Value::as_f64).map_or(looks.inside, |it| it.clamp(25.0, 100.0) as u32),
                steady: part(from, "steady", looks.steady),
            },
            sound: Levels {
                whole: step(sound, "whole", levels.whole),
                voices: step(sound, "voices", levels.voices),
                music: step(sound, "music", levels.music),
                effects: step(sound, "effects", levels.effects),
            },
            mouse: turns("mouse"),
            stick: turns("stick"),
            keys: from.get("keys").map(Keys::read).unwrap_or_default(),
        }
    }

    pub fn keep(&self, home: &Path) -> Result<()> {
        save(&home.join(CHOSEN), self)
    }
}

/// Where the game keeps what belongs to the player.
pub fn home() -> PathBuf {
    // A path that is not whole does not count, as the rules for XDG say.
    let of = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|it| it.is_absolute());
    let data = if cfg!(windows) { of("APPDATA") } else { of("XDG_DATA_HOME").or_else(|| Some(of("HOME")?.join(".local/share"))) };
    data.unwrap_or_default().join(&heaven_asset::app().id)
}

/// Where the saved games are. On Linux they go with everything else of the player, in the folder for data of XDG. Windows has a
/// folder for saved games, which a player and his backup know.
pub fn games(home: &Path) -> PathBuf {
    #[cfg(windows)]
    if home == self::home() {
        if let Some(folder) = known() {
            return folder.join(&heaven_asset::app().name);
        }
    }
    home.join("games")
}

/// Saved Games of whoever is signed in, wherever he moved it.
#[cfg(windows)]
fn known() -> Option<PathBuf> {
    use std::{
        ffi::{OsString, c_void},
        os::windows::ffi::OsStringExt,
        ptr::null_mut,
    };
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(which: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(memory: *mut c_void);
    }
    const SAVED_GAMES: Guid = Guid(0x4C5C_32FF, 0xBB9D, 0x43B0, [0xB5, 0xB4, 0x2D, 0x72, 0xE5, 0x4E, 0xAA, 0xA4]);
    let mut raw: *mut u16 = null_mut();
    // SAFETY: Windows fills `raw` with a text that ends in a zero, or leaves it null. It is given back below in both cases.
    unsafe {
        let found = SHGetKnownFolderPath(&SAVED_GAMES, 0, null_mut(), &mut raw) == 0 && !raw.is_null();
        let path = found.then(|| {
            let long = (0..).take_while(|it| *raw.add(*it) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, long)))
        });
        CoTaskMemFree(raw.cast());
        path
    }
}

/// Reads something back. None when it was never kept or cannot be read any more.
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).inspect_err(|why| eprintln!("{} cannot be read: {why}", path.display())).ok()
}

pub fn save<T: Serialize>(path: &Path, what: &T) -> Result<()> {
    write(path, &serde_json::to_vec_pretty(what)?)
}

/// Writes it beside the old one first, so that a crash never leaves half of it. Two copies of the game can do that at once: each has
/// a file of its own, and the last one that is whole counts.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let folder = path.parent().context("a folder")?;
    let name = path.file_name().context("a name")?.to_string_lossy();
    std::fs::create_dir_all(folder)?;
    let beside = folder.join(format!("{name}.{}-{}.new", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let written = (|| {
        let mut file = std::fs::File::create(&beside)?;
        file.write_all(bytes)?;
        // Before the name changes, or a computer that loses its power keeps the new name of an empty file.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&beside, path)
    })();
    if written.is_err() {
        std::fs::remove_file(&beside).ok();
    }
    written.with_context(|| format!("writing {}", path.display()))?;
    // The new name is only safe once the folder is on the disk as well.
    #[cfg(unix)]
    std::fs::File::open(folder).and_then(|it| it.sync_all()).ok();
    rests(folder, &name);
    Ok(())
}

/// What a crash left of this file. A young one belongs to another copy of the game that writes it now.
fn rests(folder: &Path, name: &str) {
    const OLD: Duration = Duration::from_secs(60);
    let first = Path::new(name).with_extension("new");
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let own = file.file_name().to_string_lossy().strip_prefix(name).is_some_and(|it| it.starts_with('.') && it.ends_with(".new"))
            || file.file_name() == *first.as_os_str();
        let old = file.metadata().and_then(|it| it.modified()).is_ok_and(|it| it.elapsed().is_ok_and(|it| it > OLD));
        if own && old {
            std::fs::remove_file(file.path()).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn settings_of_another_version_stay_as_far_as_they_mean_something() {
        // As the game wrote them before there was more to choose.
        let old = Settings::read(&json!({ "captions": "Large", "picture": "High" }));
        assert_eq!(old, Settings { captions: Captions::Large, looks: Looks { picture: Picture::High, ..Looks::default() }, ..Settings::default() });
        // And as a later one may write them, or somebody by hand.
        let odd = Settings::read(&json!({
            "captions": "Huge", "picture": "Low", "window": [0, 9], "inside": 900, "more": 1,
            "sound": { "whole": 300, "music": 3, "voices": -1, "effects": "loud" }, "mouse": { "speed": 77, "over": true }, "stick": { "speed": 2, "over": 5 },
            "keys": { "own": { "Fly": "KeyX", "Use": "Space", "Menu": "F10", "Jump": "Digit1", "Run": 7 }, "prints": { "KeyW": "z", "KeyA": "long", "Oops": "?" } },
        }));
        assert_eq!((odd.captions, odd.looks), (Captions::Normal, Looks { picture: Picture::Low, ..Looks::default() }));
        assert_eq!(odd.sound, Levels { whole: 10, music: 3, voices: 0, effects: 10 });
        assert_eq!((odd.mouse, odd.stick), (Turns { speed: STEPS, over: true }, Turns { speed: 2, over: false }));
        // The one good key stays beside one of the future, and keys that the game needs itself are never taken.
        let mut keys = Keys::default();
        keys.set(crate::keys::Does::Use, "Space").unwrap();
        keys.learn("KeyW", "z");
        assert_eq!(odd.keys, keys);
        // What it writes itself comes back as it was.
        let mut own = Settings { mouse: Turns { speed: 2, over: true }, ..old };
        own.keys.set(crate::keys::Does::Use, "Space").unwrap();
        assert_eq!(Settings::read(&serde_json::to_value(&own).unwrap()), own);
    }

    #[test]
    fn the_standard_turns_as_it_always_did() {
        assert_eq!(Turns::default().turn(vec2(3.0, -2.0)), vec2(3.0, -2.0));
        assert_eq!(Turns { speed: 7, over: true }.turn(vec2(1.0, 1.0)), vec2(2.0, -2.0));
    }

    #[test]
    fn a_picture_on_a_whole_screen_keeps_its_shape() {
        let looks = |full, inside| Looks { full, inside, ..Looks::default() };
        assert_eq!(looks(true, 100).inside([3440, 1440]), [3440, 1440]);
        assert_eq!(looks(true, 50).inside([3440, 1440]), [1720, 720]);
        assert_eq!(looks(false, 50).inside([1280, 720]), [1280, 720]);
        assert_eq!(looks(true, 25).inside([1280, 720]), LEAST);
    }

    #[test]
    fn a_window_for_a_larger_screen_gets_smaller() {
        let looks = |window| Looks { window, ..Looks::default() };
        assert_eq!(looks([3840, 2160]).window_on([1920, 1080]), [1920, 1080]);
        assert_eq!(looks([3440, 1440]).window_on([1920, 1200]), [1920, 802]);
        assert_eq!(looks([1280, 720]).window_on([1920, 1080]), [1280, 720]);
        assert_eq!(looks([16384, 16384]).window_on([0, 0]), [2160, 2160]);
        assert_eq!(looks([16384, 400]).window_on([800, 600]), [800, 360]);
    }

    /// Two copies of the game keep the same file again and again. At every moment it is a whole one of either.
    #[test]
    fn two_copies_at_once_never_break_a_file() {
        let folder = std::env::temp_dir().join(format!("heaven-copies-{}", std::process::id()));
        let path = folder.join("auto.json");
        let texts = ["a".repeat(9000), "b".repeat(20)];
        write(&path, texts[0].as_bytes()).unwrap();
        std::thread::scope(|scope| {
            for text in &texts {
                scope.spawn(|| (0..60).for_each(|_| write(&path, text.as_bytes()).unwrap()));
            }
            for _ in 0..200 {
                let now = std::fs::read_to_string(&path).unwrap();
                assert!(texts.contains(&now), "{} bytes", now.len());
            }
        });
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "nothing stays beside it");
        std::fs::remove_dir_all(folder).ok();
    }
}
