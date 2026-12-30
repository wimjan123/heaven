//! Arrays that lie in a file in pieces, each packed by itself without loss. Whoever needs a few rows unpacks the pieces that they lie in
//! and nothing else, so a texture can still come to the card mip by mip and a mesh block by block.

use std::{borrow::Cow, ops::Range};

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

/// How the bytes of a piece lie before they are packed. All of it goes back exactly, and only how small it gets differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Laid {
    Rows,
    /// First byte 0 of every row, then byte 1 of every row. Numbers that look alike pack better that way.
    Planes,
    /// Samples of 16 bits, as how far each is from where the ones before it point. See [`waves`].
    Waves,
}

/// How the rows of an array were packed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pieces {
    /// Rows in each piece but the last.
    rows: u64,
    laid: Laid,
    /// Where each piece ends, in bytes from the first one.
    ends: Vec<u64>,
}

impl Pieces {
    /// Packs `bytes`, of `row` bytes each, or nothing when that hardly helps. `sound` says that they are samples of 16 bits.
    pub(super) fn pack(bytes: &[u8], row: usize, sound: bool, level: i32) -> Result<Option<(Self, Vec<u8>)>> {
        let rows = (PIECE / row).max(1);
        let pieces: Vec<&[u8]> = bytes.chunks(rows * row).collect();
        let mut quick = Compressor::new(QUICK)?;
        let mut tried = |laid: Laid| -> Result<usize> {
            pieces.iter().step_by(pieces.len().div_ceil(TRIES).max(1)).map(|it| Ok(quick.compress(&laid.out(it, row))?.len())).sum()
        };
        let (mut laid, mut least) = (Laid::Rows, tried(Laid::Rows)?);
        for (other, fits) in [(Laid::Planes, row > 1), (Laid::Waves, sound)] {
            let size = if fits { tried(other)? } else { usize::MAX };
            if size < least {
                (laid, least) = (other, size);
            }
        }
        let mut packer = Compressor::new(level)?;
        let (mut out, mut ends) = (Vec::new(), Vec::with_capacity(pieces.len()));
        for piece in pieces {
            out.extend(packer.compress(&laid.out(piece, row))?);
            ends.push(out.len() as u64);
        }
        let worth = (out.len() as f64) < bytes.len() as f64 * WORTH;
        Ok(worth.then_some((Self { rows: rows as u64, laid, ends }, out)))
    }

    /// Bytes in the file.
    pub(super) fn size(&self) -> u64 {
        self.ends.last().copied().unwrap_or_default()
    }

    /// Rows in each piece but the last.
    pub(super) fn rows(&self) -> usize {
        self.rows as usize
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
        let (mut flat, mut other) = (vec![0; whole.min(total)], Vec::new());
        for index in range.start / whole..range.end.div_ceil(whole) {
            let (first, long) = (index * whole, whole.min(total - index * whole));
            let from = if index == 0 { 0 } else { self.ends[index - 1] as usize };
            let piece = packed.get(from..self.ends[index] as usize).context("a piece is cut off")?;
            let got = if self.laid == Laid::Rows {
                unpacker.decompress_to_buffer(piece, &mut flat[..long])?
            } else {
                let long = long + self.laid.more(row);
                other.resize(long, 0);
                let got = unpacker.decompress_to_buffer(piece, &mut other[..])?;
                ensure!(got == long, "a piece holds {got} bytes and not {long}");
                self.laid.back(&other, row, &mut flat[..got - self.laid.more(row)]);
                got - self.laid.more(row)
            };
            ensure!(got == long, "a piece holds {got} bytes and not {long}");
            let part = range.start.max(first)..range.end.min(first + long);
            to(part.start - range.start, &flat[part.start - first..part.end - first]);
        }
        Ok(())
    }
}

impl Laid {
    fn out(self, rows: &[u8], row: usize) -> Cow<'_, [u8]> {
        match self {
            Self::Rows => rows.into(),
            Self::Planes => (0..row).flat_map(|byte| rows.iter().skip(byte).step_by(row).copied()).collect(),
            Self::Waves => waves(rows, row / 2).into(),
        }
    }

    /// Bytes that a piece has more this way.
    fn more(self, row: usize) -> usize {
        if self == Self::Waves { row / 2 } else { 0 }
    }

    /// The other way round.
    fn back(self, laid: &[u8], row: usize, rows: &mut [u8]) {
        if self == Self::Waves {
            return samples(laid, row / 2, rows);
        }
        let count = (rows.len() / row).max(1);
        for (byte, plane) in laid.chunks_exact(count).enumerate() {
            for (to, from) in rows[byte..].iter_mut().step_by(row).zip(plane) {
                *to = *from;
            }
        }
    }
}

/// The second channel is written as how far it is from the first.
const BESIDE: u8 = 128;
/// So many times at most a channel becomes the steps between its samples.
const STEPS: u8 = 4;

/// Each channel by itself: one byte that says how it is written, then the high bytes of all its numbers, then the low ones. A number is a
/// step from the sample before it, or a step between those steps, whatever leaves the smallest ones. All of it goes round at 16 bits, so
/// nothing is ever lost.
pub(super) fn waves(rows: &[u8], channels: usize) -> Vec<u8> {
    let whole: Vec<Vec<i16>> =
        (0..channels).map(|it| rows.chunks_exact(2 * channels).map(|row| i16::from_le_bytes([row[2 * it], row[2 * it + 1]])).collect()).collect();
    let mut out = Vec::with_capacity(rows.len() + channels);
    for (index, channel) in whole.iter().enumerate() {
        let (mut how, mut numbers) = least(channel.clone());
        if index == 1 {
            let beside = least(channel.iter().zip(&whole[0]).map(|(it, first)| it.wrapping_sub(*first)).collect());
            if loud(&beside.1) < loud(&numbers) {
                (how, numbers) = (beside.0 | BESIDE, beside.1);
            }
        }
        // The sign goes to the lowest bit, so that a small number has an empty high byte, whichever way it goes.
        let folded = |it: &i16| ((it << 1) ^ (it >> 15)).to_le_bytes();
        out.push(how);
        out.extend(numbers.iter().map(|it| folded(it)[1]));
        out.extend(numbers.iter().map(|it| folded(it)[0]));
    }
    out
}

fn loud(numbers: &[i16]) -> u64 {
    numbers.iter().map(|it| u64::from(it.unsigned_abs())).sum()
}

fn least(mut numbers: Vec<i16>) -> (u8, Vec<i16>) {
    let mut best = (0, numbers.clone());
    for steps in 1..=STEPS {
        let mut last = 0;
        numbers.iter_mut().for_each(|it| *it = it.wrapping_sub(std::mem::replace(&mut last, *it)));
        if loud(&numbers) < loud(&best.1) {
            best = (steps, numbers.clone());
        }
    }
    best
}

pub(super) fn samples(laid: &[u8], channels: usize, rows: &mut [u8]) {
    let count = rows.len() / (2 * channels);
    for (index, channel) in laid.chunks_exact(1 + 2 * count).enumerate() {
        let (high, low) = channel[1..].split_at(count);
        let mut last = [0i16; STEPS as usize];
        let steps = &mut last[..usize::from(channel[0] & !BESIDE).min(usize::from(STEPS))];
        for (at, (high, low)) in high.iter().zip(low).enumerate() {
            let folded = u16::from_le_bytes([*low, *high]);
            let mut it = (folded >> 1) as i16 ^ -((folded & 1) as i16);
            for last in steps.iter_mut() {
                it = it.wrapping_add(*last);
                *last = it;
            }
            let row = at * 2 * channels;
            if channel[0] & BESIDE != 0 {
                it = it.wrapping_add(i16::from_le_bytes([rows[row], rows[row + 1]]));
            }
            rows[row + 2 * index..][..2].copy_from_slice(&it.to_le_bytes());
        }
    }
}
