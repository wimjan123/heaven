use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use ash::{khr, vk};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::{Buffer, Cmd, Gpu, Image, Reach, device::Core};

/// The pictures of a window. It holds the card, so that it can give everything back whenever it goes.
pub struct Swapchain {
    core: Arc<Core>,
    push: khr::swapchain::Device,
    windows: khr::surface::Instance,
    physical: vk::PhysicalDevice,
    queue: vk::Queue,
    family: u32,
    /// What the card is called.
    name: String,
    surface: vk::SurfaceKHR,
    format: vk::Format,
    stills: Option<Stills>,
    raw: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    /// One for each picture the processor may be ahead, to know that the window has given one back.
    given: Vec<vk::Semaphore>,
    /// One for each picture of the window, to tell it that the drawing is done.
    drawn: Vec<vk::Semaphore>,
    at: usize,
    pub size: [u32; 2],
    /// Wait for the screen instead of drawing as fast as possible.
    pub steady: bool,
}

/// What a picture goes through that the processor painted.
struct Stills {
    pool: vk::CommandPool,
    commands: vk::CommandBuffer,
    /// The last one is on the screen.
    there: vk::Fence,
    texels: Option<Buffer>,
}

pub struct Next {
    pub index: u32,
    pub given: vk::Semaphore,
    pub drawn: vk::Semaphore,
}

/// What the window has to say when somebody wants to draw in it.
pub enum Turn {
    Draw(Next),
    /// Nobody can see it now: it is minimised, covered, or on another desktop.
    Hidden,
    /// It has another size, so [`Swapchain::resize`] comes first.
    Changed,
}

/// The kind of picture for a window. `takes` says whether the card can put a finished one into it, stretched.
fn choose(formats: &[vk::SurfaceFormatKHR], takes: impl Fn(vk::Format) -> bool) -> Option<vk::SurfaceFormatKHR> {
    let mut fit = formats.iter().filter(|it| takes(it.format));
    // The finish writes display values itself, so the window must not bend them a second time.
    fit.clone().find(|it| matches!(it.format, vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM)).or(fit.next()).copied()
}

/// Keep the camera's framing when the compositor chooses a different window shape.
fn fitted([w, h]: [u32; 2], [width, height]: [u32; 2]) -> [u32; 2] {
    let scale = (f64::from(width) / f64::from(w)).min(f64::from(height) / f64::from(h));
    [w, h].map(|n| ((f64::from(n) * scale).round() as u32).max(1))
}

impl Swapchain {
    /// # Safety
    /// The window has to live longer than this.
    pub unsafe fn new(gpu: &Gpu, display: RawDisplayHandle, window: RawWindowHandle, size: [u32; 2], steady: bool) -> Result<Self> {
        // SAFETY: the caller keeps the window alive.
        let surface = unsafe { ash_window::create_surface(gpu.core.entry(), gpu.instance(), display, window, None)? };
        // SAFETY: card, queue and window belong together, and the window is alive.
        let shows = unsafe { gpu.surface.get_physical_device_surface_support(gpu.physical, gpu.family, surface) };
        let mut chain = Self {
            core: gpu.core.clone(),
            push: gpu.push.clone(),
            windows: gpu.surface.clone(),
            physical: gpu.physical,
            queue: gpu.queue,
            family: gpu.family,
            name: gpu.name.clone(),
            surface,
            format: vk::Format::UNDEFINED,
            stills: None,
            raw: vk::SwapchainKHR::null(),
            images: Vec::new(),
            given: Vec::new(),
            drawn: Vec::new(),
            at: 0,
            size,
            steady,
        };
        ensure!(shows?, "{} draws, but cannot show pictures in this window. Is the screen connected to another card?", gpu.name);
        chain.resize(gpu, size)?;
        Ok(chain)
    }

    /// False when the window has no size at all, because it is minimised. Then the old pictures stay.
    pub fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) -> Result<bool> {
        gpu.idle();
        self.remake(size)
    }

    fn remake(&mut self, size: [u32; 2]) -> Result<bool> {
        self.core.raw_idle();
        // SAFETY: the card is idle, so nothing uses the old pictures any more.
        unsafe {
            let limits = self.windows.get_physical_device_surface_capabilities(self.physical, self.surface)?;
            let formats = self.windows.get_physical_device_surface_formats(self.physical, self.surface)?;
            let takes = |format| {
                self.core
                    .instance
                    .get_physical_device_format_properties(self.physical, format)
                    .optimal_tiling_features
                    .contains(vk::FormatFeatureFlags::BLIT_DST)
            };
            let format = choose(&formats, takes).with_context(|| format!("this window does not take finished pictures from {}", self.name))?;
            let modes = self.windows.get_physical_device_surface_present_modes(self.physical, self.surface)?;
            let quick = [vk::PresentModeKHR::MAILBOX, vk::PresentModeKHR::IMMEDIATE].into_iter().find(|it| modes.contains(it));
            let mode = if self.steady { vk::PresentModeKHR::FIFO } else { quick.unwrap_or(vk::PresentModeKHR::FIFO) };
            let (least, most) = (limits.min_image_extent, limits.max_image_extent);
            let free = vk::Extent2D { width: size[0].min(most.width).max(least.width), height: size[1].min(most.height).max(least.height) };
            let extent = if limits.current_extent.width == u32::MAX { free } else { limits.current_extent };
            if extent.width == 0 || extent.height == 0 {
                return Ok(false);
            }
            let count = (limits.min_image_count + 1).min(if limits.max_image_count == 0 { u32::MAX } else { limits.max_image_count });
            ensure!(limits.supported_usage_flags.contains(vk::ImageUsageFlags::TRANSFER_DST), "this window does not take finished pictures from {}", self.name);
            // Whatever is behind the window should not shine through, but any way that the window knows will do.
            let covers = limits.supported_composite_alpha;
            let cover = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::INHERIT,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
            ]
            .into_iter()
            .find(|it| covers.contains(*it))
            .context("the window takes no pictures")?;
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(self.surface)
                .min_image_count(count)
                .image_format(format.format)
                .image_color_space(format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
                .pre_transform(limits.current_transform)
                .composite_alpha(cover)
                .present_mode(mode)
                .clipped(true)
                .old_swapchain(self.raw);
            let raw = self.push.create_swapchain(&info, None)?;
            self.clear();
            self.raw = raw;
            self.format = format.format;
            self.images = self.push.get_swapchain_images(raw)?;
            for _ in 0..=self.images.len() {
                self.given.push(self.core.raw.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
                self.drawn.push(self.core.raw.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
            }
            self.size = [extent.width, extent.height];
        }
        Ok(true)
    }

    /// Never waits long, because the story and the sound go on behind a window that is covered.
    pub fn next(&mut self, _: &Gpu) -> Result<Turn> {
        self.turn()
    }

    fn turn(&mut self) -> Result<Turn> {
        if self.given.is_empty() {
            return Ok(Turn::Changed);
        }
        self.at = (self.at + 1) % self.given.len();
        let given = self.given[self.at];
        // SAFETY: the semaphore is free, because the picture that used it last is long finished.
        match unsafe { self.push.acquire_next_image(self.raw, 100_000_000, given, vk::Fence::null()) } {
            Ok((index, _)) => Ok(Turn::Draw(Next { index, given, drawn: self.drawn[index as usize] })),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(Turn::Changed),
            // A window that nobody can see gives none back.
            Err(vk::Result::TIMEOUT | vk::Result::NOT_READY) => Ok(Turn::Hidden),
            Err(error) => Err(error.into()),
        }
    }

    /// Put a finished picture in the window, stretched when the sizes differ.
    pub fn put(&self, cmd: &Cmd, next: &Next, image: &Image) {
        self.blit(cmd, next, image, self.size);
    }

    /// Keep a directed shot at its original aspect ratio, with black bars if necessary.
    pub fn put_fit(&self, cmd: &Cmd, next: &Next, image: &Image) {
        self.blit(cmd, next, image, fitted([image.width(), image.height()], self.size));
    }

    fn blit(&self, cmd: &Cmd, next: &Next, image: &Image, [w, h]: [u32; 2]) {
        let target = self.images[next.index as usize];
        cmd.layout_raw(target, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        if [w, h] != self.size {
            let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
            let black = vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] };
            // SAFETY: this acquired swapchain image has one colour layer and transfer destination usage.
            unsafe { cmd.gpu.core.raw.cmd_clear_color_image(cmd.raw, target, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &black, &[range]) };
            cmd.after();
        }
        let layers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let (x, y) = ((self.size[0] - w) / 2, (self.size[1] - h) / 2);
        let point = |x: u32, y: u32, z| vk::Offset3D { x: x as i32, y: y as i32, z };
        let blit = [vk::ImageBlit::default()
            .src_subresource(layers)
            .src_offsets([point(0, 0, 0), point(image.width(), image.height(), 1)])
            .dst_subresource(layers)
            .dst_offsets([point(x, y, 0), point(x + w, y + h, 1)])];
        // SAFETY: both pictures live until this one is shown.
        unsafe {
            cmd.gpu.core.raw.cmd_blit_image(
                cmd.raw,
                image.raw,
                vk::ImageLayout::GENERAL,
                target,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &blit,
                vk::Filter::LINEAR,
            )
        };
        cmd.layout_raw(target, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::PRESENT_SRC_KHR);
    }

    /// False when the window changed and needs [`Swapchain::resize`].
    pub fn show(&self, _: &Gpu, next: &Next) -> Result<bool> {
        self.present(next)
    }

    fn present(&self, next: &Next) -> Result<bool> {
        let (chains, indices, waits) = ([self.raw], [next.index], [next.drawn]);
        let _turn = self.core.turn.lock().unwrap();
        // SAFETY: the picture was drawn by the commands that signal `drawn`, and no other thread uses the queue now.
        match unsafe { self.push.queue_present(self.queue, &vk::PresentInfoKHR::default().swapchains(&chains).image_indices(&indices).wait_semaphores(&waits)) }
        {
            Ok(stale) => Ok(!stale),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Puts a picture in the window that the processor painted, while another thread works with the [`Gpu`]. `paint` gets the size of
    /// the window, which can be another one than before, and gives red, green, blue and nothing for each pixel.
    pub fn still(&mut self, size: [u32; 2], paint: impl FnOnce([u32; 2]) -> Vec<u8>) -> Result<()> {
        if (size != self.size || self.given.is_empty()) && !self.remake(size)? {
            return Ok(());
        }
        let device = self.core.raw.clone();
        let stills = match &mut self.stills {
            Some(it) => it,
            // SAFETY: everything that is made here goes when this does.
            none => none.insert(unsafe {
                let pool = device.create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(self.family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )?;
                Stills {
                    pool,
                    commands: device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))?[0],
                    there: device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None)?,
                    texels: None,
                }
            }),
        };
        let (commands, there) = (stills.commands, stills.there);
        // SAFETY: the fence is alive.
        if unsafe { device.wait_for_fences(&[there], true, 100_000_000) }.is_err() {
            // The card is busy with something large, and the picture before stays a moment longer.
            return Ok(());
        }
        let next = match self.turn()? {
            Turn::Draw(next) => next,
            Turn::Hidden => return Ok(()),
            Turn::Changed => return self.remake(size).map(|_| ()),
        };
        let mut picture = paint(self.size);
        ensure!(picture.len() == self.size[0] as usize * self.size[1] as usize * 4, "a still of another size than the window");
        if self.format == vk::Format::B8G8R8A8_UNORM {
            picture.chunks_exact_mut(4).for_each(|it| it.swap(0, 2));
        }
        let texels = &mut self.stills.as_mut().context("just made")?.texels;
        if texels.as_ref().is_none_or(|it| it.size < picture.len() as u64) {
            *texels = Some(Buffer::new(&self.core, "still", picture.len() as u64, Reach::Write)?);
        }
        let texels = texels.as_mut().context("just made")?;
        texels.write(0, &picture);
        let target = self.images[next.index as usize];
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let all = vk::PipelineStageFlags2::ALL_COMMANDS;
        let turns = |from, to| {
            [vk::ImageMemoryBarrier2::default()
                .src_stage_mask(all)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                .dst_stage_mask(all)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                .old_layout(from)
                .new_layout(to)
                .image(target)
                .subresource_range(range)]
        };
        let layers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let part =
            [vk::BufferImageCopy::default().image_subresource(layers).image_extent(vk::Extent3D { width: self.size[0], height: self.size[1], depth: 1 })];
        let (given, drawn) = (
            [vk::SemaphoreSubmitInfo::default().semaphore(next.given).stage_mask(all)],
            [vk::SemaphoreSubmitInfo::default().semaphore(next.drawn).stage_mask(all)],
        );
        let infos = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let info = [vk::SubmitInfo2::default().command_buffer_infos(&infos).wait_semaphore_infos(&given).signal_semaphore_infos(&drawn)];
        // SAFETY: the fence says that the card is done with these commands and this buffer, and nobody else uses the queue now.
        unsafe {
            device.begin_command_buffer(commands, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let ready = turns(vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            device.cmd_pipeline_barrier2(commands, &vk::DependencyInfo::default().image_memory_barriers(&ready));
            device.cmd_copy_buffer_to_image(commands, texels.raw, target, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &part);
            let done = turns(vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::PRESENT_SRC_KHR);
            device.cmd_pipeline_barrier2(commands, &vk::DependencyInfo::default().image_memory_barriers(&done));
            device.end_command_buffer(commands)?;
            device.reset_fences(&[there])?;
            let _turn = self.core.turn.lock().unwrap();
            device.queue_submit2(self.queue, &info, there)?;
        }
        if !self.present(&next)? {
            self.remake(size)?;
        }
        Ok(())
    }

    fn clear(&mut self) {
        // SAFETY: the card is idle.
        unsafe {
            for semaphore in self.given.drain(..).chain(self.drawn.drain(..)) {
                self.core.raw.destroy_semaphore(semaphore, None);
            }
            if self.raw != vk::SwapchainKHR::null() {
                self.push.destroy_swapchain(self.raw, None);
            }
        }
        self.raw = vk::SwapchainKHR::null();
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        self.core.raw_idle();
        self.clear();
        if let Some(stills) = self.stills.take() {
            // SAFETY: the card is idle.
            unsafe {
                self.core.raw.destroy_fence(stills.there, None);
                self.core.raw.destroy_command_pool(stills.pool, None);
            }
        }
        // SAFETY: the swapchain on it is gone, and the window lives longer than this.
        unsafe { self.windows.destroy_surface(self.surface, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_preserves_the_directed_shot() {
        let shot = [1920, 1080];
        assert_eq!(fitted(shot, [1280, 720]), [1280, 720]);
        assert_eq!(fitted(shot, [2560, 1080]), shot);
        assert_eq!(fitted(shot, [1080, 1920]), [1080, 608]);
        assert_eq!(fitted(shot, [1, 200]), [1, 1]);
    }

    #[test]
    fn a_window_gets_a_format_that_a_finished_picture_can_go_into() {
        let all = [vk::Format::R16G16B16A16_SFLOAT, vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
            .map(|format| vk::SurfaceFormatKHR { format, ..Default::default() });
        let chosen = |takes: &dyn Fn(vk::Format) -> bool| choose(&all, takes).map(|it| it.format);
        assert_eq!(chosen(&|_| true), Some(vk::Format::B8G8R8A8_UNORM));
        assert_eq!(chosen(&|it| it != vk::Format::B8G8R8A8_UNORM), Some(vk::Format::R8G8B8A8_UNORM));
        assert_eq!(chosen(&|it| it == vk::Format::R16G16B16A16_SFLOAT), Some(vk::Format::R16G16B16A16_SFLOAT));
        assert_eq!(chosen(&|_| false), None);
    }
}
