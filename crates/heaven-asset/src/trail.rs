//! Tracks files opened by the engine so asset packaging and [`crate::live`] hot-reload know every input dependency.
//! [`crate::live`] listens as well, to know what something was made of. So whoever reads a file of the game does it with [`read`] or
//! [`text`], or calls [`note`].

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Result,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, Default)]
pub struct Trail {
    pub files: BTreeSet<PathBuf>,
    /// The size and time of raw files, by name. See `Store::stamp` in heaven-bake.
    pub stamps: BTreeMap<String, String>,
    /// What had to be left out, because it could not be opened. The game goes on without it, but a pack may not.
    pub lost: BTreeSet<String>,
    /// Raw files whose arrays the game reads itself, such as a body that somebody dresses. Of any other a header is enough.
    pub whole: BTreeSet<PathBuf>,
}

static TRAIL: Mutex<Option<Trail>> = Mutex::new(None);

fn with(work: impl FnOnce(&mut Trail)) {
    if let Some(trail) = TRAIL.lock().unwrap_or_else(|it| it.into_inner()).as_mut() {
        work(trail);
    }
}

/// Begin to listen.
pub fn listen() {
    *TRAIL.lock().unwrap_or_else(|it| it.into_inner()) = Some(Trail::default());
}

/// Whether somebody listens, such as whoever packs the game.
pub fn is_on() -> bool {
    TRAIL.lock().unwrap_or_else(|it| it.into_inner()).is_some()
}

/// Everything since [`listen`].
pub fn heard() -> Trail {
    TRAIL.lock().unwrap_or_else(|it| it.into_inner()).take().unwrap_or_default()
}

pub fn note(path: &Path) {
    crate::live::opens(path);
    with(|trail| {
        trail.files.insert(path.into());
    });
}

/// A raw file that the game needs with everything in it.
pub fn whole(path: &Path) {
    note(path);
    with(|trail| {
        trail.whole.insert(path.into());
    });
}

/// Whether a file is there. One that comes later is a change as well.
pub fn exists(path: impl AsRef<Path>) -> bool {
    note(path.as_ref());
    path.as_ref().exists()
}

pub fn stamped(name: &str, stamp: &str) {
    with(|trail| {
        trail.stamps.insert(name.into(), stamp.into());
    });
}

/// Something is left out of the picture. Says so, and tells whoever listens.
pub fn lost(what: String) {
    eprintln!("{what}");
    with(|trail| {
        trail.lost.insert(what);
    });
}

pub fn read(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    note(path.as_ref());
    crate::trace::count(crate::trace::Metric::TrailRead);
    let data = std::fs::read(path)?;
    crate::trace::count_add(crate::trace::Metric::TrailReadBytes, data.len() as u64);
    Ok(data)
}

pub fn text(path: impl AsRef<Path>) -> Result<String> {
    note(path.as_ref());
    crate::trace::count(crate::trace::Metric::TrailRead);
    let data = std::fs::read_to_string(path)?;
    crate::trace::count_add(crate::trace::Metric::TrailReadBytes, data.len() as u64);
    Ok(data)
}
