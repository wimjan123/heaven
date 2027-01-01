//! Output image access, deferred photo capture, and synchronous GPU readback helpers for [`Renderer`].

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_gpu::{Buffer, Gpu, Image, Reach};

use crate::{Photo, Renderer};

/// A finished picture on its way back from the card, for a saved game.
pub(crate) struct Behind {
    pub(crate) back: Buffer,
    pub(crate) size: [u32; 2],
    /// The work of the card that brings it. None before it was asked, and the highest number while that is written.
    pub(crate) done: Option<u64>,
}

impl Behind {
    pub(crate) fn new(gpu: &Gpu, size: [u32; 2]) -> Result<Self> {
        Ok(Self { back: gpu.buffer("photo read", u64::from(size[0]) * u64::from(size[1]) * 4, Reach::Read)?, size, done: None })
    }
}

impl Renderer {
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

    /// Where the points of something that bends were in the last picture, before [`crate::Thing::place`]. For tests.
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
pub(crate) fn read_half(gpu: &mut Gpu, image: &Image) -> Result<Vec<[f32; 4]>> {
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
