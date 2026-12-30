//! Shaders are Slang files that compile when somebody asks for them and again when they change.
//!
//! A compiled shader is remembered under the hash of its text and of everything it imports, for all checkouts together.
//! Unchanged imported modules are kept as `.slang-module` files per checkout, and an in-process Slang compiler keeps the
//! standard library loaded across reloads. A mistake prints what the compiler says, and the last good version goes on.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hasher},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use ash::vk;
use heaven_asset::seen::Seen;

use heaven_asset::{home, packed, sdk};

use crate::{
    device::{Core, Gpu},
    memory::Retired,
};

pub struct Shaders {
    dirs: Arc<[PathBuf]>,
    made: Vec<Weak<dyn Made>>,
    batch: Option<Vec<Arc<dyn Made>>>,
    seen: BTreeMap<PathBuf, Seen>,
    /// The shaders that do not compile, and what is wrong with each.
    broken: Vec<(Weak<dyn Made>, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Off,
    /// The colour is already multiplied by its share.
    Over,
    Add,
    /// The shader says in a second colour which share of the old picture stays.
    Through,
}

#[derive(Clone, Debug)]
pub struct RasterState {
    pub samples: vk::SampleCountFlags,
    pub colours: Vec<vk::Format>,
    pub blend: Blend,
    pub depth: Option<vk::Format>,
    pub depth_write: bool,
    pub shape: vk::PrimitiveTopology,
    pub cull: vk::CullModeFlags,
}

impl Default for RasterState {
    fn default() -> Self {
        Self {
            samples: vk::SampleCountFlags::TYPE_1,
            colours: Vec::new(),
            blend: Blend::Off,
            depth: None,
            depth_write: true,
            shape: vk::PrimitiveTopology::TRIANGLE_LIST,
            cull: vk::CullModeFlags::NONE,
        }
    }
}

/// A pipeline that can be swapped for a newer version while others hold on to it.
struct Slot {
    core: Arc<Core>,
    raw: Mutex<vk::Pipeline>,
    used: AtomicBool,
    dirty: AtomicBool,
    building: Mutex<()>,
    /// When it last did not compile. Somebody may be halfway saving it, so it is tried again, but not for every picture.
    failed: Mutex<Option<Instant>>,
}

impl Slot {
    fn new(core: Arc<Core>) -> Self {
        Self { core, raw: Mutex::default(), used: AtomicBool::new(false), dirty: AtomicBool::new(false), building: Mutex::new(()), failed: Mutex::default() }
    }

    /// Compile what was put off until now. A mistake in it is told by [`Gpu::mistake`], and nothing is drawn with it.
    fn late(&self, gpu: &Gpu, make: impl FnOnce() -> Result<()>) {
        let mut failed = self.failed.lock().unwrap();
        if failed.is_some_and(|it| it.elapsed() < Duration::from_secs(1)) {
            return gpu.mistaken(None);
        }
        match make() {
            Ok(()) => {
                *failed = None;
                self.dirty.store(false, Ordering::Release);
            }
            Err(error) => {
                *failed = Some(Instant::now());
                gpu.mistaken(Some(format!("{error:#}")));
            }
        }
    }

    fn set(&self, new: vk::Pipeline) {
        let old = std::mem::replace(&mut *self.raw.lock().unwrap(), new);
        if old != vk::Pipeline::null() {
            self.core.retire(Retired::Pipeline(old));
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.set(vk::Pipeline::null());
    }
}

trait Made: Send + Sync {
    fn make(&self, gpu: &Gpu, dirs: &[PathBuf]) -> Result<()>;
    fn file(&self) -> &str;
    fn defines(&self) -> Vec<(String, String)>;
    fn slot(&self) -> &Slot;
    /// The compiled shaders of it: function, defines and code.
    fn code(&self, dirs: &[PathBuf]) -> Result<Vec<(PathBuf, Vec<u32>)>>;
}

pub struct Compute {
    dirs: Arc<[PathBuf]>,
    file: String,
    entry: String,
    defines: Mutex<Vec<(String, String)>>,
    slot: Slot,
}

pub struct Raster {
    dirs: Arc<[PathBuf]>,
    file: String,
    /// The function that places triangles: `vertex`, or a mesh shader by any other name.
    first: &'static str,
    defines: Mutex<Vec<(String, String)>>,
    state: RasterState,
    slot: Slot,
}

/// Keep the result of every build, including failures, in registration order for hot reload.
fn build_all<T: Sync>(passes: &[T], build: impl Fn(&T) -> Result<()> + Sync) -> Vec<Result<()>> {
    std::thread::scope(|scope| {
        let builds: Vec<_> = passes.iter().map(|pass| scope.spawn(|| build(pass))).collect();
        builds.into_iter().map(|it| it.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a shader broke the engine")))).collect()
    })
}

fn build_pair(first: bool, second: bool, a: impl FnOnce() -> Result<()> + Send, b: impl FnOnce() -> Result<()>) -> Result<()> {
    match (first, second) {
        (false, false) => Ok(()),
        (true, false) => a(),
        (false, true) => b(),
        (true, true) => std::thread::scope(|scope| {
            let first = scope.spawn(a);
            let second = b();
            first.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a shader broke the engine")))?;
            second
        }),
    }
}

impl Compute {
    /// Update preprocessor defines and mark this pass dirty so it compiles on next use (or `ensure`).
    pub fn set_defines(&self, defines: &[(&str, &str)]) {
        let next: Vec<(String, String)> = defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let mut cur = self.defines.lock().unwrap();
        if *cur != next {
            *cur = next;
            self.slot.dirty.store(true, Ordering::Release);
        }
    }

    /// Ensure the pipeline is compiled right now (for building several dirty passes in parallel before a draw).
    pub fn ensure(&self, gpu: &Gpu) -> Result<()> {
        if self.slot.dirty.load(Ordering::Acquire) {
            ensure!(Arc::ptr_eq(&self.slot.core, &gpu.core), "shader belongs to another device");
            let _guard = self.slot.building.lock().unwrap();
            if self.slot.dirty.load(Ordering::Acquire) {
                self.make(gpu, &self.dirs)?;
            }
        }
        Ok(())
    }

    /// Build two independent pipelines before recording. Only start a worker when both need a build.
    pub fn ensure_pair(&self, gpu: &Gpu, other: &Self) -> Result<()> {
        build_pair(self.slot.dirty.load(Ordering::Acquire), other.slot.dirty.load(Ordering::Acquire), || self.ensure(gpu), || other.ensure(gpu))
    }

    pub(crate) fn raw(&self, gpu: &Gpu) -> vk::Pipeline {
        self.slot.used.store(true, Ordering::Relaxed);
        if self.slot.dirty.load(Ordering::Acquire) {
            let _guard = self.slot.building.lock().unwrap();
            if self.slot.dirty.load(Ordering::Acquire) {
                self.slot.late(gpu, || self.make(gpu, &self.dirs));
            }
        }
        *self.slot.raw.lock().unwrap()
    }
}

impl Raster {
    /// Update preprocessor defines and mark this pass dirty so it compiles on next use.
    pub fn set_defines(&self, defines: &[(&str, &str)]) {
        let next: Vec<(String, String)> = defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let mut cur = self.defines.lock().unwrap();
        if *cur != next {
            *cur = next;
            self.slot.dirty.store(true, Ordering::Release);
        }
    }

    /// Ensure the raster pipeline is compiled right now (for building several dirty passes in parallel before a draw).
    pub fn ensure(&self, gpu: &Gpu) -> Result<()> {
        if self.slot.dirty.load(Ordering::Acquire) {
            ensure!(Arc::ptr_eq(&self.slot.core, &gpu.core), "shader belongs to another device");
            let _guard = self.slot.building.lock().unwrap();
            if self.slot.dirty.load(Ordering::Acquire) {
                self.make(gpu, &self.dirs)?;
            }
        }
        Ok(())
    }

    pub(crate) fn raw(&self, gpu: &Gpu) -> vk::Pipeline {
        self.slot.used.store(true, Ordering::Relaxed);
        if self.slot.dirty.load(Ordering::Acquire) {
            let _guard = self.slot.building.lock().unwrap();
            if self.slot.dirty.load(Ordering::Acquire) {
                self.slot.late(gpu, || self.make(gpu, &self.dirs));
            }
        }
        *self.slot.raw.lock().unwrap()
    }
}

impl Made for Compute {
    fn file(&self) -> &str {
        &self.file
    }

    fn defines(&self) -> Vec<(String, String)> {
        self.defines.lock().unwrap().clone()
    }

    fn slot(&self) -> &Slot {
        &self.slot
    }

    fn code(&self, dirs: &[PathBuf]) -> Result<Vec<(PathBuf, Vec<u32>)>> {
        let defines = self.defines();
        Ok(vec![(sealed(Path::new(""), &self.file, &self.entry, &defines), compile(dirs, &self.file, &self.entry, &defines)?)])
    }

    fn make(&self, gpu: &Gpu, dirs: &[PathBuf]) -> Result<()> {
        let _span_make = heaven_asset::trace::span_detail("shader", "shader.compute_make", || format!("{}:{}", self.file, self.entry));
        let start = Instant::now();
        let defines = self.defines();
        let code = {
            let _s = heaven_asset::trace::span_detail("shader", "shader.compile", || format!("{}:{}", self.file, self.entry));
            compile(dirs, &self.file, &self.entry, &defines)?
        };
        let compiled = start.elapsed();
        let _s_drv = heaven_asset::trace::span_detail("shader", "shader.vk_pipeline", || format!("{}:{}", self.file, self.entry));
        let module = module(gpu, &code)?;
        let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
        let info = [vk::ComputePipelineCreateInfo::default().stage(stage).layout(gpu.layout)];
        // SAFETY: the module is only needed while the pipeline is made.
        let made = unsafe {
            let made = gpu.core.raw.create_compute_pipelines(gpu.pipelines, &info, None);
            gpu.core.raw.destroy_shader_module(module, None);
            made.map_err(|(_, error)| error)?[0]
        };
        self.slot.set(made);
        gpu.made_pipeline();
        self.slot.dirty.store(false, Ordering::Release);
        told(&self.file, &self.entry, start, compiled);
        Ok(())
    }
}

/// `HEAVEN_TIMES=1` tells what a shader cost to get ready.
fn told(file: &str, entry: &str, start: Instant, compiled: Duration) {
    if std::env::var_os("HEAVEN_TIMES").is_some() {
        eprintln!("{file} {entry}: {:.2} s to compile, {:.2} s in the driver", compiled.as_secs_f32(), (start.elapsed() - compiled).as_secs_f32());
    }
}

impl Made for Raster {
    fn file(&self) -> &str {
        &self.file
    }

    fn defines(&self) -> Vec<(String, String)> {
        self.defines.lock().unwrap().clone()
    }

    fn slot(&self) -> &Slot {
        &self.slot
    }

    fn code(&self, dirs: &[PathBuf]) -> Result<Vec<(PathBuf, Vec<u32>)>> {
        let defines = self.defines();
        [self.first, "fragment"]
            .into_iter()
            .map(|entry| Ok((sealed(Path::new(""), &self.file, entry, &defines), compile(dirs, &self.file, entry, &defines)?)))
            .collect()
    }

    fn make(&self, gpu: &Gpu, dirs: &[PathBuf]) -> Result<()> {
        let _span_make = heaven_asset::trace::span_detail("shader", "shader.raster_make", || format!("{}:{}", self.file, self.first));
        let start = Instant::now();
        let defines = self.defines();
        // Compile both stages side by side, and both before creating modules so a mistake in one leaves nothing behind.
        let (vertex, fragment) = {
            let _s = heaven_asset::trace::span_detail("shader", "shader.compile", || format!("{}:{}", self.file, self.first));
            std::thread::scope(|scope| {
                let first = scope.spawn(|| compile(dirs, &self.file, self.first, &defines));
                let second = compile(dirs, &self.file, "fragment", &defines);
                (first.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a shader broke the engine"))), second)
            })
        };
        let (vertex, fragment) = (vertex?, fragment?);
        let _s_drv = heaven_asset::trace::span_detail("shader", "shader.vk_pipeline", || format!("{}:{}", self.file, self.first));
        let (vertex, fragment) = (module(gpu, &vertex)?, module(gpu, &fragment)?);
        let compiled = start.elapsed();
        let first = if self.first != "vertex" { vk::ShaderStageFlags::MESH_EXT } else { vk::ShaderStageFlags::VERTEX };
        let stages = [(first, vertex), (vk::ShaderStageFlags::FRAGMENT, fragment)]
            .map(|(stage, module)| vk::PipelineShaderStageCreateInfo::default().stage(stage).module(module).name(c"main"));
        let state = &self.state;
        let input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(state.shape);
        let view = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(state.cull)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(state.samples);
        // Depth runs from 1 at the lens to 0 at the horizon, which keeps far things from flickering.
        let depth = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(state.depth.is_some())
            .depth_write_enable(state.depth_write)
            .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
        let mix = vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA);
        let mix = match state.blend {
            Blend::Off | Blend::Through => mix,
            Blend::Over => mix
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA),
            Blend::Add => mix
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE),
        };
        let mix = if state.blend == Blend::Through {
            mix.blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::SRC1_COLOR)
                .src_alpha_blend_factor(vk::BlendFactor::ZERO)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        } else {
            mix
        };
        let mixes = vec![mix; state.colours.len()];
        let mixing = vk::PipelineColorBlendStateCreateInfo::default().attachments(&mixes);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let mut formats = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&state.colours)
            .depth_attachment_format(state.depth.unwrap_or(vk::Format::UNDEFINED));
        let info = [vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&input)
            .input_assembly_state(&assembly)
            .viewport_state(&view)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth)
            .color_blend_state(&mixing)
            .dynamic_state(&dynamic)
            .layout(gpu.layout)
            .push_next(&mut formats)];
        // SAFETY: the modules are only needed while the pipeline is made.
        let made = unsafe {
            let made = gpu.core.raw.create_graphics_pipelines(gpu.pipelines, &info, None);
            gpu.core.raw.destroy_shader_module(vertex, None);
            gpu.core.raw.destroy_shader_module(fragment, None);
            made.map_err(|(_, error)| error)?[0]
        };
        self.slot.set(made);
        gpu.made_pipeline();
        self.slot.dirty.store(false, Ordering::Release);
        told(&self.file, "vertex and fragment", start, compiled);
        Ok(())
    }
}

/// Makes a pipeline of `name.slang` into this cache and lets it go.
///
/// # Safety
/// The cache belongs to this device.
#[cfg(test)]
pub(crate) unsafe fn tried(gpu: &Gpu, folder: &Path, name: &str, cache: vk::PipelineCache) -> Result<()> {
    let module = module(gpu, &compile(&[folder.to_path_buf()], &format!("{name}.slang"), name, &[])?)?;
    let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
    let info = [vk::ComputePipelineCreateInfo::default().stage(stage).layout(gpu.layout)];
    // SAFETY: nothing uses the pipeline.
    unsafe {
        let made = gpu.core.raw.create_compute_pipelines(cache, &info, None).map_err(|(_, error)| error)?;
        gpu.core.raw.destroy_shader_module(module, None);
        gpu.core.raw.destroy_pipeline(made[0], None);
    }
    Ok(())
}

fn module(gpu: &Gpu, code: &[u32]) -> Result<vk::ShaderModule> {
    // SAFETY: the code comes from the compiler and is whole.
    Ok(unsafe { gpu.core.raw.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(code), None) }?)
}

impl Shaders {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self::with_paths(vec![folder.into()])
    }

    /// Start the process-wide compiler workers in advance when entering a live shader editor.
    /// Otherwise the first cache miss pays for loading the Slang standard library.
    pub fn prepare_reload() {
        #[cfg(slang_lib)]
        if packed().is_none() {
            inproc::prepare();
        }
    }

    /// Search shaders across multiple directories in priority order (first matching file wins).
    pub fn with_paths(dirs: Vec<PathBuf>) -> Self {
        assert!(!dirs.is_empty(), "Shaders::with_paths needs at least one directory");
        let dirs: Arc<[PathBuf]> = dirs.into();
        // From the start, so that the first change after opening counts too.
        Self {
            seen: files(&dirs)
                .into_iter()
                .map(|it| {
                    let seen = Seen::of(&it);
                    (it, seen)
                })
                .collect(),
            dirs,
            made: Vec::new(),
            batch: None,
            broken: Vec::new(),
        }
    }

    fn keep<M: Made + 'static>(&mut self, gpu: &Gpu, made: M, lazy: bool) -> Result<Arc<M>> {
        if lazy {
            made.slot().dirty.store(true, Ordering::Release);
        } else {
            made.make(gpu, &self.dirs)?;
        }
        let made = Arc::new(made);
        let weak: Weak<dyn Made> = Arc::<M>::downgrade(&made);
        self.made.push(weak);
        Ok(made)
    }

    /// Register independent compute and raster passes, then build their pipelines side by side before returning.
    /// The constructor must use the supplied GPU and leave the passes unused until it returns.
    pub fn build_together<T>(&mut self, gpu: &Gpu, register: impl FnOnce(&Gpu, &mut Self) -> Result<T>) -> Result<T> {
        let outer = self.batch.replace(Vec::new());
        let result = register(gpu, self);
        let batch = std::mem::replace(&mut self.batch, outer).expect("a batch was started");
        let passes = result?;
        let dirs = &self.dirs;
        for result in build_all(&batch, |pass| {
            if pass.slot().dirty.load(Ordering::Acquire) {
                ensure!(Arc::ptr_eq(&pass.slot().core, &gpu.core), "shader belongs to another device");
                let _guard = pass.slot().building.lock().unwrap();
                if pass.slot().dirty.load(Ordering::Acquire) {
                    pass.make(gpu, dirs)?;
                }
            }
            Ok(())
        }) {
            result?;
        }
        Ok(passes)
    }

    /// Register independent compute passes, then build their pipelines side by side before returning.
    pub fn compute_together<T>(&mut self, gpu: &Gpu, register: impl FnOnce(&Gpu, &mut Self) -> Result<T>) -> Result<T> {
        self.build_together(gpu, register)
    }

    /// Build all dirty compute and raster passes in parallel (no-op when everything is already clean).
    pub fn ensure_all(gpu: &Gpu, computes: &[&Compute], rasters: &[&Raster]) -> Result<()> {
        let dirty_c: Vec<&Compute> = computes.iter().copied().filter(|p| p.slot.dirty.load(Ordering::Acquire)).collect();
        let dirty_r: Vec<&Raster> = rasters.iter().copied().filter(|p| p.slot.dirty.load(Ordering::Acquire)).collect();
        let total = dirty_c.len() + dirty_r.len();
        if total == 0 {
            return Ok(());
        }
        if total == 1 {
            return if let Some(c) = dirty_c.first() { c.ensure(gpu) } else { dirty_r[0].ensure(gpu) };
        }
        let _span = heaven_asset::trace::span_detail("shader", "shader.ensure_all", || format!("{total} passes"));
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(total);
            for pass in dirty_c {
                handles.push(scope.spawn(move || pass.ensure(gpu)));
            }
            for pass in dirty_r {
                handles.push(scope.spawn(move || pass.ensure(gpu)));
            }
            for h in handles {
                h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a shader broke the engine")))?;
            }
            Ok(())
        })
    }

    pub fn compute(&mut self, gpu: &Gpu, file: &str, entry: &str, defines: &[(&str, &str)]) -> Result<Arc<Compute>> {
        let defines = Mutex::new(defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect());
        let pass = Compute { dirs: self.dirs.clone(), file: file.into(), entry: entry.into(), defines, slot: Slot::new(gpu.core.clone()) };
        let pass = self.keep(gpu, pass, self.batch.is_some())?;
        if let Some(batch) = &mut self.batch {
            batch.push(pass.clone());
        }
        Ok(pass)
    }

    /// Register a compute shader that compiles lazily on first use (or `ensure`).
    pub fn compute_lazy(&mut self, gpu: &Gpu, file: &str, entry: &str, defines: &[(&str, &str)]) -> Result<Arc<Compute>> {
        let defines = Mutex::new(defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect());
        self.keep(gpu, Compute { dirs: self.dirs.clone(), file: file.into(), entry: entry.into(), defines, slot: Slot::new(gpu.core.clone()) }, true)
    }

    /// The file holds the functions `vertex` and `fragment`.
    pub fn raster(&mut self, gpu: &Gpu, file: &str, defines: &[(&str, &str)], state: RasterState) -> Result<Arc<Raster>> {
        self.draws(gpu, file, "vertex", defines, state, false)
    }

    /// The file holds a mesh shader called `entry`, and `fragment`.
    pub fn meshes(&mut self, gpu: &Gpu, file: &str, entry: &'static str, defines: &[(&str, &str)], state: RasterState) -> Result<Arc<Raster>> {
        self.draws(gpu, file, entry, defines, state, false)
    }

    /// Register a mesh/fragment raster pipeline that compiles lazily on first use.
    pub fn meshes_lazy(&mut self, gpu: &Gpu, file: &str, entry: &'static str, defines: &[(&str, &str)], state: RasterState) -> Result<Arc<Raster>> {
        self.draws(gpu, file, entry, defines, state, true)
    }

    fn draws(&mut self, gpu: &Gpu, file: &str, first: &'static str, defines: &[(&str, &str)], state: RasterState, lazy: bool) -> Result<Arc<Raster>> {
        let defines = Mutex::new(defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect());
        let defer = lazy || self.batch.is_some();
        let pass = self.keep(gpu, Raster { dirs: self.dirs.clone(), file: file.into(), first, defines, state, slot: Slot::new(gpu.core.clone()) }, defer)?;
        if !lazy && let Some(batch) = &mut self.batch {
            batch.push(pass.clone());
        }
        Ok(pass)
    }

    /// Compile many at once, so that the first start does not wait for one after the other. Mistakes show up later.
    pub fn warm(&self, wanted: &[(&str, &str, &[(&str, &str)])]) {
        let _span = heaven_asset::trace::span_detail("shader", "shader.warm", || format!("{} shaders", wanted.len()));
        std::thread::scope(|scope| {
            for (file, entry, defines) in wanted {
                let defines: Vec<_> = defines.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
                scope.spawn(move || {
                    let _ = compile(&self.dirs, file, entry, &defines);
                });
            }
        });
    }

    /// Write every shader in use into a folder for a packed game.
    pub fn pack(&self, to: &Path) -> Result<()> {
        for made in self.made.iter().filter_map(Weak::upgrade) {
            for (path, code) in made.code(&self.dirs)? {
                let path = to.join(path);
                std::fs::create_dir_all(path.parent().expect("a folder"))?;
                std::fs::write(path, code.iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<u8>>())?;
            }
        }
        Ok(())
    }

    fn whole(&self, changed: bool) -> Result<bool> {
        // One mistake in a shared file comes back from every shader that uses it.
        let mut told = Vec::<&str>::new();
        for (_, error) in &self.broken {
            let what = |text: &str| text.split_once('\n').map(|(_, what)| what.to_owned());
            if !told.iter().any(|it| what(it) == what(error)) {
                told.push(error);
            }
        }
        ensure!(told.is_empty(), "{}", told.join("\n"));
        Ok(changed)
    }

    /// Compile again what changed on disk. Says whether something did. A shader with a mistake keeps its last good version, and
    /// this keeps failing until it is repaired, so nobody judges an old picture as if it were new.
    pub fn refresh(&mut self, gpu: &Gpu) -> Result<bool> {
        // A file that is gone counts as well.
        let changed: BTreeSet<PathBuf> =
            files(&self.dirs).into_iter().chain(self.seen.keys().cloned()).filter(|path| self.seen.get(path).is_none_or(|it| !it.is_still(path))).collect();
        if changed.is_empty() && self.broken.is_empty() {
            return Ok(false);
        }
        for path in &changed {
            if path.exists() {
                self.seen.insert(path.clone(), Seen::of(path));
            } else {
                self.seen.remove(path);
            }
        }
        self.made.retain(|it| it.strong_count() > 0);
        let is_broken = |made: &Arc<dyn Made>| self.broken.iter().any(|(it, _)| std::ptr::addr_eq(it.as_ptr(), Arc::as_ptr(made)));
        let touched = |made: &Arc<dyn Made>| {
            let mut files = BTreeSet::new();
            let defines = made.defines();
            // What does not compile yet is tried again each time, because somebody may have been halfway saving it.
            is_broken(made) || gather(&self.dirs, made.file(), &defines, &mut files).is_err() || !files.is_disjoint(&changed)
        };
        let mut eager = Vec::new();
        for made in self.made.iter().filter_map(Weak::upgrade).filter(touched) {
            let direct = resolve(&self.dirs, made.file()).is_some_and(|path| changed.contains(&path));
            // Unused passes wait until a frame actually draws with them, unless their own file was edited directly.
            if made.slot().used.load(Ordering::Relaxed) || direct || is_broken(&made) {
                eager.push(made);
            } else {
                made.slot().dirty.store(true, Ordering::Release);
            }
        }
        // Compiler and driver both take a moment, so everything that changed goes side by side.
        let results = build_all(&eager, |made| made.make(gpu, &self.dirs));
        self.broken = eager.iter().zip(results).filter_map(|(made, result)| Some((Arc::downgrade(made), format!("{:#}", result.err()?)))).collect();
        self.whole(true)
    }
}

/// First matching shader path across search directories (highest-priority directory first).
fn resolve(dirs: &[PathBuf], file: &str) -> Option<PathBuf> {
    dirs.iter().map(|dir| dir.join(file)).find(|path| path.is_file())
}

/// Resolve an imported shader file the way Slang does: relative to the importing file's directory first, then search paths.
fn resolve_from(dirs: &[PathBuf], importer_dir: Option<&Path>, file: &str) -> Option<PathBuf> {
    if let Some(local) = importer_dir.map(|dir| dir.join(file)).filter(|path| path.is_file()) {
        return Some(local);
    }
    resolve(dirs, file)
}

/// Every shader file across all search directories.
fn files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in dirs {
        let entries = [folder.to_owned(), folder.join("looks")].into_iter().filter_map(|it| std::fs::read_dir(it).ok()).flatten().flatten();
        out.extend(entries.map(|it| it.path()).filter(|it| it.is_file()));
    }
    out
}

/// A shader file with everything it imports under `defines`.
fn gather(dirs: &[PathBuf], file: &str, defines: &[(String, String)], files: &mut BTreeSet<PathBuf>) -> Result<()> {
    gather_from(dirs, None, file, defines, files)
}

fn gather_from(dirs: &[PathBuf], importer_dir: Option<&Path>, file: &str, defines: &[(String, String)], files: &mut BTreeSet<PathBuf>) -> Result<()> {
    let path = resolve_from(dirs, importer_dir, file).with_context(|| format!("the shader {file}"))?;
    if files.contains(&path) {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("the shader {}", path.display()))?;
    let next_dir = path.parent().map(Path::to_path_buf);
    files.insert(path);
    // Track simple #ifdef / #ifndef / #else / #endif blocks so inactive conditional imports do not trigger recompiles.
    let mut stack: Vec<bool> = Vec::new();
    let active = |stack: &[bool]| stack.iter().all(|it| *it);
    let has = |name: &str| defines.iter().any(|(key, _)| key == name);
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("#ifdef ").map(str::trim) {
            stack.push(has(name));
            continue;
        }
        if let Some(name) = line.strip_prefix("#ifndef ").map(str::trim) {
            stack.push(!has(name));
            continue;
        }
        if let Some(expr) = line.strip_prefix("#if ").map(str::trim) {
            let eval = expr.split("||").any(|part| {
                let part = part.trim();
                if let Some(name) = part.strip_prefix("!defined(").and_then(|rest| rest.strip_suffix(')')) {
                    !has(name.trim())
                } else if let Some(name) = part.strip_prefix("defined(").and_then(|rest| rest.strip_suffix(')')) {
                    has(name.trim())
                } else {
                    true
                }
            });
            stack.push(eval);
            continue;
        }
        if line == "#else" {
            if let Some(last) = stack.last_mut() {
                *last = !*last;
            }
            continue;
        }
        if line.starts_with("#endif") {
            stack.pop();
            continue;
        }
        if !active(&stack) {
            continue;
        }
        let import = line.strip_prefix("__exported import ").or_else(|| line.strip_prefix("import "));
        if let Some(name) = import.and_then(|rest| rest.strip_suffix(';')) {
            gather_from(dirs, next_dir.as_deref(), &format!("{}.slang", name.trim().replace('.', "/")), defines, files)?;
        } else if let Some(name) = line.strip_prefix("#include \"").and_then(|rest| rest.strip_suffix('"')) {
            gather_from(dirs, next_dir.as_deref(), name, defines, files)?;
        }
    }
    Ok(())
}

const VERSION: &str = "2026.24.2";
/// More optimising makes the code no faster on the card, because the driver does it again, and it doubles the wait after a change.
/// None at all makes the driver wait longer.
const FLAGS: &[&str] = &[
    "-target",
    "spirv",
    "-profile",
    "spirv_1_6",
    "-O1",
    "-fvk-use-scalar-layout",
    "-matrix-layout-row-major",
    "-default-image-format-unknown",
    "-ignore-capabilities",
    "-warnings-disable",
    "41012,39001",
];

/// Where a packed game keeps a compiled shader. There the sources and the compiler stay at home.
fn sealed(folder: &Path, file: &str, entry: &str, defines: &[(String, String)]) -> PathBuf {
    let with: String = defines.iter().map(|(name, value)| format!("-{name}={value}")).collect();
    folder.join(COMPILED).join(format!("{}-{entry}{with}.spv", file.trim_end_matches(".slang")))
}

/// The folder of [`sealed`], beside the looks.
const COMPILED: &str = "compiled";

/// Hash of one module file and everything it transitively imports under `defines`.
#[cfg(slang_lib)]
fn module_hash(dirs: &[PathBuf], file: &str, defines: &[(String, String)]) -> Result<u64> {
    let mut files = BTreeSet::new();
    gather(dirs, file, defines, &mut files)?;
    let mut hash = DefaultHasher::new();
    for text in [VERSION, file].into_iter().chain(defines.iter().flat_map(|(name, value)| [name.as_str(), value.as_str()])) {
        hash.write(text.as_bytes());
        hash.write_u8(0);
    }
    for path in &files {
        hash.write(&std::fs::read(path)?);
    }
    Ok(hash.finish())
}

/// Where the compiled shader lies. Its name holds everything that goes into it.
fn kept(dirs: &[PathBuf], file: &str, entry: &str, defines: &[(String, String)]) -> Result<PathBuf> {
    let mut files = BTreeSet::new();
    gather(dirs, file, defines, &mut files)?;
    let mut hash = DefaultHasher::new();
    for text in FLAGS.iter().copied().chain([VERSION, file, entry]).chain(defines.iter().flat_map(|(name, value)| [name.as_str(), value.as_str()])) {
        hash.write(text.as_bytes());
        hash.write_u8(0);
    }
    for path in &files {
        hash.write(&std::fs::read(path)?);
    }
    Ok(home().join("shaders").join(format!("{}-{entry}-{:016x}.spv", file.trim_end_matches(".slang"), hash.finish())))
}

/// Per-search-path, per-defines folder holding precompiled `.slang-module` files for fast incremental reloads.
#[cfg(slang_lib)]
fn mod_cache_dir(dirs: &[PathBuf], defines: &[(String, String)]) -> PathBuf {
    let mut hash = DefaultHasher::new();
    for folder in dirs {
        let canon = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        hash.write(canon.to_string_lossy().as_bytes());
        hash.write_u8(0);
    }
    hash.write_u8(1);
    for (name, value) in defines {
        hash.write(name.as_bytes());
        hash.write_u8(b'=');
        hash.write(value.as_bytes());
        hash.write_u8(0);
    }
    home().join("shaders").join(format!("mods-{VERSION}")).join(format!("{:016x}", hash.finish()))
}

#[cfg(slang_lib)]
static MOD_SYNC: Mutex<()> = Mutex::new(());

/// Remove any cached `.slang-module` whose transitive input hash changed, and return the current hashes.
#[cfg(slang_lib)]
fn sync_modules(dirs: &[PathBuf], defines: &[(String, String)], mod_dir: &Path) -> BTreeMap<String, u64> {
    let _guard = MOD_SYNC.lock().unwrap();
    let _ = std::fs::create_dir_all(mod_dir.join("looks"));
    let mut rels = BTreeSet::new();
    for folder in dirs {
        for prefix in ["", "looks/"] {
            let dir = if prefix.is_empty() { folder.to_path_buf() } else { folder.join("looks") };
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().and_then(|it| it.to_str()) == Some("slang") {
                    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                    rels.insert(format!("{prefix}{stem}"));
                }
            }
        }
    }
    let mut current = BTreeMap::new();
    for rel in rels {
        let file = format!("{rel}.slang");
        let mod_path = mod_dir.join(format!("{rel}.slang-module"));
        let hash_path = mod_dir.join(format!("{rel}.hash"));
        match module_hash(dirs, &file, defines) {
            Ok(h) => {
                let want = format!("{h:016x}");
                if mod_path.exists() && std::fs::read_to_string(&hash_path).ok().as_deref() != Some(want.as_str()) {
                    let _ = std::fs::remove_file(&mod_path);
                    let _ = std::fs::remove_file(&hash_path);
                }
                current.insert(rel, h);
            }
            Err(_) => {
                let _ = std::fs::remove_file(&mod_path);
                let _ = std::fs::remove_file(&hash_path);
            }
        }
    }
    current
}

#[cfg(slang_lib)]
mod inproc {
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        sync::{
            LazyLock,
            mpsc::{self, Sender},
        },
    };

    use super::*;

    unsafe extern "C" {
        fn heaven_slang_open(lib_path: *const c_char) -> *mut c_void;
        fn heaven_slang_close(handle: *mut c_void);
        fn heaven_slang_free(ptr: *mut c_void);
        fn heaven_slang_compile(
            handle: *mut c_void,
            search_dirs: *const *const c_char,
            search_dir_count: usize,
            mod_dir: *const c_char,
            tag: *const c_char,
            module_name: *const c_char,
            entry_name: *const c_char,
            define_keys: *const *const c_char,
            define_vals: *const *const c_char,
            define_count: usize,
            opt_level: c_int,
            out_spv: *mut *mut u8,
            out_spv_len: *mut usize,
            out_diag: *mut *mut c_char,
            out_written: *mut *mut c_char,
        ) -> c_int;
    }

    struct Job {
        dirs: Vec<PathBuf>,
        mod_dir: PathBuf,
        file: String,
        entry: String,
        defines: Vec<(String, String)>,
        opt_level: i32,
        hashes: BTreeMap<String, u64>,
        reply: mpsc::SyncSender<Result<(Vec<u8>, String)>>,
    }

    struct Pool {
        send: Sender<Job>,
    }

    /// As much as the first thread of a program has. The compiler goes one deeper for every bracket.
    const STACK: usize = 16 << 20;

    /// Persistent worker threads, each holding its own warm `IGlobalSession` so the Slang standard library is loaded once.
    static POOL: LazyLock<Option<Pool>> = LazyLock::new(|| {
        let lib = sdk().join(format!("slang-{VERSION}/lib/libslang-compiler.so"));
        if !lib.exists() {
            return None;
        }
        let lib_c = CString::new(lib.to_string_lossy().as_bytes()).ok()?;
        let (send, recv) = mpsc::channel::<Job>();
        let recv = Arc::new(Mutex::new(recv));
        let workers = std::thread::available_parallelism().map_or(4, |it| it.get().clamp(2, 6));
        for index in 0..workers {
            let (recv, lib_c) = (recv.clone(), lib_c.clone());
            let _ = std::thread::Builder::new().name(format!("slang-{index}")).stack_size(STACK).spawn(move || {
                // Open in parallel on the first cache miss. If no session can open, dropping
                // the last receiver also releases queued callers to use slangc.
                let global = unsafe { heaven_slang_open(lib_c.as_ptr()) };
                if global.is_null() {
                    return;
                }
                loop {
                    // The next one has to be able to take a job while this one works.
                    let job = recv.lock().unwrap().recv();
                    let Ok(job) = job else { break };
                    let res = run_job(global, &job);
                    let _ = job.reply.send(res);
                }
                unsafe { heaven_slang_close(global) };
            });
        }
        Some(Pool { send })
    });

    pub(super) fn prepare() {
        LazyLock::force(&POOL);
    }

    #[test]
    fn cached_shaders_leave_the_compiler_pool_closed() {
        let file = format!("cached-{}.slang", std::process::id());
        let dir = std::env::temp_dir().join(file.trim_end_matches(".slang"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&file), "// cache hit").unwrap();
        let shaders = Shaders::new(&dir);
        let path = kept(&shaders.dirs, &file, "main", &[]).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let magic = 0x07230203_u32;
        std::fs::write(&path, magic.to_le_bytes()).unwrap();
        assert_eq!(compile(&shaders.dirs, &file, "main", &[]).unwrap(), [magic]);
        assert!(LazyLock::get(&POOL).is_none());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(dir.join(file)).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn run_job(global: *mut c_void, job: &Job) -> Result<(Vec<u8>, String)> {
        let search_dirs: Vec<CString> = job.dirs.iter().map(|dir| CString::new(dir.to_string_lossy().as_bytes())).collect::<std::result::Result<_, _>>()?;
        let search_ptrs: Vec<*const c_char> = search_dirs.iter().map(|it| it.as_ptr()).collect();
        let mod_dir = CString::new(job.mod_dir.to_string_lossy().as_bytes())?;
        let tag = CString::new(format!("{}.{:?}", std::process::id(), std::thread::current().id()))?;
        let module_name = CString::new(job.file.trim_end_matches(".slang"))?;
        let entry_name = CString::new(job.entry.as_str())?;
        let keys: Vec<CString> = job.defines.iter().map(|(k, _)| CString::new(k.as_str())).collect::<std::result::Result<_, _>>()?;
        let vals: Vec<CString> = job.defines.iter().map(|(_, v)| CString::new(v.as_str())).collect::<std::result::Result<_, _>>()?;
        let key_ptrs: Vec<*const c_char> = keys.iter().map(|it| it.as_ptr()).collect();
        let val_ptrs: Vec<*const c_char> = vals.iter().map(|it| it.as_ptr()).collect();

        let (mut spv_ptr, mut spv_len, mut diag_ptr, mut written_ptr) = (std::ptr::null_mut(), 0usize, std::ptr::null_mut(), std::ptr::null_mut());
        let rc = unsafe {
            heaven_slang_compile(
                global,
                search_ptrs.as_ptr(),
                search_ptrs.len(),
                mod_dir.as_ptr(),
                tag.as_ptr(),
                module_name.as_ptr(),
                entry_name.as_ptr(),
                key_ptrs.as_ptr(),
                val_ptrs.as_ptr(),
                key_ptrs.len(),
                job.opt_level,
                &mut spv_ptr,
                &mut spv_len,
                &mut diag_ptr,
                &mut written_ptr,
            )
        };
        let diag = if !diag_ptr.is_null() {
            let text = unsafe { CStr::from_ptr(diag_ptr) }.to_string_lossy().into_owned();
            unsafe { heaven_slang_free(diag_ptr.cast()) };
            text
        } else {
            String::new()
        };
        let written = if !written_ptr.is_null() {
            let text = unsafe { CStr::from_ptr(written_ptr) }.to_string_lossy().into_owned();
            unsafe { heaven_slang_free(written_ptr.cast()) };
            text
        } else {
            String::new()
        };
        let spv = if !spv_ptr.is_null() {
            let bytes = unsafe { std::slice::from_raw_parts(spv_ptr, spv_len) }.to_vec();
            unsafe { heaven_slang_free(spv_ptr.cast()) };
            bytes
        } else {
            Vec::new()
        };

        // Atomically commit newly compiled imported modules only if their inputs did not change mid-compile.
        let tag_str = tag.to_string_lossy();
        for rel in written.lines().filter(|it| !it.is_empty()) {
            let final_path = job.mod_dir.join(format!("{rel}.slang-module"));
            let tmp_path = job.mod_dir.join(format!("{rel}.slang-module.{tag_str}"));
            let hash_path = job.mod_dir.join(format!("{rel}.hash"));
            let file = format!("{rel}.slang");
            let same = job.hashes.get(rel).is_some_and(|old| module_hash(&job.dirs, &file, &job.defines).is_ok_and(|now| now == *old));
            if same {
                let _guard = MOD_SYNC.lock().unwrap();
                if let Some(h) = job.hashes.get(rel) {
                    let _ = std::fs::write(&hash_path, format!("{h:016x}"));
                    let _ = std::fs::rename(&tmp_path, &final_path);
                }
            } else {
                let _ = std::fs::remove_file(&tmp_path);
            }
        }

        if rc != 0 {
            ensure!(!diag.trim().is_empty(), "{}, {}: the shader compiler failed ({rc})", job.file, job.entry);
            bail!("{}, {}\n{}", job.file, job.entry, first_mistake(&diag));
        }
        Ok((spv, diag))
    }

    pub fn compile_bytes(dirs: &[PathBuf], file: &str, entry: &str, defines: &[(String, String)], opt_level: i32) -> Option<Result<(Vec<u8>, String)>> {
        let pool = POOL.as_ref()?;
        let mod_dir = mod_cache_dir(dirs, defines);
        let hashes = sync_modules(dirs, defines, &mod_dir);
        let (reply, wait) = mpsc::sync_channel(1);
        let job = Job { dirs: dirs.to_vec(), mod_dir, file: file.into(), entry: entry.into(), defines: defines.to_vec(), opt_level, hashes, reply };
        pool.send.send(job).ok()?;
        wait.recv().ok()
    }
}

fn compile(dirs: &[PathBuf], file: &str, entry: &str, defines: &[(String, String)]) -> Result<Vec<u32>> {
    if packed().is_some() {
        let base = dirs.last().expect("at least one shader dir");
        let path = sealed(base, file, entry, defines);
        return words(&std::fs::read(&path).with_context(|| format!("the shader {} was not packed", path.display()))?);
    }
    let kept = kept(dirs, file, entry, defines)?;
    if let Ok(bytes) = std::fs::read(&kept) {
        heaven_asset::trace::count(heaven_asset::trace::Metric::ShaderCacheHit);
        return words(&bytes);
    }
    heaven_asset::trace::count(heaven_asset::trace::Metric::ShaderCacheMiss);
    std::fs::create_dir_all(kept.parent().expect("a folder"))?;
    let beside = kept.with_extension(format!("{}.{:?}", std::process::id(), std::thread::current().id()));
    #[cfg(slang_lib)]
    if let Some(result) = inproc::compile_bytes(dirs, file, entry, defines, 1) {
        let (bytes, said) = result?;
        if !said.trim().is_empty() {
            eprintln!("{file}, {entry}\n{said}");
        }
        let code = words(&bytes)?;
        if self::kept(dirs, file, entry, defines).is_ok_and(|now| now == kept) {
            std::fs::write(&beside, &bytes)?;
            std::fs::rename(&beside, &kept)?;
            return Ok(code);
        }
        // Somebody saved while the compiler was reading. All checkouts share these files, so this one may not get the old name.
        return compile(dirs, file, entry, defines);
    }
    let compiler = sdk().join(format!("slang-{VERSION}/bin/slangc"));
    ensure!(compiler.exists(), "the shader compiler is missing. Run tools/setup.py (or set HEAVEN_SDK)");
    let source = resolve(dirs, file).with_context(|| format!("the shader {file}"))?;
    let mut command = Command::new(compiler);
    command.arg(source).args(FLAGS);
    for dir in dirs {
        command.arg("-I").arg(dir);
    }
    command.args(["-entry", entry]).arg("-o").arg(&beside);
    for (name, value) in defines {
        command.arg(format!("-D{name}={value}"));
    }
    let out = command.output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let _ = std::fs::remove_file(&beside);
        ensure!(!said.trim().is_empty(), "{file}, {entry}: the shader compiler crashed ({})", out.status);
        bail!("{file}, {entry}\n{}", first_mistake(&said));
    }
    if !said.trim().is_empty() {
        eprintln!("{file}, {entry}\n{said}");
    }
    let code = words(&std::fs::read(&beside)?)?;
    if self::kept(dirs, file, entry, defines).is_ok_and(|now| now == kept) {
        std::fs::rename(beside, kept)?;
        return Ok(code);
    }
    // Somebody saved while the compiler was reading. All checkouts share these files, so this one may not get the old name.
    std::fs::remove_file(beside)?;
    compile(dirs, file, entry, defines)
}

/// The compiler repeats one mistake for every file that imports it. Only the first tells where it is.
fn first_mistake(said: &str) -> String {
    let blocks: Vec<&str> =
        said.split("\nerror").filter(|it| !it.trim().is_empty() && !it.contains("import failed due to") && !it.contains("compilation ceased")).collect();
    if blocks.is_empty() { said.into() } else { format!("error{}", blocks.join("\nerror").trim_start_matches("error")) }
}

fn words(bytes: &[u8]) -> Result<Vec<u32>> {
    Ok(ash::util::read_spv(&mut std::io::Cursor::new(bytes))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_pipelines_build_on_separate_threads_and_keep_their_errors() {
        let threads = Mutex::new(std::collections::HashSet::new());
        let results = build_all(&["first", "second"], |name| {
            threads.lock().unwrap().insert(std::thread::current().id());
            bail!("{name}")
        });
        assert_eq!(threads.into_inner().unwrap().len(), 2);
        assert_eq!(results.into_iter().map(|r| r.unwrap_err().to_string()).collect::<Vec<_>>(), ["first", "second"]);
    }

    #[test]
    fn only_two_dirty_passes_start_a_worker() {
        let caller = std::thread::current().id();
        for (first, second) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut a = None;
            let mut b = None;
            build_pair(
                first,
                second,
                || {
                    a = Some(std::thread::current().id());
                    Ok(())
                },
                || {
                    b = Some(std::thread::current().id());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(a.is_some(), first);
            assert_eq!(a.is_some_and(|id| id != caller), first && second);
            assert_eq!(b, second.then_some(caller));
        }
    }

    #[test]
    fn overlay_directories_win_and_resolve_transitive_imports() {
        let root = std::env::temp_dir().join(format!("heaven-shader-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let generated = root.join("gen");
        let extra = root.join("extra");
        let base = root.join("base");
        std::fs::create_dir_all(&generated).unwrap();
        std::fs::create_dir_all(extra.join("looks")).unwrap();
        std::fs::create_dir_all(base.join("looks")).unwrap();
        std::fs::write(generated.join("kinds.slang"), "import looks.custom;\nimport looks.plain;\n").unwrap();
        std::fs::write(extra.join("looks/custom.slang"), "import look;\n").unwrap();
        std::fs::write(base.join("looks/plain.slang"), "import look;\n").unwrap();
        std::fs::write(base.join("look.slang"), "struct Surface {};\n").unwrap();

        let dirs = [generated.clone(), extra.clone(), base.clone()];
        let mut gathered = BTreeSet::new();
        gather(&dirs, "kinds.slang", &[], &mut gathered).unwrap();
        assert!(gathered.contains(&generated.join("kinds.slang")));
        assert!(gathered.contains(&extra.join("looks/custom.slang")));
        assert!(gathered.contains(&base.join("looks/plain.slang")));
        assert!(gathered.contains(&base.join("look.slang")));

        // Sibling imports inside base shaders resolve in base first, matching Slang's resolution order.
        std::fs::write(base.join("shade.slang"), "import air;\n").unwrap();
        std::fs::write(base.join("air.slang"), "float fog() { return 0.0; }\n").unwrap();
        std::fs::write(extra.join("air.slang"), "invalid syntax\n").unwrap();
        let mut core = BTreeSet::new();
        gather(&dirs, "shade.slang", &[], &mut core).unwrap();
        assert!(core.contains(&base.join("air.slang")));
        assert!(!core.contains(&extra.join("air.slang")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
