//! Vulkan, and nothing about the game.
//!
//! Three choices keep every pass small. All textures sit in one table and are reached by number. All buffers are reached by
//! address. And every picture stays in the general layout, so a pass only says that it waits for the ones before it.

mod accel;
mod command;
mod device;
pub mod dlss;
mod keep;
mod memory;
mod shader;
mod swapchain;

pub use accel::{Accel, Part, Scale, Shape, Small, Top, instance};
pub use ash::vk;
pub use command::{Cmd, Depth, Drawing, Multisample, Target, Timing};
pub use device::{Gpu, Maker, Mistake, NO_CARD};
pub use memory::{AllocationEntry, AllocationKind, BlockSummary, Buffer, Image, ImageKind, MemoryReport, Mips, Reach};
pub use shader::{Blend, Compute, Raster, RasterState, Shaders};
pub use swapchain::{Next, Swapchain, Turn};
