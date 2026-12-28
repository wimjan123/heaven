//! What a picture saw, told back to the processor: how wide it would like each texture, and which blocks were in it.
//! Only that has to be sharp, so the rest of a city takes little memory.

use anyhow::Result;
use heaven_gpu::{Buffer, Cmd, Gpu, Reach};

/// As many textures as the table of the card has room for.
pub(crate) const TEXTURES: usize = 8192;
/// Blocks behind these always count as seen.
pub(crate) const BLOCKS: usize = 1 << 15;

/// How a block is in a picture: `SAW` and `MET` in shaders/frame.slang.
pub(crate) const SAW: u32 = 1;
pub(crate) const MET: u32 = 2;

struct Round {
    back: Buffer,
    /// Which picture this is about, and what the clock of the card says when it is there. 0 when it was read.
    number: u64,
    done: u64,
}

/// Behind those: how much sky the eye sees around it (2 slots, see outside.rs) and live bounce cells (1 slot).
const EXTRA: usize = 3;
/// And behind those, in what comes back: how many clusters each of the three lists of a picture wanted.
const LISTS: usize = 3;

pub(crate) struct Wishes {
    card: Buffer,
    rounds: [Round; 3],
}

impl Wishes {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let size = ((TEXTURES + BLOCKS + EXTRA) * 4) as u64;
        let round = || Ok::<_, anyhow::Error>(Round { back: gpu.buffer("wishes read", size + LISTS as u64 * 4, Reach::Read)?, number: 0, done: 0 });
        Ok(Self { card: gpu.buffer("wishes", size, Reach::Card)?, rounds: [round()?, round()?, round()?] })
    }

    /// Where this picture may write, or nothing while the card is still busy with the last three.
    pub fn begin(&self, cmd: &Cmd) -> u64 {
        if self.rounds.iter().all(|it| it.done != 0) {
            return 0;
        }
        cmd.fill(&self.card, 0);
        self.card.address
    }

    /// Where the sky is counted.
    pub fn open(&self) -> u64 {
        self.card.address + ((TEXTURES + BLOCKS) * 4) as u64
    }

    fn free(&self) -> Option<usize> {
        self.rounds.iter().position(|it| it.done == 0)
    }

    /// Send back how many clusters the picture wanted, before something else is drawn with the same `lists`.
    pub fn count(&self, cmd: &Cmd, lists: &Buffer) {
        let Some(free) = self.free() else { return };
        // Each list has three numbers for the card and then its count.
        (0..LISTS as u64).for_each(|it| cmd.copy(lists, it * 16 + 12, &self.rounds[free].back, self.card.size + it * 4, 4));
        cmd.after();
    }

    /// Send the others back. Give the number that this returns to [`Wishes::sent`].
    pub fn end(&self, cmd: &Cmd) -> Option<usize> {
        let free = self.free()?;
        cmd.copy(&self.card, 0, &self.rounds[free].back, 0, self.card.size);
        Some(free)
    }

    pub fn sent(&mut self, round: usize, number: u64, done: u64) {
        (self.rounds[round].number, self.rounds[round].done) = (number, done);
    }

    /// Discard any pending rounds after the card is idle.
    pub fn clear(&mut self) {
        for it in &mut self.rounds {
            (it.number, it.done) = (0, 0);
        }
    }

    /// Tell `each` about every picture that is finished: its number, what it wants of textures, the blocks it saw, open sky, live cells, and
    /// how many clusters its longest list wanted.
    pub fn read(&mut self, gpu: &Gpu, mut each: impl FnMut(u64, &[u32], &[u32], u32, u32, u32)) {
        self.rounds.sort_by_key(|it| it.number);
        for it in &mut self.rounds {
            if it.done != 0 && gpu.reached(it.done) {
                let all: &[u32] = bytemuck::cast_slice(&it.back.read()[..(TEXTURES + BLOCKS + EXTRA + LISTS) * 4]);
                let (seen, extra) = all[TEXTURES..].split_at(BLOCKS);
                let longest = extra[EXTRA..].iter().copied().max().unwrap_or(0);
                each(it.number, &all[..TEXTURES], seen, extra[0], extra[2], longest);
                it.done = 0;
            }
        }
    }
}
