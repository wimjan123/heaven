//! Arrays that lie in a file in pieces, each packed by itself without loss. Whoever needs a few rows unpacks the pieces that they lie in
//! and nothing else, so a texture can still come to the card mip by mip and a mesh block by block.

use std::ops::Range;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use zstd::bulk::{Compressor, Decompressor};

/// Bytes of a piece before it is packed. Larger ones pack hardly better, and then a small block unpacks more than it needs.
const PIECE: usize = 128 << 10;
/// What does not become at least this much smaller stays as it is, because then it can be mapped.
const WORTH: f64 = 0.95;
/// Pieces to try both ways on, and how hard.
const TRIES: usize = 6;
const QUICK: i32 = 3;

/// How the rows of an array were packed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pieces {
    /// Rows in each piece but the last.
    rows: u64,
    /// First byte 0 of every row, then byte 1 of every row. Numbers that look alike pack better that way.
    planes: bool,
    /// Where each piece ends, in bytes from the first one.
    ends: Vec<u64>,
}

impl Pieces {
    /// Packs `bytes`, of `row` bytes each, or nothing when that hardly helps.
    pub(super) fn pack(bytes: &[u8], row: usize, level: i32) -> Result<Option<(Self, Vec<u8>)>> {
        let rows = (PIECE / row).max(1);
        let pieces: Vec<&[u8]> = bytes.chunks(rows * row).collect();
        let mut quick = Compressor::new(QUICK)?;
        let mut tried = |planes: bool| -> Result<usize> {
            pieces.iter().step_by(pieces.len().div_ceil(TRIES).max(1)).map(|it| Ok(quick.compress(&turned(it, row, planes))?.len())).sum()
        };
        let planes = row > 1 && tried(true)? < tried(false)?;
        let mut packer = Compressor::new(level)?;
        let (mut out, mut ends) = (Vec::new(), Vec::with_capacity(pieces.len()));
        for piece in pieces {
            out.extend(packer.compress(&turned(piece, row, planes))?);
            ends.push(out.len() as u64);
        }
        let worth = (out.len() as f64) < bytes.len() as f64 * WORTH;
        Ok(worth.then_some((Self { rows: rows as u64, planes, ends }, out)))
    }

    /// Bytes in the file.
    pub(super) fn size(&self) -> u64 {
        self.ends.last().copied().unwrap_or_default()
    }

    pub(super) fn check(&self, count: u64, row: usize) -> Result<()> {
        ensure!(
            self.rows > 0 && self.rows.checked_mul(row as u64).is_some() && self.ends.len() as u64 == count.div_ceil(self.rows) && self.ends.is_sorted(),
            "its pieces do not add up"
        );
        Ok(())
    }

    /// Hands over these bytes of the array, a part at a time and in order, with how many came before.
    pub(super) fn pour(&self, packed: &[u8], row: usize, total: usize, range: Range<usize>, mut to: impl FnMut(usize, &[u8])) -> Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        let whole = self.rows as usize * row;
        let mut unpacker = Decompressor::new()?;
        let (mut flat, mut turned) = (vec![0; whole.min(total)], Vec::new());
        for index in range.start / whole..range.end.div_ceil(whole) {
            let (first, long) = (index * whole, whole.min(total - index * whole));
            let from = if index == 0 { 0 } else { self.ends[index - 1] as usize };
            let piece = packed.get(from..self.ends[index] as usize).context("a piece is cut off")?;
            let got = if self.planes {
                turned.resize(long, 0);
                let got = unpacker.decompress_to_buffer(piece, &mut turned[..])?;
                rows(&turned, row, &mut flat[..long]);
                got
            } else {
                unpacker.decompress_to_buffer(piece, &mut flat[..long])?
            };
            ensure!(got == long, "a piece holds {got} bytes and not {long}");
            let part = range.start.max(first)..range.end.min(first + long);
            to(part.start - range.start, &flat[part.start - first..part.end - first]);
        }
        Ok(())
    }
}

fn turned(rows: &[u8], row: usize, planes: bool) -> std::borrow::Cow<'_, [u8]> {
    if planes { (0..row).flat_map(|byte| rows.iter().skip(byte).step_by(row).copied()).collect() } else { rows.into() }
}

/// The other way round.
fn rows(planes: &[u8], row: usize, out: &mut [u8]) {
    let count = planes.len() / row;
    for (byte, plane) in planes.chunks_exact(count.max(1)).enumerate() {
        for (to, from) in out[byte..].iter_mut().step_by(row).zip(plane) {
            *to = *from;
        }
    }
}
