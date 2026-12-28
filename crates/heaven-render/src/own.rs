//! Settles a picture on any card with rays: shaders/own.slang takes the noise out and shaders/grow.slang smooths the edges and
//! makes the picture larger. Nothing of this is loaded while the network does it.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use ash::vk;
use heaven_gpu::{Cmd, Compute, Gpu, Image, ImageKind, Shaders};

use crate::{Pictures, shared};

struct Passes {
    gather: Arc<Compute>,
    shade: Arc<Compute>,
    follow: Arc<Compute>,
    calm: Arc<Compute>,
    join: Arc<Compute>,
    grow: Arc<Compute>,
    sharpen: Arc<Compute>,
}

/// What a picture leaves for the next one, taking turns.
struct Kept {
    guide: Image,
    matte: Image,
    shine: Image,
    way: Image,
    gleam: Image,
    moments: Image,
    quick: Image,
    air: Image,
}

struct Small {
    matte: Image,
    shine: Image,
    air: Image,
    /// Where matte and mirrored light come from.
    way: Image,
    gleam: Image,
    kept: [Kept; 2],
    /// Between the steps of `calm`, which also writes over the four above once `follow` has read them.
    soft: [Image; 4],
    lit: Image,
}

pub(crate) struct Own {
    passes: Passes,
    /// With its size, and whether it has room for mist.
    small: Option<(([u32; 2], bool), Small)>,
    large: Option<([u32; 2], [Image; 2])>,
    turn: usize,
    /// Nothing is known yet, so the next picture begins anew.
    pub fresh: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Table {
    matte: u32,
    shine: u32,
    air: u32,
    way: u32,
    gleam: u32,
    surface: u32,
    motion: u32,
    color: u32,
    diffuse: u32,
    specular: u32,
    guide_old: u32,
    guide: u32,
    guide_out: u32,
    matte_old: u32,
    matte_out: u32,
    shine_old: u32,
    shine_out: u32,
    way_old: u32,
    way_out: u32,
    gleam_old: u32,
    gleam_out: u32,
    air_old: u32,
    air_new: u32,
    air_out: u32,
    moments_old: u32,
    moments: u32,
    moments_out: u32,
    quick_old: u32,
    quick: u32,
    quick_out: u32,
    lit_out: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    frame: u64,
    own: u64,
    matte_in: u32,
    shine_in: u32,
    way_in: u32,
    gleam_in: u32,
    matte_out: u32,
    shine_out: u32,
    way_out: u32,
    gleam_out: u32,
    step: i32,
    last: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Grow {
    frame: u64,
    lit: u32,
    old: u32,
    out: u32,
    from: u32,
    strength: f32,
    motion: u32,
    size: [f32; 2],
    quick: u32,
    diffuse: u32,
}

const STEPS: [i32; 5] = [1, 2, 4, 8, 16];

impl Own {
    pub fn new(gpu: &Gpu, shaders: &mut Shaders) -> Result<Self> {
        shaders.warm(&[
            ("gather.slang", "gather", &[("SPLIT", "1")]),
            ("shade.slang", "shade", &[("SPLIT", "1")]),
            ("own.slang", "follow", &[]),
            ("own.slang", "calm", &[]),
            ("own.slang", "join", &[]),
            ("grow.slang", "grow", &[]),
            ("grow.slang", "sharpen", &[]),
        ]);
        let passes = Passes {
            gather: shaders.compute(gpu, "gather.slang", "gather", &[("SPLIT", "1")])?,
            shade: shaders.compute(gpu, "shade.slang", "shade", &[("SPLIT", "1")])?,
            follow: shaders.compute(gpu, "own.slang", "follow", &[])?,
            calm: shaders.compute(gpu, "own.slang", "calm", &[])?,
            join: shaders.compute(gpu, "own.slang", "join", &[])?,
            grow: shaders.compute(gpu, "grow.slang", "grow", &[])?,
            sharpen: shaders.compute(gpu, "grow.slang", "sharpen", &[])?,
        };
        Ok(Self { passes, small: None, large: None, turn: 0, fresh: true })
    }

    /// Makes room for pictures of these sizes.
    pub fn fit(&mut self, gpu: &mut Gpu, small: [u32; 2], large: [u32; 2], mist: bool) -> Result<()> {
        use vk::Format as F;
        if self.small.as_ref().is_none_or(|(was, _)| *was != (small, mist)) {
            self.small = None;
            let air = if mist { small } else { [8, 8] };
            let mut airs =
                (0..3).map(|_| gpu.image("light in the air", ImageKind::work(F::R16G16B16A16_SFLOAT, air[0], air[1]))).collect::<Result<Vec<_>>>()?.into_iter();
            let mut air = || airs.next().context("three of them");
            let mut work = |name, format| gpu.image(name, ImageKind::work(format, small[0], small[1]));
            let mut kept = || -> Result<Kept> {
                Ok(Kept {
                    guide: work("guide", F::R32G32_UINT)?,
                    matte: work("known matte light", F::R16G16B16A16_SFLOAT)?,
                    shine: work("known mirrored light", F::R16G16B16A16_SFLOAT)?,
                    way: work("known ways of light", F::R16G16B16A16_SFLOAT)?,
                    gleam: work("known ways of mirrored light", F::R16G16B16A16_SFLOAT)?,
                    moments: work("moments", F::R16G16B16A16_SFLOAT)?,
                    quick: work("quick memory", F::R16G16B16A16_SFLOAT)?,
                    air: air()?,
                })
            };
            let kept = [kept()?, kept()?];
            let mut light = |name| work(name, F::R16G16B16A16_SFLOAT);
            let some = [light("matte light")?, light("mirrored light")?, light("ways of light")?, light("ways of mirrored light")?];
            let soft = [light("soft")?, light("soft")?, light("soft")?, light("soft")?];
            let lit = gpu.image("lit", ImageKind { drawn: true, ..ImageKind::work(F::R16G16B16A16_SFLOAT, small[0], small[1]) })?;
            let [matte, shine, way, gleam] = some;
            self.small = Some(((small, mist), Small { matte, shine, air: air()?, way, gleam, kept, soft, lit }));
            self.fresh = true;
        }
        if self.large.as_ref().is_none_or(|(size, _)| *size != large) {
            self.large = None;
            let mut work = || gpu.image("kept picture", ImageKind::work(F::R16G16B16A16_SFLOAT, large[0], large[1]));
            self.large = Some((large, [work()?, work()?]));
            self.fresh = true;
        }
        Ok(())
    }

    /// Where the shading pass leaves its light.
    pub fn targets(&self) -> [u32; 5] {
        self.small.as_ref().map_or([0; 5], |(_, it)| [it.matte.storage[0], it.shine.storage[0], it.air.storage[0], it.way.storage[0], it.gleam.storage[0]])
    }

    pub fn gather(&self) -> &Compute {
        &self.passes.gather
    }

    pub fn shade(&self) -> &Compute {
        &self.passes.shade
    }

    /// The picture without noise and still small, as light. Glass goes over it after [`Own::calm`].
    pub fn lit(&self) -> Option<&Image> {
        self.small.as_ref().map(|(_, it)| &it.lit)
    }

    /// `frame` is the address of the [`shared::Frame`].
    pub fn calm(&mut self, cmd: &mut Cmd, frame: u64, p: &Pictures) -> Result<()> {
        let ((size, _), small) = self.small.as_ref().context("no room yet")?;
        self.turn = 1 - self.turn;
        self.fresh = false;
        let (now, old) = (&small.kept[self.turn], &small.kept[1 - self.turn]);
        let table = Table {
            matte: small.matte.sampled,
            shine: small.shine.sampled,
            air: small.air.sampled,
            way: small.way.sampled,
            gleam: small.gleam.sampled,
            surface: p.surface.sampled,
            motion: p.motion.sampled,
            color: p.color.sampled,
            diffuse: p.diffuse.sampled,
            specular: p.specular.sampled,
            guide_old: old.guide.sampled,
            guide: now.guide.sampled,
            guide_out: now.guide.storage[0],
            matte_old: old.matte.sampled,
            matte_out: now.matte.storage[0],
            shine_old: old.shine.sampled,
            shine_out: now.shine.storage[0],
            way_old: old.way.sampled,
            way_out: now.way.storage[0],
            gleam_old: old.gleam.sampled,
            gleam_out: now.gleam.storage[0],
            air_old: old.air.sampled,
            air_new: now.air.sampled,
            air_out: now.air.storage[0],
            moments_old: old.moments.sampled,
            moments: now.moments.sampled,
            moments_out: now.moments.storage[0],
            quick_old: old.quick.sampled,
            quick: now.quick.sampled,
            quick_out: now.quick.storage[0],
            lit_out: small.lit.storage[0],
        };
        let own = cmd.give(&[table])?;
        let mut push =
            Push { frame, own, matte_in: 0, shine_in: 0, way_in: 0, gleam_in: 0, matte_out: 0, shine_out: 0, way_out: 0, gleam_out: 0, step: 0, last: 0 };
        cmd.pixels(&self.passes.follow, &push, size[0], size[1]);
        cmd.after();
        cmd.mark("follow");
        let mut from = [now.matte.sampled, now.shine.sampled, now.way.sampled, now.gleam.sampled];
        for (index, step) in STEPS.into_iter().enumerate() {
            let [a, b, c, d] = &small.soft;
            let to = if index % 2 == 0 { [a, b, c, d] } else { [&small.matte, &small.shine, &small.way, &small.gleam] };
            push = Push {
                matte_in: from[0],
                shine_in: from[1],
                way_in: from[2],
                gleam_in: from[3],
                matte_out: to[0].storage[0],
                shine_out: to[1].storage[0],
                way_out: to[2].storage[0],
                gleam_out: to[3].storage[0],
                step,
                last: u32::from(index + 1 == STEPS.len()),
                ..push
            };
            cmd.pixels(&self.passes.calm, &push, size[0], size[1]);
            cmd.after();
            from = [to[0].sampled, to[1].sampled, to[2].sampled, to[3].sampled];
        }
        cmd.mark("calm");
        push = Push { matte_in: from[0], shine_in: from[1], way_in: from[2], gleam_in: from[3], ..push };
        cmd.pixels(&self.passes.join, &push, size[0], size[1]);
        cmd.after();
        cmd.mark("join");
        Ok(())
    }

    /// The finished picture lands in `out`, as light.
    pub fn grow(&self, cmd: &mut Cmd, frame: u64, p: &Pictures, out: &Image) -> Result<()> {
        let (Some((_, small)), Some((large_size, large))) = (&self.small, &self.large) else { bail!("no room yet") };
        let (new, kept) = (&large[self.turn], &large[1 - self.turn]);
        let grow = Grow {
            frame,
            lit: small.lit.sampled,
            old: kept.sampled,
            out: new.storage[0],
            from: new.sampled,
            strength: 1.0,
            motion: p.motion.sampled,
            size: large_size.map(|it| it as f32),
            quick: small.kept[self.turn].quick.sampled,
            diffuse: p.diffuse.sampled,
        };
        cmd.pixels(&self.passes.grow, &grow, large_size[0], large_size[1]);
        cmd.after();
        cmd.pixels(&self.passes.sharpen, &Grow { out: out.storage[0], ..grow }, large_size[0], large_size[1]);
        cmd.after();
        cmd.mark("grow");
        Ok(())
    }
}

const _: () = assert!(size_of::<shared::Frame>() % 8 == 0);

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, f32::consts::PI, path::Path};

    use glam::{Affine3A, Vec3, Vec4};
    use heaven_asset::{
        blob::{Blobs, Writer},
        pack,
    };

    use super::*;
    use crate::{Camera, Frame, Lamp, LampKind, Quality, Renderer, Settle, Thing, read_half};

    const DARK: f32 = 0.01;

    /// A floor that is nearly black, so that its light without its colour is large.
    fn floor(gpu: &mut Gpu, renderer: &mut Renderer) -> Thing {
        let points = [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
        let mut out = Writer::default();
        out.put("points", "f32x3", &points)
            .put("frames", "u32x2", &[pack::frame(Vec3::Z, Vec4::new(1.0, 0.0, 0.0, 1.0)); 4])
            .put("uv", "f32x2", &[[0.0f32; 2]; 4])
            .put("indices", "u32", &[0u32, 1, 2, 0, 2, 3]);
        let path = std::env::temp_dir().join(format!("heaven-own-{}", std::process::id()));
        let part = pack::MeshPart { slot: "all".into(), first: 0, count: 6, casts_shadow: true, ..Default::default() };
        out.save(
            &path,
            "mesh",
            &pack::Mesh { stamp: String::new(), parts: vec![part], min: points[0].into(), max: points[2].into(), influences: 0, bones: vec![] },
        )
        .unwrap();
        let blobs = Blobs::open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let paint = renderer.material(pack::Material {
            kind: "plain".into(),
            values: BTreeMap::from([("color".into(), vec![DARK; 3]), ("rough".into(), vec![1.0]), ("specular".into(), vec![0.0])]),
            ..Default::default()
        });
        let shape = renderer.shape(gpu, "floor", &blobs, vec![paint]).unwrap();
        Thing { id: 1, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false }
    }

    /// Right under it the floor is this bright, without its colour.
    fn lamp(high: f32, bright: f32) -> Lamp {
        Lamp {
            kind: LampKind::Sphere,
            at: Vec3::Z * high,
            ahead: Vec3::NEG_Z,
            power: Vec3::splat(bright * PI * high * high),
            radius: high * 0.1,
            reach: 1000.0,
            shadow: true,
            people_only: false,
            mirrored: 1.0,
            housing: 0.0,
        }
    }

    /// How many numbers of each picture that is kept are none, or too large. Light is never brighter than the brightest answer, and
    /// what falls off the end of half precision becomes infinite on one card and 65504 on another.
    fn lost(gpu: &mut Gpu, renderer: &Renderer) -> [usize; 6] {
        let own = renderer.own.as_ref().unwrap();
        let kept = &own.small.as_ref().unwrap().1.kept[own.turn];
        [(&kept.matte, 2e4), (&kept.shine, 2e4), (&kept.way, 2e4), (&kept.gleam, 2e4), (&kept.moments, 6e4), (&kept.quick, 2e4)]
            .map(|(it, most)| read_half(gpu, it).unwrap().as_flattened().iter().filter(|it| !(it.abs() <= most)).count())
    }

    /// Light is kept in half precision, which ends at 65504. On a machine without a graphics card set HEAVEN_NO_CARD=1.
    #[test]
    fn no_light_is_too_bright_to_remember() {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return;
        }
        let mut gpu = Gpu::new(None).unwrap();
        let mut renderer =
            Renderer::new(&mut gpu, &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"), [256, 144], Settle::Own(Quality::Whole)).unwrap();
        let floor = floor(&mut gpu, &mut renderer);
        let draw = |gpu: &mut Gpu, renderer: &mut Renderer, lamps: Vec<Lamp>, times: u32| {
            let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), lamps, things: vec![floor.clone()], ..Default::default() };
            for _ in 0..times {
                renderer.draw(gpu, &frame).unwrap();
            }
            lost(gpu, renderer)
        };
        let mut wrong = Vec::new();
        // The square of 300 is more than that.
        wrong.push(("bright", draw(&mut gpu, &mut renderer, vec![lamp(2.0, 300.0)], 8)));
        // One bright spot in the dark, and then all of it is as bright. What the spot learns from its neighbours comes on top.
        draw(&mut gpu, &mut renderer, vec![Lamp { shadow: false, ..lamp(0.006, 19000.0) }, lamp(2.0, 0.1)], 48);
        for _ in 0..4 {
            wrong.push(("brighter", draw(&mut gpu, &mut renderer, vec![lamp(2.0, 19000.0)], 1)));
        }
        eprintln!("{wrong:?}");
        assert!(wrong.iter().all(|(_, it)| *it == [0; 6]), "{wrong:?}");

        // Whatever still went wrong once is not believed.
        let own = renderer.own.as_ref().unwrap();
        let kept = &own.small.as_ref().unwrap().1.kept[own.turn];
        gpu.once(|cmd| {
            for image in [&kept.matte, &kept.shine, &kept.way, &kept.gleam, &kept.moments, &kept.quick] {
                cmd.clear(image, [f32::NAN; 4]);
            }
            cmd.after();
            Ok(())
        })
        .unwrap();
        assert_eq!(draw(&mut gpu, &mut renderer, vec![lamp(2.0, 25.0)], 1), [0; 6]);
        draw(&mut gpu, &mut renderer, vec![lamp(2.0, 25.0)], 47);
        let light = renderer.read_light(&mut gpu).unwrap()[72 * 256 + 128][0];
        assert!((light / (DARK * 25.0) - 1.0).abs() < 0.05, "{light}");
        renderer.close(&gpu);
    }
}
