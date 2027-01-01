//! Renderer configuration, shader directory discovery, generated `kinds.slang` management, and look pruning.

use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use heaven_asset::{home, packed};
use heaven_gpu::dlss::Quality;

use crate::{Looks, version, words::Fonts};

/// DLSS Ray Reconstruction model requested when the first traced picture opens the network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DlssPreset {
    /// Let the driver choose.
    #[default]
    Default,
    D = 4,
    E = 5,
    F = 6,
}

/// How the noise goes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// The network, from a smaller picture. For playing.
    Network(Quality),
    /// Our own way, which every card with rays can do. [`Settle::Network`] turns into this where there is no network.
    Own(Quality),
    /// So many pictures of the same moment on top of each other. For films, and to hold the network against.
    Patience(u32),
}

/// Path to the engine's built-in Slang shaders directory in a source/path/git checkout.
pub fn engine_shaders_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders")
}

/// Path to the engine's built-in assets directory (`agx.heav`, `film.heav`, `translate.json`).
pub fn engine_assets_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// Configuration for creating a [`crate::Renderer`], allowing external games to supply
/// custom look shader directories, LUT paths, and overlay fonts without modifying the engine.
pub struct RenderConfig {
    /// Core engine Slang shaders directory (defaults to [`engine_shaders_dir`]).
    pub shaders: PathBuf,
    /// Optional additional shader directories searched before `shaders`, for game-specific `looks/*.slang` files.
    pub extra_shaders: Vec<PathBuf>,
    /// Directory containing `agx.heav` and `film.heav` colour LUTs (defaults to [`engine_assets_dir`]).
    pub assets: PathBuf,
    /// Initial output picture dimensions `[width, height]`.
    pub size: [u32; 2],
    /// Temporal denoising and settling mode.
    pub settle: Settle,
    /// Optional font pair for 2D overlay text (defaults to [`Fonts::empty`]).
    pub fonts: Option<Fonts>,
}

impl RenderConfig {
    pub fn new(size: [u32; 2], settle: Settle) -> Self {
        Self { shaders: engine_shaders_dir(), extra_shaders: Vec::new(), assets: engine_assets_dir(), size, settle, fonts: None }
    }

    pub fn with_shaders(mut self, shaders: impl Into<PathBuf>) -> Self {
        self.shaders = shaders.into();
        self
    }

    pub fn with_extra_shaders(mut self, dir: impl Into<PathBuf>) -> Self {
        self.extra_shaders.push(dir.into());
        self
    }

    pub fn with_assets(mut self, assets: impl Into<PathBuf>) -> Self {
        self.assets = assets.into();
        self
    }

    pub fn with_fonts(mut self, fonts: Fonts) -> Self {
        self.fonts = Some(fonts);
        self
    }
}

/// Which looks the large shaders are compiled with: all of them, as in a packed game, so that no scene waits for a build because of
/// the ones before it. With `HEAVEN_PRUNE_KINDS` only those of materials that were loaded, which builds faster for whoever edits one
/// look, and again for each new one.
pub(crate) struct Kinds {
    prunes: bool,
    worn: BTreeSet<String>,
    /// The shaders do not know yet what is worn.
    stale: bool,
}

impl Kinds {
    pub(crate) fn new(prunes: bool) -> Self {
        Self { prunes, worn: BTreeSet::new(), stale: prunes }
    }

    pub(crate) fn wear(&mut self, kind: &str) {
        if self.prunes && !self.worn.contains(kind) {
            self.worn.insert(kind.into());
            self.stale = true;
        }
    }

    /// What the shaders have to be compiled with from now on, or none when they stay as they are.
    pub(crate) fn defines(&mut self) -> Option<Vec<String>> {
        std::mem::take(&mut self.stale).then(|| ["PRUNE_KINDS".into()].into_iter().chain(self.worn.iter().map(|it| format!("KIND_{it}"))).collect())
    }
}

/// Fails when the shaders in this folder belong to another version of the renderer.
pub(crate) fn own(shaders: &Path) -> Result<()> {
    let beside = version::of(&shaders.join("../crates/heaven-render/src"));
    ensure!(beside.is_none_or(|it| it == env!("HEAVEN_RENDER")), "renderer sources changed after compilation; rebuild the binary before restarting");
    Ok(())
}

/// Ordered shader directories for look discovery (extra overlays first, core engine shaders last).
pub(crate) fn look_dirs(shaders: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    extra.iter().cloned().chain(std::iter::once(shaders.to_path_buf())).collect()
}

/// Writable directory under [`home`] for generated `kinds.slang`, keeping engine/Cargo shader trees read-only.
pub(crate) fn generated_kinds_dir(dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
    if packed().is_some() {
        return Ok(None);
    }
    let mut hash = DefaultHasher::new();
    for dir in dirs {
        let canon = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        hash.write(canon.to_string_lossy().as_bytes());
        hash.write_u8(0);
    }
    let out = home().join("shaders/gen").join(format!("{:016x}", hash.finish()));
    std::fs::create_dir_all(&out)?;
    Ok(Some(out))
}

pub(crate) fn write_kinds(folder: &Path, looks: &Looks) -> Result<()> {
    if packed().is_some() {
        return Ok(());
    }
    let (path, text) = (folder.join("kinds.slang"), looks.switch());
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        let beside = folder.join(format!(".kinds.{}.slang", std::process::id()));
        std::fs::write(&beside, text)?;
        std::fs::rename(beside, path)?;
    }
    Ok(())
}
