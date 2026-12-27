//! Optional, bounded copies from a frame submission. A slot stays occupied until the reader takes it.

use std::collections::VecDeque;

use anyhow::{Context, Result, ensure};
use ash::vk;
use heaven_gpu::{Buffer, Cmd, Compute, Gpu, Image, Reach};

use crate::{ImageId, words::Writer};

/// Pixel layout written into each readback buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadbackFormat {
    /// Four bytes per pixel, rows from the top.
    #[default]
    Rgba,
    /// BT.709 limited-range NV12 (Y plane followed by interleaved UV at half height).
    /// Requires width divisible by 4 and even height.
    Nv12,
}

impl ReadbackFormat {
    pub fn bytes(self, [w, h]: [u32; 2]) -> Option<usize> {
        let pixels = (w as usize).checked_mul(h as usize)?;
        match self {
            Self::Rgba => pixels.checked_mul(4),
            Self::Nv12 => pixels.checked_mul(3).map(|n| n / 2),
        }
    }
}

/// Mapped rows from the top. Borrowing the pixels keeps the slot from being reused.
pub struct Readback<'a> {
    pub image: Option<ImageId>,
    pub size: [u32; 2],
    pub format: ReadbackFormat,
    pub pixels: &'a [u8],
}

/// Owned readback buffer loaned from [`Readbacks`], so a background thread can write directly from the mapped bytes
/// without copying and then return it through [`Readbacks::recycle`].
pub struct ReadbackBuffer {
    pub image: Option<ImageId>,
    pub size: [u32; 2],
    pub format: ReadbackFormat,
    buffer: Buffer,
    len: usize,
}

impl ReadbackBuffer {
    pub fn pixels(&self) -> &[u8] {
        &self.buffer.read()[..self.len]
    }
}

struct Pending {
    back: Buffer,
    image: Option<ImageId>,
    size: [u32; 2],
    done: u64,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Nv12Push {
    out: u64,
    from: u32,
    width: u32,
    height: u32,
    spare: u32,
}

/// Install on [`crate::Renderer::readbacks`] before asking for [`crate::Frame::readbacks`].
#[derive(Default)]
pub struct Readbacks {
    free: Vec<Buffer>,
    inflight: VecDeque<Pending>,
    /// Keeps the buffer borrowed by the most recent [`Self::poll`] alive until the next poll, record or take.
    held: Option<Buffer>,
    format: ReadbackFormat,
    bytes: usize,
}

impl Readbacks {
    /// Each slot can hold any RGBA8 picture of at most this many pixels.
    pub fn new(gpu: &Gpu, size: [u32; 2], slots: usize) -> Result<Self> {
        Self::with_format(gpu, size, slots, ReadbackFormat::Rgba)
    }

    /// Each slot holds a BT.709 limited-range NV12 picture converted on the GPU.
    /// `size` must have width divisible by 4 and even height.
    pub fn new_nv12(gpu: &Gpu, size: [u32; 2], slots: usize) -> Result<Self> {
        ensure!(size[0] > 0 && size[1] > 0 && size[0] % 4 == 0 && size[1] % 2 == 0, "NV12 readback needs width % 4 == 0 and height % 2 == 0");
        Self::with_format(gpu, size, slots, ReadbackFormat::Nv12)
    }

    fn with_format(gpu: &Gpu, size: [u32; 2], slots: usize, format: ReadbackFormat) -> Result<Self> {
        let bytes = format.bytes(size).filter(|n| *n > 0).context("invalid readback size")?;
        let mut free = Vec::with_capacity(slots);
        for _ in 0..slots {
            free.push(gpu.buffer("finished picture", bytes as u64, Reach::Read)?);
        }
        Ok(Self { free, inflight: VecDeque::with_capacity(slots), held: None, format, bytes })
    }

    pub fn format(&self) -> ReadbackFormat {
        self.format
    }

    pub fn available(&self) -> usize {
        self.free.len() + usize::from(self.held.is_some())
    }

    pub fn pending(&self) -> usize {
        self.inflight.len()
    }

    fn reclaim_held(&mut self) {
        if let Some(buffer) = self.held.take() {
            self.free.push(buffer);
        }
    }

    /// Take the oldest completed copy without waiting. None if empty or still in flight.
    pub fn poll(&mut self, gpu: &Gpu) -> Option<Readback<'_>> {
        self.reclaim_held();
        let front = self.inflight.front()?;
        if !gpu.reached(front.done) {
            return None;
        }
        let pending = self.inflight.pop_front()?;
        let len = self.format.bytes(pending.size)?;
        let buffer = self.held.insert(pending.back);
        Some(Readback { image: pending.image, size: pending.size, format: self.format, pixels: &buffer.read()[..len] })
    }

    /// Take the oldest completed copy as an owned buffer without waiting.
    /// Return it through [`Self::recycle`] once its bytes have been consumed.
    pub fn take(&mut self, gpu: &Gpu) -> Option<ReadbackBuffer> {
        self.reclaim_held();
        let front = self.inflight.front()?;
        if !gpu.reached(front.done) {
            return None;
        }
        let pending = self.inflight.pop_front()?;
        let len = self.format.bytes(pending.size)?;
        Some(ReadbackBuffer { image: pending.image, size: pending.size, format: self.format, buffer: pending.back, len })
    }

    /// Wait for the oldest in-flight copy and return it as an owned buffer. None if no copies are pending.
    pub fn take_wait(&mut self, gpu: &Gpu) -> Result<Option<ReadbackBuffer>> {
        self.reclaim_held();
        let Some(pending) = self.inflight.pop_front() else { return Ok(None) };
        gpu.wait(pending.done)?;
        let len = self.format.bytes(pending.size).context("invalid readback size")?;
        Ok(Some(ReadbackBuffer { image: pending.image, size: pending.size, format: self.format, buffer: pending.back, len }))
    }

    /// Return a buffer taken with [`Self::take`] or [`Self::take_wait`] to the free pool.
    pub fn recycle(&mut self, buffer: ReadbackBuffer) {
        if buffer.buffer.size as usize == self.bytes {
            self.free.push(buffer.buffer);
        }
    }

    /// Check the entire batch before recording any commands.
    pub(super) fn check(&self, images: &Writer, out: &Image, requests: &[Option<ImageId>]) -> Result<()> {
        ensure!(requests.len() <= self.available(), "not enough free readback slots");
        for id in requests {
            let from = match id {
                Some(id) => images.canvas_image(*id)?,
                None => out,
            };
            let size = [from.width(), from.height()];
            if self.format == ReadbackFormat::Nv12 {
                ensure!(from.kind.format == vk::Format::R8G8B8A8_UNORM, "NV12 readback requires R8G8B8A8_UNORM image");
                ensure!(size[0] % 4 == 0 && size[1] % 2 == 0, "NV12 readback needs width % 4 == 0 and height % 2 == 0");
            }
            ensure!(self.format.bytes(size).is_some_and(|n| n <= self.bytes), "picture exceeds readback slot size");
        }
        Ok(())
    }

    pub(super) fn record(&mut self, cmd: &mut Cmd, images: &Writer, out: &Image, nv12: Option<&Compute>, requests: &[Option<ImageId>]) {
        if requests.is_empty() {
            return;
        }
        self.reclaim_held();
        cmd.after();
        for &id in requests {
            let back = self.free.pop().expect("checked available readback slots");
            let from = id.map_or(out, |id| images.found(id).expect("checked canvas"));
            let size = [from.width(), from.height()];
            match self.format {
                ReadbackFormat::Rgba => cmd.save(from, &back),
                ReadbackFormat::Nv12 => {
                    let pass = nv12.expect("NV12 pass prepared before recording");
                    let push = Nv12Push { out: back.address, from: from.sampled, width: size[0], height: size[1], spare: 0 };
                    cmd.compute(pass, &push, [(size[0] >> 2).div_ceil(8), (size[1] >> 1).div_ceil(8), 1]);
                }
            }
            self.inflight.push_back(Pending { back, image: id, size, done: u64::MAX });
        }
        cmd.after();
        cmd.mark("readback");
    }

    pub(super) fn submitted(&mut self, count: usize, done: u64) {
        let start = self.inflight.len().saturating_sub(count);
        for slot in self.inflight.iter_mut().skip(start) {
            slot.done = done;
        }
    }
}
