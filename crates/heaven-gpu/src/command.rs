use anyhow::Result;
use ash::vk;

use crate::{
    device::{AHEAD, Gpu, MARKS, PUSH},
    memory::{Buffer, Image, ImageKind, Reach, aspect},
    shader::{Compute, Raster},
};

/// How long one pass took on the card, in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub name: &'static str,
    pub ms: f32,
}

/// Something to draw into. Without a colour the old picture stays.
pub struct Target<'a> {
    pub image: &'a Image,
    pub clear: Option<[f32; 4]>,
}

pub struct Depth<'a> {
    pub image: &'a Image,
    pub clear: Option<f32>,
}

/// The work for one picture, while it is being written down.
pub struct Cmd<'a> {
    pub gpu: &'a mut Gpu,
    pub raw: vk::CommandBuffer,
}

unsafe extern "C" {
    fn _exit(code: i32) -> !;
}

/// Leave without saying goodbye. What the driver does on the way out waits for the card as well, for ever.
pub(crate) fn gone() -> ! {
    // SAFETY: it ends the program, and nothing that was open needs to be written.
    unsafe { _exit(70) }
}

/// Let the program end without the driver's own cleaning up. Seconds after a shader was first used the driver still improves it on
/// a thread of its own, and what it clears away at the end is what that thread works with. Handlers run last in, first out, so
/// this is asked for again whenever the driver may have added one.
pub(crate) fn part() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn on_exit(what: extern "C" fn(i32, *mut std::ffi::c_void), with: *mut std::ffi::c_void) -> i32;
            fn fflush(file: *mut std::ffi::c_void) -> i32;
        }
        extern "C" fn last(code: i32, _: *mut std::ffi::c_void) {
            // SAFETY: Rust has written its own output by now, this writes what C still holds, and nothing else is left to do.
            unsafe {
                fflush(std::ptr::null_mut());
                _exit(code)
            }
        }
        // SAFETY: the function stays as long as the program.
        unsafe { on_exit(last, std::ptr::null_mut()) };
    }
}

impl Gpu {
    /// Begin a picture. Waits when the processor is too far ahead, and gives back what the passes of an older one took.
    pub fn begin(&mut self) -> Result<(Cmd<'_>, Vec<Timing>)> {
        self.keeps_pipelines();
        self.slot = (self.slot + 1) % AHEAD;
        self.wait(self.slots[self.slot].done)?;
        let timings = self.timings();
        let device = &self.core.raw;
        let slot = &mut self.slots[self.slot];
        slot.names.clear();
        // One busy moment, such as a place that comes in, may not hold on to its memory for hours.
        let whole: u64 = slot.scratch.iter().map(|it| it.size).sum();
        slot.idle = if slot.scratch.len() > 1 && (slot.used as u64) < whole / 2 { slot.idle + 1 } else { 0 };
        if slot.idle > 120 {
            slot.scratch.pop();
        }
        slot.used = 0;
        // SAFETY: the card is done with everything of this slot.
        unsafe {
            device.reset_command_pool(slot.pool, vk::CommandPoolResetFlags::empty())?;
            device.reset_query_pool(slot.queries, 0, MARKS);
            device.begin_command_buffer(slot.commands, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
        }
        let raw = slot.commands;
        let mut cmd = Cmd { gpu: self, raw };
        cmd.bind();
        // The picture before may still be drawing, from the same buffers that this one is about to fill.
        cmd.after();
        cmd.mark("");
        Ok((cmd, timings))
    }

    /// Hand the picture to the card. Returns a number to [`Gpu::wait`] for.
    pub fn submit(&mut self, wait: Option<vk::Semaphore>, signal: Option<vk::Semaphore>) -> Result<u64> {
        let value = {
            let mut time = self.core.time.lock().unwrap();
            *time += 1;
            *time
        };
        let slot = &mut self.slots[self.slot];
        slot.done = value;
        let commands = [vk::CommandBufferSubmitInfo::default().command_buffer(slot.commands)];
        let all = vk::PipelineStageFlags2::ALL_COMMANDS;
        let waits: Vec<_> = wait.iter().map(|it| vk::SemaphoreSubmitInfo::default().semaphore(*it).stage_mask(all)).collect();
        let mut signals = vec![vk::SemaphoreSubmitInfo::default().semaphore(self.timeline).value(value).stage_mask(all)];
        signals.extend(signal.iter().map(|it| vk::SemaphoreSubmitInfo::default().semaphore(*it).stage_mask(all)));
        // SAFETY: the commands were begun by `begin`, and everything they use is kept until this value is reached.
        unsafe {
            self.core.raw.end_command_buffer(slot.commands)?;
            let info = [vk::SubmitInfo2::default().command_buffer_infos(&commands).wait_semaphore_infos(&waits).signal_semaphore_infos(&signals)];
            let _turn = self.core.turn.lock().unwrap();
            self.core.raw.queue_submit2(self.queue, &info, vk::Fence::null()).inspect_err(|error| {
                if *error == vk::Result::ERROR_DEVICE_LOST {
                    eprintln!("the graphics card gave up. journalctl -k tells what it thinks of it");
                    gone();
                }
            })?;
        }
        Ok(value)
    }

    /// Whether the card finished the picture with this number. Never waits.
    pub fn reached(&self, value: u64) -> bool {
        // SAFETY: the semaphore lives as long as `self`.
        unsafe { self.core.raw.get_semaphore_counter_value(self.timeline) }.is_ok_and(|now| now >= value)
    }

    pub fn wait(&self, value: u64) -> Result<()> {
        let (semaphores, values) = ([self.timeline], [value]);
        let info = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
        // SAFETY: the semaphore lives as long as `self`.
        if let Err(error) = unsafe { self.core.raw.wait_semaphores(&info, 10_000_000_000) } {
            // The driver never answers again after this, not even to close, so waiting for it would only burn a processor.
            eprintln!("the graphics card did not finish a picture ({error}){}. journalctl -k tells what it thinks of it", self.stuck(value));
            gone();
        }
        self.core.free(value);
        Ok(())
    }

    /// Wait until the next picture can begin, as [`Gpu::begin`] would.
    pub fn catch_up(&self) -> Result<()> {
        self.wait(self.slots[(self.slot + 1) % AHEAD].done)
    }

    /// The pass a picture hangs in: the first one whose end was never reached.
    fn stuck(&self, value: u64) -> String {
        let Some(slot) = self.slots.iter().find(|slot| slot.done == value) else { return String::new() };
        let reached = |mark: usize| {
            let mut time = [0u64];
            // SAFETY: the picture has written its commands, so the query exists. It is only read when it has an answer.
            unsafe { self.core.raw.get_query_pool_results(slot.queries, mark as u32, &mut time, vk::QueryResultFlags::TYPE_64) }.is_ok()
        };
        (0..slot.names.len()).find(|mark| !reached(*mark)).map_or(String::new(), |mark| format!(", in the pass {:?}", slot.names[mark]))
    }

    fn timings(&self) -> Vec<Timing> {
        let slot = &self.slots[self.slot];
        if slot.names.len() < 2 {
            return Vec::new();
        }
        let mut marks = vec![0u64; slot.names.len()];
        // SAFETY: these queries were written by the picture that just finished.
        if unsafe { self.core.raw.get_query_pool_results(slot.queries, 0, &mut marks, vk::QueryResultFlags::TYPE_64) }.is_err() {
            return Vec::new();
        }
        slot.names
            .iter()
            .skip(1)
            .zip(marks.windows(2))
            .map(|(name, pair)| Timing { name, ms: pair[1].saturating_sub(pair[0]) as f32 * self.tick / 1e6 })
            .collect()
    }

    /// Do something on the card now and wait for it. For loading and for tests.
    pub fn once<T>(&mut self, work: impl FnOnce(&mut Cmd) -> Result<T>) -> Result<T> {
        let (mut cmd, _) = self.begin()?;
        let out = work(&mut cmd)?;
        let value = self.submit(None, None)?;
        self.wait(value)?;
        Ok(out)
    }

    /// A new picture that still needs [`Cmd::ready`], for making many at once.
    pub fn blank(&self, name: &str, kind: ImageKind) -> Result<Image> {
        Image::new(&self.core, name, kind)
    }

    /// A new picture, ready for use.
    pub fn image(&mut self, name: &str, kind: ImageKind) -> Result<Image> {
        self.prepare(Image::new(&self.core, name, kind)?)
    }

    /// An RGBA8 display image that supports both screen-space [`Cmd::draw`] and linear [`Cmd::draw_light`] blending.
    pub fn output(&mut self, width: u32, height: u32) -> Result<Image> {
        self.prepare(Image::output(&self.core, width, height)?)
    }

    fn prepare(&mut self, image: Image) -> Result<Image> {
        self.once(|cmd| {
            cmd.ready(&image);
            Ok(())
        })?;
        Ok(image)
    }
}

impl Cmd<'_> {
    fn device(&self) -> &ash::Device {
        &self.gpu.core.raw
    }

    /// Make a picture that belongs to the commands being written, such as a texture that is about to be filled.
    pub fn image(&mut self, name: &str, kind: ImageKind) -> Result<Image> {
        let image = Image::new(&self.gpu.core, name, kind)?;
        self.ready(&image);
        Ok(image)
    }

    pub(crate) fn bind(&self) {
        for point in [vk::PipelineBindPoint::COMPUTE, vk::PipelineBindPoint::GRAPHICS] {
            // SAFETY: the one set of the engine lives as long as the device.
            unsafe { self.device().cmd_bind_descriptor_sets(self.raw, point, self.gpu.layout, 0, &[self.gpu.core.set], &[]) };
        }
    }

    /// Give a picture from [`Gpu::blank`] its layout.
    pub fn ready(&self, image: &Image) {
        self.layout(&[image], vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL);
    }

    /// Only the outside world needs layouts: the window and DLSS. Inside the engine everything is GENERAL.
    pub fn layout(&self, images: &[&Image], from: vk::ImageLayout, to: vk::ImageLayout) {
        let barriers: Vec<_> = images.iter().map(|image| barrier(image.raw, image.range(), from, to)).collect();
        // SAFETY: the pictures are alive, and the command buffer is being written.
        unsafe { self.device().cmd_pipeline_barrier2(self.raw, &vk::DependencyInfo::default().image_memory_barriers(&barriers)) };
    }

    pub(crate) fn layout_raw(&self, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout) {
        let range =
            vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        // SAFETY: as in `layout`.
        unsafe { self.device().cmd_pipeline_barrier2(self.raw, &vk::DependencyInfo::default().image_memory_barriers(&[barrier(image, range, from, to)])) };
    }

    /// What comes next sees everything that came before.
    pub fn after(&self) {
        let all = vk::PipelineStageFlags2::ALL_COMMANDS;
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(all)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(all)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)];
        // SAFETY: the command buffer is being written.
        unsafe { self.device().cmd_pipeline_barrier2(self.raw, &vk::DependencyInfo::default().memory_barriers(&barrier)) };
    }

    /// Everything since the last mark took the time of `name`.
    pub fn mark(&mut self, name: &'static str) {
        if self.gpu.tick == 0.0 {
            return;
        }
        let slot = &mut self.gpu.slots[self.gpu.slot];
        let index = slot.names.len() as u32;
        if index < MARKS {
            slot.names.push(name);
            // SAFETY: the query was reset when the picture began and is written once.
            unsafe { self.gpu.core.raw.cmd_write_timestamp2(self.raw, vk::PipelineStageFlags2::ALL_COMMANDS, slot.queries, index) };
        }
    }

    /// Data for this picture only. Returns its address on the card.
    pub fn give<T: bytemuck::NoUninit>(&mut self, data: &[T]) -> Result<u64> {
        let (block, at) = self.keep(data)?;
        Ok(self.gpu.slots[self.gpu.slot].scratch[block].address + at as u64)
    }

    /// The block where it lies, and how far in it.
    fn keep<T: bytemuck::NoUninit>(&mut self, data: &[T]) -> Result<(usize, usize)> {
        const BLOCK: u64 = 4 << 20;
        let size = size_of_val(data).next_multiple_of(256).max(256);
        let slot = &mut self.gpu.slots[self.gpu.slot];
        // `used` counts through all blocks as if they were one, and nothing lies across two of them.
        let (mut block, mut start) = (0, 0);
        while block < slot.scratch.len() {
            let end = start + slot.scratch[block].size as usize;
            if slot.used.max(start) + size <= end {
                break;
            }
            start = end;
            block += 1;
        }
        if block == slot.scratch.len() {
            slot.scratch.push(Buffer::new(&self.gpu.core, "for this picture", BLOCK.max(size as u64), Reach::Write)?);
        }
        let at = slot.used.max(start) - start;
        slot.used = start + at + size;
        slot.scratch[block].write(at, data);
        Ok((block, at))
    }

    fn push<P: bytemuck::NoUninit>(&self, push: &P) {
        assert!(size_of::<P>() <= PUSH as usize);
        // SAFETY: the layout has this one range for all stages.
        unsafe { self.device().cmd_push_constants(self.raw, self.gpu.layout, vk::ShaderStageFlags::ALL, 0, bytemuck::bytes_of(push)) };
    }

    pub fn compute<P: bytemuck::NoUninit>(&self, pipeline: &Compute, push: &P, groups: [u32; 3]) {
        // One that does not compile yet. Binding nothing is not allowed, and `Gpu::mistake` tells it.
        let pipeline = pipeline.raw(self.gpu);
        if pipeline == vk::Pipeline::null() {
            return;
        }
        self.push(push);
        // SAFETY: the pipeline is kept until this picture is finished.
        unsafe {
            self.device().cmd_bind_pipeline(self.raw, vk::PipelineBindPoint::COMPUTE, pipeline);
            self.device().cmd_dispatch(self.raw, groups[0], groups[1], groups[2]);
        }
    }

    /// One thread for each pixel, in groups of 8 by 8.
    pub fn pixels<P: bytemuck::NoUninit>(&self, pipeline: &Compute, push: &P, width: u32, height: u32) {
        self.compute(pipeline, push, [width.div_ceil(8), height.div_ceil(8), 1]);
    }

    pub fn compute_indirect<P: bytemuck::NoUninit>(&self, pipeline: &Compute, push: &P, from: &Buffer, at: u64) {
        let pipeline = pipeline.raw(self.gpu);
        if pipeline == vk::Pipeline::null() {
            return;
        }
        self.push(push);
        // SAFETY: as in `compute`, and the buffer holds the three counts.
        unsafe {
            self.device().cmd_bind_pipeline(self.raw, vk::PipelineBindPoint::COMPUTE, pipeline);
            self.device().cmd_dispatch_indirect(self.raw, from.raw, at);
        }
    }

    pub fn draw(&mut self, width: u32, height: u32, colours: &[Target], depth: Option<Depth>, work: impl FnOnce(&mut Drawing)) {
        let colours = colours.iter().map(|it| (it.image.target, it.clear));
        self.draw_views(width, height, colours, depth, None, work);
    }

    /// Draw light into an R8G8B8A8_UNORM picture that keeps the numbers of a screen, so that what is half clear mixes as light does.
    /// The pipeline has to say R8G8B8A8_SRGB.
    pub fn draw_light(&mut self, to: Target, work: impl FnOnce(&mut Drawing)) {
        assert!(to.image.light != vk::ImageView::null(), "draw_light requires Gpu::output");
        self.draw_views(to.image.width(), to.image.height(), [(to.image.light, to.clear)], None, None, work);
    }

    /// Reusable multisample colour and depth. Only the resolved picture survives a draw.
    pub fn multisample(&mut self, size: [u32; 2], samples: vk::SampleCountFlags) -> Result<Multisample> {
        anyhow::ensure!(
            matches!(samples, vk::SampleCountFlags::TYPE_2 | vk::SampleCountFlags::TYPE_4 | vk::SampleCountFlags::TYPE_8),
            "invalid multisample count"
        );
        let make = |name, format| -> Result<_> {
            let image = Image::attachment(&self.gpu.core, name, size, format, samples)?;
            self.ready(&image);
            Ok(image)
        };
        Ok(Multisample { colour: make("multisample colour", vk::Format::R8G8B8A8_SRGB)?, depth: make("multisample depth", vk::Format::D32_SFLOAT)? })
    }

    /// Clear a multisample render area and resolve it directly into a canvas or display image.
    pub fn resolve(&mut self, scratch: &Multisample, to: &Image, clear: [f32; 4], work: impl FnOnce(&mut Drawing)) {
        let view = if to.kind.format == scratch.colour.kind.format { to.target } else { to.light };
        assert!(view != vk::ImageView::null() && to.width() <= scratch.colour.width() && to.height() <= scratch.colour.height());
        let depth = Depth { image: &scratch.depth, clear: Some(0.0) };
        self.draw_views(to.width(), to.height(), [(scratch.colour.target, Some(clear))], Some(depth), Some(view), work);
    }

    fn draw_views(
        &mut self,
        width: u32,
        height: u32,
        colours: impl IntoIterator<Item = (vk::ImageView, Option<[f32; 4]>)>,
        depth: Option<Depth>,
        resolve: Option<vk::ImageView>,
        work: impl FnOnce(&mut Drawing),
    ) {
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width, height } };
        let load = |clear: bool| if clear { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD };
        let attach = |view: vk::ImageView, clear: Option<vk::ClearValue>| {
            vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)
                .load_op(load(clear.is_some()))
                .store_op(if resolve.is_some() { vk::AttachmentStoreOp::DONT_CARE } else { vk::AttachmentStoreOp::STORE })
                .clear_value(clear.unwrap_or_default())
        };
        let colours: Vec<_> = colours
            .into_iter()
            .map(|it| {
                let colour = attach(it.0, it.1.map(|float32| vk::ClearValue { color: vk::ClearColorValue { float32 } }));
                match resolve {
                    None => colour,
                    Some(view) => colour.resolve_image_view(view).resolve_image_layout(vk::ImageLayout::GENERAL).resolve_mode(vk::ResolveModeFlags::AVERAGE),
                }
            })
            .collect();
        let mut info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&colours);
        let depth = depth.map(|it| {
            debug_assert_eq!(aspect(it.image.kind.format), vk::ImageAspectFlags::DEPTH);
            attach(it.image.target, it.clear.map(|depth| vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth, stencil: 0 } }))
        });
        if let Some(depth) = &depth {
            info = info.depth_attachment(depth);
        }
        // SAFETY: rendering begins and ends here, and everything drawn is kept until the picture is finished.
        unsafe {
            self.device().cmd_begin_rendering(self.raw, &info);
            // Y points up in the engine and down in Vulkan, so the window is turned over here and nowhere else.
            let view = vk::Viewport { x: 0.0, y: height as f32, width: width as f32, height: -(height as f32), min_depth: 0.0, max_depth: 1.0 };
            self.device().cmd_set_viewport(self.raw, 0, &[view]);
            self.device().cmd_set_scissor(self.raw, 0, &[area]);
        }
        work(&mut Drawing { cmd: self, bound: false });
        // SAFETY: as above.
        unsafe { self.device().cmd_end_rendering(self.raw) };
    }

    pub fn copy(&self, from: &Buffer, from_at: u64, to: &Buffer, to_at: u64, size: u64) {
        // SAFETY: both buffers are alive until the picture is finished.
        unsafe { self.device().cmd_copy_buffer(self.raw, from.raw, to.raw, &[vk::BufferCopy { src_offset: from_at, dst_offset: to_at, size }]) };
    }

    /// New bytes for a part of a buffer that the pictures before may still read. What comes next sees them after [`Cmd::after`].
    pub fn write<T: bytemuck::NoUninit>(&mut self, data: &[T], to: &Buffer, at: u64) -> Result<()> {
        let (block, from) = self.keep(data)?;
        self.copy(&self.gpu.slots[self.gpu.slot].scratch[block], from as u64, to, at, size_of_val(data) as u64);
        Ok(())
    }

    pub fn fill(&self, buffer: &Buffer, value: u32) {
        // SAFETY: as in `copy`.
        unsafe { self.device().cmd_fill_buffer(self.raw, buffer.raw, 0, vk::WHOLE_SIZE, value) };
    }

    /// A few numbers into the beginning of a buffer.
    pub fn set(&self, buffer: &Buffer, numbers: &[u32]) {
        // SAFETY: as in `copy`.
        unsafe { self.device().cmd_update_buffer(self.raw, buffer.raw, 0, bytemuck::cast_slice(numbers)) };
    }

    pub fn clear(&self, image: &Image, float32: [f32; 4]) {
        // SAFETY: as in `copy`. Only for colours.
        unsafe { self.device().cmd_clear_color_image(self.raw, image.raw, vk::ImageLayout::GENERAL, &vk::ClearColorValue { float32 }, &[image.range()]) };
    }

    /// One mip from a buffer.
    pub fn load(&self, from: &Buffer, at: u64, to: &Image, mip: u32) {
        let [width, height, depth] = to.kind.size.map(|it| (it >> mip).max(1));
        let region = vk::BufferImageCopy::default()
            .buffer_offset(at)
            .image_subresource(vk::ImageSubresourceLayers { aspect_mask: aspect(to.kind.format), mip_level: mip, base_array_layer: 0, layer_count: 1 })
            .image_extent(vk::Extent3D { width, height, depth });
        // SAFETY: as in `copy`.
        unsafe { self.device().cmd_copy_buffer_to_image(self.raw, from.raw, to.raw, vk::ImageLayout::GENERAL, &[region]) };
    }

    /// A part of a picture, such as one new letter. `texels` are its rows.
    pub fn load_part(&mut self, texels: &[u8], to: &Image, [x, y]: [u32; 2], [width, height]: [u32; 2]) -> Result<()> {
        let (block, at) = self.keep(texels)?;
        let buffer = self.gpu.slots[self.gpu.slot].scratch[block].raw;
        let layers = vk::ImageSubresourceLayers { aspect_mask: aspect(to.kind.format), mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let region = vk::BufferImageCopy::default()
            .buffer_offset(at as u64)
            .image_subresource(layers)
            .image_offset(vk::Offset3D { x: x as i32, y: y as i32, z: 0 })
            .image_extent(vk::Extent3D { width, height, depth: 1 });
        // SAFETY: as in `copy`, and the texels stay until this picture is finished.
        unsafe { self.device().cmd_copy_buffer_to_image(self.raw, buffer, to.raw, vk::ImageLayout::GENERAL, &[region]) };
        Ok(())
    }

    /// Every smaller mip from the one above it, for a picture that was just drawn. What comes next sees them.
    pub fn smaller(&self, image: &Image) {
        let corner = |mip: u32| {
            let [x, y, z] = image.kind.size.map(|it| (it >> mip).max(1) as i32);
            [vk::Offset3D::default(), vk::Offset3D { x, y, z }]
        };
        let layers = |mip_level: u32| vk::ImageSubresourceLayers { aspect_mask: aspect(image.kind.format), mip_level, base_array_layer: 0, layer_count: 1 };
        self.after();
        for mip in 1..image.mips {
            let part = vk::ImageBlit { src_subresource: layers(mip - 1), src_offsets: corner(mip - 1), dst_subresource: layers(mip), dst_offsets: corner(mip) };
            // SAFETY: as in `copy`. The two mips are not the same one.
            unsafe {
                self.device().cmd_blit_image(self.raw, image.raw, vk::ImageLayout::GENERAL, image.raw, vk::ImageLayout::GENERAL, &[part], vk::Filter::LINEAR)
            };
            self.after();
        }
    }

    /// Exact copy between two display images. No filtering or colour conversion.
    pub fn copy_picture(&self, from: &Image, to: &Image) {
        assert_eq!(from.kind.size, to.kind.size);
        assert_eq!(from.kind.format, to.kind.format);
        let layer = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        let extent = vk::Extent3D { width: from.width(), height: from.height(), depth: 1 };
        let region = vk::ImageCopy::default().src_subresource(layer).dst_subresource(layer).extent(extent);
        // SAFETY: the two images are live and in GENERAL, with matching extents and formats.
        unsafe { self.device().cmd_copy_image(self.raw, from.raw, vk::ImageLayout::GENERAL, to.raw, vk::ImageLayout::GENERAL, &[region]) };
    }

    /// The finest mip into a buffer, rows from the top.
    pub fn save(&self, from: &Image, to: &Buffer) {
        let [width, height, depth] = from.kind.size;
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers { aspect_mask: aspect(from.kind.format), mip_level: 0, base_array_layer: 0, layer_count: 1 })
            .image_extent(vk::Extent3D { width, height, depth });
        // SAFETY: as in `copy`.
        unsafe { self.device().cmd_copy_image_to_buffer(self.raw, from.raw, vk::ImageLayout::GENERAL, to.raw, &[region]) };
    }
}

fn barrier(image: vk::Image, range: vk::ImageSubresourceRange, from: vk::ImageLayout, to: vk::ImageLayout) -> vk::ImageMemoryBarrier2<'static> {
    let all = vk::PipelineStageFlags2::ALL_COMMANDS;
    let any = vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE;
    vk::ImageMemoryBarrier2::default()
        .image(image)
        .subresource_range(range)
        .old_layout(from)
        .new_layout(to)
        .src_stage_mask(all)
        .src_access_mask(any)
        .dst_stage_mask(all)
        .dst_access_mask(any)
}

/// Shared transient attachments for [`Cmd::resolve`].
pub struct Multisample {
    colour: Image,
    depth: Image,
}

impl Multisample {
    pub fn size(&self) -> [u32; 2] {
        [self.colour.width(), self.colour.height()]
    }
}

/// Inside [`Cmd::draw`].
pub struct Drawing<'a, 'b> {
    cmd: &'a mut Cmd<'b>,
    /// Not when its shader does not compile. Then nothing is drawn.
    bound: bool,
}

impl Drawing<'_, '_> {
    pub fn with<P: bytemuck::NoUninit>(&mut self, pipeline: &Raster, push: &P) -> &mut Self {
        self.cmd.push(push);
        let pipeline = pipeline.raw(self.cmd.gpu);
        self.bound = pipeline != vk::Pipeline::null();
        if self.bound {
            // SAFETY: as in `Cmd::compute`.
            unsafe { self.cmd.device().cmd_bind_pipeline(self.cmd.raw, vk::PipelineBindPoint::GRAPHICS, pipeline) };
        }
        self
    }

    pub fn push<P: bytemuck::NoUninit>(&mut self, push: &P) -> &mut Self {
        self.cmd.push(push);
        self
    }

    pub fn vertices(&mut self, count: u32, instances: u32, first_instance: u32) -> &mut Self {
        // SAFETY: a pipeline was bound by `with`.
        if self.bound {
            unsafe { self.cmd.device().cmd_draw(self.cmd.raw, count, instances, 0, first_instance) };
        }
        self
    }

    pub fn meshes(&mut self, groups: u32) -> &mut Self {
        // SAFETY: as in `vertices`, with a pipeline from `Shaders::meshes`.
        if self.bound {
            unsafe { self.cmd.gpu.core.meshes.cmd_draw_mesh_tasks(self.cmd.raw, groups, 1, 1) };
        }
        self
    }

    /// As many groups of a mesh shader as the card wrote in `from`, three numbers from `at`.
    pub fn meshes_indirect(&mut self, from: &Buffer, at: u64) -> &mut Self {
        // SAFETY: as in `vertices`, with a pipeline from `Shaders::meshes`.
        if self.bound {
            unsafe { self.cmd.gpu.core.meshes.cmd_draw_mesh_tasks_indirect(self.cmd.raw, from.raw, at, 1, 12) };
        }
        self
    }

    pub fn indices(&mut self, buffer: &Buffer, at: u64) -> &mut Self {
        // SAFETY: the buffer is kept until the picture is finished.
        unsafe { self.cmd.device().cmd_bind_index_buffer(self.cmd.raw, buffer.raw, at, vk::IndexType::UINT32) };
        self
    }

    pub fn indexed(&mut self, first: u32, count: u32, instances: u32, first_instance: u32) -> &mut Self {
        // SAFETY: as in `vertices`, after `indices`.
        if self.bound {
            unsafe { self.cmd.device().cmd_draw_indexed(self.cmd.raw, count, instances, first, 0, first_instance) };
        }
        self
    }
}
