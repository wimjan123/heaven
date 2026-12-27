use std::{
    ptr::NonNull,
    sync::{Arc, atomic::Ordering},
};

use anyhow::{Context, Result, ensure};
use ash::vk;
use gpu_allocator::{
    MemoryLocation,
    vulkan::{Allocation, AllocationCreateDesc, AllocationScheme},
};

use crate::device::{Core, SAMPLED, STORAGE, WRITTEN};

/// A driver gives memory in steps of 64 KB, and in steps of 2 MB from there on (measured on an RTX 3080, 0.06 ms each time).
const SMALL: u64 = 64 << 10;
const LARGE: u64 = 2 << 20;
/// So many things may have memory of their own. Every card allows 4096, and the shared blocks need some too.
const MOST_ALONE: u32 = 3000;

/// Whether something gets memory of its own. A shared block keeps holes when somebody leaves, and at a megabyte a piece two of them
/// already leave a quarter of it empty. Only what would waste more than a quarter by itself has to share.
fn alone(size: u64) -> bool {
    let step = if size < LARGE { SMALL } else { LARGE };
    size.next_multiple_of(step) - size <= size / 4
}

/// Takes back what was half made when the rest of it fails.
struct Undo<F: FnMut()>(F, bool);

impl<F: FnMut()> Undo<F> {
    fn unless_done(undo: F) -> Self {
        Self(undo, true)
    }

    fn done(mut self) {
        self.1 = false;
    }
}

impl<F: FnMut()> Drop for Undo<F> {
    fn drop(&mut self) {
        if self.1 {
            (self.0)();
        }
    }
}

/// Where something lies on the card.
pub(crate) enum Memory {
    /// A piece of a block that others share.
    Shared(Allocation),
    /// All of its own, straight from the driver. That can take a while, and whoever draws never waits for it: only a shared block has
    /// a lock.
    Alone { raw: vk::DeviceMemory, size: u64 },
}

impl Memory {
    pub(crate) fn at(&self) -> (vk::DeviceMemory, u64) {
        match self {
            // SAFETY: the allocator keeps the block as long as a piece of it is taken.
            Self::Shared(it) => (unsafe { it.memory() }, it.offset()),
            Self::Alone { raw, .. } => (*raw, 0),
        }
    }

    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Shared(it) => it.size(),
            Self::Alone { size, .. } => *size,
        }
    }

    pub(crate) fn is_alone(&self) -> bool {
        matches!(self, Self::Alone { .. })
    }

    pub(crate) fn is_on_card(&self) -> bool {
        match self {
            Self::Shared(it) => it.memory_properties().contains(vk::MemoryPropertyFlags::DEVICE_LOCAL),
            Self::Alone { .. } => true,
        }
    }

    /// Memory for something that asks for this much: its own when `whose` says so and that is worth it, or else a piece of a block.
    /// When the card is full, what is still on its way back to the driver may be enough.
    fn find(
        core: &Core,
        name: &str,
        requirements: vk::MemoryRequirements,
        location: MemoryLocation,
        linear: bool,
        ephemeral: bool,
        whose: Option<vk::MemoryDedicatedAllocateInfo>,
    ) -> Result<Self> {
        let whose = whose.filter(|_| alone(requirements.size));
        let get = || -> Result<Self> {
            if location == MemoryLocation::GpuOnly {
                let after = core.taken.load(Ordering::Relaxed) + requirements.size;
                ensure!(after <= core.limit.load(Ordering::Relaxed), "the card may not hold {} MB", after >> 20);
            }
            if let Some(whose) = whose
                && core.alone.try_update(Ordering::AcqRel, Ordering::Acquire, |it| (it < MOST_ALONE).then_some(it + 1)).is_ok()
            {
                return Self::alone(core, &requirements, whose).inspect_err(|_| {
                    core.alone.fetch_sub(1, Ordering::Release);
                });
            }
            let pool = if ephemeral { &core.ephemeral } else { &core.allocator };
            Ok(Self::Shared(pool.lock().unwrap().as_mut().context("the card is closed")?.allocate(&AllocationCreateDesc {
                name,
                requirements,
                location,
                linear,
                allocation_scheme: AllocationScheme::GpuAllocatorManaged,
            })?))
        };
        get()
            .or_else(|_| {
                core.settle();
                get()
            })
            .inspect_err(|_| {
                core.refused.fetch_add(1, Ordering::Relaxed);
            })
            .with_context(|| format!("{} MB for {name}", requirements.size >> 20))
    }

    fn alone(core: &Core, requirements: &vk::MemoryRequirements, mut whose: vk::MemoryDedicatedAllocateInfo) -> Result<Self> {
        let kinds = &core.kinds.memory_types[..core.kinds.memory_type_count as usize];
        let fits = |(index, it): (usize, &vk::MemoryType)| {
            requirements.memory_type_bits & 1 << index != 0 && it.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        };
        let kind = kinds.iter().enumerate().position(fits).context("no memory on the card for this")? as u32;
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let info = vk::MemoryAllocateInfo::default().allocation_size(requirements.size).memory_type_index(kind).push_next(&mut flags).push_next(&mut whose);
        // SAFETY: the kind of memory is one that this thing may lie in. `Memory::back` gives it back.
        Ok(Self::Alone { raw: unsafe { core.raw.allocate_memory(&info, None)? }, size: requirements.size })
    }

    /// Nothing lies in it any more.
    fn back(self, core: &Core, ephemeral: bool) {
        core.unrecord(&self);
        match self {
            Self::Alone { raw, .. } => core.give_back(raw),
            Self::Shared(memory) => {
                let pool = if ephemeral { &core.ephemeral } else { &core.allocator };
                if let Some(allocator) = pool.lock().unwrap().as_mut() {
                    let _ = allocator.free(memory);
                }
            }
        }
    }
}

/// Who gets at a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Only the card.
    Card,
    /// The processor writes, the card reads.
    Write,
    /// The processor writes it in its own memory, and the card fetches it from there once.
    Travel,
    /// The card writes, the processor reads.
    Read,
}

/// What kind of Vulkan resource owns an allocation, for memory accounting.
#[derive(Clone, Debug)]
pub enum AllocationKind {
    Buffer { reach: Reach },
    Image { format: vk::Format, size: [u32; 3], mips: u32, written: bool, drawn: bool },
    AliasedImages { images: Vec<(String, vk::Format, [u32; 3], u32)> },
}

/// One live allocation recorded by `heaven-gpu`.
#[derive(Clone, Debug)]
pub struct AllocationEntry {
    pub name: String,
    pub kind: AllocationKind,
    pub size: u64,
    pub device_local: bool,
    pub dedicated: bool,
}

/// Summary of `gpu-allocator` memory blocks (live + empty space inside blocks).
#[derive(Clone, Debug, Default)]
pub struct BlockSummary {
    pub device_blocks: usize,
    pub device_dedicated: usize,
    pub device_allocated: u64,
    pub device_capacity: u64,
    pub device_empty: u64,
    pub host_blocks: usize,
    pub host_allocated: u64,
    pub host_capacity: u64,
    pub retired_device_bytes: u64,
    pub retired_count: usize,
}

/// Complete card memory accounting snapshot.
#[derive(Clone, Debug)]
pub struct MemoryReport {
    pub entries: Vec<AllocationEntry>,
    pub blocks: BlockSummary,
    pub vk_device_usage: u64,
    pub vk_device_budget: u64,
    pub vk_host_usage: u64,
    pub baseline_device: u64,
}

pub(crate) enum Retired {
    Buffer(vk::Buffer, Memory, bool),
    Image { image: vk::Image, views: Vec<vk::ImageView>, memory: Option<Memory>, _pool: Option<Arc<Pool>>, sampled: Vec<u32>, storage: Vec<u32> },
    Accel(vk::AccelerationStructureKHR),
    Pipeline(vk::Pipeline),
}

impl Retired {
    pub(crate) fn free(self, core: &Core) {
        // SAFETY: the card finished every picture that could still use this.
        unsafe {
            let (memory, ephemeral) = match self {
                Self::Buffer(buffer, memory, ephemeral) => {
                    core.raw.destroy_buffer(buffer, None);
                    core.handles.fetch_sub(1, Ordering::Release);
                    (Some(memory), ephemeral)
                }
                Self::Image { image, views, memory, _pool, sampled, storage } => {
                    for view in views {
                        core.raw.destroy_image_view(view, None);
                    }
                    core.raw.destroy_image(image, None);
                    core.handles.fetch_sub(1, Ordering::Release);
                    let mut table = core.table.lock().unwrap();
                    table.sampled.free.extend(sampled);
                    table.storage.free.extend(storage);
                    drop(table);
                    drop(_pool);
                    (memory, false)
                }
                Self::Accel(accel) => return core.accel.destroy_acceleration_structure(accel, None),
                Self::Pipeline(pipeline) => return core.raw.destroy_pipeline(pipeline, None),
            };
            if let Some(memory) = memory {
                memory.back(core, ephemeral);
            }
        }
    }
}

impl Retired {
    pub(crate) fn device_bytes(&self) -> u64 {
        let memory = match self {
            Self::Buffer(_, memory, _) => Some(memory),
            Self::Image { memory, .. } => memory.as_ref(),
            Self::Accel(_) | Self::Pipeline(_) => None,
        };
        memory.filter(|it| it.is_on_card()).map_or(0, Memory::size)
    }
}

/// Shared GPU memory backing aliased images whose lifetimes within a frame do not overlap.
/// Every image holds an `Arc<Pool>` until retired and freed after the card finishes with it, so dropping the last `Pool` frees directly.
pub struct Pool {
    core: Arc<Core>,
    memory: Option<Memory>,
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Some(memory) = self.memory.take() {
            memory.back(&self.core, false);
        }
    }
}

/// Which places in the table of textures are taken.
#[derive(Default)]
pub(crate) struct Table {
    sampled: Places,
    storage: Places,
}

#[derive(Default)]
struct Places {
    next: u32,
    free: Vec<u32>,
}

impl Places {
    fn take(&mut self, most: u32) -> Result<u32> {
        if let Some(index) = self.free.pop() {
            return Ok(index);
        }
        ensure!(self.next < most, "the table of textures is full");
        self.next += 1;
        Ok(self.next - 1)
    }
}

pub struct Buffer {
    core: Arc<Core>,
    pub raw: vk::Buffer,
    pub address: u64,
    pub size: u64,
    memory: Option<Memory>,
    mapped: Option<NonNull<u8>>,
    ephemeral: bool,
}

// SAFETY: the mapped memory belongs to this buffer alone, and writing takes `&mut self`.
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    pub(crate) fn new(core: &Arc<Core>, name: &str, size: u64, reach: Reach) -> Result<Self> {
        Self::allocate(core, name, size, reach, false, true)
    }

    /// For what is made in the middle of a picture: it always shares a block, because asking the driver can take milliseconds.
    pub(crate) fn new_shared(core: &Arc<Core>, name: &str, size: u64, reach: Reach) -> Result<Self> {
        Self::allocate(core, name, size, reach, false, false)
    }

    /// Buffer backed by the separate ephemeral pool (for short-lived uncompacted BLASes and build scratch).
    pub(crate) fn new_ephemeral(core: &Arc<Core>, name: &str, size: u64, reach: Reach) -> Result<Self> {
        Self::allocate(core, name, size, reach, true, false)
    }

    fn allocate(core: &Arc<Core>, name: &str, size: u64, reach: Reach, ephemeral: bool, may_be_alone: bool) -> Result<Self> {
        let size = size.max(16);
        // What the processor writes may lie in the memory of the card as well, and the blocks of the other pool took 64 MB of it for 9.
        let ephemeral = ephemeral || reach == Reach::Write;
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::INDEX_BUFFER
            | vk::BufferUsageFlags::INDIRECT_BUFFER
            | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR;
        // SAFETY: the new buffer gets memory of its own that fits what it asks for.
        unsafe {
            let raw = core.raw.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None)?;
            core.handles.fetch_add(1, Ordering::Release);
            let undo = Undo::unless_done(|| {
                core.raw.destroy_buffer(raw, None);
                core.handles.fetch_sub(1, Ordering::Release);
            });
            let mut requirements = core.raw.get_buffer_memory_requirements(raw);
            requirements.alignment = requirements.alignment.max(256);
            let location = match reach {
                Reach::Card => MemoryLocation::GpuOnly,
                Reach::Write => MemoryLocation::CpuToGpu,
                Reach::Read | Reach::Travel => MemoryLocation::GpuToCpu,
            };
            let whose = (may_be_alone && reach == Reach::Card).then(|| vk::MemoryDedicatedAllocateInfo::default().buffer(raw));
            let memory = Memory::find(core, name, requirements, location, true, ephemeral, whose)?;
            core.record(&memory, name, AllocationKind::Buffer { reach });
            let (handle, at) = memory.at();
            if let Err(error) = core.raw.bind_buffer_memory(raw, handle, at) {
                memory.back(core, ephemeral);
                return Err(error.into());
            }
            undo.done();
            let address = core.raw.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(raw));
            let mapped = match &memory {
                Memory::Shared(it) => it.mapped_ptr().map(NonNull::cast),
                Memory::Alone { .. } => None,
            };
            Ok(Self { core: core.clone(), raw, address, size, memory: Some(memory), mapped, ephemeral })
        }
    }

    pub fn write<T: bytemuck::NoUninit>(&mut self, at: usize, data: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        assert!(at + bytes.len() <= self.size as usize, "{} bytes at {at} do not fit in {}", bytes.len(), self.size);
        let mapped = self.mapped.expect("only a buffer with Reach::Write can be written");
        // SAFETY: the range was just checked, and `&mut self` keeps others out.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.as_ptr().add(at), bytes.len()) };
    }

    /// What the card left here. Only sensible after the card is done.
    pub fn read(&self) -> &[u8] {
        let mapped = self.mapped.expect("only a buffer with Reach::Read can be read");
        // SAFETY: the memory stays mapped and is `size` long.
        unsafe { std::slice::from_raw_parts(mapped.as_ptr(), self.size as usize) }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Some(memory) = self.memory.take() {
            self.core.retire(Retired::Buffer(self.raw, memory, self.ephemeral));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mips {
    One,
    All,
    Given(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct ImageKind {
    pub format: vk::Format,
    pub size: [u32; 3],
    pub mips: Mips,
    /// Shaders write to it.
    pub written: bool,
    /// It is drawn into.
    pub drawn: bool,
}

impl ImageKind {
    /// A picture that shaders write and read.
    pub fn work(format: vk::Format, width: u32, height: u32) -> Self {
        Self { format, size: [width, height, 1], mips: Mips::One, written: true, drawn: false }
    }

    pub fn texture(format: vk::Format, width: u32, height: u32, mips: u32) -> Self {
        Self { format, size: [width, height, 1], mips: Mips::Given(mips), written: false, drawn: false }
    }
}

pub struct Image {
    core: Arc<Core>,
    pub raw: vk::Image,
    /// Every mip.
    pub view: vk::ImageView,
    pub kind: ImageKind,
    pub mips: u32,
    /// Its number in the table of textures.
    pub sampled: u32,
    /// The number of each mip in the table of pictures that shaders write. Empty when they do not.
    pub storage: Vec<u32>,
    /// The number of each mip by itself for reading, for a picture that is written mip by mip.
    pub single: Vec<u32>,
    /// The largest mip, for drawing into.
    pub(crate) target: vk::ImageView,
    /// The same for whoever writes light into a picture that keeps the numbers of a screen. See [`crate::Cmd::draw_light`].
    pub(crate) light: vk::ImageView,
    views: Vec<vk::ImageView>,
    memory: Option<Memory>,
    pool: Option<Arc<Pool>>,
    alive: bool,
}

pub(crate) fn aspect(format: vk::Format) -> vk::ImageAspectFlags {
    if format == vk::Format::D32_SFLOAT { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR }
}

fn image_setup(name: &str, kind: ImageKind, flags: vk::ImageCreateFlags) -> (vk::ImageCreateInfo<'static>, u32, vk::ImageViewType) {
    let [width, height, depth] = kind.size.map(|it| it.max(1));
    let mips = match kind.mips {
        Mips::One => 1,
        Mips::All => width.max(height).max(depth).ilog2() + 1,
        Mips::Given(count) => count,
    };
    let mut usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC;
    if kind.written {
        debug_assert!(WRITTEN.contains(&kind.format), "{name} is written, so {:?} belongs in the list of device.rs that every card is asked for", kind.format);
        usage |= vk::ImageUsageFlags::STORAGE;
    }
    if kind.drawn {
        usage |= if aspect(kind.format) == vk::ImageAspectFlags::DEPTH {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
        } else {
            vk::ImageUsageFlags::COLOR_ATTACHMENT
        };
    }
    let (shape, view_shape) =
        if depth > 1 { (vk::ImageType::TYPE_3D, vk::ImageViewType::TYPE_3D) } else { (vk::ImageType::TYPE_2D, vk::ImageViewType::TYPE_2D) };
    let info = vk::ImageCreateInfo::default()
        .flags(flags)
        .image_type(shape)
        .format(kind.format)
        .extent(vk::Extent3D { width, height, depth })
        .mip_levels(mips)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage);
    (info, mips, view_shape)
}

/// A picture without memory or views. Whoever drops it before it is finished gives it back to the driver.
struct Raw<'a>(vk::Image, &'a Arc<Core>);

impl<'a> Raw<'a> {
    fn new(core: &'a Arc<Core>, name: &str, info: &vk::ImageCreateInfo) -> Result<Self> {
        // SAFETY: the card can do what `info` asks, and `Raw` or the finished [`Image`] gives it back.
        let raw = unsafe { core.raw.create_image(info, None) }.with_context(|| format!("the picture {name}"))?;
        core.handles.fetch_add(1, Ordering::Release);
        Ok(Self(raw, core))
    }
}

impl Drop for Raw<'_> {
    fn drop(&mut self) {
        if self.0 != vk::Image::null() {
            // SAFETY: nobody saw it yet.
            unsafe { self.1.raw.destroy_image(self.0, None) };
            self.1.handles.fetch_sub(1, Ordering::Release);
        }
    }
}

impl Image {
    /// The picture has no layout yet. [`crate::Cmd::ready`] takes care of that before its first use.
    pub(crate) fn new(core: &Arc<Core>, name: &str, kind: ImageKind) -> Result<Self> {
        Self::with_flags(core, name, kind, vk::ImageCreateFlags::empty(), vk::SampleCountFlags::TYPE_1)
    }

    /// Only the final display image needs two attachment formats. Its sampled and storage views stay UNORM.
    pub(crate) fn output(core: &Arc<Core>, width: u32, height: u32) -> Result<Self> {
        let kind = ImageKind { drawn: true, ..ImageKind::work(vk::Format::R8G8B8A8_UNORM, width, height) };
        let mut image = Self::with_flags(core, "out", kind, vk::ImageCreateFlags::MUTABLE_FORMAT, vk::SampleCountFlags::TYPE_1)?;
        // The sRGB view cannot inherit STORAGE from the image.
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::COLOR_ATTACHMENT);
        let info = vk::ImageViewCreateInfo::default()
            .image(image.raw)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_SRGB)
            .subresource_range(image.range());
        // SAFETY: the formats are compatible, and the image owns the view.
        image.light = unsafe { core.raw.create_image_view(&info.push_next(&mut usage), None)? };
        image.views.push(image.light);
        Ok(image)
    }

    pub(crate) fn attachment(core: &Arc<Core>, name: &str, size: [u32; 2], format: vk::Format, samples: vk::SampleCountFlags) -> Result<Self> {
        let kind = ImageKind { format, size: [size[0], size[1], 1], mips: Mips::One, written: false, drawn: true };
        Self::with_flags(core, name, kind, vk::ImageCreateFlags::empty(), samples)
    }

    fn with_flags(core: &Arc<Core>, name: &str, kind: ImageKind, flags: vk::ImageCreateFlags, samples: vk::SampleCountFlags) -> Result<Self> {
        let (mut info, mips, view_shape) = image_setup(name, kind, flags);
        if samples != vk::SampleCountFlags::TYPE_1 {
            info.samples = samples;
            info.usage &= vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
            info.usage |= vk::ImageUsageFlags::TRANSIENT_ATTACHMENT;
        }
        // SAFETY: the picture gets memory that fits, and its views and table entries live as long as it does.
        unsafe {
            let raw = Raw::new(core, name, &info)?;
            let requirements = core.raw.get_image_memory_requirements(raw.0);
            let whose = Some(vk::MemoryDedicatedAllocateInfo::default().image(raw.0));
            let memory = Memory::find(core, name, requirements, MemoryLocation::GpuOnly, false, false, whose)?;
            core.record(
                &memory,
                name,
                AllocationKind::Image { format: kind.format, size: kind.size.map(|it| it.max(1)), mips, written: kind.written, drawn: kind.drawn },
            );
            let (handle, at) = memory.at();
            if let Err(error) = core.raw.bind_image_memory(raw.0, handle, at) {
                memory.back(core, false);
                return Err(error.into());
            }
            Self::finish(raw, kind, mips, view_shape, Some(memory), None, samples)
        }
    }

    /// Create images that alias the same GPU memory across disjoint time phases. Within each phase images sit side by side;
    /// different phases start at offset 0 (or `start` for sub-phases that share a prefix with an earlier phase).
    pub(crate) fn alias(core: &Arc<Core>, name: &str, phases: &[(Option<(usize, usize)>, &[(&str, ImageKind)])]) -> Result<Vec<Vec<Self>>> {
        struct Pending<'a> {
            raw: Raw<'a>,
            kind: ImageKind,
            mips: u32,
            view_shape: vk::ImageViewType,
            offset: u64,
            end: u64,
        }
        let mut built: Vec<Vec<Pending>> = Vec::with_capacity(phases.len());
        let mut total_size = 0u64;
        let mut max_align = 1u64;
        let mut type_bits = u32::MAX;
        // SAFETY: images are created with ALIAS and bound to disjoint ranges within each phase before being returned.
        unsafe {
            for (after, list) in phases {
                let mut at = after.map_or(0, |(phase, item)| built[phase][item].end);
                let mut row = Vec::with_capacity(list.len());
                for &(img_name, kind) in *list {
                    let (info, mips, view_shape) = image_setup(img_name, kind, vk::ImageCreateFlags::ALIAS);
                    let raw = Raw::new(core, img_name, &info)?;
                    let req = core.raw.get_image_memory_requirements(raw.0);
                    let offset = at.next_multiple_of(req.alignment.max(1));
                    at = offset + req.size;
                    total_size = total_size.max(at);
                    max_align = max_align.max(req.alignment);
                    type_bits &= req.memory_type_bits;
                    row.push(Pending { raw, kind, mips, view_shape, offset, end: at });
                }
                built.push(row);
            }
            if type_bits == 0 || total_size == 0 {
                // Fallback if this card cannot share one memory type across all images in the pool.
                drop(built);
                return phases.iter().map(|(_, list)| list.iter().map(|&(n, k)| Self::new(core, n, k)).collect()).collect();
            }
            let requirements = vk::MemoryRequirements { size: total_size, alignment: max_align, memory_type_bits: type_bits };
            let memory = Memory::find(core, name, requirements, MemoryLocation::GpuOnly, false, false, None)?;
            let aliased: Vec<_> = phases
                .iter()
                .flat_map(|(_, list)| list.iter())
                .map(|&(img_name, kind)| {
                    let sz = kind.size.map(|it| it.max(1));
                    let m = match kind.mips {
                        Mips::One => 1,
                        Mips::All => sz[0].max(sz[1]).max(sz[2]).ilog2() + 1,
                        Mips::Given(c) => c,
                    };
                    (img_name.to_owned(), kind.format, sz, m)
                })
                .collect();
            core.record(&memory, name, AllocationKind::AliasedImages { images: aliased });
            let (handle, base) = memory.at();
            let pool = Arc::new(Pool { core: core.clone(), memory: Some(memory) });
            let mut out = Vec::with_capacity(built.len());
            for row in built {
                let mut group = Vec::with_capacity(row.len());
                for it in row {
                    core.raw.bind_image_memory(it.raw.0, handle, base + it.offset)?;
                    group.push(Self::finish(it.raw, it.kind, it.mips, it.view_shape, None, Some(pool.clone()), vk::SampleCountFlags::TYPE_1)?);
                }
                out.push(group);
            }
            Ok(out)
        }
    }

    unsafe fn finish(
        mut from: Raw,
        kind: ImageKind,
        mips: u32,
        view_shape: vk::ImageViewType,
        memory: Option<Memory>,
        pool: Option<Arc<Pool>>,
        samples: vk::SampleCountFlags,
    ) -> Result<Self> {
        let core = from.1.clone();
        let raw = std::mem::replace(&mut from.0, vk::Image::null());
        // From here on it gives back what it has so far when something below fails.
        let mut made = Self {
            core: core.clone(),
            raw,
            view: vk::ImageView::null(),
            kind,
            mips,
            sampled: u32::MAX,
            storage: Vec::new(),
            single: Vec::new(),
            target: vk::ImageView::null(),
            light: vk::ImageView::null(),
            views: Vec::new(),
            memory,
            pool,
            alive: true,
        };
        unsafe {
            let see = |first: u32, count: u32| {
                let range = vk::ImageSubresourceRange {
                    aspect_mask: aspect(kind.format),
                    base_mip_level: first,
                    level_count: count,
                    base_array_layer: 0,
                    layer_count: 1,
                };
                core.raw
                    .create_image_view(&vk::ImageViewCreateInfo::default().image(raw).view_type(view_shape).format(kind.format).subresource_range(range), None)
            };
            made.view = see(0, mips)?;
            made.views.push(made.view);
            made.target = made.view;
            // Multisample attachments live only inside a render pass and never occupy a texture slot.
            if samples != vk::SampleCountFlags::TYPE_1 {
                return Ok(made);
            }
            if kind.drawn && mips > 1 {
                made.target = see(0, 1)?;
                made.views.push(made.target);
            }
            let mut table = core.table.lock().unwrap();
            made.sampled = table.sampled.take(SAMPLED)?;
            let enter = |binding, index, view, ty| {
                let info = [vk::DescriptorImageInfo::default().image_view(view).image_layout(vk::ImageLayout::GENERAL)];
                core.raw.update_descriptor_sets(
                    &[vk::WriteDescriptorSet::default().dst_set(core.set).dst_binding(binding).dst_array_element(index).descriptor_type(ty).image_info(&info)],
                    &[],
                );
            };
            enter(0, made.sampled, made.view, vk::DescriptorType::SAMPLED_IMAGE);
            if kind.written {
                for mip in 0..mips {
                    let one = see(mip, 1)?;
                    made.views.push(one);
                    let index = table.storage.take(STORAGE)?;
                    made.storage.push(index);
                    enter(1, index, one, vk::DescriptorType::STORAGE_IMAGE);
                    if mips > 1 {
                        let index = table.sampled.take(SAMPLED)?;
                        made.single.push(index);
                        enter(0, index, one, vk::DescriptorType::SAMPLED_IMAGE);
                    }
                }
            }
            drop(table);
            Ok(made)
        }
    }

    pub fn width(&self) -> u32 {
        self.kind.size[0]
    }

    pub fn height(&self) -> u32 {
        self.kind.size[1]
    }

    pub(crate) fn range(&self) -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange { aspect_mask: aspect(self.kind.format), base_mip_level: 0, level_count: self.mips, base_array_layer: 0, layer_count: 1 }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if self.alive {
            self.alive = false;
            self.core.retire(Retired::Image {
                image: self.raw,
                views: std::mem::take(&mut self.views),
                memory: self.memory.take(),
                _pool: self.pool.take(),
                sampled: self.single.drain(..).chain([self.sampled]).filter(|it| *it != u32::MAX).collect(),
                storage: std::mem::take(&mut self.storage),
            });
        }
    }
}

impl crate::Gpu {
    /// Make transient pictures that share one allocation across disjoint time phases within a frame.
    /// Call [`crate::Cmd::ready`] on each phase's pictures before writing them after another phase used the pool.
    pub fn alias_images(&self, name: &str, phases: &[(Option<(usize, usize)>, &[(&str, ImageKind)])]) -> Result<Vec<Vec<Image>>> {
        Image::alias(&self.core, name, phases)
    }
}
