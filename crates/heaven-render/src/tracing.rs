//! Traced-frame GPU pipelines, transient image aliasing, bounce-light cell tables, weather draws, and camera/shader helpers.

use std::{path::Path, sync::Arc};

use anyhow::{Context, Result};
use ash::vk;
use glam::{Affine3A, Vec2, Vec3};
use heaven_asset::{blob::Blobs, packed};
use heaven_gpu::{Blend, Buffer, Cmd, Compute, Depth, Gpu, Image, ImageKind, Mips, Raster, RasterState, Reach, Shaders, Target, Top, dlss, instance};

use crate::{Camera, Dust, Frame, Lamp, LampKind, Settle, flakes, lens, shared, smoke, wishes};

/// Minimum and maximum bounce-light hash table sizes (powers of two).
/// Starts at 512k cells (16 MB) and doubles up to 2M cells (64 MB) via GPU rehash when occupancy exceeds 45%.
pub(crate) const MIN_CELLS: u32 = 1 << 19;
pub(crate) const MAX_CELLS: u32 = 1 << 21;
/// So many pictures without asking for a larger table after the card was full.
pub(crate) const CELLS_WAIT: u64 = 180;
/// Clusters of each kind in one picture. What comes after that is not drawn, and the people and what they hold come last. A slope
/// full of trees wants more than 130 thousand.
pub(crate) const MOST_CLUSTERS: u32 = 1 << 19;
pub(crate) const NEAR: f32 = 0.02;

pub(crate) struct Pictures {
    pub(crate) size: [u32; 2],
    pub(crate) visible: Image,
    /// The first cloth that one sees through, in front of what `visible` shows.
    pub(crate) veil: Image,
    pub(crate) depth: Image,
    pub(crate) surface: Image,
    pub(crate) color: Image,
    pub(crate) normal: Image,
    pub(crate) diffuse: Image,
    pub(crate) specular: Image,
    pub(crate) motion: Image,
    pub(crate) distance: Image,
    pub(crate) far: Image,
}

pub(crate) struct Passes {
    pub(crate) deform: Arc<Compute>,
    pub(crate) keep: Arc<Compute>,
    pub(crate) settle_cells: Arc<Compute>,
    pub(crate) grow_cells: Arc<Compute>,
    pub(crate) solid: Arc<Raster>,
    pub(crate) holes: Arc<Raster>,
    pub(crate) veils: Arc<Raster>,
    pub(crate) choose: Arc<Compute>,
    pub(crate) solid_clusters: Arc<Raster>,
    pub(crate) holed_clusters: Arc<Raster>,
    pub(crate) patches: Arc<Raster>,
    pub(crate) panes: Arc<Raster>,
    pub(crate) streaks: Arc<Raster>,
    pub(crate) splashes: Arc<Raster>,
    pub(crate) specks: Arc<Raster>,
    pub(crate) flakes: Arc<Raster>,
    pub(crate) gather: Arc<Compute>,
    pub(crate) shade: Arc<Compute>,
    pub(crate) hung: Arc<Compute>,
    pub(crate) leave: Arc<Compute>,
    pub(crate) repaint: Arc<Compute>,
    pub(crate) add: Arc<Compute>,
    pub(crate) bloom: Arc<Compute>,
    pub(crate) lens: [Arc<Compute>; 5],
    pub(crate) finish: Arc<Compute>,
}

/// The table that turns light into the approved colours.
pub(crate) struct Look {
    pub(crate) picture: Image,
    pub(crate) side: f32,
    pub(crate) low: f32,
    pub(crate) high: f32,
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

pub(crate) struct Cells {
    pub(crate) keys: Buffer,
    pub(crate) sums: Buffer,
    pub(crate) means: Buffer,
    pub(crate) count: u32,
}

impl Cells {
    pub(crate) fn new(gpu: &Gpu, count: u32) -> Result<Self> {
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
pub(crate) struct CellsPush {
    pub(crate) frame: u64,
    pub(crate) old_keys: u64,
    pub(crate) old_sums: u64,
    pub(crate) old_means: u64,
    pub(crate) new_keys: u64,
    pub(crate) new_sums: u64,
    pub(crate) new_means: u64,
    pub(crate) old_count: u32,
    pub(crate) new_mask: u32,
    pub(crate) history: f32,
    pub(crate) spare: u32,
}

/// Resources that a canvas, a clear or an unlit scene never needs.
pub(crate) struct Tracing {
    pub(crate) passes: Passes,
    pub(crate) wishes: wishes::Wishes,
    pub(crate) clusters: Buffer,
    pub(crate) cluster_args: Buffer,
    pub(crate) top: Top,
    pub(crate) cells: Cells,
    pub(crate) cells_used: u32,
    /// The most clusters that a picture wanted in one list.
    pub(crate) crowded: u32,
    /// The first picture that may ask for a larger table again.
    pub(crate) cells_wait: u64,
    /// In the order of [`crate::Curve`].
    pub(crate) curves: [Look; 2],
    pub(crate) pictures: Pictures,
    /// The picture without noise, still as light.
    pub(crate) clean: Image,
    pub(crate) sum: Option<Image>,
    pub(crate) smoke_half: smoke::Half,
    pub(crate) lens: Option<lens::Pictures>,
    pub(crate) bloom: Image,
}

impl Tracing {
    pub(crate) fn uses_lens(camera: &Camera, size: [u32; 2]) -> bool {
        camera.lens.is_some_and(|it| lens::active(it, camera.width, size[0].div_ceil(2)))
    }

    pub(crate) fn new(gpu: &mut Gpu, shaders: &mut Shaders, assets: &Path, size: [u32; 2], settle: Settle, camera: &Camera) -> Result<Self> {
        Self::new_with_lens(gpu, shaders, assets, size, settle, Self::uses_lens(camera, size))
    }

    pub(crate) fn new_with_lens(gpu: &mut Gpu, shaders: &mut Shaders, assets: &Path, size: [u32; 2], settle: Settle, with_lens: bool) -> Result<Self> {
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

pub(crate) fn compile(gpu: &Gpu, shaders: &mut Shaders) -> Result<Passes> {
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

pub(crate) fn transient(
    gpu: &mut Gpu,
    small: [u32; 2],
    full: [u32; 2],
    with_lens: bool,
) -> Result<(Pictures, Image, Image, smoke::Half, Option<lens::Pictures>)> {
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

/// Draw near-camera dust specks, rain streaks/splashes, and snow flakes directly into `trace.clean`.
pub(crate) fn draw_weather(cmd: &mut Cmd, trace: &Tracing, frame: &Frame, camera: &Camera, size: [u32; 2], at: u64) -> Result<()> {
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
    let passes = &trace.passes;
    // Only what is near enough to see, and never more than the card draws in a moment.
    let near = |it: &Dust| it.middle.distance(camera.eye) < it.half.length() + 9.0;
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
        cmd.draw(size[0], size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
            for (count, dust) in &sent {
                drawing
                    .with(
                        &passes.specks,
                        &Wet {
                            frame: at,
                            fall: [0.0; 3],
                            many: 0.0,
                            landing: 0.0,
                            size: size.map(|it| it as f32),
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
    if let Some(rain) = frame.rain {
        // As large as BOX and FLOOR in shaders/rain.slang.
        let (streaks, splashes) = ((rain.many * 40.0 * 40.0 * 18.0) as u32, (rain.landing * 16.0 * 16.0 * 0.16) as u32);
        let push = |count: u32| Wet {
            frame: at,
            fall: rain.fall.to_array(),
            many: rain.many,
            landing: rain.landing,
            size: size.map(|it| it as f32),
            count,
            dust: 0,
            went: rain.went.to_array(),
            spare: 0,
        };
        cmd.draw(size[0], size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
            drawing.with(&passes.streaks, &push(streaks)).meshes(streaks.div_ceil(32));
            drawing.with(&passes.splashes, &push(splashes)).meshes(splashes.div_ceil(4));
        });
        cmd.after();
        cmd.mark("rain");
    }
    if frame.flakes.iter().any(|it| it.count() > 0) {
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
                Ok(Snow { frame: at, flakes: row, size: size.map(|it| it as f32), count: it.count(), spare: 0 })
            })
            .collect::<Result<Vec<_>>>()?;
        cmd.draw(size[0], size[1], &[Target { image: &trace.clean, clear: None }], None, |drawing| {
            for push in &sent {
                drawing.with(&passes.flakes, push).meshes(push.count.div_ceil(32));
            }
        });
        cmd.after();
        cmd.mark("flakes");
    }
    Ok(())
}

/// A row of points that covers a pixel evenly after any number of steps (Halton).
pub(crate) fn halton(mut index: u32, base: u32) -> f32 {
    let (mut share, mut out) = (1.0, 0.0);
    while index > 0 {
        share /= base as f32;
        out += share * (index % base) as f32;
        index /= base;
    }
    out
}

pub(crate) fn rows(place: &Affine3A) -> [[f32; 4]; 3] {
    let (m, t) = (place.matrix3.transpose(), place.translation);
    [m.x_axis.extend(t.x).to_array(), m.y_axis.extend(t.y).to_array(), m.z_axis.extend(t.z).to_array()]
}

pub(crate) fn lamp(from: &Lamp) -> shared::Lamp {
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

pub(crate) fn far_from(last: &shared::View, camera: &Camera) -> bool {
    let (eye, ahead, right) = (Vec3::from(last.eye), Vec3::from(last.ahead), Vec3::from(last.right).length());
    let wide = (camera.width / 2.0).tan();
    eye.distance(camera.eye) > 1.5 || ahead.dot(camera.turn * Vec3::Y) < 0.6 || !(0.7..1.4).contains(&(wide / right))
}

/// How a camera looks at a picture of `size`, a little beside the middle of every pixel.
pub(crate) fn view_of(camera: &Camera, size: [u32; 2], small: [u32; 2], jitter: Vec2) -> shared::View {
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
    pub(crate) fn into(self, p: &Pictures) -> Self {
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
pub(crate) fn network_inputs<'a>(
    p: &'a Pictures,
    output: &'a Image,
    camera: &Camera,
    size: [u32; 2],
    jitter: Vec2,
    milliseconds: f32,
    reset: bool,
) -> dlss::Inputs<'a> {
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
pub(crate) fn correct(cmd: &mut Cmd, trace: &Tracing, at: u64, size: Option<[u32; 2]>) {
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
pub(crate) fn draw_panes(cmd: &mut Cmd, trace: &Tracing, at: u64, behind: &Image) {
    let (p, clusters, args) = (&trace.pictures, trace.clusters.address + 2 * u64::from(MOST_CLUSTERS) * 8, trace.cluster_args.address + 32);
    cmd.draw(p.size[0], p.size[1], &[Target { image: behind, clear: None }], Some(Depth { image: &p.depth, clear: None }), |drawing| {
        drawing.with(&trace.passes.panes, &[at, clusters, args, u64::from(MOST_CLUSTERS)]).meshes_indirect(&trace.cluster_args, 32);
    });
    cmd.after();
}

/// The same as [`instance`], but rays ask at each triangle whether it is there, because patches of ground that gives way lie over it.
pub(crate) fn asks(accel: u64, rows: [[f32; 4]; 3], index: u32, mask: u8) -> vk::AccelerationStructureInstanceKHR {
    let flags = vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE | vk::GeometryInstanceFlagsKHR::FORCE_NO_OPAQUE;
    vk::AccelerationStructureInstanceKHR {
        instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(0, flags.as_raw() as u8),
        ..instance(accel, rows, index, mask)
    }
}

/// Whether a ball can be in the picture.
pub(crate) fn inside(view: &shared::View, at: Vec3, radius: f32) -> bool {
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
