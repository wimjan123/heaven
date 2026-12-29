//! The program around a game: it opens the card and a window, plays scenes that somebody walks through, and makes pictures and films of
//! them. A game gives its folder, its fonts and its rules for materials in a [`Host`], and hands over what stands on the command line.

mod attempt;
mod batch;
mod film;
mod pack;
mod pads;
mod picture;
mod place;
mod regie;
mod rehearse;
mod session;
mod shot;
mod sync;
mod table;
mod tell;
mod times;
mod waits;
mod watched;
mod weather;
mod window;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use heaven_render::{Fonts, Quality, RenderConfig, Settle};

/// What a game needs of the layers below, to bring vehicles of its own.
pub use heaven_game as game;
pub use heaven_scene as scene;
pub use pack::{Packed, pack};
pub use session::{Open, Session};
pub use table::Table;
pub use weather::{Now, Weathers};

/// What a game brings along.
#[derive(Clone, Debug)]
pub struct Host {
    /// The checkout, with BuildData, Config and Saved in it.
    pub root: PathBuf,
    /// The folder with what was exported (`raw`) and what is made of it (`baked`).
    pub home: PathBuf,
    /// Tables for materials on top of those of the engine, the last one first in rank.
    pub rules: Vec<PathBuf>,
    /// Folders with looks of the game.
    pub shaders: Vec<PathBuf>,
    /// The folder with the fonts, the one to read and the one for names and titles.
    pub fonts: (PathBuf, String, String),
    /// The shaders and tables of the engine, when they lie elsewhere than in its checkout, as in a packed game.
    pub engine: Option<PathBuf>,
    /// Gives what the player drives in the scenes that have `vehicle` in a cue.
    pub rides: Option<Rides>,
    /// Gives what the player looks at and works with his own hands.
    pub handles: Option<fn(&std::path::Path) -> Result<Box<dyn heaven_game::Handles>>>,
    /// Gives what falls from the sky, for a game that has weather.
    pub weathers: Option<fn(&std::path::Path) -> Result<Box<dyn Weathers>>>,
}

/// Opens the vehicles of a game. It gets the checkout.
pub type Rides = fn(&std::path::Path) -> Result<Box<dyn heaven_game::Ride>>;

impl Host {
    pub(crate) fn fonts(&self) -> Result<Fonts> {
        Fonts::open_in(&self.fonts.0, &self.fonts.1, &self.fonts.2)
    }

    fn assets(&self) -> PathBuf {
        self.engine.as_ref().map_or_else(heaven_render::engine_assets_dir, |it| it.join("assets"))
    }

    pub(crate) fn rules(&self) -> Vec<PathBuf> {
        std::iter::once(self.assets().join("translate.json")).chain(self.rules.iter().cloned()).collect()
    }

    pub(crate) fn render(&self, size: [u32; 2], settle: Settle) -> Result<RenderConfig> {
        let mut made = RenderConfig::new(size, settle).with_fonts(self.fonts()?).with_assets(self.assets());
        if let Some(engine) = &self.engine {
            made = made.with_shaders(engine.join("shaders"));
        }
        Ok(self.shaders.iter().fold(made, |made, it| made.with_extra_shaders(it)))
    }
}

/// What stands behind a command: words, and options with their value.
pub struct Words {
    words: Vec<String>,
}

impl Words {
    fn flag(&mut self, name: &str) -> bool {
        let found = self.words.iter().position(|it| it == name);
        found.map(|at| self.words.remove(at)).is_some()
    }

    fn option(&mut self, name: &str) -> Option<String> {
        let at = self.words.iter().position(|it| it == name)?;
        self.words.remove(at);
        (at < self.words.len()).then(|| self.words.remove(at))
    }

    fn number(&mut self, name: &str) -> Result<Option<f64>> {
        self.option(name).map(|it| it.parse::<f64>().with_context(|| format!("{name} needs a number"))).transpose()
    }

    fn next(&mut self) -> Option<String> {
        (!self.words.is_empty()).then(|| self.words.remove(0))
    }

    /// Nothing may be left that nobody understood.
    fn done(&self) -> Result<()> {
        if self.words.is_empty() { Ok(()) } else { bail!("nobody knows what to do with {}", self.words.join(" ")) }
    }
}

/// Options that every picture has.
#[derive(Clone)]
pub struct Shot {
    pub size: [u32; 2],
    pub settle: Settle,
    /// Whether somebody said how, or else the choice of the player counts. The same for the size.
    pub asked: bool,
    pub sized: bool,
    pub times: bool,
    pub out: Option<PathBuf>,
}

impl Shot {
    fn read(words: &mut Words, film: bool) -> Result<Self> {
        Self::read_with(words, film, false)
    }

    pub(crate) fn read_film(words: &mut Words) -> Result<(Self, film::FilmOptions)> {
        let archival = words.flag("--final");
        let preset = if archival { film::FilmPreset::Final } else { film::FilmPreset::Fast };
        let shot = Self::read_with(words, true, archival)?;
        let sharpest = match words.option("--sharpest") {
            Some(text) => text.parse::<u32>().context("--sharpest needs a positive texture size")?,
            None => preset.sharpest(),
        };
        anyhow::ensure!(sharpest >= 64, "--sharpest must be at least 64");
        let warmup = match words.option("--warmup") {
            Some(text) => text.parse::<u32>().context("--warmup needs a frame count")?,
            None => preset.warmup(shot.settle),
        };
        let jobs = match words.option("--jobs") {
            Some(text) => text.parse::<usize>().context("--jobs needs a positive count")?,
            None => 1,
        };
        anyhow::ensure!(jobs >= 1, "--jobs must be at least 1");
        Ok((shot, film::FilmOptions { preset, sharpest, warmup, jobs }))
    }

    fn read_with(words: &mut Words, film: bool, archival: bool) -> Result<Self> {
        let size = words.option("--size");
        let sized = size.is_some();
        let size = match size {
            Some(text) => match text.split_once('x').map(|(w, h)| (w.parse(), h.parse())) {
                Some((Ok(w), Ok(h))) => [w, h],
                _ => bail!("--size looks like 1920x1080"),
            },
            None if film && !archival => [1280, 720],
            None => [1920, 1080],
        };
        let quality = words.option("--quality");
        let asked = quality.is_some() || film;
        let quality = match quality.as_deref() {
            None if film && archival => Quality::Whole,
            None if film => Quality::Balanced,
            None | Some("quality") => Quality::Quality,
            Some("whole") => Quality::Whole,
            Some("balanced") => Quality::Balanced,
            Some("performance") => Quality::Performance,
            Some(other) => bail!("{other} is not a quality: whole, quality, balanced or performance"),
        };
        let settle = match words.option("--clean") {
            Some(count) => Settle::Patience(count.parse()?),
            None if words.flag("--own") => Settle::Own(quality),
            None => Settle::Network(quality),
        };
        Ok(Self { size, settle, asked, sized, times: words.flag("--times"), out: words.option("-o").map(PathBuf::from) })
    }

    /// Where a picture goes when nobody said.
    fn out(&self, host: &Host, name: &str) -> PathBuf {
        match &self.out {
            Some(path) if path.extension().is_some() => path.clone(),
            Some(folder) => folder.join(name),
            None => host.root.join("Saved/Pictures").join(name),
        }
    }
}

/// Path to Heaven Engine's `tools/` directory (including the `regie` desktop workspace).
pub fn tools_dir() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
    path.canonicalize().unwrap_or(path)
}

/// The commands that this crate knows, for a game that has others beside them.
pub const COMMANDS: [&str; 10] = ["play", "try", "rehearse", "sync", "shot", "film", "films", "place", "regie-view", "regie-tools"];

/// Does what stands on the command line, such as `play Cellar --from 12`.
pub fn run(host: &Host, list: Vec<String>) -> Result<()> {
    let mut words = Words { words: list };
    match words.next().as_deref() {
        Some("play") => window::run(host, words),
        Some("try") => attempt::run(host, words),
        Some("rehearse") => rehearse::run(host, words),
        Some("sync") => sync::run(host, words),
        Some("shot") => shot::run(host, words),
        Some("film") => film::run(host, words),
        Some("films") => batch::run(host, words),
        Some("place") => place::run(host, words),
        Some("regie-view") => regie::run(host, words),
        Some("regie-tools") => {
            words.done()?;
            println!("{}", tools_dir().display());
            Ok(())
        }
        other => bail!("{} is not a command. There is {}", other.unwrap_or("nothing"), COMMANDS.join(", ")),
    }
}
