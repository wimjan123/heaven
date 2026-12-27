//! Waves and foam on water that something goes through. Whoever works them out gives how high every small square of it stands, and
//! shaders/ripples.slang makes the slope of it that a mirror image follows.

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
pub use heaven_asset::Ripples;
use heaven_gpu::Cmd;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Shared {
    first: [f32; 2],
    cell: f32,
    many: u32,
    water: f32,
    spare: f32,
    cells: u64,
}

/// Brings them to the card for this picture. Nothing when all water is still.
pub(crate) fn ready(cmd: &mut Cmd, ripples: Option<&Ripples>) -> Result<u64> {
    let Some(it) = ripples.filter(|it| it.many > 4 && it.cells.len() == (it.many * it.many) as usize) else { return Ok(0) };
    let cells = cmd.give(&it.cells)?;
    cmd.give(&[Shared { first: it.first.to_array(), cell: it.cell, many: it.many, water: it.water, spare: 0.0, cells }])
}
