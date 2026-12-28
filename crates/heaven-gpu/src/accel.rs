//! What rays meet: one structure for each shape, and one on top that says where the shapes stand.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use anyhow::Result;
use ash::vk;

use crate::{
    command::Cmd,
    device::{Core, Gpu, TOPS},
    memory::{Buffer, Reach, Retired},
};

/// Triangles on the card that rays can hit. Points are three floats.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub points: u64,
    pub stride: u32,
    pub point_count: u32,
    pub indices: u64,
    /// First index and number of indices for each part. The number of a part comes back with a hit.
    pub parts: Part,
}

/// Every part of a mesh, in a list that lives as long as the build.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub first: u32,
    pub count: u32,
}

pub struct Accel {
    core: Arc<Core>,
    raw: vk::AccelerationStructureKHR,
    pub address: u64,
    /// Scratch bytes needed for `[update, build]` when moving. `[0, 0]` for static structures.
    scratch_sizes: [u64; 2],
    /// How it is built. Every later build has to ask for the same.
    flags: vk::BuildAccelerationStructureFlagsKHR,
    _memory: Buffer,
}

impl Drop for Accel {
    fn drop(&mut self) {
        self.core.retire(Retired::Accel(self.raw));
    }
}

fn geometry<'a>(shape: &Shape, solid: bool) -> vk::AccelerationStructureGeometryKHR<'a> {
    let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR { device_address: shape.points })
        .vertex_stride(u64::from(shape.stride))
        .max_vertex(shape.point_count.saturating_sub(1))
        .index_type(vk::IndexType::UINT32)
        .index_data(vk::DeviceOrHostAddressConstKHR { device_address: shape.indices });
    let flags = if solid { vk::GeometryFlagsKHR::OPAQUE } else { vk::GeometryFlagsKHR::NO_DUPLICATE_ANY_HIT_INVOCATION };
    vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })
        .flags(flags)
}

fn range(shape: &Shape) -> vk::AccelerationStructureBuildRangeInfoKHR {
    vk::AccelerationStructureBuildRangeInfoKHR {
        primitive_count: shape.parts.count / 3,
        primitive_offset: shape.parts.first * 4,
        first_vertex: 0,
        transform_offset: 0,
    }
}

/// One that follows its points in nearly every picture.
const MOVING: vk::BuildAccelerationStructureFlagsKHR = vk::BuildAccelerationStructureFlagsKHR::from_raw(
    vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE.as_raw() | vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.as_raw(),
);
/// One that is built anew now and then, and small in between.
const SELDOM: vk::BuildAccelerationStructureFlagsKHR = vk::BuildAccelerationStructureFlagsKHR::from_raw(
    vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION.as_raw() | vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.as_raw(),
);

/// Bytes of scratch for structures that move. More of them, as when a crowd comes in at once, go in turns.
const SCRATCH: u64 = 32 << 20;

impl Cmd<'_> {
    /// Build a structure. A `moving` one costs more memory and can follow its points.
    pub fn accel(&mut self, name: &str, shapes: &[(Shape, bool)], moving: bool) -> Result<Accel> {
        self.structure(name, shapes, if moving { MOVING } else { vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE }, true)
    }

    /// Only the room for a moving one. The first [`Cmd::follow_all`] has to build it `fresh`.
    pub fn accel_room(&mut self, name: &str, shapes: &[(Shape, bool)]) -> Result<Accel> {
        self.structure(name, shapes, MOVING, false)
    }

    /// Room for one that changes seldom. [`Cmd::follow_all`] may only build it `fresh`, and in between [`Cmd::weigh`] and [`Cmd::shrink`] make it
    /// as small as it can be. What comes out of that cannot be built again: that takes a new room.
    pub fn accel_seldom(&mut self, name: &str, shapes: &[(Shape, bool)]) -> Result<Accel> {
        self.structure(name, shapes, SELDOM, false)
    }

    fn structure(&mut self, name: &str, shapes: &[(Shape, bool)], flags: vk::BuildAccelerationStructureFlagsKHR, build: bool) -> Result<Accel> {
        let geometries: Vec<_> = shapes.iter().map(|(shape, solid)| geometry(shape, *solid)).collect();
        let ranges: Vec<_> = shapes.iter().map(|(shape, _)| range(shape)).collect();
        let counts: Vec<_> = ranges.iter().map(|it| it.primitive_count).collect();
        let core = self.gpu.core.clone();
        let mut info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(flags)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geometries);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: the buffers are as large as the driver asks, and the points were written before (the caller calls `after`).
        unsafe {
            core.accel.get_acceleration_structure_build_sizes(vk::AccelerationStructureBuildTypeKHR::DEVICE, &info, &counts, &mut sizes);
            let memory = Buffer::new(&core, name, sizes.acceleration_structure_size, Reach::Card)?;
            let raw = core.accel.create_acceleration_structure(
                &vk::AccelerationStructureCreateInfoKHR::default()
                    .buffer(memory.raw)
                    .size(sizes.acceleration_structure_size)
                    .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL),
                None,
            )?;
            let align = self.gpu.scratch_align;
            if build {
                let scratch = Buffer::new_ephemeral(&core, "scratch", sizes.build_scratch_size + align, Reach::Card)?;
                info =
                    info.dst_acceleration_structure(raw).scratch_data(vk::DeviceOrHostAddressKHR { device_address: scratch.address.next_multiple_of(align) });
                core.accel.cmd_build_acceleration_structures(self.raw, &[info], &[&ranges]);
            }
            let address =
                core.accel.get_acceleration_structure_device_address(&vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(raw));
            let again = flags == MOVING || flags == SELDOM;
            let scratch_sizes = if again { [sizes.update_scratch_size, sizes.build_scratch_size] } else { [0, 0] };
            Ok(Accel { core, raw, address, scratch_sizes, flags, _memory: memory })
        }
    }

    /// Bring moving structures up to date with their points. Each has a piece of the scratch buffer of its own, so the card does as many
    /// at once as fit in there: one after the other ninety of them take ten times as long.
    pub fn follow_all(&mut self, scratch: &mut Option<Buffer>, items: &[(&Accel, Vec<(Shape, bool)>, bool)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let align = self.gpu.scratch_align;
        let size = |accel: &Accel, fresh: bool| accel.scratch_sizes[usize::from(fresh)].next_multiple_of(align);
        let sizes = || items.iter().map(|(accel, _, fresh)| size(accel, *fresh));
        let need = sizes().sum::<u64>().min(SCRATCH.max(sizes().max().unwrap_or(0))) + align;
        if scratch.as_ref().is_none_or(|it| it.size < need) {
            *scratch = Some(Buffer::new_ephemeral(&self.gpu.core, "scratch", need.next_multiple_of(1 << 20), Reach::Card)?);
        }
        let buffer = scratch.as_ref().expect("just made");
        let base = buffer.address.next_multiple_of(align);
        let room = buffer.address + buffer.size - base;
        let mut offset = 0u64;
        for (accel, shapes, fresh) in items {
            assert!(accel.scratch_sizes[1] > 0, "only a moving structure can follow");
            assert!(*fresh || accel.flags == MOVING, "one that changes seldom is built anew each time");
            let size = size(accel, *fresh);
            if offset + size > room {
                self.after();
                offset = 0;
            }
            let geometries: Vec<_> = shapes.iter().map(|(shape, solid)| geometry(shape, *solid)).collect();
            let ranges: Vec<_> = shapes.iter().map(|(shape, _)| range(shape)).collect();
            let mode = if *fresh { vk::BuildAccelerationStructureModeKHR::BUILD } else { vk::BuildAccelerationStructureModeKHR::UPDATE };
            let at = base + offset;
            offset += size;
            let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
                .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
                .flags(accel.flags)
                .mode(mode)
                .src_acceleration_structure(if *fresh { vk::AccelerationStructureKHR::null() } else { accel.raw })
                .dst_acceleration_structure(accel.raw)
                .geometries(&geometries)
                .scratch_data(vk::DeviceOrHostAddressKHR { device_address: at });
            // SAFETY: the same shapes as in `accel`, with memory that was sized for them.
            unsafe { self.gpu.core.accel.cmd_build_acceleration_structures(self.raw, &[info], &[&ranges]) };
        }
        Ok(())
    }
}

/// Where a shape stands. `mask` picks who sees it, and `index` comes back with a hit.
pub fn instance(accel: u64, rows: [[f32; 4]; 3], index: u32, mask: u8) -> vk::AccelerationStructureInstanceKHR {
    let [a, b, c] = rows;
    vk::AccelerationStructureInstanceKHR {
        transform: vk::TransformMatrixKHR { matrix: [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3]] },
        instance_custom_index_and_mask: vk::Packed24_8::new(index, mask),
        instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(
            0,
            vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE.as_raw() as u8,
        ),
        acceleration_structure_reference: vk::AccelerationStructureReferenceKHR { device_handle: accel },
    }
}

/// The structure on top. It is built again for every picture.
pub struct Top {
    core: Arc<Core>,
    raw: vk::AccelerationStructureKHR,
    most: u32,
    scratch: Buffer,
    _memory: Buffer,
}

impl Top {
    pub fn most(&self) -> u32 {
        self.most
    }
}

impl Drop for Top {
    fn drop(&mut self) {
        self.core.retire(Retired::Accel(self.raw));
    }
}

fn standing<'a>(instances: u64) -> vk::AccelerationStructureGeometryKHR<'a> {
    let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(vk::DeviceOrHostAddressConstKHR { device_address: instances });
    vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::INSTANCES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { instances })
}

impl Gpu {
    /// Room for `most` shapes, under `number` in the table that shaders look in.
    pub fn top(&self, most: u32, number: u32) -> Result<Top> {
        assert!(number < TOPS);
        let core = self.core.clone();
        let geometries = [standing(0)];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .geometries(&geometries);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: as in `Cmd::accel`.
        unsafe {
            core.accel.get_acceleration_structure_build_sizes(vk::AccelerationStructureBuildTypeKHR::DEVICE, &info, &[most], &mut sizes);
            let memory = Buffer::new(&core, "top", sizes.acceleration_structure_size, Reach::Card)?;
            let scratch = Buffer::new(&core, "scratch of the top", sizes.build_scratch_size + self.scratch_align, Reach::Card)?;
            let raw = core.accel.create_acceleration_structure(
                &vk::AccelerationStructureCreateInfoKHR::default()
                    .buffer(memory.raw)
                    .size(sizes.acceleration_structure_size)
                    .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL),
                None,
            )?;
            let list = [raw];
            let mut write = vk::WriteDescriptorSetAccelerationStructureKHR::default().acceleration_structures(&list);
            let entry = vk::WriteDescriptorSet::default()
                .dst_set(core.set)
                .dst_binding(3)
                .dst_array_element(number)
                .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
                .descriptor_count(1)
                .push_next(&mut write);
            core.raw.update_descriptor_sets(&[entry], &[]);
            Ok(Top { core, raw, most, scratch, _memory: memory })
        }
    }
}

impl Cmd<'_> {
    pub fn stand(&mut self, top: &Top, instances: &[vk::AccelerationStructureInstanceKHR]) -> Result<()> {
        assert!(instances.len() <= top.most as usize, "{} shapes are more than {}", instances.len(), top.most);
        // SAFETY: the type is plain data of 64 bytes without gaps.
        let bytes = unsafe { std::slice::from_raw_parts(instances.as_ptr().cast::<u8>(), size_of_val(instances)) };
        let address = self.give(bytes)?;
        let geometries = [standing(address)];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .dst_acceleration_structure(top.raw)
            .geometries(&geometries)
            .scratch_data(vk::DeviceOrHostAddressKHR { device_address: top.scratch.address.next_multiple_of(self.gpu.scratch_align) });
        let ranges = [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(instances.len() as u32)];
        // SAFETY: the memory was sized for `most` shapes.
        unsafe { self.gpu.core.accel.cmd_build_acceleration_structures(self.raw, &[info], &[&ranges]) };
        Ok(())
    }
}

/// Triangles of a block: points as three floats, and three small numbers for each triangle.
pub struct Small<'a> {
    pub points: u64,
    pub point_count: u32,
    pub indices: u64,
    /// First row and number of rows for each part, and whether rays may hit it without asking.
    pub parts: &'a [([u32; 2], bool)],
}

/// Asks the card how small a structure could be.
pub struct Scale {
    core: Arc<Core>,
    raw: vk::QueryPool,
    pub places: u32,
    /// The picture that asked at each place last. Until the card is done with that one, the answer to an older question still stands there.
    asked: Vec<AtomicU64>,
}

impl Drop for Scale {
    fn drop(&mut self) {
        self.core.raw_idle();
        // SAFETY: the card is idle.
        unsafe { self.core.raw.destroy_query_pool(self.raw, None) };
    }
}

impl Gpu {
    pub fn scale(&self, places: u32) -> Result<Scale> {
        // SAFETY: destroyed once, by `Scale`.
        let raw = unsafe {
            self.core.raw.create_query_pool(
                &vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR).query_count(places),
                None,
            )
        }?;
        Ok(Scale { core: self.core.clone(), raw, places, asked: (0..places).map(|_| AtomicU64::new(u64::MAX)).collect() })
    }
}

impl Scale {
    /// What `place` weighed, or nothing while the card is still busy with the picture of [`Cmd::weigh`]. Whoever takes the answer to an older
    /// question makes a structure that is far too small, and the card never comes back from walking through that.
    pub fn read(&self, gpu: &Gpu, place: u32) -> Option<u64> {
        if !gpu.reached(self.asked[place as usize].load(Ordering::Relaxed)) {
            return None;
        }
        let mut out = [0u64];
        // SAFETY: a query of this pool.
        unsafe { self.core.raw.get_query_pool_results(self.raw, place, &mut out, vk::QueryResultFlags::TYPE_64) }.ok()?;
        (out[0] > 0).then_some(out[0])
    }
}

impl Cmd<'_> {
    /// Build a structure that never changes, from memory that only has to live until this picture is done.
    pub fn accel_small(&mut self, shape: &Small) -> Result<Accel> {
        let mut scratch = None;
        self.accel_small_with(shape, &mut scratch)
    }

    /// As [`Cmd::accel_small`], reusing `scratch` across builds. The caller calls [`Cmd::after`] before reusing it in the same picture.
    pub fn accel_small_with(&mut self, shape: &Small, scratch: &mut Option<Buffer>) -> Result<Accel> {
        let flags = vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION | vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE;
        let geometries: Vec<_> = shape
            .parts
            .iter()
            .map(|(_, solid)| {
                let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                    .vertex_format(vk::Format::R32G32B32_SFLOAT)
                    .vertex_data(vk::DeviceOrHostAddressConstKHR { device_address: shape.points })
                    .vertex_stride(12)
                    .max_vertex(shape.point_count.saturating_sub(1))
                    .index_type(vk::IndexType::UINT16)
                    .index_data(vk::DeviceOrHostAddressConstKHR { device_address: shape.indices });
                let flags = if *solid { vk::GeometryFlagsKHR::OPAQUE } else { vk::GeometryFlagsKHR::NO_DUPLICATE_ANY_HIT_INVOCATION };
                vk::AccelerationStructureGeometryKHR::default()
                    .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                    .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })
                    .flags(flags)
            })
            .collect();
        let ranges: Vec<_> = shape
            .parts
            .iter()
            .map(|([first, count], _)| vk::AccelerationStructureBuildRangeInfoKHR {
                primitive_count: count / 3,
                primitive_offset: first * 2,
                first_vertex: 0,
                transform_offset: 0,
            })
            .collect();
        let counts: Vec<_> = ranges.iter().map(|it| it.primitive_count).collect();
        let core = self.gpu.core.clone();
        let mut info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(flags)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geometries);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        let align = self.gpu.scratch_align;
        // SAFETY: as in `accel`. Any replaced scratch retires when dropped, after this picture.
        unsafe {
            core.accel.get_acceleration_structure_build_sizes(vk::AccelerationStructureBuildTypeKHR::DEVICE, &info, &counts, &mut sizes);
            let made = Accel::empty_in(&core, sizes.acceleration_structure_size, true)?;
            let need = sizes.build_scratch_size + align;
            if scratch.as_ref().is_none_or(|it| it.size < need) {
                *scratch = Some(Buffer::new_ephemeral(&core, "scratch", need.next_multiple_of(1 << 20), Reach::Card)?);
            }
            let buffer = scratch.as_ref().expect("just made");
            info =
                info.dst_acceleration_structure(made.raw).scratch_data(vk::DeviceOrHostAddressKHR { device_address: buffer.address.next_multiple_of(align) });
            core.accel.cmd_build_acceleration_structures(self.raw, &[info], &[&ranges]);
            Ok(made)
        }
    }

    /// Ask how small it could be. The answer is in `scale` when this picture is done.
    pub fn weigh(&self, accel: &Accel, scale: &Scale, place: u32) {
        // This picture gets the next number when it is handed in.
        scale.asked[place as usize].store(*self.gpu.core.time.lock().unwrap() + 1, Ordering::Relaxed);
        // SAFETY: the caller uses each place once until it read the answer.
        unsafe {
            self.gpu.core.raw.cmd_reset_query_pool(self.raw, scale.raw, place, 1);
            self.gpu.core.accel.cmd_write_acceleration_structures_properties(
                self.raw,
                &[accel.raw],
                vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,
                scale.raw,
                place,
            );
        }
    }

    /// The same structure in the memory it really needs.
    pub fn shrink(&self, accel: &Accel, size: u64) -> Result<Accel> {
        let made = Accel::empty(&self.gpu.core, size)?;
        let info = vk::CopyAccelerationStructureInfoKHR::default().src(accel.raw).dst(made.raw).mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
        // SAFETY: the size is what the card answered for this structure.
        unsafe { self.gpu.core.accel.cmd_copy_acceleration_structure(self.raw, &info) };
        Ok(made)
    }
}

impl Accel {
    fn empty(core: &Arc<Core>, size: u64) -> Result<Self> {
        Self::empty_in(core, size, false)
    }

    fn empty_in(core: &Arc<Core>, size: u64, ephemeral: bool) -> Result<Self> {
        let memory = if ephemeral { Buffer::new_ephemeral(core, "rays", size, Reach::Card)? } else { Buffer::new_shared(core, "rays", size, Reach::Card)? };
        // SAFETY: the buffer is as large as asked.
        unsafe {
            let raw = core.accel.create_acceleration_structure(
                &vk::AccelerationStructureCreateInfoKHR::default().buffer(memory.raw).size(size).ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL),
                None,
            )?;
            let address =
                core.accel.get_acceleration_structure_device_address(&vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(raw));
            Ok(Self {
                core: core.clone(),
                raw,
                address,
                scratch_sizes: [0, 0],
                flags: vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE,
                _memory: memory,
            })
        }
    }

    pub fn bytes(&self) -> u64 {
        self._memory.size
    }
}
