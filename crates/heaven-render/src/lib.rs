//! Turns a [`Frame`] into a picture.
//!
//! [`Frame::base`] can keep a previous trace, clear the screen or rasterize an unlit scene.
//! In the default traced picture, people follow their bones. Every pixel finds out which triangle it sees, then what that is made
//! of, then asks one lamp and one ray for light. That gives a sharp but noisy picture, and one network takes the noise out,
//! smooths the edges and makes it larger. The finish turns light into colours for a screen.

#![forbid(unsafe_code)]

mod again;
mod aside;
mod bed;
mod blocks;
mod flakes;
mod flesh;
mod frame;
mod hair;
mod lamps;
mod lens;
mod looks;
mod outside;
mod own;
mod parcel;
mod readback;
mod ripples;
mod shape;
mod shared;
mod sharpen;
mod smoke;
mod still;
mod turns;
mod unlit;
mod version;
mod wishes;
mod words;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    hash::{DefaultHasher, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use ash::vk;
pub use bed::{Pressed, Soft, clod, dust, scatter, trail_dust};
use blocks::{Blocks, Eye};
pub use flakes::Flakes;
pub use flesh::{FIRM, Firm, Flesh, cores, firm};
pub use frame::{
    Base, Bend, Camera, Curve, Dust, Finish, Fog, Frame, Haze, Lamp, LampKind, Lens, MaterialId, MeshId, Next, Rain, Scene, ShaderId, ShapeId, Thing, Unlit,
    WRINKLES,
};
use glam::{Affine3A, Vec2, Vec3};
use hair::Hairs;
pub use hair::{GuidePoint, Hair, HairId, HairLook};
pub use heaven_asset::wrinkles;
use heaven_asset::{blob::Blobs, home, pack, packed};
use heaven_gpu::{Accel, Buffer, Cmd, Compute, Depth, Drawing, Gpu, Image, ImageKind, Mips, Raster, RasterState, Reach, Shaders, Target, Top, dlss, instance};
pub use heaven_gpu::{Blend, Timing, dlss::Quality};
pub use looks::Looks;
pub use outside::Outside;
pub use parcel::{HairParcel, Packer, ShapeParcel, TextureParcel};
pub use readback::{Readback, ReadbackBuffer, ReadbackFormat, Readbacks};
pub use ripples::Ripples;
use shape::{Shape, Truck};
pub use smoke::{Ball, Billow, NODES, Smoke};
pub use still::Still;
pub use turns::Followed;
use words::Writer;
pub use words::{
    Blending, Border, Canvas, Clip, DARK, Eyes, Fill, FontId, Fonts, Glyph, Gradient, Hand, ImageId, Ink, Line, Mix, Part, PassId, Photo, Picture, Place,
    Plane, Rect, Row, Sign, Stroke,
};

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

/// A finished picture on its way back from the card, for a saved game.
struct Behind {
    back: Buffer,
    size: [u32; 2],
    /// The work of the card that brings it. None before it was asked, and the highest number while that is written.
    done: Option<u64>,
}

impl Behind {
    fn new(gpu: &Gpu, size: [u32; 2]) -> Result<Self> {
        Ok(Self { back: gpu.buffer("photo read", u64::from(size[0]) * u64::from(size[1]) * 4, Reach::Read)?, size, done: None })
    }
}

/// How one picture settles, now that it is known what this card can do.
#[derive(Clone, Copy)]
enum Way {
    Network(Quality),
    Own(Quality),
    /// This one of so many.
    Patience(u32, u32),
}

struct Entry {
    kind: Kind,
    materials: Vec<MaterialId>,
    /// How each point hangs on a simulated cage, for cloth that swings.
    ties: Option<Arc<Buffer>>,
    /// How many points a cage needs at least to carry it.
    cage: usize,
    /// How much each point gives way under clothes.
    tuck: Option<Arc<Buffer>>,
    /// A place inside the flesh for each point, see flesh.rs.
    cores: Option<Arc<Buffer>>,
}

#[allow(clippy::large_enum_variant)]
enum Kind {
    /// It bends, or it is small and close.
    Shape(Shape),
    /// It never bends, and its number in [`Blocks`].
    Blocks(usize),
}

impl Entry {
    fn shape(&self) -> Option<&Shape> {
        if let Kind::Shape(shape) = &self.kind { Some(shape) } else { None }
    }
}

/// What belongs to one thing that bends.
struct Bent {
    shape: ShapeId,
    /// Points of this picture and of the last one, taking turns.
    points: [Buffer; 2],
    frames: Buffer,
    /// Cloth before it is kept outside the skin.
    loose: Option<Buffer>,
    accel: Accel,
    /// What rays may meet of each part, as [`Renderer::solid`] says it for the materials that this body has on.
    solid: Vec<Option<bool>>,
    turn: usize,
    last: u64,
    /// The picture for which its shape for rays was built from nothing. In between that only follows.
    built: u64,
    /// The last picture in which rays met it as it was there.
    met: u64,
    /// For ground that gives way: of all that its points follow from, and the last picture in which that was new.
    still: Option<u64>,
    moved: u64,
    /// How much each of its points gives way, once it lies in a bed.
    takes: Option<Buffer>,
    /// Where its cores are in this picture, once something presses on cloth that is kept off its skin.
    posed: Option<Buffer>,
}

struct Pictures {
    size: [u32; 2],
    visible: Image,
    /// The first cloth that one sees through, in front of what `visible` shows.
    veil: Image,
    depth: Image,
    surface: Image,
    color: Image,
    normal: Image,
    diffuse: Image,
    specular: Image,
    motion: Image,
    distance: Image,
    far: Image,
}

struct Passes {
    deform: Arc<Compute>,
    keep: Arc<Compute>,
    settle_cells: Arc<Compute>,
    grow_cells: Arc<Compute>,
    solid: Arc<Raster>,
    holes: Arc<Raster>,
    veils: Arc<Raster>,
    choose: Arc<Compute>,
    solid_clusters: Arc<Raster>,
    holed_clusters: Arc<Raster>,
    patches: Arc<Raster>,
    panes: Arc<Raster>,
    streaks: Arc<Raster>,
    splashes: Arc<Raster>,
    specks: Arc<Raster>,
    flakes: Arc<Raster>,
    gather: Arc<Compute>,
    shade: Arc<Compute>,
    hung: Arc<Compute>,
    leave: Arc<Compute>,
    repaint: Arc<Compute>,
    add: Arc<Compute>,
    bloom: Arc<Compute>,
    lens: [Arc<Compute>; 5],
    finish: Arc<Compute>,
}

/// The table that turns light into the approved colours.
struct Look {
    picture: Image,
    side: f32,
    low: f32,
    high: f32,
}

fn look(gpu: &mut Gpu, path: &Path) -> Result<Look> {
    #[derive(serde::Deserialize)]
    struct About {
        side: u32,
        low: f32,
        high: f32,
    }
    let file = Blobs::open(path)?;
    let About { side, low, high } = file.header()?;
    let picture = gpu.image("look", ImageKind { format: vk::Format::R16G16B16A16_UNORM, size: [side; 3], mips: Mips::One, written: false, drawn: false })?;
    let bytes = file.bytes("texels")?;
    let mut staging = gpu.buffer("look", bytes.len() as u64, Reach::Write)?;
    staging.write(0, bytes);
    gpu.once(|cmd| {
        cmd.load(&staging, 0, &picture, 0);
        cmd.after();
        Ok(())
    })?;
    Ok(Look { picture, side: side as f32, low, high })
}

/// Minimum and maximum bounce-light hash table sizes (powers of two).
/// Starts at 512k cells (16 MB) and doubles up to 2M cells (64 MB) via GPU rehash when occupancy exceeds 45%.
const MIN_CELLS: u32 = 1 << 19;
const MAX_CELLS: u32 = 1 << 21;
/// So many pictures without asking for a larger table after the card was full.
const CELLS_WAIT: u64 = 180;

struct Cells {
    keys: Buffer,
    sums: Buffer,
    means: Buffer,
    count: u32,
}

impl Cells {
    fn new(gpu: &Gpu, count: u32) -> Result<Self> {
        let n = u64::from(count);
        Ok(Self {
            keys: gpu.buffer("cells", n * 8, Reach::Card)?,
            sums: gpu.buffer("light on its way to cells", n * 16, Reach::Card)?,
            means: gpu.buffer("light in cells", n * 8, Reach::Card)?,
            count,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CellsPush {
    frame: u64,
    old_keys: u64,
    old_sums: u64,
    old_means: u64,
    new_keys: u64,
    new_sums: u64,
    new_means: u64,
    old_count: u32,
    new_mask: u32,
    history: f32,
    spare: u32,
}

/// Path to the engine's built-in Slang shaders directory in a source/path/git checkout.
pub fn engine_shaders_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders")
}

/// Path to the engine's built-in assets directory (`agx.heav`, `film.heav`, `translate.json`).
pub fn engine_assets_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// Configuration for creating a [`Renderer`], allowing external games to supply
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

/// Resources that a canvas, a clear or an unlit scene never needs.
struct Tracing {
    passes: Passes,
    wishes: wishes::Wishes,
    clusters: Buffer,
    cluster_args: Buffer,
    top: Top,
    cells: Cells,
    cells_used: u32,
    /// The most clusters that a picture wanted in one list.
    crowded: u32,
    /// The first picture that may ask for a larger table again.
    cells_wait: u64,
    /// In the order of [`Curve`].
    curves: [Look; 2],
    pictures: Pictures,
    /// The picture without noise, still as light.
    clean: Image,
    sum: Option<Image>,
    smoke_half: smoke::Half,
    lens: Option<lens::Pictures>,
    bloom: Image,
}

impl Tracing {
    fn uses_lens(camera: &Camera, size: [u32; 2]) -> bool {
        camera.lens.is_some_and(|it| lens::active(it, camera.width, size[0].div_ceil(2)))
    }

    fn new(gpu: &mut Gpu, shaders: &mut Shaders, assets: &Path, size: [u32; 2], settle: Settle, camera: &Camera) -> Result<Self> {
        Self::new_with_lens(gpu, shaders, assets, size, settle, Self::uses_lens(camera, size))
    }

    fn new_with_lens(gpu: &mut Gpu, shaders: &mut Shaders, assets: &Path, size: [u32; 2], settle: Settle, with_lens: bool) -> Result<Self> {
        let _span = heaven_asset::trace::span("render", "render.tracing_new");
        let share = match settle {
            Settle::Network(q) | Settle::Own(q) => q.share(),
            Settle::Patience(_) => 1.0,
        };
        let small = size.map(|it| ((it as f32 * share).round() as u32).max(8));
        let (pictures, clean, bloom, smoke_half, lens) = {
            let _s = heaven_asset::trace::span("render", "render.transient");
            transient(gpu, small, size, with_lens)?
        };
        let passes = {
            let _s = heaven_asset::trace::span("render", "render.compile_passes");
            compile(gpu, shaders)?
        };
        let curves = {
            let _s = heaven_asset::trace::span("render", "render.luts");
            [look(gpu, &assets.join("agx.heav"))?, look(gpu, &assets.join("film.heav"))?]
        };
        Ok(Self {
            passes,
            wishes: wishes::Wishes::new(gpu)?,
            clusters: gpu.buffer("clusters", u64::from(MOST_CLUSTERS) * 24, Reach::Card)?,
            cluster_args: gpu.buffer("how many clusters", 48, Reach::Card)?,
            top: gpu.top(2048, 0)?,
            cells: Cells::new(gpu, MIN_CELLS)?,
            cells_used: 0,
            crowded: 0,
            cells_wait: 0,
            curves,
            pictures,
            clean,
            bloom,
            smoke_half,
            lens,
            sum: None,
        })
    }
}

pub struct Renderer {
    folder: PathBuf,
    assets: PathBuf,
    tracing: Option<Box<Tracing>>,
    extra_shaders: Vec<PathBuf>,
    generated_dir: Option<PathBuf>,
    shaders: Shaders,
    looks: Looks,
    truck: Truck,
    shapes: Vec<Option<Entry>>,
    /// Numbers of shapes that were let go.
    empty: Vec<u32>,
    materials: Vec<pack::Material>,
    /// Original paint until a trace succeeds. Repainting twice, even across a kept picture, is one change.
    repainted: HashMap<MaterialId, pack::Material>,
    /// For DLSS, the paint before the latest change and how many traces it stays. The network can bring old colour back from
    /// its own history after the change itself.
    recent: HashMap<MaterialId, (pack::Material, u8)>,
    material_buffer: Option<Buffer>,
    /// What the card does not know yet: materials that are new or changed, and names that stand for another texture now.
    stale_materials: HashSet<MaterialId>,
    stale_textures: HashSet<String>,
    kinds: Kinds,
    followed: Followed,
    textures: HashMap<String, Arc<Image>>,
    bent: HashMap<u64, Bent>,
    follow_scratch: Option<Buffer>,
    blocks: Blocks,
    lamps: lamps::Lamps,
    behind: Option<Behind>,
    sharpener: sharpen::Sharpener,
    smokes: smoke::Smokes,
    billows: smoke::Billows,
    beds: bed::Beds,
    sides: flesh::Sides,
    skies: outside::Skies,
    hairs: Hairs,
    before: HashMap<u64, (Affine3A, u64)>,
    /// Whether the textures of each material are known to be on something else than a person.
    placed: Vec<bool>,
    network: Option<dlss::Dlss>,
    /// Why there is none.
    alone: Option<String>,
    /// Only loaded for whoever needs it.
    own: Option<own::Own>,
    pub settle: Settle,
    dlss_preset: DlssPreset,
    /// Only light that comes straight from a lamp, to tell it from what bounces.
    pub straight: bool,
    out: Image,
    size: [u32; 2],
    number: u64,
    view: Option<shared::View>,
    /// The second of the last picture.
    seconds: f32,
    fresh: bool,
    /// This picture begins anew, because of [`Frame::cut`] and without a history that was waiting for it.
    cut: bool,
    /// The camera of [`Frame::next`].
    aside: aside::Aside,
    /// The picture that this one builds on when a cut just went to that camera.
    turned: Option<u64>,
    /// Paint from before the picture in `turned`, of what was repainted since then. The history of that camera never saw the change.
    missed: HashMap<MaterialId, pack::Material>,
    /// How much darker the last picture was made for an eye in daylight.
    dims: f32,
    /// [`Frame::jumps`] of the last picture.
    jumps: u32,
    /// Pictures in a row without a sky of its own, without smoke, and without a next shot or things that leave.
    idle: [u32; 3],
    words: Writer,
    unlit: unlit::Scenes,
    /// Empty until a consumer installs a ring with [`Readbacks::new`] or [`Readbacks::new_nv12`].
    pub readbacks: Readbacks,
    /// Display RGBA8 to BT.709 NV12 pass, compiled lazily on first NV12 readback.
    nv12: Option<Arc<Compute>>,
    /// The last trace is in out until something is about to draw over it.
    pristine: bool,
    saved: Option<Image>,
    /// Its shaders may belong to another version of this program.
    foreign: bool,
    /// Textures wider than this load a smaller mip.
    pub sharpest: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Draw {
    Solid,
    Holes,
    /// Over all of the others, in a picture of its own.
    Veil,
    Never,
}

/// A thing in a picture: its number, its shape, how each part is drawn, and whether it is on somebody one looks through.
type Shown = (u32, ShapeId, Vec<Draw>, bool);

/// What one camera sees of the things in a picture.
struct Sight<'a> {
    view: shared::View,
    eye: Eye,
    fades: &'a [(std::ops::Range<u64>, f32)],
    /// Which things it draws, by how much of them has left.
    only: std::ops::Range<u32>,
    draws: Vec<Shown>,
    batches: Vec<blocks::Batch>,
}

impl<'a> Sight<'a> {
    fn new(view: shared::View, eye: Eye, fades: &'a [(std::ops::Range<u64>, f32)], only: std::ops::Range<u32>) -> Self {
        Self { view, eye, fades, only, draws: Vec::new(), batches: Vec::new() }
    }

    fn gone(&self, id: u64) -> u32 {
        frame::gone(self.fades, id)
    }

    fn veiled(&self) -> bool {
        self.draws.iter().any(|(_, _, ways, _)| ways.contains(&Draw::Veil))
    }
}

/// Which looks the large shaders are compiled with: all of them, as in a packed game, so that no scene waits for a build because of
/// the ones before it. With HEAVEN_PRUNE_KINDS only those of materials that were loaded, which builds faster for whoever edits one
/// look, and again for each new one.
struct Kinds {
    prunes: bool,
    worn: BTreeSet<String>,
    /// The shaders do not know yet what is worn.
    stale: bool,
}

impl Kinds {
    fn new(prunes: bool) -> Self {
        Self { prunes, worn: BTreeSet::new(), stale: prunes }
    }

    fn wear(&mut self, kind: &str) {
        if self.prunes && !self.worn.contains(kind) {
            self.worn.insert(kind.into());
            self.stale = true;
        }
    }

    /// What the shaders have to be compiled with from now on, or none when they stay as they are.
    fn defines(&mut self) -> Option<Vec<String>> {
        std::mem::take(&mut self.stale).then(|| ["PRUNE_KINDS".into()].into_iter().chain(self.worn.iter().map(|it| format!("KIND_{it}"))).collect())
    }
}

/// The look of cloth that one sees through.
const VEIL: &str = "veil";
const MOST_THINGS: u32 = 32768;
/// Clusters of each kind in one picture. What comes after that is not drawn, and the people and what they hold come last. A slope
/// full of trees wants more than 130 thousand.
const MOST_CLUSTERS: u32 = 1 << 19;
const NEAR: f32 = 0.02;
/// After so many pictures without them, a sky and smoke give their memory back.
const RESTS: u32 = 600;
/// Metres that cloth may be away from where the bones have it. A coat is not longer than this.
const TORN: f32 = 2.0;
/// Part of a pixel that a texture is averaged over. Lower is sharper, until fine patterns begin to crawl.
const SHARP: f32 = 0.6;
/// A card takes no more than 65535 groups at once.
const ROW_OF_GROUPS: usize = 32768;
/// Once in so many pictures the renderer looks who is how near.
const LOOK_ROUND: u64 = 8;

fn compile(gpu: &Gpu, shaders: &mut Shaders) -> Result<Passes> {
    let prune = packed().is_none();
    let mut warm: Vec<(&str, &str, &[(&str, &str)])> = vec![
        ("deform.slang", "deform", &[]),
        ("keep.slang", "keep", &[]),
        ("settle_cells.slang", "settle", &[]),
        ("settle_cells.slang", "grow", &[]),
        ("visible.slang", "vertex", &[]),
        ("visible.slang", "fragment", &[]),
        ("visible.slang", "vertex", &[("WITH_HOLES", "1")]),
        ("visible.slang", "fragment", &[("WITH_HOLES", "1")]),
        ("visible.slang", "vertex", &[("WITH_VEILS", "1")]),
        ("visible.slang", "fragment", &[("WITH_VEILS", "1")]),
        ("choose.slang", "choose", &[]),
        ("cluster.slang", "mesh", &[]),
        ("cluster.slang", "fragment", &[]),
        ("cluster.slang", "mesh", &[("WITH_HOLES", "1")]),
        ("cluster.slang", "fragment", &[("WITH_HOLES", "1")]),
        ("bloom.slang", "bloom", &[]),
        ("finish.slang", "finish", &[]),
        ("words.slang", "vertex", &[]),
        ("words.slang", "fragment", &[]),
        ("eyes.slang", "eyes", &[]),
    ];
    if !prune {
        warm.extend_from_slice(&[
            ("rain.slang", "streaks", &[]),
            ("rain.slang", "splashes", &[]),
            ("rain.slang", "specks", &[]),
            ("rain.slang", "fragment", &[]),
            ("flakes.slang", "flakes", &[]),
            ("flakes.slang", "fragment", &[]),
            ("cluster.slang", "mesh", &[("GLASS", "1")]),
            ("cluster.slang", "fragment", &[("GLASS", "1")]),
            ("veils.slang", "veils", &[]),
            ("repaint.slang", "correct", &[]),
            ("leave.slang", "leave", &[]),
            ("add.slang", "add", &[]),
            ("lens.slang", "remember", &[]),
            ("lens.slang", "prepare", &[]),
            ("lens.slang", "tiles", &[]),
            ("lens.slang", "gather", &[]),
            ("lens.slang", "mix", &[]),
        ]);
    }
    shaders.warm(&warm);
    let raster = RasterState { colours: vec![vk::Format::R32G32_UINT], depth: Some(vk::Format::D32_SFLOAT), ..Default::default() };
    let wet = RasterState { colours: vec![vk::Format::R16G16B16A16_SFLOAT], blend: Blend::Add, ..Default::default() };
    let panes_state = RasterState {
        colours: vec![vk::Format::R16G16B16A16_SFLOAT],
        blend: Blend::Through,
        depth: Some(vk::Format::D32_SFLOAT),
        depth_write: false,
        ..Default::default()
    };
    shaders.build_together(gpu, |gpu, shaders| {
        let compute =
            |shaders: &mut Shaders, file, entry| if prune { shaders.compute_lazy(gpu, file, entry, &[]) } else { shaders.compute(gpu, file, entry, &[]) };
        let meshes = |shaders: &mut Shaders, file, entry, defs, state| {
            if prune { shaders.meshes_lazy(gpu, file, entry, defs, state) } else { shaders.meshes(gpu, file, entry, defs, state) }
        };
        Ok(Passes {
            deform: shaders.compute(gpu, "deform.slang", "deform", &[])?,
            keep: shaders.compute(gpu, "keep.slang", "keep", &[])?,
            settle_cells: shaders.compute(gpu, "settle_cells.slang", "settle", &[])?,
            grow_cells: shaders.compute(gpu, "settle_cells.slang", "grow", &[])?,
            solid: shaders.raster(gpu, "visible.slang", &[], raster.clone())?,
            holes: shaders.raster(gpu, "visible.slang", &[("WITH_HOLES", "1")], raster.clone())?,
            veils: shaders.raster(gpu, "visible.slang", &[("WITH_VEILS", "1")], raster.clone())?,
            choose: shaders.compute(gpu, "choose.slang", "choose", &[])?,
            solid_clusters: shaders.meshes(gpu, "cluster.slang", "mesh", &[], raster.clone())?,
            holed_clusters: shaders.meshes(gpu, "cluster.slang", "mesh", &[("WITH_HOLES", "1")], raster.clone())?,
            patches: meshes(shaders, "patch.slang", "mesh", &[], raster)?,
            panes: meshes(shaders, "cluster.slang", "mesh", &[("GLASS", "1")], panes_state)?,
            streaks: meshes(shaders, "rain.slang", "streaks", &[], wet.clone())?,
            splashes: meshes(shaders, "rain.slang", "splashes", &[], wet.clone())?,
            specks: meshes(shaders, "rain.slang", "specks", &[], wet.clone())?,
            flakes: meshes(shaders, "flakes.slang", "flakes", &[], RasterState { blend: Blend::Over, ..wet })?,
            // The network may fall back to Own, which has its own split pair. Wait for the actual way.
            gather: shaders.compute_lazy(gpu, "gather.slang", "gather", &[])?,
            shade: shaders.compute_lazy(gpu, "shade.slang", "shade", &[])?,
            hung: compute(shaders, "veils.slang", "veils")?,
            repaint: compute(shaders, "repaint.slang", "correct")?,
            leave: compute(shaders, "leave.slang", "leave")?,
            add: compute(shaders, "add.slang", "add")?,
            bloom: shaders.compute(gpu, "bloom.slang", "bloom", &[])?,
            lens: [
                compute(shaders, "lens.slang", "remember")?,
                compute(shaders, "lens.slang", "prepare")?,
                compute(shaders, "lens.slang", "tiles")?,
                compute(shaders, "lens.slang", "gather")?,
                compute(shaders, "lens.slang", "mix")?,
            ],
            finish: shaders.compute(gpu, "finish.slang", "finish", &[])?,
        })
    })
}

fn transient(gpu: &mut Gpu, small: [u32; 2], full: [u32; 2], with_lens: bool) -> Result<(Pictures, Image, Image, smoke::Half, Option<lens::Pictures>)> {
    use vk::Format as F;
    let [sw, sh] = small;
    let [fw, fh] = full;
    let drawn = |format| ImageKind { format, size: [sw, sh, 1], mips: Mips::One, written: false, drawn: true };
    let shown = ImageKind { written: true, ..drawn(F::R32G32_UINT) };
    let clean_kind = ImageKind { drawn: true, ..ImageKind::work(F::R16G16B16A16_SFLOAT, fw, fh) };
    let bloom_kind = ImageKind {
        format: F::R16G16B16A16_SFLOAT,
        size: [fw / 2, fh / 2, 1],
        mips: Mips::Given(6.min((fw.min(fh) / 2).ilog2().max(1))),
        written: true,
        drawn: false,
    };

    // Pool A: `surface` + `visible` + `veil` (dead after shade/own.calm) share memory with `clean` (written in settle).
    let mut pool_a = gpu.alias_images(
        "frame surface/clean",
        &[
            (None, &[("surface", ImageKind::work(F::R32G32B32A32_UINT, sw, sh)), ("visible", drawn(F::R32G32_UINT)), ("veil", shown)]),
            (None, &[("clean", clean_kind)]),
        ],
    )?;
    let clean = pool_a.pop().unwrap().pop().unwrap();
    let mut a0 = pool_a.pop().unwrap();
    let veil = a0.pop().unwrap();
    let visible = a0.pop().unwrap();
    let surface = a0.pop().unwrap();

    // Pool B: G-buffer inputs to settle (dead after settle) share memory with smoke half-res intermediates, lens intermediates and bloom.
    let phase0 = [
        ("light", ImageKind { drawn: true, ..ImageKind::work(F::R16G16B16A16_SFLOAT, sw, sh) }),
        ("normal", ImageKind::work(F::R16G16B16A16_SFLOAT, sw, sh)),
        ("diffuse", ImageKind::work(F::R16G16B16A16_SFLOAT, sw, sh)),
        ("specular", ImageKind::work(F::R16G16B16A16_SFLOAT, sw, sh)),
        ("distance", ImageKind::work(F::R16_SFLOAT, sw, sh)),
    ];
    let smoke_kinds = smoke::Half::transient_kinds(full);
    let (color, normal, diffuse, specular, distance, smoke_half, bloom, lens) = if with_lens {
        let lens_kinds = lens::Pictures::transient_kinds(full);
        let bloom_phase = [("bloom", bloom_kind)];
        let mut pool_b = gpu.alias_images(
            "frame light/post",
            &[
                (None, &phase0),
                (None, &smoke_kinds),
                (None, &lens_kinds),
                // `bloom` runs after `lens`, while `lens.out` (index 0 of phase 2) is still read by `bloom` and `finish`.
                (Some((2, 0)), &bloom_phase),
            ],
        )?;
        let bloom = pool_b.pop().unwrap().pop().unwrap();
        let [out, half, tiles, blur]: [Image; 4] = pool_b.pop().unwrap().try_into().ok().context("four lens pictures")?;
        let [s_near, s_far, s_depth]: [Image; 3] = pool_b.pop().unwrap().try_into().ok().context("three smoke pictures")?;
        let [color, normal, diffuse, specular, distance]: [Image; 5] = pool_b.pop().unwrap().try_into().ok().context("five light pictures")?;
        let lens = lens::Pictures::from_aliased(gpu, full, [out, half, tiles, blur])?;
        (color, normal, diffuse, specular, distance, smoke::Half::from_aliased(full, [s_near, s_far, s_depth]), bloom, Some(lens))
    } else {
        let bloom_phase = [("bloom", bloom_kind)];
        let mut pool_b = gpu.alias_images("frame light/post", &[(None, &phase0), (None, &smoke_kinds), (None, &bloom_phase)])?;
        let bloom = pool_b.pop().unwrap().pop().unwrap();
        let [s_near, s_far, s_depth]: [Image; 3] = pool_b.pop().unwrap().try_into().ok().context("three smoke pictures")?;
        let [color, normal, diffuse, specular, distance]: [Image; 5] = pool_b.pop().unwrap().try_into().ok().context("five light pictures")?;
        (color, normal, diffuse, specular, distance, smoke::Half::from_aliased(full, [s_near, s_far, s_depth]), bloom, None)
    };

    let pictures = Pictures {
        size: small,
        surface,
        color,
        normal,
        diffuse,
        specular,
        motion: gpu.image("motion", ImageKind::work(F::R16G16_SFLOAT, sw, sh))?,
        distance,
        // How far, and whether a strand of hair is what stands there.
        far: gpu.image("far", ImageKind::work(F::R32G32_SFLOAT, sw, sh))?,
        visible,
        veil,
        depth: gpu.image("depth", drawn(F::D32_SFLOAT))?,
    };
    Ok((pictures, clean, bloom, smoke_half, lens))
}

/// A row of points that covers a pixel evenly after any number of steps (Halton).
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut share, mut out) = (1.0, 0.0);
    while index > 0 {
        share /= base as f32;
        out += share * (index % base) as f32;
        index /= base;
    }
    out
}

fn rows(place: &Affine3A) -> [[f32; 4]; 3] {
    let (m, t) = (place.matrix3.transpose(), place.translation);
    [m.x_axis.extend(t.x).to_array(), m.y_axis.extend(t.y).to_array(), m.z_axis.extend(t.z).to_array()]
}

impl Renderer {
    /// Create a renderer from a shader directory, using sibling `../assets` (or the engine's built-in LUTs) and empty overlay fonts.
    pub fn new(gpu: &mut Gpu, folder: &Path, size: [u32; 2], settle: Settle) -> Result<Self> {
        let sibling_assets = folder.join("../assets");
        let assets = if sibling_assets.join("agx.heav").is_file() { sibling_assets } else { engine_assets_dir() };
        Self::with_config(gpu, RenderConfig { shaders: folder.to_path_buf(), extra_shaders: Vec::new(), assets, size, settle, fonts: None })
    }

    /// Create a renderer using explicit [`RenderConfig`] paths, overlay shader directories, and fonts.
    pub fn with_config(gpu: &mut Gpu, config: RenderConfig) -> Result<Self> {
        let _span = heaven_asset::trace::span("render", "render.with_config");
        own(&config.shaders)?;
        for extra in &config.extra_shaders {
            ensure!(extra.is_dir(), "extra shader directory does not exist: {}", extra.display());
        }
        let look_dirs = look_dirs(&config.shaders, &config.extra_shaders);
        let looks = {
            let _s = heaven_asset::trace::span("render", "render.looks_read_all");
            Looks::read_all(&look_dirs)?
        };
        let generated_dir = generated_kinds_dir(&look_dirs)?;
        if let Some(dir) = &generated_dir {
            let _s = heaven_asset::trace::span("render", "render.write_kinds");
            write_kinds(dir, &looks)?;
        }
        let mut search_dirs = Vec::with_capacity(look_dirs.len() + 1);
        if let Some(dir) = &generated_dir {
            search_dirs.push(dir.clone());
        }
        search_dirs.extend(look_dirs);
        let mut shaders = Shaders::with_paths(search_dirs);
        let words = {
            let _s = heaven_asset::trace::span("render", "render.writer_new");
            Writer::new(gpu, &mut shaders, config.fonts.unwrap_or_else(Fonts::empty))?
        };
        let size = config.size.map(|it| it.max(8));
        Ok(Self {
            out: gpu.output(size[0], size[1])?,
            size,
            assets: config.assets,
            tracing: None,
            network: None,
            alone: None,
            folder: config.shaders,
            extra_shaders: config.extra_shaders,
            generated_dir,
            shaders,
            looks,
            truck: Truck::default(),
            shapes: Vec::new(),
            empty: Vec::new(),
            materials: Vec::new(),
            repainted: HashMap::new(),
            recent: HashMap::new(),
            dlss_preset: DlssPreset::Default,
            material_buffer: None,
            stale_materials: HashSet::new(),
            stale_textures: HashSet::new(),
            kinds: Kinds::new(packed().is_none() && std::env::var_os("HEAVEN_PRUNE_KINDS").is_some()),
            followed: Followed::default(),
            textures: HashMap::new(),
            bent: HashMap::new(),
            follow_scratch: None,
            blocks: Blocks::new(gpu)?,
            lamps: Default::default(),
            behind: None,
            sharpener: sharpen::Sharpener::new(gpu)?,
            smokes: Default::default(),
            billows: Default::default(),
            beds: Default::default(),
            sides: Default::default(),
            skies: Default::default(),
            hairs: Hairs::new(gpu)?,
            before: HashMap::new(),
            placed: Vec::new(),
            own: None,
            settle: config.settle,
            straight: false,
            number: 0,
            view: None,
            seconds: 0.0,
            fresh: true,
            cut: false,
            aside: Default::default(),
            turned: None,
            missed: HashMap::new(),
            dims: 1.0,
            jumps: 0,
            idle: [0; 3],
            words,
            unlit: Default::default(),
            readbacks: Default::default(),
            nv12: None,
            pristine: false,
            saved: None,
            foreign: false,
            sharpest: 4096,
        })
    }

    /// Choose a Ray Reconstruction preset before the first network trace. The default leaves
    /// the choice to the driver. Preset E is useful for rapidly changing colours.
    pub fn set_dlss_preset(&mut self, preset: DlssPreset) -> Result<()> {
        ensure!(self.network.is_none(), "choose the DLSS preset before the first network trace");
        self.dlss_preset = preset;
        Ok(())
    }

    /// Whether DLSS has opened successfully. Checked on the first trace requesting the network.
    pub fn has_network(&self) -> bool {
        self.network.is_some()
    }

    /// Bytes DLSS holds on the card, or 0 when DLSS is not active.
    pub fn dlss_memory(&self) -> u64 {
        self.network.as_ref().map_or(0, dlss::Dlss::memory)
    }

    /// Give back what [`Frame::next`] holds on the card, when no cuts come for a long time. The next shot that is said makes it again, and
    /// that picture takes tens of milliseconds longer.
    pub fn forget_next(&mut self, gpu: &Gpu) {
        self.aside.rest();
        if let Some(network) = &mut self.network {
            network.drop_aside(gpu);
        }
    }

    /// Drop all scene resources and temporal history while keeping compiled shaders, pipelines and the DLSS context warm.
    pub fn reset(&mut self, gpu: &mut Gpu, settle: Settle) -> Result<()> {
        gpu.idle();
        self.truck = Truck::default();
        self.shapes.clear();
        self.empty.clear();
        self.materials.clear();
        self.repainted.clear();
        self.recent.clear();
        self.material_buffer = None;
        self.stale_materials.clear();
        self.stale_textures.clear();
        self.followed = Followed::default();
        self.textures.clear();
        self.bent.clear();
        self.follow_scratch = None;
        self.blocks = Blocks::new(gpu)?;
        self.lamps = Default::default();
        self.behind = None;
        self.sharpener = sharpen::Sharpener::new(gpu)?;
        self.smokes = Default::default();
        self.billows = Default::default();
        self.beds = Default::default();
        self.sides = Default::default();
        self.skies = Default::default();
        self.hairs.clear();
        self.before.clear();
        self.placed.clear();
        self.aside = Default::default();
        if let Some(network) = &mut self.network {
            network.reset(gpu);
        }
        if let Some(trace) = &mut self.tracing {
            trace.wishes.clear();
            trace.cells = Cells::new(gpu, MIN_CELLS)?;
            trace.cells_used = 0;
            trace.crowded = 0;
            trace.cells_wait = 0;
        }
        self.words.clear();
        self.unlit.clear();
        self.readbacks = Default::default();
        self.settle = settle;
        self.straight = false;
        self.number = 0;
        self.view = None;
        self.seconds = 0.0;
        self.fresh = true;
        self.cut = false;
        self.turned = None;
        self.missed.clear();
        self.dims = 1.0;
        self.jumps = 0;
        self.idle = [0; 3];
        self.pristine = false;
        self.saved = None;
        Ok(())
    }

    /// Summary of renderer-side state for memory diagnostics:
    /// (loaded textures, loaded block meshes, resident blocks, unseen blocks, bent bodies, hair shapes, hair clouds).
    pub fn memory_state(&self) -> (usize, usize, usize, usize, usize, usize, usize) {
        let (block_meshes, resident, unseen) = self.blocks.counts(self.number);
        let (hair_shapes, hair_clouds) = self.hairs.counts();
        (self.textures.len(), block_meshes, resident, unseen, self.bent.len(), hair_shapes, hair_clouds)
    }

    /// How full the fullest picture was, for the log. What goes over the room is not drawn.
    pub fn crowd(&self) -> String {
        format!("{} of {MOST_CLUSTERS} clusters at most", self.tracing.as_ref().map_or(0, |it| it.crowded))
    }

    /// How pictures settle here, and why, for the log.
    pub fn settles(&self) -> String {
        match (self.settle, &self.alone) {
            (Settle::Patience(count), _) => format!("Pictures settle by stacking {count} of them"),
            (Settle::Network(_), None) if self.network.is_none() => "DLSS availability is checked on the first trace".into(),
            (Settle::Network(_), None) => "Pictures settle with DLSS Ray Reconstruction".into(),
            (Settle::Network(_), Some(why)) => format!("Pictures settle in our own way, because {why}"),
            (Settle::Own(_), _) => "Pictures settle in our own way, as asked".into(),
        }
    }

    /// Whether pictures build on the ones before them.
    pub fn follows(&self) -> bool {
        !matches!(self.settle, Settle::Patience(_))
    }

    pub fn resize(&mut self, gpu: &mut Gpu, size: [u32; 2]) -> Result<()> {
        let [width, height] = size.map(|it| it.max(8));
        self.out = gpu.output(width, height)?;
        self.size = [width, height];
        self.pristine = false;
        self.saved = None;
        self.view = None;
        self.fresh = true;
        self.aside.rest();
        if let Some(trace) = &mut self.tracing {
            // Even two output sizes that round to the same input size need different targets.
            trace.pictures.size = [0, 0];
            trace.sum = None;
        }
        Ok(())
    }

    // ---- what is on the card ----

    /// Load a texture, or find it when it is there already. `most` leaves out what is wider, for one that nobody sees up close.
    pub fn texture(&mut self, gpu: &mut Gpu, name: &str, most: u32, open: impl FnOnce() -> Result<Blobs>) -> Result<()> {
        if !self.textures.contains_key(name) {
            let file = Arc::new(open()?);
            let most = self.sharpener.add(name, file.clone(), self.sharpest.min(most), sharpen::BASE, self.number)?;
            let image = self.truck.texture(gpu, name, &file, most)?;
            self.textures.insert(name.into(), image);
            self.stale_textures.insert(name.into());
            self.unload_when_full(gpu)?;
        }
        Ok(())
    }

    /// Its textures have to be loaded by [`Renderer::texture`] before the next picture, or it shows without them.
    pub fn material(&mut self, material: pack::Material) -> MaterialId {
        self.kinds.wear(&material.kind);
        self.materials.push(material);
        let id = MaterialId(self.materials.len() as u32 - 1);
        self.stale_materials.insert(id);
        id
    }

    pub fn painted(&self, id: MaterialId) -> &pack::Material {
        &self.materials[id.0 as usize]
    }

    /// Change how something looks while it stands there. The next trace rejects the old
    /// colour locally, even if a kept picture or an overlay intervenes. No cut is needed.
    pub fn repaint(&mut self, id: MaterialId, material: pack::Material) {
        self.kinds.wear(&material.kind);
        let current = &mut self.materials[id.0 as usize];
        if *current == material {
            return;
        }
        let previous = std::mem::replace(current, material);
        if *self.repainted.entry(id).or_insert(previous) == *current {
            self.repainted.remove(&id);
        }
        if let Some(it) = self.placed.get_mut(id.0 as usize) {
            *it = false;
        }
        self.stale_materials.insert(id);
    }

    /// `materials` has one for each part of the mesh.
    pub fn shape(&mut self, gpu: &mut Gpu, name: &str, blobs: &Blobs, materials: Vec<MaterialId>) -> Result<ShapeId> {
        let shape = self.truck.shape(gpu, name, blobs)?;
        ensure!(materials.len() == shape.parts.len(), "{name} has {} parts and got {} materials", shape.parts.len(), materials.len());
        let id = self.stands(Kind::Shape(shape), materials);
        self.unload_when_full(gpu)?;
        Ok(id)
    }

    /// Something that never bends, from a file with all its levels of detail. It loads as far as pictures need it.
    pub fn blocks(&mut self, file: Blobs, materials: Vec<MaterialId>) -> Result<ShapeId> {
        let solid = self.solid(&materials);
        let panes = materials.iter().map(|id| self.materials[id.0 as usize].clear).collect();
        let kind = Kind::Blocks(self.blocks.add(file, solid, panes)?);
        Ok(self.stands(kind, materials))
    }

    /// Gives a shape its number: one that somebody took off and nobody uses any more, or a new one.
    pub(crate) fn stands(&mut self, kind: Kind, materials: Vec<MaterialId>) -> ShapeId {
        if let Kind::Shape(shape) = &kind {
            for (part, id) in shape.parts.iter().zip(&materials).filter(|it| it.0.span > 0.0) {
                for name in self.materials[id.0 as usize].textures.values() {
                    self.sharpener.worn(name, part.span, f32::INFINITY);
                }
            }
        }
        let entry = Some(Entry { kind, materials, ties: None, cage: 0, tuck: None, cores: None });
        if let Some(index) = self.empty.pop() {
            self.shapes[index as usize] = entry;
            return ShapeId(index);
        }
        self.shapes.push(entry);
        ShapeId(self.shapes.len() as u32 - 1)
    }

    /// How many times coarser everything is than it should be, because the card has no room. 1 when all is well.
    pub fn rough(&self) -> f32 {
        self.blocks.coarse
    }

    /// What rays had to do in the last picture for shapes that move.
    pub fn followed(&self) -> Followed {
        self.followed
    }

    /// What ground that gives way took in the last picture.
    pub fn pressed(&self) -> Pressed {
        self.beds.told()
    }

    /// Bytes of blocks on the card, bytes that rays need for them, and the triangles those meet.
    pub fn weight(&self) -> [u64; 3] {
        self.blocks.weight()
    }

    /// A hairstyle, without its materials: those come with every [`Hair`].
    pub fn hair(&mut self, gpu: &mut Gpu, name: &str, hair: &pack::Hair) -> Result<HairId> {
        let (shape, staging) = hair::Shape::pack(&gpu.maker(), name, hair, hair::Initial::Full)?;
        let id = self.hairs.shape(&mut self.truck, shape, staging);
        self.unload_when_full(gpu)?;
        Ok(id)
    }

    /// Let the points of a body give way under what is worn over it, each from 0 to 255. Nothing lets all of them stand again.
    pub fn tuck(&mut self, gpu: &Gpu, id: ShapeId, much: &[u8]) -> Result<()> {
        let entry = self.shapes[id.0 as usize].as_mut().context("a shape")?;
        let count = entry.shape().context("blocks wear nothing")?.count;
        ensure!(much.is_empty() || much.len() == count as usize, "{} numbers for {count} points", much.len());
        entry.tuck = if much.is_empty() { None } else { Some(self.truck.bytes(gpu, "tuck", much)?) };
        Ok(())
    }

    /// Tell where the flesh below each point of a body is, for a [`Frame::flesh`] that gives way in the right direction. [`cores`] works that out.
    pub fn flesh(&mut self, gpu: &Gpu, id: ShapeId, cores: &[Vec3]) -> Result<()> {
        let entry = self.shapes[id.0 as usize].as_mut().context("a shape")?;
        let count = entry.shape().context("blocks have no flesh")?.count;
        ensure!(cores.len() == count as usize && cores.iter().all(|it| it.is_finite()), "{} cores for {count} points", cores.len());
        entry.cores = Some(self.truck.bytes(gpu, "cores", bytemuck::cast_slice(cores))?);
        Ok(())
    }

    /// Hang a shape on a cage. `ties` has ten bytes for each of its points, see `heaven_asset::pack::Tie`.
    pub fn hang(&mut self, gpu: &Gpu, id: ShapeId, ties: &[u8]) -> Result<()> {
        let entry = self.shapes[id.0 as usize].as_mut().context("a shape")?;
        let count = entry.shape().context("blocks never swing")?.count;
        ensure!(ties.len() == count as usize * 10, "{} bytes do not tie {count} points", ties.len());
        entry.ties = Some(self.truck.bytes(gpu, "ties", ties)?);
        entry.cage = ties
            .chunks_exact(10)
            .flat_map(|tie| (0..3).filter(|at| tie[6 + at] > 0).map(|at| usize::from(u16::from_le_bytes([tie[2 * at], tie[2 * at + 1]])) + 1))
            .max()
            .unwrap_or(0);
        Ok(())
    }

    /// Bytes that go to the card with the next picture.
    pub fn waits(&self) -> u64 {
        self.truck.size + self.unlit.truck.size
    }

    /// For whoever loads much at once, without a picture in between.
    pub fn unload_when_full(&mut self, gpu: &mut Gpu) -> Result<()> {
        if self.truck.full() {
            self.truck.unload(gpu)?;
        }
        if self.unlit.truck.full() {
            self.unlit.truck.unload(gpu)?;
        }
        Ok(())
    }

    /// What rays may hit without asking the texture first. Nothing for a part that is hidden or as clear as water.
    fn solid(&self, materials: &[MaterialId]) -> Vec<Option<bool>> {
        materials
            .iter()
            .map(|id| &self.materials[id.0 as usize])
            .map(|it| (it.kind != "hidden" && !it.clear && !it.film).then(|| !it.textures.contains_key("alpha") && it.kind != VEIL))
            .collect()
    }

    /// The same for somebody's body or clothes. A piece of the wardrobe library has no materials of its own, only those that somebody
    /// chose for it.
    fn worn(&self, thing: &Thing) -> Vec<Option<bool>> {
        match self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref) {
            Some(entry) if thing.materials.is_empty() => self.solid(&entry.materials),
            _ => self.solid(&thing.materials),
        }
    }

    /// Everything that was loaded goes to the card, and rays learn about it. Without `patient` only what rays have to know waits
    /// for that, and the rest goes along with the picture.
    fn arrive(&mut self, gpu: &mut Gpu, passes: &Passes, patient: bool) -> Result<()> {
        let new: Vec<usize> = self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, it)| it.as_ref().and_then(Entry::shape).is_some_and(|it| it.influences == 0 && it.accel.is_none()))
            .map(|(index, _)| index)
            .collect();
        if patient || !new.is_empty() {
            self.truck.unload(gpu)?;
        }
        for some in new.chunks(32) {
            let made = gpu.once(|cmd| {
                let mut made = Vec::new();
                for index in some {
                    let entry = self.shapes[*index].as_ref().context("a shape")?;
                    let solid = self.solid(&entry.materials);
                    let shape = entry.shape().context("a shape")?;
                    made.push(cmd.accel("rays", &shape.triangles(shape.points, &solid), false)?);
                }
                Ok(made)
            })?;
            for (index, accel) in some.iter().zip(made) {
                if let Some(Entry { kind: Kind::Shape(shape), .. }) = &mut self.shapes[*index] {
                    shape.accel = Some(accel);
                }
            }
        }
        if let Some(names) = self.kinds.defines() {
            let mut defs: Vec<(&str, &str)> = names.iter().map(|it| (it.as_str(), "1")).collect();
            passes.gather.set_defines(&defs);
            passes.shade.set_defines(&defs);
            passes.hung.set_defines(&defs);
            defs.push(("GLASS", "1"));
            passes.panes.set_defines(&defs);
        }
        Ok(())
    }

    fn stale(&self) -> bool {
        !self.stale_materials.is_empty() || !self.stale_textures.is_empty()
    }

    /// The bytes of `all` materials, or only of those that the card does not know yet.
    fn packed_materials(&self, all: bool) -> Result<Vec<(usize, [u8; looks::BYTES])>> {
        let stale = |index: usize, it: &pack::Material| {
            self.stale_materials.contains(&MaterialId(index as u32)) || it.textures.values().any(|name| self.stale_textures.contains(name))
        };
        let mut out = Vec::new();
        for (index, material) in self.materials.iter().enumerate().filter(|(index, it)| all || stale(*index, it)) {
            let (bytes, strange) = self.looks.bytes(material, |name| self.textures.get(name).map(|it| it.sampled))?;
            if !strange.is_empty() && cfg!(debug_assertions) {
                eprintln!("the look {} does not know {}", material.kind, strange.join(", "));
            }
            out.push((index, bytes));
        }
        Ok(out)
    }

    /// Tell the card what changed about the materials. They stay in one buffer until it is too small. It changes between two
    /// pictures on the card itself, because the last one may still read it.
    fn dress(&mut self, cmd: &mut Cmd) -> Result<()> {
        if self.material_buffer.is_some() && !self.stale() {
            return Ok(());
        }
        // When something goes wrong halfway there is no buffer, and the next picture tells the card everything again.
        let kept = self.material_buffer.take().filter(|it| (self.materials.len() * looks::BYTES) as u64 <= it.size);
        let packed = self.packed_materials(kept.is_none())?;
        let buffer = match kept {
            Some(it) => it,
            None => cmd.gpu.buffer("materials", (self.materials.len().next_power_of_two() * looks::BYTES) as u64, Reach::Card)?,
        };
        for run in packed.chunk_by(|a, b| a.0 + 1 == b.0) {
            let bytes: Vec<_> = run.iter().map(|it| it.1).collect();
            cmd.write(bytes.as_flattened(), &buffer, (run[0].0 * looks::BYTES) as u64)?;
        }
        cmd.after();
        self.material_buffer = Some(buffer);
        self.stale_materials.clear();
        self.stale_textures.clear();
        Ok(())
    }

    /// Take over shaders that changed on disk. Says whether the picture may look different.
    pub fn refresh(&mut self, gpu: &Gpu) -> Result<bool> {
        own(&self.folder)?;
        let looks = Looks::read_all(&look_dirs(&self.folder, &self.extra_shaders))?;
        if looks.switch() != self.looks.switch() || !self.materials.iter().all(|it| looks.bytes(it, |_| None).ok() == self.looks.bytes(it, |_| None).ok()) {
            if let Some(dir) = &self.generated_dir {
                write_kinds(dir, &looks)?;
            }
            self.looks = looks;
            self.stale_materials.extend((0..self.materials.len() as u32).map(MaterialId));
        }
        let changed = self.shaders.refresh(gpu);
        // Somebody can write all of it while the shaders compile, and then this program has the wrong ones already.
        self.foreign = own(&self.folder).is_err();
        Ok(changed? || (self.tracing.is_some() && self.stale()))
    }

    /// Pre-initialize the tracing state, hair shaders, and DLSS network ahead of the first frame
    /// (for example while an external scene preparation step runs in parallel).
    pub fn warm_trace(&mut self, gpu: &mut Gpu, with_lens: bool) -> Result<()> {
        let _span = heaven_asset::trace::span("render", "render.warm_trace");
        if self.tracing.is_none() {
            {
                let _s = heaven_asset::trace::span("render", "render.hairs_prepare");
                self.hairs.prepare(gpu, &mut self.shaders)?;
            }
            self.tracing = Some(Box::new(Tracing::new_with_lens(gpu, &mut self.shaders, &self.assets, self.size, self.settle, with_lens)?));
        }
        if matches!(self.settle, Settle::Network(_)) && self.network.is_none() && self.alone.is_none() {
            let _s = heaven_asset::trace::span("render", "render.dlss_new");
            match dlss::Dlss::new(gpu) {
                Ok(mut network) => {
                    network.preset = self.dlss_preset as u32;
                    if let Some(trace) = &self.tracing {
                        trace.passes.repaint.ensure(gpu)?;
                    }
                    self.network = Some(network);
                }
                Err(why) => self.alone = Some(format!("{why:#}")),
            }
        }
        Ok(())
    }

    /// Register the smoke pipelines lazily so they compile alongside the main trace passes instead of stalling serially before the first draw.
    pub fn prepare_smoke(&mut self, gpu: &Gpu) -> Result<()> {
        self.smokes.register_lazy(gpu, &mut self.shaders)
    }

    /// Write the compiled shaders into a folder for a packed game, also those for a card without the network.
    pub fn pack(&mut self, gpu: &mut Gpu, to: &Path) -> Result<()> {
        // Packed games must include every look so any scene or walk works.
        let compiled;
        let passes = if let Some(trace) = &self.tracing {
            &trace.passes
        } else {
            compiled = compile(gpu, &mut self.shaders)?;
            &compiled
        };
        passes.gather.set_defines(&[]);
        passes.shade.set_defines(&[]);
        passes.hung.set_defines(&[]);
        passes.panes.set_defines(&[("GLASS", "1")]);
        self.hairs.prepare(gpu, &mut self.shaders)?;
        if self.own.is_none() {
            self.own = Some(self.shaders.compute_together(gpu, own::Own::new)?);
        }
        self.prepare_smoke(gpu)?;
        self.beds.prepare_passes(gpu, &mut self.shaders)?;
        self.skies.pack(gpu, &mut self.shaders)?;
        self.billows.pack(gpu, &mut self.shaders)?;
        if self.nv12.is_none() {
            self.nv12 = Some(self.shaders.compute(gpu, "nv12.slang", "nv12", &[])?);
        }
        self.shaders.pack(to)
    }

    // ---- strokes ----

    /// Write with these from now on. Whoever lays out words by itself, without a card, gives a copy of its own fonts here.
    pub fn wear_fonts(&mut self, fonts: Fonts) {
        self.words.wear(fonts);
    }

    /// A picture for [`Fill::Image`]. It goes to the card along with the next one that is drawn, and nobody waits for that.
    pub fn image(&mut self, gpu: &Gpu, picture: &Picture) -> Result<ImageId> {
        self.words.image(gpu, picture)
    }

    /// One reusable picture without mips, initially zero. Drop it with [`Self::drop_image`].
    pub fn plane(&mut self, gpu: &Gpu, size: [u32; 2], plane: Plane) -> Result<ImageId> {
        self.words.plane(gpu, size, plane)
    }

    /// Queue a complete plane for the next draw. Later updates before that draw replace this one.
    pub fn update_texture(&mut self, id: ImageId, texels: &[u8]) -> Result<()> {
        self.words.update_texture(id, texels)
    }

    /// An empty picture that strokes are drawn into, by [`Frame::canvases`] or [`Renderer::draw_canvas`].
    pub fn canvas(&mut self, gpu: &Gpu, size: [u32; 2]) -> Result<ImageId> {
        self.words.canvas(gpu, size)
    }

    /// Give its memory back. A stroke that still asks for it shows nothing, and so does a material that wears it.
    pub fn drop_image(&mut self, id: ImageId) {
        if let Some(image) = self.words.found(id) {
            self.stale_textures.extend(self.textures.extract_if(|_, it| Arc::ptr_eq(it, image)).map(|(name, _)| name));
        }
        self.words.drop_image(id);
    }

    /// Let materials use a picture or a canvas as the texture `name`. What is drawn into it later shows without asking again.
    pub fn name_image(&mut self, name: &str, id: ImageId) -> Result<()> {
        let image = self.words.found(id).context("a picture that is not there")?;
        ensure!(image.kind.format == vk::Format::R8G8B8A8_SRGB, "materials need RGBA");
        self.sharpener.forget(name);
        self.textures.insert(name.into(), image.clone());
        self.stale_textures.insert(name.into());
        Ok(())
    }

    /// A fragment shader for [`Stroke::Own`], from one of the shader folders. It is told what is wrong with it like any other shader,
    /// and [`Renderer::refresh`] takes over what changed in it.
    pub fn pass(&mut self, gpu: &Gpu, file: &str) -> Result<PassId> {
        self.words.pass(gpu, &mut self.shaders, file)
    }

    /// Draw into a canvas now, and wait for nothing. What a frame shows is better in [`Frame::canvases`], which goes along with it.
    pub fn draw_canvas(&mut self, gpu: &mut Gpu, id: ImageId, strokes: &[Stroke]) -> Result<Vec<Timing>> {
        let (mut cmd, timings) = gpu.begin()?;
        let drawn = self.words.arrive(&mut cmd).and_then(|()| {
            cmd.mark("before");
            self.words.draw_canvas(&mut cmd, id, strokes)
        });
        cmd.mark("canvases");
        gpu.submit(None, None)?;
        drawn?;
        gpu.mistake()?;
        Ok(timings)
    }

    /// A picture or a canvas as bytes, four a pixel, rows from the top. The colour is multiplied by the alpha, as in [`Picture`].
    pub fn read_image(&mut self, gpu: &mut Gpu, id: ImageId) -> Result<Vec<u8>> {
        let image = self.words.found(id).context("a picture that is not there")?.clone();
        ensure!(image.kind.format == vk::Format::R8G8B8A8_SRGB, "read_image needs RGBA");
        let size = u64::from(image.width()) * u64::from(image.height()) * 4;
        let buffer = gpu.buffer("back", size, Reach::Read)?;
        gpu.once(|cmd| {
            self.words.arrive(cmd)?;
            cmd.save(&image, &buffer);
            cmd.after();
            Ok(())
        })?;
        Ok(buffer.read()[..size as usize].to_vec())
    }

    // ---- a picture ----

    /// Draw one moment. The picture stays valid until the next one.
    pub fn draw(&mut self, gpu: &mut Gpu, frame: &Frame) -> Result<(&Image, Vec<Timing>)> {
        if self.foreign {
            own(&self.folder)?;
        }
        self.readbacks.check(&self.words, &self.out, &frame.readbacks)?;
        if self.readbacks.format() == ReadbackFormat::Nv12 && !frame.readbacks.is_empty() && self.nv12.is_none() {
            self.nv12 = Some(self.shaders.compute(gpu, "nv12.slang", "nv12", &[])?);
        }
        if self.behind.as_ref().is_some_and(|it| it.done.is_none() && it.size != self.size) {
            self.behind = Some(Behind::new(gpu, self.size)?);
        }
        let timings = if matches!(frame.base, Base::Trace) {
            let mut trace = match self.tracing.take() {
                Some(trace) => trace,
                None => {
                    {
                        let _s = heaven_asset::trace::span("render", "render.hairs_prepare");
                        self.hairs.prepare(gpu, &mut self.shaders)?;
                    }
                    Box::new(Tracing::new(gpu, &mut self.shaders, &self.assets, self.size, self.settle, &frame.camera)?)
                }
            };
            let result = self.trace(gpu, frame, &mut trace);
            self.tracing = Some(trace);
            result?
        } else {
            self.compose(gpu, frame)?
        };
        gpu.mistake()?;
        Ok((&self.out, timings))
    }

    /// The same submission carries the uploads and the ordered canvas jobs, whatever the base.
    fn begin_picture(&mut self, cmd: &mut Cmd, frame: &Frame, canvases: &[Canvas]) -> Result<()> {
        self.words.arrive(cmd)?;
        self.unlit.prepare(cmd, frame, self.size, &self.words)?;
        for canvas in canvases {
            if let Some(scene) = frame.canvas_scenes.get(&canvas.image) {
                let image = self.words.canvas_image(canvas.image)?.clone();
                self.unlit.draw(cmd, &image, scene, &self.words)?;
                self.words.draw(cmd, &image, &canvas.strokes, Blending::Light)?;
                cmd.smaller(&image);
            } else {
                self.words.draw_canvas(cmd, canvas.image, &canvas.strokes)?;
            }
        }
        if !canvases.is_empty() {
            cmd.mark("canvases");
        }
        Ok(())
    }

    /// Copy on the first overwrite. Tracing without strokes and immediately tracing again needs no copy.
    fn preserve(&mut self, cmd: &mut Cmd) -> Result<()> {
        if self.pristine {
            if self.saved.is_none() {
                let kind = ImageKind::texture(self.out.kind.format, self.size[0], self.size[1], 1);
                self.saved = Some(cmd.image("last trace", kind)?);
            }
            cmd.copy_picture(&self.out, self.saved.as_ref().context("missing trace copy")?);
            cmd.after();
            self.pristine = false;
        }
        Ok(())
    }

    fn compose(&mut self, gpu: &mut Gpu, frame: &Frame) -> Result<Vec<Timing>> {
        let (mut cmd, timings) = gpu.begin()?;
        let written = (|| {
            self.begin_picture(&mut cmd, frame, &frame.canvases)?;
            if !matches!(frame.base, Base::Keep) {
                self.preserve(&mut cmd)?;
            }
            match &frame.base {
                Base::Keep if self.pristine => {}
                Base::Keep => match &self.saved {
                    Some(image) => cmd.copy_picture(image, &self.out),
                    None => cmd.clear(&self.out, [0.0, 0.0, 0.0, 1.0]),
                },
                Base::Clear(ink) => cmd.clear(&self.out, *ink),
                Base::Unlit(scene) => self.unlit.draw(&mut cmd, &self.out, scene, &self.words)?,
                Base::Trace => unreachable!(),
            }
            cmd.after();
            cmd.mark(match frame.base {
                Base::Keep => "keep",
                Base::Clear(_) => "clear",
                _ => "unlit",
            });
            self.photo(&mut cmd);
            self.overlay(&mut cmd, frame)
        })();
        let done = gpu.submit(None, None)?;
        self.submitted(done, frame, written.is_ok());
        written?;
        Ok(timings)
    }

    fn photo(&mut self, cmd: &mut Cmd) {
        if let Some(it) = self.behind.as_mut().filter(|it| it.done.is_none()) {
            cmd.save(&self.out, &it.back);
            cmd.after();
            it.done = Some(u64::MAX);
        }
    }

    fn overlay(&mut self, cmd: &mut Cmd, frame: &Frame) -> Result<()> {
        if !frame.words.is_empty() {
            self.preserve(cmd)?;
            self.words.draw(cmd, &self.out, &frame.words, frame.blending)?;
            cmd.mark("words");
        }
        self.readbacks.record(cmd, &self.words, &self.out, self.nv12.as_deref(), &frame.readbacks);
        Ok(())
    }

    fn submitted(&mut self, done: u64, frame: &Frame, presented: bool) {
        if let Some(it) = self.behind.as_mut().filter(|it| it.done == Some(u64::MAX)) {
            it.done = Some(done);
        }
        if presented {
            self.readbacks.submitted(frame.readbacks.len(), done);
        }
    }

    fn trace(&mut self, gpu: &mut Gpu, frame: &Frame, trace: &mut Tracing) -> Result<Vec<Timing>> {
        heaven_asset::trace::count(heaven_asset::trace::Metric::DrawCall);
        let _span_trace = heaven_asset::trace::span("render", "render.trace");
        if matches!(self.settle, Settle::Network(_)) && self.network.is_none() && self.alone.is_none() {
            let _s = heaven_asset::trace::span("render", "render.dlss_new");
            match dlss::Dlss::new(gpu) {
                Ok(mut network) => {
                    network.preset = self.dlss_preset as u32;
                    // The first repaint can be in the middle of a shot. Compile its pass at startup.
                    trace.passes.repaint.ensure(gpu)?;
                    self.network = Some(network);
                }
                Err(why) => self.alone = Some(format!("{why:#}")),
            }
        }
        self.turned = self.turn_to(frame);
        self.cut = frame.cut && self.turned.is_none();
        self.arrive(gpu, &trace.passes, self.cut || self.fresh)?;
        // Another hour at once is a cut for the light: the sky, everything that bounced, and what the eye got used to.
        self.fresh |= std::mem::replace(&mut self.jumps, frame.jumps) != frame.jumps;
        let used = [frame.outside.is_some(), !frame.smoke.is_empty(), frame.next.is_some() || !frame.leaving.is_empty()];
        for (idle, used) in self.idle.iter_mut().zip(used) {
            *idle = if used { 0 } else { idle.saturating_add(1) };
        }
        if self.idle[0] == RESTS {
            self.skies.rest();
        }
        if self.idle[1] == RESTS {
            self.smokes.rest();
        }
        if self.idle[2] == RESTS {
            self.aside.rest();
        }
        let begins = self.cut || self.fresh;
        let jumps = begins || self.leaps(&frame.camera);
        if jumps || self.turned.is_some() || self.number % LOOK_ROUND == 0 {
            self.look_round(frame);
        }
        if jumps {
            let _span_jump = heaven_asset::trace::span("render", "render.cut_probe");
            let before = self.view;
            // The first picture after a cut is only there to say what is in it. What the last ones saw has to be read before that:
            // it says nothing about this place, and as long as it lies there nobody can write.
            gpu.idle();
            // Drain old wishes and any in-flight texture transfers before the cut probe frame runs.
            self.heed(gpu, frame, trace, false)?;
            let (sharpener, textures) = (&mut self.sharpener, &mut self.textures);
            let number = self.number;
            self.stale_textures.extend(gpu.once(|cmd| {
                let new = sharpener.arrive(cmd, number, true, textures)?;
                cmd.after();
                Ok(new)
            })?);
            self.blocks.blind();
            {
                let _s = heaven_asset::trace::span("render", "render.cut_probe_bring");
                self.bring(gpu, frame)?;
            }
            let way = match self.settle {
                Settle::Network(quality) if self.network.is_some() => Way::Network(quality),
                Settle::Network(quality) | Settle::Own(quality) => Way::Own(quality),
                Settle::Patience(_) => Way::Patience(0, 1),
            };
            {
                let _s = heaven_asset::trace::span("render", "render.cut_probe_once");
                self.once(gpu, frame, trace, way, &frame.canvases, true)?;
            }
            gpu.idle();
            self.heed(gpu, frame, trace, true)?;
            self.blocks.forget_the_last();
            let (sharpener, textures) = (&mut self.sharpener, &mut self.textures);
            let number = self.number;
            {
                let _s = heaven_asset::trace::span("render", "render.cut_probe_sharpener");
                self.stale_textures.extend(gpu.once(|cmd| {
                    let new = sharpener.arrive(cmd, number, true, textures)?;
                    cmd.after();
                    Ok(new)
                })?);
            }
            // The next one begins again as well. From one shot to the next the light in the room stays, see `looks_new`.
            self.fresh = begins;
            self.view = before;
        }
        self.heed(gpu, frame, trace, true)?;
        {
            let _s = heaven_asset::trace::span("render", "render.bring");
            self.bring(gpu, frame)?;
        }
        // The cut probe already drew the canvases. Replaying a chain of jobs could change its result.
        let canvases = if jumps { &[][..] } else { &frame.canvases };
        let timings = match self.settle {
            Settle::Network(quality) if self.network.is_some() => self.once(gpu, frame, trace, Way::Network(quality), canvases, false)?,
            Settle::Network(quality) | Settle::Own(quality) => self.once(gpu, frame, trace, Way::Own(quality), canvases, false)?,
            Settle::Patience(count) => {
                let mut timings = Vec::new();
                for turn in 0..count.max(1) {
                    timings = self.once(gpu, frame, trace, Way::Patience(turn, count.max(1)), canvases, false)?;
                }
                timings
            }
        };
        // The history that is not on the screen hears of every change later, also of one that a cut hides here.
        self.aside.note(self.number, &self.repainted);
        if !jumps && matches!(self.settle, Settle::Network(_)) && self.network.is_some() {
            self.recent.retain(|_, (_, left)| {
                *left -= 1;
                *left > 0
            });
            // What the history missed is older than what changed now, so that comes last and stays.
            for (id, paint) in self.repainted.drain().chain(self.missed.drain()) {
                self.recent.insert(id, (paint, 7));
            }
        } else {
            self.recent.clear();
            self.repainted.clear();
            self.missed.clear();
        }
        Ok(timings)
    }

    /// The commands of the last picture were written, and nothing waited for them. Call this before reading the picture.
    pub fn wait(&self, gpu: &Gpu) {
        gpu.idle();
    }

    /// Send for what the last pictures would have liked to have.
    /// Without `sharpen` no texture is sent for, because they were about another place.
    fn heed(&mut self, gpu: &Gpu, frame: &Frame, trace: &mut Tracing, sharpen: bool) -> Result<()> {
        let mut out = Ok(());
        let spread = self.spread(&frame.camera);
        // A hole is part of a shape, and the sky is read without a pixel that asks for it.
        let holes: HashSet<&str> = self.materials.iter().filter_map(|it| it.textures.get("alpha")).map(String::as_str).chain(frame.dome.as_deref()).collect();
        trace.wishes.read(gpu, |number, textures, blocks, open, cells_used, clusters| {
            if clusters > MOST_CLUSTERS && trace.crowded <= MOST_CLUSTERS {
                heaven_asset::trail::lost(format!("a picture has room for {MOST_CLUSTERS} clusters and wanted {clusters}, so something in it is missing"));
            }
            trace.crowded = trace.crowded.max(clusters);
            self.skies.saw(open);
            self.blocks.saw(number, blocks);
            if cells_used > 0 {
                trace.cells_used = cells_used;
            }
            if sharpen {
                let sent = self.sharpener.follow(number, textures, &self.textures, |name| holes.contains(name), spread, frame.hides);
                if out.is_ok() {
                    out = sent;
                }
            }
        });
        out
    }

    /// How much of a texture a pixel covers for each metre that it is away, with textures that cover one metre.
    fn spread(&self, camera: &Camera) -> f32 {
        2.0 * (camera.width / 2.0).tan() / self.size[0] as f32 * SHARP
    }

    /// See who is how near, for the textures that they wear.
    fn look_round(&mut self, frame: &Frame) {
        self.sharpener.look_round();
        self.placed.resize(self.materials.len(), false);
        for hair in &frame.hair {
            for look in &hair.looks {
                self.place(look.material);
            }
        }
        for thing in &frame.things {
            let Some(entry) = self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref) else { continue };
            let materials = if thing.materials.is_empty() { &entry.materials } else { &thing.materials };
            let worn = entry
                .shape()
                .zip(thing.bend)
                .and_then(|(shape, bend)| Some((shape, frame.bones.get(bend.first as usize..bend.first as usize + shape.bones as usize)?)));
            let Some((shape, bones)) = worn else {
                for id in materials.clone() {
                    self.place(id);
                }
                continue;
            };
            // Some of her bones say about where she is, and she may come nearer until somebody looks round again.
            let far =
                bones.iter().step_by((bones.len() / 8).max(1)).map(|it| it.transform_point3(shape.middle).distance(frame.camera.eye)).fold(f32::MAX, f32::min);
            let far = (far - shape.radius - 1.0).max(0.1);
            for (part, id) in shape.parts.iter().zip(materials) {
                for name in self.materials[id.0 as usize].textures.values() {
                    self.sharpener.worn(name, part.span, far);
                }
            }
        }
    }

    /// Its textures are on something else than a person.
    fn place(&mut self, id: MaterialId) {
        if !std::mem::replace(&mut self.placed[id.0 as usize], true) {
            for name in self.materials[id.0 as usize].textures.values() {
                self.sharpener.stays(name);
            }
        }
    }

    fn eye(&self, camera: &Camera) -> Eye {
        Eye { at: camera.eye, pixel: 2.0 * (camera.width / 2.0).tan() / self.size[0] as f32 }
    }

    /// The next shot, when this renderer can get ready for it. In the open the eye has to get used to the light there first, and only a
    /// cut that begins anew sees to that. The patches of soft ground are chosen for one eye.
    fn next<'a>(&self, frame: &'a Frame) -> Option<&'a Next> {
        frame.next.as_ref().filter(|_| matches!(self.settle, Settle::Network(_)) && self.network.is_some() && frame.outside.is_none() && frame.soft.is_empty())
    }

    /// Go on with the history of the other camera, when that stands where this picture suddenly is. Returns the last picture in it.
    fn turn_to(&mut self, frame: &Frame) -> Option<u64> {
        let stays = !self.fresh && self.jumps == frame.jumps && matches!(self.settle, Settle::Network(_)) && frame.outside.is_none() && frame.soft.is_empty();
        if !stays || !(frame.cut || self.leaps(&frame.camera)) {
            return None;
        }
        let network = self.network.as_mut()?;
        let shown = self.view.map(|view| aside::Past { view, number: self.number });
        let (past, missed) = self.aside.turn_to(&frame.camera, self.number + 1, shown)?;
        network.swap();
        self.missed = missed;
        self.view = Some(past.view);
        Some(past.number)
    }

    /// See to it that every block has what this picture needs. After a cut that is worth a wait, and so is something of which
    /// there is nothing yet. Else it comes when it comes.
    fn bring(&mut self, gpu: &mut Gpu, frame: &Frame) -> Result<()> {
        let eyes = [Some(&frame.camera), self.next(frame).map(|it| &it.camera)].map(|it| it.map(|it| self.eye(it)));
        // A cut also hides the moment it takes to bring what is seen from the new place.
        let mut patient = self.cut || self.fresh || self.leaps(&frame.camera);
        let number = self.number + 1;
        loop {
            for thing in &frame.things {
                if let Some(Some(Entry { kind: Kind::Blocks(index), .. })) = self.shapes.get(thing.shape.0 as usize) {
                    let over = |min, max| !frame.soft.is_empty() && bed::Beds::is_over(&frame.soft, thing.id, &thing.place, min, max);
                    for eye in eyes.iter().flatten() {
                        patient |= self.blocks.want(*index, &thing.place, eye, number, over);
                    }
                }
            }
            self.blocks.short = false;
            if self.blocks.fits(number) {
                self.blocks.fetch(number, patient)?;
                let mut more = patient;
                while more && !self.blocks.short {
                    let blocks = &mut self.blocks;
                    more = gpu.once(|cmd| {
                        let more = blocks.arrive(cmd, number, true)?;
                        cmd.after();
                        Ok(more)
                    })? || self.blocks.has_heavy();
                    more |= self.blocks.fetch(number, true)? || self.blocks.is_busy();
                }
                if !self.blocks.short {
                    return Ok(());
                }
            }
            self.blocks.forget(number);
        }
    }

    /// Whether the camera is suddenly somewhere else, as at a cut from one shot to the next. Nobody walks, rides or turns that
    /// far from one picture to the next, and what the last one saw says nothing about this one.
    fn leaps(&self, camera: &Camera) -> bool {
        self.view.is_some_and(|it| far_from(&it, camera))
    }

    fn once(&mut self, gpu: &mut Gpu, frame: &Frame, trace: &mut Tracing, way: Way, canvases: &[Canvas], probe: bool) -> Result<Vec<Timing>> {
        let (share, patience) = match way {
            Way::Network(quality) | Way::Own(quality) => (quality.share(), None),
            Way::Patience(turn, count) => (1.0, Some((turn, count))),
        };
        let small = self.size.map(|it| ((it as f32 * share).round() as u32).max(8));
        // Room for the lens of the next shot comes before the cut, and not in it.
        let next = self.next(frame).filter(|_| !probe);
        let want_lens = [Some(&frame.camera), next.map(|it| &it.camera)].into_iter().flatten().any(|it| Tracing::uses_lens(it, self.size));
        let drop_lens = !want_lens && trace.lens.is_some() && (self.cut || self.fresh || self.leaps(&frame.camera));
        if trace.pictures.size != small || (want_lens && trace.lens.is_none()) || drop_lens {
            let resized = trace.pictures.size != small;
            let (pictures, clean, bloom, smoke_half, lens) = transient(gpu, small, self.size, want_lens)?;
            (trace.pictures, trace.clean, trace.bloom, trace.smoke_half, trace.lens) = (pictures, clean, bloom, smoke_half, lens);
            self.fresh |= resized;
        }
        if patience.is_some() && trace.sum.is_none() {
            trace.sum = Some(gpu.image("sum", ImageKind::work(vk::Format::R32G32B32A32_SFLOAT, self.size[0], self.size[1]))?);
        }
        if let Way::Own(_) = way {
            if self.own.is_none() {
                self.own = Some(self.shaders.compute_together(gpu, own::Own::new)?);
            }
            let own = self.own.as_mut().context("just made")?;
            own.fit(gpu, small, self.size, !frame.hazes.is_empty())?;
            self.fresh |= own.fresh;
        } else {
            let _s = heaven_asset::trace::span("render", "render.gather_shade_ensure");
            if !frame.smoke.is_empty() {
                self.smokes.register_lazy(gpu, &mut self.shaders)?;
            }
            let mut computes: Vec<&Compute> = vec![&trace.passes.gather, &trace.passes.shade];
            computes.extend(self.smokes.pass_refs());
            Shaders::ensure_all(gpu, &computes, &[&trace.passes.panes])?;
        }
        self.number += 1;
        let number = self.number;
        let cut = self.cut || self.fresh;
        let again = patience.is_some_and(|(turn, _)| turn > 0);
        // The light in the room stays what it was, and only what belongs to one view begins again.
        let looks_new = !again && (cut || self.leaps(&frame.camera));
        let repaint = !looks_new && patience.is_none() && !(self.repainted.is_empty() && self.missed.is_empty() && self.recent.is_empty());
        // Two pictures of the same second, or a jump in the story, say nothing about how fast it goes.
        let passed = Some(frame.seconds - self.seconds).filter(|it| (0.001..0.1).contains(it)).unwrap_or(1.0 / 60.0);
        self.seconds = frame.seconds;

        let camera = &frame.camera;
        let wide = (camera.width / 2.0).tan();
        // More different places for a smaller picture, because every pixel of the large one has to be seen at some point.
        let round = if patience.is_some() { u32::MAX } else { ((8.0 / (share * share)).ceil() as u32).max(16) };
        let jitter = |sample: u64| {
            let step = (sample % u64::from(round)) as u32 + 1;
            Vec2::new(halton(step, 2) - 0.5, halton(step, 3) - 0.5)
        };
        // Things on their way out of the picture are a layer of their own. Without the network nothing would take the noise out of that.
        let fades: Vec<_>;
        let (fades, leaving) = if matches!(way, Way::Network(_)) {
            (&frame.fades, &frame.leaving[..])
        } else if frame.leaving.is_empty() {
            (&frame.fades, &[][..])
        } else {
            fades = frame.leaving.iter().chain(&frame.fades).cloned().collect();
            (&fades, &[][..])
        };
        let layered = leaving.iter().any(|it| (1..255).contains(&frame::share(it.1)));
        let step = match next {
            // The other camera waits for that layer, because there is room for one of them.
            Some(_) if layered => {
                self.aside.lend();
                None
            }
            Some(next) => {
                if cut {
                    self.aside.forget();
                }
                Some(self.aside.step(&next.camera, number))
            }
            None => None,
        };
        let drawn = match (&step, next) {
            (Some(aside::Step::Draw), Some(next)) => {
                self.aside.samples = self.aside.samples.wrapping_add(1);
                let jitter = jitter(self.aside.samples.into());
                let since = self.aside.past().map(|it| number - it.number);
                Some(aside::Drawn { camera: next.camera, view: view_of(&next.camera, self.size, small, jitter), jitter, number, since })
            }
            _ => None,
        };
        let jitter = jitter(number);
        let view = view_of(camera, self.size, small, jitter);
        let before = self.view.filter(|_| !looks_new).unwrap_or(view);
        self.view = Some(view);

        ensure!(frame.soft.iter().all(|it| it.place.is_finite()), "ground that gives way lies nowhere");
        let patches = self.beds.take(gpu, &mut self.shaders, &frame.soft, number, !cut || again)?;
        let needed_top: usize = frame
            .things
            .iter()
            .map(|thing| match self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref) {
                Some(Entry { kind: Kind::Blocks(index), .. }) => self.blocks.meshes[*index].about.blocks.len() * 2,
                Some(_) => 1,
                None => 0,
            })
            .sum::<usize>()
            + patches;
        if needed_top > trace.top.most() as usize {
            let most = (needed_top as u32).next_power_of_two().min(MOST_THINGS);
            gpu.idle();
            trace.top = gpu.top(most, 0)?;
        }

        // One number that is none can keep the card busy for ever, and this is the last place where somebody can still say whose it was.
        ensure!(frame.bones.iter().all(|it| it.is_finite()), "a bone stands nowhere");
        // Cloth that tears itself apart gives every ray thousands of giant triangles to ask, which is as bad as no number at all.
        let torn = frame.shifts.iter().filter(|[from, to, _]| !(Vec3::from_slice(from).distance(Vec3::from_slice(to)) < TORN)).count();
        ensure!(torn == 0, "{torn} of {} points of cloth are torn away from their body", frame.shifts.len());
        ensure!(frame.things.iter().all(|it| it.place.is_finite()) && frame.hair.iter().all(|it| it.place.is_finite()), "a thing stands nowhere");
        ensure!(frame.lamps.iter().all(|it| it.at.is_finite() && it.power.is_finite() && it.ahead.is_finite()), "a lamp shines from nowhere");
        ensure!(camera.eye.is_finite() && camera.turn.is_finite() && camera.width > 0.0, "nobody looks from nowhere");

        let lamp_lists = self.lamps.ready(gpu, &frame.lamps, camera.eye)?;
        let present = !probe && patience.is_none_or(|(turn, count)| turn + 1 == count);
        let (mut cmd, timings) = gpu.begin()?;
        // Many things count as brought or built from here on, while the card only does so when this is handed in. So that
        // happens also when something goes wrong halfway.
        let written = (|| {
            self.truck.ride(&mut cmd);
            if step.is_some() || layered {
                self.aside.fit(&mut cmd, small)?;
            }
            if !again {
                self.begin_picture(&mut cmd, frame, canvases)?;
            }
            self.beds.send(&mut cmd)?;
            // Whoever is new gets a body of their own.
            for thing in &frame.things {
                if self.bends(thing) && self.bent.get(&thing.id).is_none_or(|it| it.shape != thing.shape || it.solid != self.worn(thing)) {
                    // Its file can be broken since the last picture, and then it is not there until somebody repairs that.
                    if self.shapes.get(thing.shape.0 as usize).is_some_and(Option::is_some) {
                        self.wake(&mut cmd, thing)?;
                    }
                }
            }
            let bones: Vec<[[f32; 4]; 3]> = frame.bones.iter().map(rows).collect();
            let bones_at = cmd.give(&bones)?;
            let shifts_at = cmd.give(&frame.shifts)?;
            let wrinkles_at = if frame.wrinkles.is_empty() { 0 } else { cmd.give(&frame.wrinkles)? };

            // Bend, and note where everything is.
            let mut things = vec![shared::Thing::default(); self.hairs.count(&frame.hair)];
            ensure!(things.len() <= hair::MOST_HAIRS, "{} pieces of hair are more than {}", things.len(), hair::MOST_HAIRS);
            let mut skins = HashMap::new();
            let mut parts = Vec::new();
            let mut standing = Vec::with_capacity(frame.things.len());
            let mut moved = Vec::new();
            // What rays have to follow of everybody, with all that she has on.
            let mut weights = HashMap::new();
            for thing in frame.things.iter().filter(|it| it.bend.is_some()) {
                let shape = self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref).and_then(Entry::shape);
                if let Some((shape, bent)) = shape.zip(self.bent.get(&thing.id)) {
                    *weights.entry(thing.id >> 20).or_insert(0) += shape.met(&bent.solid);
                }
            }
            let rebuilds = weights.values().sum::<u64>() * 2 / turns::REBUILT;
            // Who came last, in how many pictures rays follow her once, and in which of those.
            let (mut who, mut turns, mut followed) = ((u64::MAX, 1, 0), turns::Turns::default(), Followed::default());
            let mut keeps = Vec::new();
            let eye = self.eye(camera);
            let mut sights = vec![Sight::new(view, eye, fades, 0..1)];
            if let Some((drawn, next)) = drawn.as_ref().zip(next) {
                sights.push(Sight::new(drawn.view, self.eye(&next.camera), &next.fades, 0..256));
            }
            if layered {
                sights.push(Sight::new(view, eye, fades, 1..255));
            }
            // How much of a thing is gone for the next shot, where that is not as much as in this one.
            let mut other_fades = Vec::new();
            self.blocks.arrive(&mut cmd, number, false)?;
            self.stale_textures.extend(self.sharpener.arrive(&cmd, number, false, &mut self.textures)?);
            self.dress(&mut cmd)?;
            let wishes = trace.wishes.begin(&cmd);
            for thing in &frame.things {
                let Some(entry) = self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref) else { continue };
                let materials = if thing.materials.is_empty() { &entry.materials } else { &thing.materials };
                let veil = |id: &MaterialId| self.materials[id.0 as usize].kind == VEIL;
                // A stocking keeps no light from anything but the leg in it, and gather.slang knows about that.
                let clings = |id: &MaterialId| veil(id) && self.materials[id.0 as usize].values.get("around").is_some_and(|it| it[0] > 0.0);
                let mask = if thing.seen { shared::SEEN } else { 0 }
                    | if thing.shadow && !materials.iter().all(clings) { shared::SHADOWS } else { 0 }
                    | if thing.seen && materials.iter().any(veil) { shared::VEILS } else { 0 };
                let old = self
                    .before
                    .insert(thing.id, (thing.place, number))
                    .filter(|(_, last)| last + 1 == number && !cut || again)
                    .map_or(thing.place, |(place, _)| place);
                let shape = match &entry.kind {
                    Kind::Shape(shape) => shape,
                    Kind::Blocks(index) => {
                        // Her earrings go with her.
                        let mut fades = sights.iter().map(|it| it.gone(thing.id)).map(|gone| if gone > 0 { gone << shared::GONE | shared::HOLES } else { 0 });
                        let (fades, other) = (fades.next().unwrap_or(0), fades.next());
                        let left = frame::gone(leaving, thing.id);
                        let like = shared::Thing {
                            place: rows(&thing.place),
                            before: rows(&old),
                            flags: shared::BLOCK | if thing.person { shared::PERSON } else { 0 },
                            id: thing.id as u32,
                            ..Default::default()
                        };
                        if materials.iter().all(|id| self.materials[id.0 as usize].kind == "hidden") {
                            continue;
                        }
                        let kind = |id: MaterialId| {
                            let it = &self.materials[id.0 as usize];
                            (if it.textures.contains_key("alpha") { shared::HOLES } else { 0 }) | (if it.clear { shared::PANES } else { 0 })
                        };
                        let made_of = materials.iter().fold(thing.id, |sum, id| sum.rotate_left(7) ^ u64::from(id.0));
                        let beds = &mut self.beds;
                        let under: Vec<u32> = if beds.has(thing.id) {
                            let boxes = self.blocks.meshes[*index].about.blocks.iter();
                            boxes.map(|it| beds.over(thing.id, &thing.place, it.min.into(), it.max.into())).collect()
                        } else {
                            Vec::new()
                        };
                        self.blocks.stand(*index, &thing.place, &like, materials, &under, kind, |mut it, some, [accel, panes], (min, max), clusters| {
                            let index = things.len() as u32;
                            let middle = thing.place.transform_point3((min + max) / 2.0);
                            let radius = (max - min).length() / 2.0 * blocks::stretch(&thing.place);
                            let over = it.beds;
                            if over != 0 {
                                beds.under(over, index as usize, accel, &thing.place, (min, max), it.indices ^ made_of);
                            }
                            standing.push(if over != 0 { asks(accel, it.place, index, mask) } else { instance(accel, it.place, index, mask) });
                            if panes != 0 && thing.seen && frame.rain.is_some() {
                                standing.push(instance(panes, it.place, index, shared::ROOFS));
                            }
                            if let Some(other) = other.filter(|it| *it != fades) {
                                other_fades.push((index, it.flags | other));
                            }
                            it.flags |= fades | left << shared::LEAVES;
                            it.parts = parts.len() as u64;
                            parts.extend(some);
                            things.push(it);
                            for sight in sights.iter_mut().filter(|it| thing.seen && it.only.contains(&left) && inside(&it.view, middle, radius)) {
                                blocks::batches(index, clusters(&sight.eye), &mut sight.batches);
                            }
                        });
                        continue;
                    }
                };
                ensure!(materials.len() == shape.parts.len(), "a thing of {} parts got {} materials", shape.parts.len(), materials.len());
                let mut it = shared::Thing {
                    place: rows(&thing.place),
                    before: rows(&old),
                    points: shape.points,
                    old_points: shape.points,
                    frames: shape.frames,
                    uv: shape.uv,
                    uv1: shape.uv1,
                    colors: shape.colors,
                    rest: shape.points,
                    rest_frames: shape.frames,
                    wrinkles: 0,
                    indices: shape.indices,
                    parts: 0,
                    flags: if thing.person { shared::PERSON } else { 0 },
                    id: thing.id as u32,
                    hair: 0,
                    ..Default::default()
                };
                let gives = if self.bends(thing) { self.beds.gives(thing.id, &thing.place) } else { None };
                let bends = thing.bend.or(gives.is_some().then_some(Bend { first: 0, cage: None, wrinkles: None }));
                let accel = if let Some(bend) = bends {
                    ensure!(bend.first as usize + shape.bones as usize <= frame.bones.len(), "a body has fewer bones than its shape");
                    if let Some(first) = bend.wrinkles {
                        ensure!(first as usize + WRINKLES <= frame.wrinkles.len(), "a face points past the wrinkles of the frame");
                        it.wrinkles = wrinkles_at + u64::from(first) * 4;
                    }
                    let bent = self.bent.get_mut(&thing.id).context("a body")?;
                    let follows = bent.last + 1 == number && (!cut || again);
                    bent.last = number;
                    // Ground that nobody touches lies as it lay, and nothing has to follow it.
                    let bones = &bones[bend.first as usize..bend.first as usize + shape.bones as usize];
                    let flesh = frame.flesh.iter().find(|it| it.on == thing.id && !it.firm.is_empty());
                    let still = gives.as_ref().filter(|_| bend.cage.is_none() && flesh.is_none()).map(|it| {
                        bones.iter().fold(it.print ^ entry.tuck.as_ref().map_or(0, |it| it.address), |sum, it| sum.rotate_left(9) ^ bed::hash_of(it))
                    });
                    if gives.is_some() && bent.takes.is_none() {
                        bent.takes = Some(cmd.gpu.buffer("what gives way", u64::from(shape.count) * 4, Reach::Card)?);
                        bent.still = None;
                    }
                    let takes = bent.takes.as_ref().map_or(0, |it| it.address);
                    let rests = follows && still.is_some() && bent.still == still;
                    bent.still = still;
                    if rests {
                        // The other one is as old as the last change.
                        (it.points, it.old_points, it.frames) = (bent.points[bent.turn].address, bent.points[bent.turn].address, bent.frames.address);
                    } else {
                        (bent.turn, bent.moved) = (1 - bent.turn, number);
                    }
                    let (now, old) = (bent.points[bent.turn].address, bent.points[1 - bent.turn].address);
                    #[repr(C)]
                    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                    struct Deform {
                        from: [u64; 7],
                        ties: u64,
                        shifts: u64,
                        tuck: u64,
                        count: u32,
                        influences: u32,
                        over: u64,
                        press: u64,
                    }
                    let (ties, shifts) = match (bend.cage, &entry.ties) {
                        (Some(first), Some(ties)) => {
                            ensure!(first as usize + entry.cage <= frame.shifts.len(), "a cloth hangs on points that its cage does not have");
                            (ties.address, shifts_at + u64::from(first) * 48)
                        }
                        _ => (0, 0),
                    };
                    let first = bent.loose.as_ref().map_or(now, |it| it.address);
                    let over = match &gives {
                        Some(gives) if !rests => gives.over(&mut cmd, takes)?,
                        _ => 0,
                    };
                    let press = match flesh {
                        Some(flesh) => {
                            // What keeps cloth off the skin comes after this, and asks for them again.
                            if bent.loose.is_some() && bent.posed.is_none() {
                                bent.posed = Some(cmd.gpu.buffer("cores", u64::from(shape.count) * 12, Reach::Card)?);
                            }
                            let cores = [&entry.cores.as_deref(), &bent.posed.as_ref()].map(|it| it.map_or(0, |it| it.address));
                            self.sides.ready(&mut cmd, flesh, &thing.place, cores, number)?
                        }
                        None => 0,
                    };
                    if bent.loose.is_some() && !rests {
                        keeps.push(([first, bent.frames.address, shape.keeps, now], shape.cloth, press));
                    }
                    let push = Deform {
                        from: [shape.points, shape.frames, shape.joints, shape.weights, bones_at + u64::from(bend.first) * 48, first, bent.frames.address],
                        ties,
                        shifts,
                        tuck: entry.tuck.as_ref().map_or(0, |it| it.address),
                        count: shape.count,
                        influences: shape.influences,
                        over,
                        press,
                    };
                    if !rests {
                        cmd.compute(&trace.passes.deform, &push, [shape.count.div_ceil(64), 1, 1]);
                        (it.points, it.old_points, it.frames) = (now, if follows { old } else { now }, bent.frames.address);
                    }
                    it.flags |= shared::BENDS;
                    if let Some(gives) = &gives {
                        it.flags |= shared::GIVES;
                        it.beds = gives.bed;
                        it.block = takes;
                    }
                    // All that she has on goes along at once.
                    let her = thing.id >> 20;
                    if who.0 != her {
                        let middle = frame.bones.get(bend.first as usize).filter(|_| shape.bones > 0).unwrap_or(&thing.place).transform_point3(shape.middle);
                        let every = if frame.refit_each_frame || patience.is_some() { 1 } else { turns::every(middle.distance(eye.at)) };
                        who = (her, every, turns.take(every, weights.get(&her).copied().unwrap_or(0)));
                    }
                    let (_, every, first) = who;
                    followed.all += u64::from(mask != 0);
                    // Turns move when somebody comes nearer, and then nobody waits more than half as long again.
                    let met = rests && bent.met >= bent.moved;
                    if !follows || mask != 0 && !met && (number % every == first || number >= bent.met + every + every / 2) {
                        let triangles = shape.met(&bent.solid);
                        // Building from nothing costs much more than following, so there is a little of it in every picture. One waits
                        // for the next when others were first.
                        let fresh = !follows || number >= bent.built + turns::REBUILT && (followed.built == 0 || followed.built + triangles <= rebuilds);
                        if follows && gives.is_none() {
                            followed.waited = followed.waited.max(number - bent.met);
                        }
                        followed.shapes += 1;
                        followed.triangles += triangles;
                        bent.met = number;
                        if !follows {
                            // Whoever comes in together is not built again together.
                            bent.built = number + (thing.id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) % turns::REBUILT;
                        } else if fresh {
                            bent.built = number;
                        }
                        if fresh {
                            followed.built += triangles;
                        }
                        moved.push((thing.id, thing.shape, now, fresh));
                    }
                    bent.accel.address
                } else {
                    shape.accel.as_ref().context("rays do not know a shape yet")?.address
                };
                let index = things.len() as u32;
                // Triangles that are too large to give way get a patch over them.
                let ends = (shape.middle - shape.half, shape.middle + shape.half);
                let over = if bends.is_none() { self.beds.over(thing.id, &thing.place, ends.0, ends.1) } else { 0 };
                if over != 0 {
                    it.flags |= shared::UNDER;
                    it.beds = over;
                    let made_of = materials.iter().fold(thing.id, |sum, id| sum.rotate_left(7) ^ u64::from(id.0));
                    self.beds.under(over, index as usize, accel, &thing.place, ends, it.points ^ made_of);
                }
                standing.push(if over != 0 { asks(accel, it.place, index, mask) } else { instance(accel, it.place, index, mask) });
                it.parts = parts.len() as u64;
                let met = if thing.bend.is_some() { self.worn(thing) } else { self.solid(&entry.materials) };
                if shape.parts.iter().zip(&met).any(|(part, solid)| *solid == Some(true) && part.rays.is_some()) {
                    it.flags |= shared::COARSE;
                }
                parts.extend(shape.parts.iter().zip(materials).zip(met).map(|((part, material), solid)| shared::Part {
                    first: part.first,
                    material: material.0,
                    rays: part.met(solid)[0],
                    previous: 0,
                }));
                if let Some(other) = sights.get(1).filter(|other| other.gone(thing.id) != sights[0].gone(thing.id)) {
                    other_fades.push((index, it.flags | other.gone(thing.id) << shared::GONE));
                }
                let left = frame::gone(leaving, thing.id);
                it.flags |= sights[0].gone(thing.id) << shared::GONE | left << shared::LEAVES;
                if thing.seen {
                    let far = thing
                        .place
                        .transform_vector3(Vec3::X)
                        .length()
                        .max(thing.place.transform_vector3(Vec3::Y).length())
                        .max(thing.place.transform_vector3(Vec3::Z).length());
                    let middle = thing.place.transform_point3(shape.middle);
                    for sight in
                        sights.iter_mut().filter(|it| it.only.contains(&left) && (thing.bend.is_some() || inside(&it.view, middle, shape.radius * far)))
                    {
                        let gone = sight.gone(thing.id);
                        sight.draws.push((
                            index,
                            thing.shape,
                            materials
                                .iter()
                                .map(|id| match &self.materials[id.0 as usize] {
                                    it if it.kind == "hidden" => Draw::Never,
                                    // It leaves the same pixels out when she fades, see visible.slang.
                                    it if it.kind == VEIL => Draw::Veil,
                                    it if gone > 0 || over != 0 || it.textures.contains_key("alpha") => Draw::Holes,
                                    _ => Draw::Solid,
                                })
                                .collect::<Vec<_>>(),
                            frame.viewers.iter().any(|it| it.contains(&thing.id)),
                        ));
                    }
                }
                if frame.hair.is_empty() {
                    things.push(it);
                    continue;
                }
                skins.insert(
                    thing.id,
                    hair::Skin {
                        thing: index,
                        triangles: shape.parts.iter().map(|it| (it.first + it.count) / 3).max().unwrap_or(0),
                        indices: shape.indices,
                        rest: shape.points,
                        frames: shape.frames,
                    },
                );
                things.push(it);
            }
            self.followed = followed;
            let patient = cut || patience.is_some();
            self.beds.stand(&mut cmd, &eye, &view, patient, !cut || again, &mut things, &mut parts, &mut standing, shared::SEEN | shared::SHADOWS)?;
            let spread = 2.0 * wide / small[0] as f32;
            let ready = self.hairs.stand(
                &mut cmd,
                &frame.hair,
                number,
                cut && !again,
                camera.eye,
                spread,
                &mut things,
                &mut parts,
                |id| skins.get(&id).copied(),
                |id, place| self.before.insert(id, (place, number)).filter(|(_, last)| last + 1 == number && !cut || again).map_or(place, |(old, _)| old),
            )?;
            let [changed, slots] = if repaint {
                let fresh = self.missed.iter().chain(&self.repainted).map(|(id, paint)| (*id, paint, false));
                self.mark(&mut cmd, &mut parts, fresh.chain(self.recent.iter().map(|(id, (paint, _))| (*id, paint, true))))?
            } else {
                [0; 2]
            };
            let parts_at = cmd.give(&parts)?;
            for thing in &mut things {
                thing.parts = parts_at + thing.parts * size_of::<shared::Part>() as u64;
            }
            self.beds.make(&mut cmd, &mut things)?;
            cmd.after();
            if !keeps.is_empty() {
                #[repr(C)]
                #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                struct Keep {
                    from: [u64; 4],
                    count: u32,
                    spare: u32,
                    press: u64,
                }
                for (from, count, press) in keeps {
                    cmd.compute(&trace.passes.keep, &Keep { from, count, spare: 0, press }, [count.div_ceil(64), 1, 1]);
                }
                cmd.after();
            }
            cmd.mark("bend");
            let mut follow_items: Vec<_> = {
                let (shapes, bent) = (&self.shapes, &self.bent);
                moved
                    .iter()
                    .map(|&(id, shape, points, fresh)| -> Result<_> {
                        let entry = shapes[shape.0 as usize].as_ref().context("a shape")?;
                        Ok((&bent[&id].accel, entry.shape().context("a shape")?.triangles(points, &bent[&id].solid), fresh))
                    })
                    .collect::<Result<_>>()?
            };
            follow_items.extend(self.beds.follow());
            cmd.follow_all(&mut self.follow_scratch, &follow_items)?;
            cmd.after();
            cmd.stand(&trace.top, &standing)?;
            cmd.after();
            cmd.mark("rays");

            let mut lamps: Vec<_> = frame.lamps.iter().map(lamp).collect();
            for beam in &frame.beams {
                if let Some(lamp) = lamps.get_mut(*beam as usize) {
                    lamp.shadow |= shared::BEAM;
                }
            }
            let billows = if frame.smoke.is_empty() && frame.outside.is_none() { 0 } else { self.billows.ready(&mut cmd, &mut self.shaders)? };
            let smoke = self.smokes.ready(&mut cmd, &mut self.shaders, frame, &view, &trace.smoke_half, number, looks_new, billows)?;
            let open = if wishes == 0 { 0 } else { trace.wishes.open() };
            // First what the eye got used to, because the light of the day under a roof depends on that.
            let dims = if again { self.dims } else { self.skies.dims(frame.outside.as_ref(), passed, looks_new) };
            self.dims = dims;
            let outside = self.skies.ready(&mut cmd, &mut self.shaders, frame.outside.as_ref(), billows, open, cut && !again)?;

            // A table that is almost half full gets one twice as large, and takes along what it learned. When the card has no room for
            // that, the old one goes on and tries again later.
            if !(cut && !again) && trace.cells_used > trace.cells.count * 45 / 100 && trace.cells.count < MAX_CELLS && number >= trace.cells_wait {
                if let Ok(grown) = Cells::new(cmd.gpu, trace.cells.count * 2) {
                    cmd.fill(&grown.keys, 0);
                    cmd.fill(&grown.sums, 0);
                    cmd.fill(&grown.means, 0);
                    cmd.after();
                    let push = CellsPush {
                        frame: 0,
                        old_keys: trace.cells.keys.address,
                        old_sums: trace.cells.sums.address,
                        old_means: trace.cells.means.address,
                        new_keys: grown.keys.address,
                        new_sums: grown.sums.address,
                        new_means: grown.means.address,
                        old_count: trace.cells.count,
                        new_mask: grown.count - 1,
                        ..Default::default()
                    };
                    cmd.compute(&trace.passes.grow_cells, &push, [trace.cells.count.div_ceil(64), 1, 1]);
                    cmd.after();
                    trace.cells = grown;
                } else {
                    trace.cells_wait = number + CELLS_WAIT;
                }
            }
            let hazes: Vec<_> = frame
                .hazes
                .iter()
                .map(|it| shared::Haze {
                    at: it.at.to_array(),
                    radius: it.radius,
                    color: it.color.to_array(),
                    height: it.height,
                    density: it.density,
                    edge: 0.35,
                })
                .collect();
            let ripples_at = ripples::ready(&mut cmd, frame.ripples.as_ref())?;
            let p = &trace.pictures;
            let veiled = sights[0].veiled();
            let [matte_out, shine_out, air_out, way_out, gleam_out] = self.own.as_ref().map_or([0; 5], own::Own::targets);
            let things_at = cmd.give(&things)?;
            let data = shared::Frame {
                now: view,
                before,
                size: small,
                number: number as u32,
                seconds: frame.seconds,
                things: things_at,
                materials: self.material_buffer.as_ref().context("no materials")?.address,
                lamps: cmd.give(&lamps)?,
                lamp_count: lamps.len() as u32,
                exposure: frame.finish.exposure * dims,
                sky: frame.sky.to_array(),
                // The large picture shows more than one small one, because every picture looks a little beside the last. So textures
                // are read as sharp as the large one can show, and a bit sharper still, which the network and patience both need.
                spread: self.spread(camera),
                cell_keys: trace.cells.keys.address,
                cell_sums: trace.cells.sums.address,
                cell_means: trace.cells.means.address,
                cell_mask: trace.cells.count - 1,
                flags: if cut && !again { shared::FRESH } else { 0 }
                    | if self.straight { shared::NO_BOUNCE } else { 0 }
                    | if looks_new { shared::LEAPS } else { 0 }
                    | if matches!(way, Way::Own(_)) { shared::ALL_GLASS } else { 0 }
                    | if frame.stationary { shared::STATIONARY } else { 0 },
                visible: p.visible.sampled,
                depth: p.depth.sampled,
                surface: p.surface.sampled,
                surface_out: p.surface.storage[0],
                color_out: p.color.storage[0],
                normal_out: p.normal.storage[0],
                diffuse_out: p.diffuse.storage[0],
                specular_out: p.specular.storage[0],
                motion_out: p.motion.storage[0],
                distance_out: p.distance.storage[0],
                far: p.far.sampled,
                far_out: p.far.storage[0],
                hazes: cmd.give(&hazes)?,
                haze_count: hazes.len() as u32,
                head_count: ready.head_count,
                dome: frame.dome.as_ref().and_then(|name| self.textures.get(&**name)).map_or(u32::MAX, |it| it.sampled),
                fog_color: frame.fog.map_or([0.0; 3], |it| it.color.to_array()),
                fog_thick: frame.fog.map_or(0.0, |it| it.thick),
                fog_fall: frame.fog.map_or(0.0, |it| it.fall),
                fog_height: frame.fog.map_or(0.0, |it| it.height),
                fog_start: frame.fog.map_or(0.0, |it| it.start),
                fog_least: frame.fog.map_or(1.0, |it| 1.0 - it.most),
                loose: eye.pixel * self.blocks.coarse * blocks::PIXELS,
                lamp_lists,
                wishes,
                smoke: smoke.as_ref().map_or(0, |it| it.at),
                outside: outside.as_ref().map_or(0, |it| it.at),
                ripples: ripples_at,
                heads: ready.heads,
                matte_out,
                shine_out,
                air_out,
                way_out,
                gleam_out,
                veil: if veiled { p.veil.sampled } else { u32::MAX },
                veil_out: p.veil.storage[0],
                powder: frame.powder.clamp(0.0, 1.0),
                fog_dome_horizon: frame.fog.and_then(|it| it.dome_horizon).unwrap_or([0.0, 0.0]),
                softs: self.beds.address(),
                changed,
                slots,
                pace: self.turned.filter(|_| !probe).map_or(1.0, |it| (number - it) as f32),
                spare: 0,
            };
            let at = cmd.give(&[data])?;
            if let Some(outside) = &outside {
                self.skies.paint(&mut cmd, at, outside, open != 0);
                cmd.mark("sky");
            }
            // A switch changes the light in the room, not the camera or the reconstruction history.
            let lamps = frame.lamps.iter().filter(|lamp| !lamp.people_only).map(|lamp| lamp.power.max_element()).sum();
            let history = self.lamps.history(lamps, self.skies.gives(frame.outside.as_ref()));
            cmd.compute(&trace.passes.settle_cells, &CellsPush { frame: at, history, ..Default::default() }, [trace.cells.count.div_ceil(64), 1, 1]);
            cmd.after();
            cmd.mark("cells");
            self.hairs.fill(&mut cmd, at, &ready)?;
            cmd.mark("hair cloud");

            let glass = things.iter().any(|it| it.flags & shared::PANES != 0);
            if let Some(aside::Step::Settle(drawn)) = &step {
                // The network needs a place for the picture that nobody sees, and this one is free until the light of the shown one is ready.
                cmd.ready(&trace.clean);
                self.aside.trade(&mut trace.pictures)?;
                let milliseconds = passed * drawn.since.unwrap_or(1) as f32 * 1000.0;
                let inputs = network_inputs(&trace.pictures, &trace.clean, &drawn.camera, self.size, drawn.jitter, milliseconds, drawn.since.is_none());
                let Way::Network(quality) = way else { unreachable!("only the network has a second camera") };
                let run = self.network.as_mut().context("no network")?.run_aside(&cmd, &inputs, quality);
                self.aside.trade(&mut trace.pictures)?;
                run?;
                cmd.after();
                cmd.mark("next shot");
            }
            if let Some((drawn, sight)) = drawn.as_ref().zip(sights.get(1)) {
                // Its history has not seen what was repainted since its own last picture, and that is not the last one on the screen.
                let old = if drawn.since.is_some() { self.aside.paints(&self.repainted) } else { Vec::new() };
                let [changed, slots] =
                    if old.is_empty() { [0; 2] } else { self.mark(&mut cmd, &mut parts, old.into_iter().map(|(id, paint)| (id, paint, false)))? };
                if changed != 0 {
                    let own_parts = cmd.give(&parts)?;
                    for thing in &mut things {
                        thing.parts = thing.parts - parts_at + own_parts;
                    }
                }
                for (index, flags) in &other_fades {
                    things[*index as usize].flags = *flags;
                }
                let things = if other_fades.is_empty() && changed == 0 { things_at } else { cmd.give(&things)? };
                self.aside.trade(&mut trace.pictures)?;
                let p = &trace.pictures;
                let data = shared::Frame {
                    now: drawn.view,
                    before: self.aside.past().map_or(drawn.view, |it| it.view),
                    // Its own count, because the card turns by this number through the pixels that say what they would like to have.
                    number: self.aside.samples,
                    things,
                    spread: self.spread(&drawn.camera),
                    loose: sight.eye.pixel * self.blocks.coarse * blocks::PIXELS,
                    flags: data.flags & !(shared::FRESH | shared::LEAPS) | if drawn.since.is_none() { shared::LEAPS } else { 0 },
                    pace: drawn.since.unwrap_or(1) as f32,
                    veil: if sight.veiled() { p.veil.sampled } else { u32::MAX },
                    changed,
                    slots,
                    ..data.into(p)
                };
                let seen = cmd.give(&[data]).and_then(|at| {
                    self.see(&mut cmd, trace, at, sight, &ready, way, glass, false)?;
                    if changed != 0 {
                        correct(&mut cmd, trace, at, None);
                    }
                    Ok(())
                });
                self.aside.trade(&mut trace.pictures)?;
                seen?;
                self.aside.drew(*drawn);
                cmd.mark("next shot");
            }
            self.see(&mut cmd, trace, at, &sights[0], &ready, way, glass, true)?;
            if wishes != 0 {
                trace.wishes.count(&cmd, &trace.cluster_args);
            }
            if let Some(sight) = sights.get(1).filter(|_| layered) {
                self.aside.trade(&mut trace.pictures)?;
                let p = &trace.pictures;
                let data = shared::Frame { veil: if sight.veiled() { p.veil.sampled } else { u32::MAX }, ..data.into(p) };
                let seen = cmd.give(&[data]).and_then(|at| self.see(&mut cmd, trace, at, sight, &Default::default(), way, false, false).map(|()| at));
                self.aside.trade(&mut trace.pictures)?;
                self.lay_over(&mut cmd, trace, seen?, sight, glass);
                cmd.mark("leaving");
            }

            let passes = &trace.passes;
            let p = &trace.pictures;

            cmd.ready(&trace.clean);
            match way {
                Way::Own(_) => self.own.as_ref().context("its own way")?.grow(&mut cmd, at, &trace.pictures, &trace.clean)?,
                Way::Network(quality) => {
                    // Before the network: drop history inside surfaces repainted since its last picture. After it: limit the old colour.
                    if repaint && !(self.repainted.is_empty() && self.missed.is_empty()) {
                        correct(&mut cmd, trace, at, None);
                    }
                    let milliseconds = passed * self.turned.map_or(1, |it| number - it) as f32 * 1000.0;
                    let inputs = network_inputs(p, &trace.clean, camera, self.size, jitter, milliseconds, looks_new);
                    self.network.as_mut().context("no network")?.run(&cmd, &inputs, quality)?;
                    cmd.after();
                    if repaint {
                        correct(&mut cmd, trace, at, Some(self.size));
                    }
                }
                Way::Patience(turn, _) => {
                    #[repr(C)]
                    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                    struct Push {
                        from: u32,
                        sum: u32,
                        sum_out: u32,
                        out: u32,
                        size: [u32; 2],
                        count: u32,
                    }
                    let sum = trace.sum.as_ref().context("a sum")?;
                    cmd.pixels(
                        &passes.add,
                        &Push { from: p.color.sampled, sum: sum.sampled, sum_out: sum.storage[0], out: trace.clean.storage[0], size: self.size, count: turn },
                        self.size[0],
                        self.size[1],
                    );
                    cmd.after();
                }
            }
            cmd.mark("settle");
            if let Some(smoke) = &smoke {
                self.smokes.light(&mut cmd, at, smoke);
                cmd.mark("light in smoke");
                if patience.is_none_or(|(turn, count)| turn + 1 == count) {
                    self.smokes.draw(&mut cmd, at, smoke, &trace.smoke_half, &trace.clean);
                }
                cmd.mark("smoke");
            }
            // The rays of the smoke were the last that say what they met.
            let round = if wishes == 0 { None } else { trace.wishes.end(&cmd) };
            #[repr(C)]
            #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
            struct Wet {
                frame: u64,
                fall: [f32; 3],
                many: f32,
                landing: f32,
                size: [f32; 2],
                count: u32,
                dust: u64,
                went: [f32; 3],
                spare: u32,
            }
            let last = patience.is_none_or(|(turn, count)| turn + 1 == count);
            // Only what is near enough to see, and never more than the card draws in a moment.
            let near = |it: &Dust| last && it.middle.distance(camera.eye) < it.half.length() + 9.0;
            if frame.dust.iter().any(near) {
                let sent: Vec<(u32, u64)> = frame
                    .dust
                    .iter()
                    .filter(|it| near(it))
                    .take(8)
                    .enumerate()
                    .map(|(index, it)| {
                        #[repr(C)]
                        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                        struct Row {
                            middle: [f32; 3],
                            yaw: f32,
                            half: [f32; 3],
                            size: f32,
                            drift: [f32; 3],
                            bright: f32,
                            color: [f32; 3],
                            salt: u32,
                        }
                        let row = Row {
                            middle: it.middle.to_array(),
                            yaw: it.yaw,
                            half: it.half.to_array(),
                            size: it.size,
                            drift: it.drift.to_array(),
                            bright: it.bright,
                            color: it.color.to_array(),
                            salt: index as u32,
                        };
                        Ok(((it.many * 8.0 * it.half.x * it.half.y * it.half.z).clamp(0.0, 8192.0) as u32, cmd.give(&[row])?))
                    })
                    .collect::<Result<_>>()?;
                cmd.draw(self.size[0], self.size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
                    for (count, dust) in &sent {
                        drawing
                            .with(
                                &passes.specks,
                                &Wet {
                                    frame: at,
                                    fall: [0.0; 3],
                                    many: 0.0,
                                    landing: 0.0,
                                    size: self.size.map(|it| it as f32),
                                    count: *count,
                                    dust: *dust,
                                    went: [0.0; 3],
                                    spare: 0,
                                },
                            )
                            .meshes(count.div_ceil(32));
                    }
                });
                cmd.after();
                cmd.mark("dust");
            }
            if let Some(rain) = frame.rain.filter(|_| last) {
                // As large as BOX and FLOOR in shaders/rain.slang.
                let (streaks, splashes) = ((rain.many * 40.0 * 40.0 * 18.0) as u32, (rain.landing * 16.0 * 16.0 * 0.16) as u32);
                let push = |count: u32| Wet {
                    frame: at,
                    fall: rain.fall.to_array(),
                    many: rain.many,
                    landing: rain.landing,
                    size: self.size.map(|it| it as f32),
                    count,
                    dust: 0,
                    went: rain.went.to_array(),
                    spare: 0,
                };
                cmd.draw(self.size[0], self.size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
                    drawing.with(&passes.streaks, &push(streaks)).meshes(streaks.div_ceil(32));
                    drawing.with(&passes.splashes, &push(splashes)).meshes(splashes.div_ceil(4));
                });
                cmd.after();
                cmd.mark("rain");
            }
            if last && frame.flakes.iter().any(|it| it.count() > 0) {
                #[repr(C)]
                #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                struct Snow {
                    frame: u64,
                    flakes: u64,
                    size: [f32; 2],
                    count: u32,
                    spare: u32,
                }
                let sent = frame
                    .flakes
                    .iter()
                    .enumerate()
                    .map(|(index, it)| {
                        let row = cmd.give(&[flakes::Row::of(it, camera, index)])?;
                        Ok(Snow { frame: at, flakes: row, size: self.size.map(|it| it as f32), count: it.count(), spare: 0 })
                    })
                    .collect::<Result<Vec<_>>>()?;
                cmd.draw(self.size[0], self.size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
                    for push in &sent {
                        drawing.with(&passes.flakes, push).meshes(push.count.div_ceil(32));
                    }
                });
                cmd.after();
                cmd.mark("flakes");
            }
            if present {
                let sharp = trace.clean.sampled;
                let light = match (camera.lens, &mut trace.lens) {
                    (Some(lens), Some(pictures)) => pictures.run(
                        &mut cmd,
                        &trace.passes.lens,
                        lens,
                        camera.width,
                        sharp,
                        trace.pictures.far.sampled,
                        trace.pictures.motion.sampled,
                        looks_new || self.turned.is_some(),
                    ),
                    _ => sharp,
                };
                cmd.mark("lens");
                self.finish(&mut cmd, trace, &frame.finish, frame.seconds, light);
                self.photo(&mut cmd);
                self.words.look(&mut cmd, &self.out, frame.eyes)?;
                self.pristine = true;
                cmd.mark("finish");
                self.overlay(&mut cmd, frame)?;
            }
            anyhow::Ok(round)
        })();
        let done = gpu.submit(None, None)?;
        self.submitted(done, frame, present && written.is_ok());
        let round = match written {
            Ok(round) => round,
            Err(error) => {
                self.fresh = true;
                self.aside.forget();
                return Err(error);
            }
        };
        if let Some(round) = round {
            trace.wishes.sent(round, number, done);
        }
        self.fresh = false;
        if number % 32 == 0 {
            self.before.retain(|_, (_, last)| *last + 60 > number);
            self.bent.retain(|_, it| it.last + 60 > number);
        }
        Ok(timings)
    }

    /// Draw what one camera sees, up to its light with all of the noise. Only the one that is `shown` tells how long each step took.
    #[allow(clippy::too_many_arguments)]
    fn see(&mut self, cmd: &mut Cmd, trace: &Tracing, at: u64, sight: &Sight, hair: &hair::Ready, way: Way, glass: bool, shown: bool) -> Result<()> {
        let passes = &trace.passes;
        let shapes = &self.shapes;
        let p = &trace.pictures;
        let small = p.size;
        let Sight { eye, draws, batches, .. } = sight;
        let veiled = sight.veiled();
        let mark = |cmd: &mut Cmd, name| {
            if shown {
                cmd.mark(name);
            }
        };
        let lists = [0, 1, 2].map(|it| trace.clusters.address + it * u64::from(MOST_CLUSTERS) * 8);
        let args = [0, 1, 2].map(|it| trace.cluster_args.address + it * 16);
        cmd.set(&trace.cluster_args, &[1024, 0, 1, 0, 1024, 0, 1, 0, 1024, 0, 1, 0]);
        if !batches.is_empty() {
            #[repr(C)]
            #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
            struct Choose {
                frame: u64,
                batches: u64,
                lists: u64,
                args: u64,
                least_error: f32,
                room: u32,
                count: u32,
                spare: u32,
            }
            let count = batches.len() as u32;
            let push = Choose {
                frame: at,
                batches: cmd.give(batches)?,
                lists: lists[0],
                args: args[0],
                least_error: eye.pixel * self.blocks.coarse * blocks::PIXELS,
                room: MOST_CLUSTERS,
                count,
                spare: 0,
            };
            cmd.after();
            cmd.compute(&passes.choose, &push, [count.min(1024), count.div_ceil(1024), 1]);
            cmd.after();
            mark(cmd, "choose");
        }
        // Soft ground never leaves.
        let patches_drawn = if sight.only.start == 0 { self.beds.draws().len() } else { 0 };
        let patches_at = if patches_drawn > 0 { cmd.give(self.beds.draws())? } else { 0 };
        let some = |drawing: &mut Drawing, wanted: Draw, pipeline: &Raster| {
            let mut bound = false;
            // Many of one shape behind each other, such as clods, are one draw.
            let same = |a: &Shown, b: &Shown| a.0 + 1 == b.0 && a.1 == b.1 && a.2.len() == 1 && a.2 == b.2 && a.3 == b.3;
            for row in draws.chunk_by(same) {
                let (index, shape, ways, viewer) = &row[0];
                let Some(shape) = shapes[shape.0 as usize].as_ref().and_then(Entry::shape) else { continue };
                let mut here = false;
                for (number, (part, way)) in shape.parts.iter().zip(ways).enumerate() {
                    let count = if *viewer { part.count - part.around } else { part.count };
                    if *way != wanted || count == 0 {
                        continue;
                    }
                    #[repr(C)]
                    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
                    struct Push {
                        frame: u64,
                        thing: u32,
                        part: u32,
                    }
                    let push = Push { frame: at, thing: *index, part: number as u32 };
                    if bound {
                        drawing.push(&push);
                    } else {
                        drawing.with(pipeline, &push);
                        bound = true;
                    }
                    if !here {
                        drawing.indices(&shape.buffer, shape.index_at);
                        here = true;
                    }
                    drawing.indexed(part.first, count, row.len() as u32, 0);
                }
            }
        };
        // Things that leave lie over a view that is there already, and only show where they are in front of it.
        let clear = (sight.only.start == 0).then_some(0.0);
        cmd.layout(
            &[&p.visible, &p.veil, &p.surface, &p.color, &p.normal, &p.diffuse, &p.specular, &p.distance],
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::GENERAL,
        );
        cmd.draw(small[0], small[1], &[Target { image: &p.visible, clear: Some([0.0; 4]) }], Some(Depth { image: &p.depth, clear }), |drawing| {
            if !batches.is_empty() {
                for (kind, pipeline) in [&passes.solid_clusters, &passes.holed_clusters].into_iter().enumerate() {
                    drawing.with(pipeline, &[at, lists[kind], args[kind], u64::from(MOST_CLUSTERS)]).meshes_indirect(&trace.cluster_args, kind as u64 * 16);
                }
            }
            some(drawing, Draw::Solid, &passes.solid);
            some(drawing, Draw::Holes, &passes.holes);
            if patches_at != 0 {
                for first in (0..patches_drawn).step_by(ROW_OF_GROUPS) {
                    let push = [at, patches_at + first as u64 * 4];
                    drawing.with(&passes.patches, &push).meshes((patches_drawn - first).min(ROW_OF_GROUPS) as u32);
                }
            }
        });
        cmd.after();
        mark(cmd, "visible");
        self.hairs.draw(cmd, at, hair, &p.visible, &p.depth)?;
        mark(cmd, "hair");
        if veiled {
            cmd.draw(small[0], small[1], &[Target { image: &p.veil, clear: Some([0.0; 4]) }], Some(Depth { image: &p.depth, clear: None }), |drawing| {
                some(drawing, Draw::Veil, &passes.veils)
            });
            cmd.after();
            mark(cmd, "veils");
        }
        let (gather, shade) = match (way, &self.own) {
            (Way::Own(_), Some(own)) => (own.gather(), own.shade()),
            _ => (&*passes.gather, &*passes.shade),
        };
        cmd.pixels(gather, &at, small[0], small[1]);
        cmd.after();
        mark(cmd, "gather");
        cmd.pixels(shade, &at, small[0], small[1]);
        cmd.after();
        mark(cmd, "shade");
        if let (Way::Own(_), Some(own)) = (way, &mut self.own) {
            own.calm(cmd, at, &trace.pictures)?;
        }
        if veiled {
            let behind = match (way, &self.own) {
                (Way::Own(_), Some(own)) => own.lit().context("nothing behind the cloth")?,
                _ => &p.color,
            };
            cmd.pixels(&passes.hung, &[at, u64::from(behind.storage[0])], small[0], small[1]);
            cmd.after();
            mark(cmd, "hung");
        }
        // The list of what to draw is only made when something is in view.
        if !batches.is_empty() && glass {
            let behind = match (way, &self.own) {
                (Way::Own(_), Some(own)) => own.lit().context("nothing behind the glass")?,
                _ => &p.color,
            };
            draw_panes(cmd, trace, at, behind);
            mark(cmd, "glass");
        }
        Ok(())
    }

    /// Mix the things that leave into the view behind them. `at` is the frame that they were drawn with.
    fn lay_over(&self, cmd: &mut Cmd, trace: &Tracing, at: u64, sight: &Sight, glass: bool) {
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct Push {
            frame: u64,
            onto: [u32; 7],
            spare: u32,
        }
        let p = &trace.pictures;
        let onto = [&p.color, &p.normal, &p.diffuse, &p.specular, &p.distance, &p.motion, &p.far].map(|it| it.storage[0]);
        cmd.pixels(&trace.passes.leave, &Push { frame: at, onto, spare: 0 }, p.size[0], p.size[1]);
        cmd.after();
        if glass && !sight.batches.is_empty() {
            draw_panes(cmd, trace, at, &p.color);
        }
    }

    /// Tell every part where the paint is that it wore before. `old` says of each paint whether it changed in
    /// an earlier trace, and of one material the first counts. Returns where those paints are, and the slot of every material.
    fn mark<'a>(&self, cmd: &mut Cmd, parts: &mut [shared::Part], old: impl Iterator<Item = (MaterialId, &'a pack::Material, bool)>) -> Result<[u64; 2]> {
        let mut slots = vec![0u32; self.materials.len()];
        let mut paints = Vec::new();
        for (id, paint, earlier) in old {
            let slot = &mut slots[id.0 as usize];
            if *slot == 0 {
                paints.push(self.looks.bytes(paint, |name| self.textures.get(name).map(|it| it.sampled))?.0);
                *slot = paints.len() as u32 | if earlier { shared::EARLIER } else { 0 };
            }
        }
        // Beside the number of the material, so that whoever reads that has both. Only ground that gives way asks the list.
        for part in parts {
            part.previous = slots[part.material as usize];
        }
        Ok([cmd.give(paints.as_flattened())?, cmd.give(&slots)?])
    }

    /// Whether it needs points of its own: it has bones, or it is ground that gives way with triangles fine enough to show that.
    fn bends(&self, thing: &Thing) -> bool {
        thing.bend.is_some()
            || self
                .shapes
                .get(thing.shape.0 as usize)
                .and_then(Option::as_ref)
                .and_then(Entry::shape)
                .is_some_and(|it| self.beds.is_fine(thing.id, it.edge * blocks::stretch(&thing.place)))
    }

    /// Make a body for something that bends. The picture that it is in fills it.
    fn wake(&mut self, cmd: &mut Cmd, thing: &Thing) -> Result<()> {
        let entry = self.shapes.get(thing.shape.0 as usize).and_then(Option::as_ref).context("a shape that is not loaded")?;
        let shape = entry.shape().context("blocks never bend")?;
        ensure!(shape.influences > 0 || thing.bend.is_none(), "a shape without bones cannot bend");
        let size = u64::from(shape.count) * 12;
        let solid = self.worn(thing);
        let points = [cmd.gpu.buffer("points", size, Reach::Card)?, cmd.gpu.buffer("points", size, Reach::Card)?];
        let frames = cmd.gpu.buffer("frames", u64::from(shape.count) * 8, Reach::Card)?;
        let accel = cmd.accel_room("rays of a body", &shape.triangles(points[0].address, &solid))?;
        let loose = if shape.keeps > 0 { Some(cmd.gpu.buffer("loose points", size, Reach::Card)?) } else { None };
        self.bent.insert(
            thing.id,
            Bent {
                shape: thing.shape,
                points,
                frames,
                loose,
                accel,
                solid,
                turn: 0,
                last: 0,
                built: 0,
                met: 0,
                still: None,
                moved: 0,
                takes: None,
                posed: None,
            },
        );
        Ok(())
    }

    /// `light` is the number of the picture to finish.
    fn finish(&self, cmd: &mut Cmd, trace: &Tracing, finish: &Finish, seconds: f32, light: u32) {
        let curve = &trace.curves[finish.curve as usize];
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct Bloom {
            from: u32,
            out: u32,
            size: [f32; 2],
            share: f32,
            up: u32,
        }
        let size = |mip: u32| [(trace.bloom.width() >> mip).max(1), (trace.bloom.height() >> mip).max(1)];
        if finish.bloom > 0.0 {
            cmd.ready(&trace.bloom);
            for mip in 0..trace.bloom.mips {
                let [w, h] = size(mip);
                let from = if mip == 0 { light } else { trace.bloom.single[mip as usize - 1] };
                cmd.pixels(
                    &trace.passes.bloom,
                    &Bloom { from, out: trace.bloom.storage[mip as usize], size: [w as f32, h as f32], share: if mip == 0 { 1.0 } else { 0.0 }, up: 0 },
                    w,
                    h,
                );
                cmd.after();
            }
            for mip in (0..trace.bloom.mips - 1).rev() {
                let [w, h] = size(mip);
                cmd.pixels(
                    &trace.passes.bloom,
                    &Bloom {
                        from: trace.bloom.single[mip as usize + 1],
                        out: trace.bloom.storage[mip as usize],
                        size: [w as f32, h as f32],
                        share: 0.6,
                        up: 1,
                    },
                    w,
                    h,
                );
                cmd.after();
            }
        }
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct Push {
            from: u32,
            bloom: u32,
            out: u32,
            size: [f32; 2],
            bloom_share: f32,
            contrast: f32,
            saturation: f32,
            vignette: f32,
            tint: [f32; 3],
            lids: f32,
            seconds: f32,
            grain: f32,
            look: u32,
            side: f32,
            low: f32,
            high: f32,
        }
        let push = Push {
            from: light,
            bloom: if finish.bloom > 0.0 { trace.bloom.single[0] } else { u32::MAX },
            out: self.out.storage[0],
            size: self.size.map(|it| it as f32),
            bloom_share: finish.bloom,
            contrast: finish.contrast,
            saturation: finish.saturation,
            vignette: finish.vignette,
            tint: finish.tint.to_array(),
            lids: 1.0,
            seconds,
            grain: finish.grain,
            look: curve.picture.sampled,
            side: curve.side,
            low: curve.low,
            high: curve.high,
        };
        cmd.pixels(&trace.passes.finish, &push, self.size[0], self.size[1]);
        cmd.after();
    }

    /// The last picture, on the card.
    pub fn picture(&self) -> &Image {
        &self.out
    }

    /// Keeps the next picture without the words over it. It comes out of [`Self::kept`] a few pictures later, and nobody waits.
    pub fn keep_next(&mut self, gpu: &Gpu) -> Result<()> {
        self.behind = Some(Behind::new(gpu, self.size)?);
        Ok(())
    }

    /// Nobody wants that picture any more.
    pub fn keep_none(&mut self) {
        self.behind = None;
    }

    /// The picture that was asked for, once the card is done with it.
    pub fn kept(&mut self, gpu: &Gpu) -> Option<Photo> {
        let it = self.behind.take_if(|it| it.done.is_some_and(|done| gpu.reached(done)))?;
        Some(Photo { size: it.size, pixels: it.back.read()[..(it.size[0] * it.size[1] * 4) as usize].to_vec() })
    }

    /// The last picture as bytes, four a pixel, rows from the top.
    pub fn read(&self, gpu: &mut Gpu) -> Result<Vec<u8>> {
        let buffer = gpu.buffer("back", u64::from(self.size[0]) * u64::from(self.size[1]) * 4, Reach::Read)?;
        gpu.once(|cmd| {
            cmd.after();
            cmd.save(&self.out, &buffer);
            cmd.after();
            Ok(())
        })?;
        Ok(buffer.read()[..(self.size[0] * self.size[1] * 4) as usize].to_vec())
    }

    /// The light of the last picture before the finish, four numbers a pixel.
    pub fn read_light(&self, gpu: &mut Gpu) -> Result<Vec<[f32; 4]>> {
        read_half(gpu, &self.tracing.as_ref().filter(|_| self.view.is_some()).context("no traced picture")?.clean)
    }

    /// Metres to what stands at a point of the last picture, in shares of it from the top left. None is the sky.
    pub fn read_distance(&self, gpu: &mut Gpu, at: [f32; 2]) -> Result<Option<f32>> {
        let far = &self.tracing.as_ref().filter(|_| self.view.is_some()).context("no traced picture")?.pictures.far;
        let [width, height] = [far.width(), far.height()];
        let size = u64::from(width) * u64::from(height) * 8;
        let buffer = gpu.buffer("back", size, Reach::Read)?;
        gpu.once(|cmd| {
            cmd.after();
            cmd.save(far, &buffer);
            cmd.after();
            Ok(())
        })?;
        // The middle one of a few, because a single pixel can fall between two strands of hair.
        let near = |share: f32, size: u32| {
            let middle = (share.clamp(0.0, 1.0) * size as f32) as u32;
            middle.saturating_sub(2)..(middle + 3).min(size)
        };
        let bytes = buffer.read();
        let mut all: Vec<f32> = near(at[1], height)
            .flat_map(|y| near(at[0], width).map(move |x| (y as usize * width as usize + x as usize) * 8))
            .map(|from| f32::from_le_bytes([bytes[from], bytes[from + 1], bytes[from + 2], bytes[from + 3]]))
            .map(|far| if far > 0.0 { far } else { f32::INFINITY })
            .collect();
        all.sort_by(f32::total_cmp);
        Ok(all.get(all.len() / 2).copied().filter(|far| *far < 1e4))
    }

    /// How far each pixel of the last picture went since the one before, in pixels of the small picture, and how large that is. For tests.
    pub fn read_motion(&self, gpu: &mut Gpu) -> Result<(Vec<[f32; 2]>, [u32; 2])> {
        let pictures = &self.tracing.as_ref().filter(|_| self.view.is_some()).context("no traced picture")?.pictures;
        let [width, height] = pictures.size;
        let size = u64::from(width) * u64::from(height) * 4;
        let buffer = gpu.buffer("back", size, Reach::Read)?;
        gpu.once(|cmd| {
            cmd.after();
            cmd.save(&pictures.motion, &buffer);
            cmd.after();
            Ok(())
        })?;
        let half = |at: &[u8]| half_to_f32(u16::from_le_bytes([at[0], at[1]]));
        Ok((buffer.read()[..size as usize].chunks_exact(4).map(|it| [half(it), half(&it[2..])]).collect(), pictures.size))
    }

    /// Where the points of something that bends were in the last picture, before [`Thing::place`]. For tests.
    pub fn read_points(&self, gpu: &mut Gpu, id: u64) -> Result<Vec<Vec3>> {
        let bent = self.bent.get(&id).context("nothing that bends")?;
        let from = &bent.points[bent.turn];
        let buffer = gpu.buffer("back", from.size, Reach::Read)?;
        gpu.once(|cmd| {
            cmd.after();
            cmd.copy(from, 0, &buffer, 0, from.size);
            cmd.after();
            Ok(())
        })?;
        Ok(buffer.read()[..from.size as usize / 12 * 12].chunks_exact(12).map(|it| Vec3::from(bytemuck::pod_read_unaligned::<[f32; 3]>(it))).collect())
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Before the card closes.
    pub fn close(self, gpu: &Gpu) {
        gpu.idle();
        if let Some(network) = self.network {
            network.close(gpu);
        }
    }
}

/// A picture of four halves a pixel.
fn read_half(gpu: &mut Gpu, image: &Image) -> Result<Vec<[f32; 4]>> {
    let size = u64::from(image.width()) * u64::from(image.height()) * 8;
    let buffer = gpu.buffer("back", size, Reach::Read)?;
    gpu.once(|cmd| {
        cmd.after();
        cmd.save(image, &buffer);
        cmd.after();
        Ok(())
    })?;
    let half = |at: &[u8]| half_to_f32(u16::from_le_bytes([at[0], at[1]]));
    Ok(buffer.read()[..size as usize].chunks_exact(8).map(|it| [half(it), half(&it[2..]), half(&it[4..]), half(&it[6..])]).collect())
}

fn half_to_f32(bits: u16) -> f32 {
    let (sign, exponent, rest) = (f32::from(bits >> 15) * -2.0 + 1.0, i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    match exponent {
        0 => sign * rest * 2f32.powi(-24),
        31 => {
            if rest == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + rest / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Fails when the shaders in this folder belong to another version of the renderer.
fn own(shaders: &Path) -> Result<()> {
    let beside = version::of(&shaders.join("../crates/heaven-render/src"));
    ensure!(beside.is_none_or(|it| it == env!("HEAVEN_RENDER")), "renderer sources changed after compilation; rebuild the binary before restarting");
    Ok(())
}

/// Ordered shader directories for look discovery (extra overlays first, core engine shaders last).
fn look_dirs(shaders: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    extra.iter().cloned().chain(std::iter::once(shaders.to_path_buf())).collect()
}

/// Writable directory under [`home`] for generated `kinds.slang`, keeping engine/Cargo shader trees read-only.
fn generated_kinds_dir(dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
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

fn write_kinds(folder: &Path, looks: &Looks) -> Result<()> {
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

fn lamp(from: &Lamp) -> shared::Lamp {
    let (kind, inner, outer) = match from.kind {
        LampKind::Sphere => (0, 0.0, 0.0),
        LampKind::Spot { inner, outer } => (1, inner.cos(), outer.cos()),
        LampKind::Sun => (2, 0.0, 0.0),
        LampKind::Panel { .. } => (3, 0.0, 0.0),
    };
    let (across, up) = if let LampKind::Panel { across, up } = from.kind { (across, up) } else { (Vec3::ZERO, Vec3::ZERO) };
    shared::Lamp {
        at: from.at.to_array(),
        radius: from.radius,
        power: from.power.to_array(),
        reach: from.reach,
        ahead: from.ahead.normalize_or(Vec3::NEG_Z).to_array(),
        outer,
        inner,
        kind,
        shadow: from.shadow.into(),
        people_only: from.people_only.into(),
        across: across.to_array(),
        up: up.to_array(),
        mirrored: from.mirrored,
        housing: from.housing,
    }
}

fn far_from(last: &shared::View, camera: &Camera) -> bool {
    let (eye, ahead, right) = (Vec3::from(last.eye), Vec3::from(last.ahead), Vec3::from(last.right).length());
    let wide = (camera.width / 2.0).tan();
    eye.distance(camera.eye) > 1.5 || ahead.dot(camera.turn * Vec3::Y) < 0.6 || !(0.7..1.4).contains(&(wide / right))
}

/// How a camera looks at a picture of `size`, a little beside the middle of every pixel.
fn view_of(camera: &Camera, size: [u32; 2], small: [u32; 2], jitter: Vec2) -> shared::View {
    let wide = (camera.width / 2.0).tan();
    let tall = wide * size[1] as f32 / size[0] as f32;
    let axis = |side: Vec3, size: f32| (camera.turn * side * size).to_array();
    shared::View {
        eye: camera.eye.to_array(),
        near: NEAR,
        right: axis(Vec3::X, wide),
        up: axis(Vec3::Z, tall),
        ahead: axis(Vec3::Y, 1.0),
        jitter: [jitter.x / small[0] as f32, jitter.y / small[1] as f32],
    }
}

impl shared::Frame {
    /// The same for a view that is drawn into other pictures.
    fn into(self, p: &Pictures) -> Self {
        Self {
            color_out: p.color.storage[0],
            normal_out: p.normal.storage[0],
            diffuse_out: p.diffuse.storage[0],
            specular_out: p.specular.storage[0],
            motion_out: p.motion.storage[0],
            distance_out: p.distance.storage[0],
            far: p.far.sampled,
            far_out: p.far.storage[0],
            ..self
        }
    }
}

/// What the network reads of one view.
fn network_inputs<'a>(p: &'a Pictures, output: &'a Image, camera: &Camera, size: [u32; 2], jitter: Vec2, milliseconds: f32, reset: bool) -> dlss::Inputs<'a> {
    let wide = (camera.width / 2.0).tan();
    let tall = wide * size[1] as f32 / size[0] as f32;
    let (r, u, a, e) = (camera.turn * Vec3::X, camera.turn * Vec3::Z, camera.turn * Vec3::Y, camera.eye);
    dlss::Inputs {
        color: &p.color,
        output,
        depth: &p.far,
        motion: &p.motion,
        diffuse: &p.diffuse,
        specular: &p.specular,
        normal: &p.normal,
        distance: &p.distance,
        scatter: None,
        // Against 300 stacked pictures, fine detail correlates 0.74 with this sign and 0.65 with the other.
        jitter: (-jitter).to_array(),
        world_to_view: [r.x, u.x, a.x, 0.0, r.y, u.y, a.y, 0.0, r.z, u.z, a.z, 0.0, -e.dot(r), -e.dot(u), -e.dot(a), 1.0],
        view_to_clip: [1.0 / wide, 0.0, 0.0, 0.0, 0.0, 1.0 / tall, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, NEAR, 0.0],
        milliseconds,
        reset,
    }
}

/// Take the old colour of repainted materials away, see repaint.slang. First per input pixel out of what the network is about to read, and
/// after it with `size` out of the finished picture.
fn correct(cmd: &mut Cmd, trace: &Tracing, at: u64, size: Option<[u32; 2]>) {
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Push {
        frame: u64,
        diffuse: u32,
        color: u32,
        out: u32,
        motion: u32,
        size: [u32; 2],
    }
    let p = &trace.pictures;
    let out = if size.is_some() { trace.clean.storage[0] } else { u32::MAX };
    let size = size.unwrap_or(p.size);
    let push = Push { frame: at, diffuse: p.diffuse.sampled, color: p.color.sampled, out, motion: p.motion.sampled, size };
    cmd.pixels(&trace.passes.repaint, &push, size[0], size[1]);
    cmd.after();
}

/// The glass among the clusters that were chosen last, over what is behind it.
fn draw_panes(cmd: &mut Cmd, trace: &Tracing, at: u64, behind: &Image) {
    let (p, clusters, args) = (&trace.pictures, trace.clusters.address + 2 * u64::from(MOST_CLUSTERS) * 8, trace.cluster_args.address + 32);
    cmd.draw(p.size[0], p.size[1], &[Target { image: behind, clear: None }], Some(Depth { image: &p.depth, clear: None }), |drawing| {
        drawing.with(&trace.passes.panes, &[at, clusters, args, u64::from(MOST_CLUSTERS)]).meshes_indirect(&trace.cluster_args, 32);
    });
    cmd.after();
}

/// The same as [`instance`], but rays ask at each triangle whether it is there, because patches of ground that gives way lie over it.
fn asks(accel: u64, rows: [[f32; 4]; 3], index: u32, mask: u8) -> vk::AccelerationStructureInstanceKHR {
    let flags = vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE | vk::GeometryInstanceFlagsKHR::FORCE_NO_OPAQUE;
    vk::AccelerationStructureInstanceKHR {
        instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(0, flags.as_raw() as u8),
        ..instance(accel, rows, index, mask)
    }
}

/// Whether a ball can be in the picture.
fn inside(view: &shared::View, at: Vec3, radius: f32) -> bool {
    let (right, up, ahead) = (Vec3::from(view.right), Vec3::from(view.up), Vec3::from(view.ahead));
    let there = at - Vec3::from(view.eye);
    if there.dot(ahead) < -radius {
        return false;
    }
    [
        ahead * right.length() - right.normalize(),
        ahead * right.length() + right.normalize(),
        ahead * up.length() - up.normalize(),
        ahead * up.length() + up.normalize(),
    ]
    .iter()
    .all(|side| there.dot(side.normalize()) > -radius)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn no_scene_waits_for_shaders_because_of_the_ones_before_it() {
        let mut kinds = Kinds::new(false);
        for kind in ["plain", "skin", "plain", "glass"] {
            kinds.wear(kind);
            assert_eq!(kinds.defines(), None, "all looks are there from the beginning");
        }
    }

    #[test]
    fn whoever_edits_one_look_gets_only_what_is_worn() {
        let mut kinds = Kinds::new(true);
        assert_eq!(kinds.defines().unwrap(), ["PRUNE_KINDS"]);
        kinds.wear("skin");
        kinds.wear("plain");
        assert_eq!(kinds.defines().unwrap(), ["PRUNE_KINDS", "KIND_plain", "KIND_skin"]);
        kinds.wear("skin");
        assert_eq!(kinds.defines(), None, "nothing new");
    }

    /// On a machine without a graphics card set HEAVEN_NO_CARD=1.
    #[test]
    fn only_materials_that_changed_go_to_the_card_again() {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return;
        }
        let mut gpu = Gpu::new(None).unwrap();
        let mut renderer = Renderer::new(&mut gpu, &engine_shaders_dir(), [64, 64], Settle::Patience(1)).unwrap();
        let plain = |bright: f32| pack::Material { kind: "plain".into(), values: BTreeMap::from([("color".into(), vec![bright; 3])]), ..Default::default() };
        let mut wears = plain(0.5);
        wears.textures.insert("color_map".into(), "sign".into());
        let ids = [plain(0.1), wears, plain(0.2), plain(0.3)].map(|it| renderer.material(it));
        let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), ..Default::default() };
        // Draws, and says where the materials are after a look at whether the card knows all of them.
        let draw = |gpu: &mut Gpu, renderer: &mut Renderer| {
            renderer.draw(gpu, &frame).unwrap();
            assert!(renderer.packed_materials(false).unwrap().is_empty(), "nothing is left to tell");
            let wanted: Vec<_> = renderer.packed_materials(true).unwrap().into_iter().map(|it| it.1).collect();
            let size = wanted.as_flattened().len();
            let back = gpu.buffer("back", size as u64, Reach::Read).unwrap();
            let buffer = renderer.material_buffer.as_ref().unwrap();
            gpu.once(|cmd| {
                cmd.copy(buffer, 0, &back, 0, size as u64);
                cmd.after();
                Ok(())
            })
            .unwrap();
            assert!(back.read()[..size] == *wanted.as_flattened(), "the card knows every material as it is");
            buffer.address
        };
        let stale = |renderer: &Renderer| renderer.packed_materials(false).unwrap().into_iter().map(|it| it.0).collect::<Vec<_>>();

        let first = draw(&mut gpu, &mut renderer);
        renderer.repaint(ids[0], plain(0.9));
        renderer.repaint(ids[2], plain(0.8));
        renderer.repaint(ids[3], plain(0.7));
        assert_eq!(stale(&renderer), [0, 2, 3], "only what was painted");
        assert_eq!(draw(&mut gpu, &mut renderer), first, "the buffer stays");

        let sign = renderer.canvas(&gpu, [4, 4]).unwrap();
        renderer.name_image("sign", sign).unwrap();
        assert_eq!(stale(&renderer), [1], "only who wears the texture");
        assert_eq!(draw(&mut gpu, &mut renderer), first, "the buffer stays");
        renderer.drop_image(sign);
        assert_eq!(stale(&renderer), [1], "it is gone for who wore it");
        assert_eq!(draw(&mut gpu, &mut renderer), first, "the buffer stays");

        renderer.repaint(ids[2], pack::Material { kind: "nothing".into(), ..Default::default() });
        for _ in 0..2 {
            assert!(renderer.draw(&mut gpu, &frame).is_err(), "a look that is not there is told until somebody repairs it");
        }
        renderer.repaint(ids[2], plain(0.6));
        draw(&mut gpu, &mut renderer);

        // One more than there is room for, and then one that fits again.
        renderer.material(plain(0.4));
        let larger = draw(&mut gpu, &mut renderer);
        renderer.material(plain(0.45));
        assert_eq!(stale(&renderer), [5]);
        assert_eq!(draw(&mut gpu, &mut renderer), larger, "there is room for more");
        renderer.close(&gpu);
    }
}
