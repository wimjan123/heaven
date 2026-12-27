//! Optional, bounded copies from a frame submission. A slot stays occupied until the reader takes it.

use anyhow::{Context, Result, ensure};
use heaven_gpu::{Buffer, Cmd, Gpu, Image, Reach};

use crate::{ImageId, words::Writer};

/// Mapped RGBA8 rows from the top. Borrowing the pixels keeps the slot from being reused.
pub struct Readback<'a> {
    pub image: Option<ImageId>,
    pub size: [u32; 2],
    pub pixels: &'a [u8],
}

struct Slot {
    back: Buffer,
    image: Option<ImageId>,
    size: [u32; 2],
    done: u64,
}

/// Install on [`crate::Renderer::readbacks`] before asking for [`crate::Frame::readbacks`].
#[derive(Default)]
pub struct Readbacks {
    slots: Vec<Slot>,
    first: usize,
    count: usize,
    bytes: usize,
}

fn bytes([w, h]: [u32; 2]) -> Option<usize> {
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

impl Readbacks {
    /// Each slot can hold any picture of at most this many pixels.
    pub fn new(gpu: &Gpu, size: [u32; 2], slots: usize) -> Result<Self> {
        let bytes = bytes(size).filter(|n| *n > 0).context("invalid readback size")?;
        let mut ring = Self { bytes, ..Default::default() };
        for _ in 0..slots {
            ring.slots.push(Slot { back: gpu.buffer("finished picture", bytes as u64, Reach::Read)?, image: None, size, done: 0 });
        }
        Ok(ring)
    }

    pub fn available(&self) -> usize {
        self.slots.len() - self.count
    }

    /// Take the oldest completed copy without waiting. None if empty or still in flight.
    pub fn poll(&mut self, gpu: &Gpu) -> Option<Readback<'_>> {
        if self.count == 0 {
            return None;
        }
        let slot = &self.slots[self.first];
        if !gpu.reached(slot.done) {
            return None;
        }
        self.first = (self.first + 1) % self.slots.len();
        self.count -= 1;
        Some(Readback { image: slot.image, size: slot.size, pixels: &slot.back.read()[..bytes(slot.size)?] })
    }

    /// Check the entire batch before recording any commands.
    pub(super) fn check(&self, images: &Writer, out: &Image, requests: &[Option<ImageId>]) -> Result<()> {
        ensure!(requests.len() <= self.available(), "not enough free readback slots");
        for id in requests {
            let from = match id {
                Some(id) => images.canvas_image(*id)?,
                None => out,
            };
            ensure!(bytes([from.width(), from.height()]).is_some_and(|n| n <= self.bytes), "picture exceeds readback slot size");
        }
        Ok(())
    }

    pub(super) fn record(&mut self, cmd: &mut Cmd, images: &Writer, out: &Image, requests: &[Option<ImageId>]) {
        if requests.is_empty() {
            return;
        }
        cmd.after();
        let n = self.slots.len();
        for (i, &id) in requests.iter().enumerate() {
            let slot = &mut self.slots[(self.first + self.count + i) % n];
            let from = id.map_or(out, |id| images.found(id).expect("checked canvas"));
            slot.image = id;
            slot.size = [from.width(), from.height()];
            cmd.save(from, &slot.back);
        }
        cmd.mark("readback");
    }

    pub(super) fn submitted(&mut self, count: usize, done: u64) {
        let n = self.slots.len();
        for _ in 0..count {
            self.slots[(self.first + self.count) % n].done = done;
            self.count += 1;
        }
    }
}
