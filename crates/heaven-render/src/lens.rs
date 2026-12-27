use std::sync::Arc;

use anyhow::Result;
use ash::vk;
use heaven_gpu::{Cmd, Compute, Gpu, Image, ImageKind};

use crate::frame::Lens;

/// What the lens needs between its steps, at half the size.
pub(crate) struct Pictures {
    size: [u32; 2],
    half: Image,
    tiles: Image,
    blur: Image,
    out: Image,
    /// Where hair was seen lately, in the last picture and in this one.
    hair: [Image; 2],
    /// Whether the last picture went through here.
    going: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    from: u32,
    far: u32,
    half_in: u32,
    half_out: u32,
    tiles_in: u32,
    tiles_out: u32,
    blur: u32,
    out: u32,
    motion: u32,
    hair_in: u32,
    hair_out: u32,
    fresh: u32,
    size: [f32; 2],
    small: [f32; 2],
    focus: f32,
    strength: f32,
    most: f32,
}

/// Millimetres.
const SENSOR: f32 = 36.0;

/// Whether the lens blurs enough to need its own pictures.
pub(crate) fn active(lens: Lens, width: f32, half_width: u32) -> bool {
    let long = SENSOR / 2.0 / (width / 2.0).tan();
    let focus = (lens.focus * 1000.0).max(long * 1.01);
    long * long / (lens.fstop.max(0.1) * (focus - long)) / 2.0 / SENSOR * half_width as f32 >= 0.4
}

impl Pictures {
    /// Image kinds for the transient lens intermediates (`[out, half, tiles, blur]`), which can alias with earlier frame images.
    pub fn transient_kinds([width, height]: [u32; 2]) -> [(&'static str, ImageKind); 4] {
        let format = vk::Format::R16G16B16A16_SFLOAT;
        let (w, h) = (width.div_ceil(2), height.div_ceil(2));
        [
            ("through the lens", ImageKind::work(format, width, height)),
            ("half", ImageKind::work(format, w, h)),
            ("tiles", ImageKind::work(vk::Format::R16G16_SFLOAT, w.div_ceil(16), h.div_ceil(16))),
            ("blur", ImageKind::work(format, w, h)),
        ]
    }

    pub fn from_aliased(gpu: &mut Gpu, [width, height]: [u32; 2], [out, half, tiles, blur]: [Image; 4]) -> Result<Self> {
        Ok(Self {
            size: [width, height],
            half,
            tiles,
            blur,
            out,
            hair: [
                gpu.image("hair seen", ImageKind::work(vk::Format::R16G16_SFLOAT, width, height))?,
                gpu.image("hair seen", ImageKind::work(vk::Format::R16G16_SFLOAT, width, height))?,
            ],
            going: false,
        })
    }

    /// Returns the number of the picture as the lens sees it, which is `from` when all of it is sharp.
    #[allow(clippy::too_many_arguments)]
    pub fn run(&mut self, cmd: &mut Cmd, passes: &[Arc<Compute>; 5], lens: Lens, width: f32, from: u32, far: u32, motion: u32, cut: bool) -> u32 {
        let [w, h] = [self.half.width(), self.half.height()];
        let long = SENSOR / 2.0 / (width / 2.0).tan();
        let focus = (lens.focus * 1000.0).max(long * 1.01);
        // The disc of a point far away, as half its width on the sensor and then in pixels.
        let disc = long * long / (lens.fstop.max(0.1) * (focus - long)) / 2.0 / SENSOR * w as f32;
        if disc < 0.4 {
            self.going = false;
            return from;
        }
        self.hair.swap(0, 1);
        let [was, now] = &self.hair;
        let push = Push {
            from,
            far,
            half_in: self.half.sampled,
            half_out: self.half.storage[0],
            tiles_in: self.tiles.sampled,
            tiles_out: self.tiles.storage[0],
            blur: self.blur.storage[0],
            out: self.out.storage[0],
            motion,
            hair_in: was.sampled,
            hair_out: now.storage[0],
            fresh: u32::from(cut || !self.going),
            size: self.size.map(|it| it as f32),
            small: [w as f32, h as f32],
            focus: lens.focus,
            strength: disc,
            most: h as f32 * 0.045,
        };
        self.going = true;
        cmd.layout(&[&self.half, &self.tiles, &self.blur, &self.out], vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL);
        let [remember, prepare, tiles, gather, mix] = passes;
        cmd.pixels(remember, &push, self.size[0], self.size[1]);
        cmd.pixels(prepare, &push, w, h);
        cmd.after();
        cmd.pixels(tiles, &push, self.tiles.width(), self.tiles.height());
        cmd.after();
        cmd.pixels(gather, &push, w, h);
        cmd.after();
        cmd.pixels(mix, &Push { half_in: self.blur.sampled, hair_in: now.sampled, ..push }, self.size[0], self.size[1]);
        cmd.after();
        self.out.sampled
    }
}
