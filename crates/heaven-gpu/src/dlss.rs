//! DLSS Ray Reconstruction: one network that takes the noise out, smooths edges and makes the picture larger.
//! It needs an RTX card. [`Dlss::new`] says no everywhere else, and the renderer then uses its own way.

use std::ffi::{CStr, CString, c_char, c_void};

use anyhow::{Result, bail};
use ash::vk::{self, Handle};

use heaven_asset::{packed, sdk};

use crate::{Cmd, Gpu, Image, device::kept};

/// A letter of the wide text that NGX reads: 32 bits on Linux and 16 on Windows.
#[cfg(not(windows))]
type Letter = i32;
#[cfg(windows)]
type Letter = u16;

pub(crate) const DEVICE_EXTENSIONS: &[&CStr] = &[c"VK_NVX_binary_import", c"VK_NVX_image_view_handle", c"VK_KHR_push_descriptor"];

pub(crate) fn instance_extensions() -> Vec<*const c_char> {
    Vec::new()
}

/// How much smaller the picture is before it goes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// The same size.
    Whole,
    /// Two thirds of the width.
    Quality,
    /// 58 percent of the width.
    Balanced,
    /// Half of the width.
    Performance,
}

impl Quality {
    pub fn share(self) -> f32 {
        match self {
            Self::Whole => 1.0,
            Self::Quality => 2.0 / 3.0,
            Self::Balanced => 0.58,
            Self::Performance => 0.5,
        }
    }

    fn code(self) -> i32 {
        match self {
            Self::Performance => 0,
            Self::Balanced => 1,
            Self::Quality => 2,
            Self::Whole => 5,
        }
    }
}

/// What the network looks at. Everything has the small size except `output`.
pub struct Inputs<'a> {
    /// Light with its noise, before the finish.
    pub color: &'a Image,
    pub output: &'a Image,
    /// Metres along the view.
    pub depth: &'a Image,
    /// Pixels from here to where this point was in the last picture.
    pub motion: &'a Image,
    pub diffuse: &'a Image,
    pub specular: &'a Image,
    /// World normal, with the roughness in the fourth channel.
    pub normal: &'a Image,
    /// Metres to what is seen in a reflection.
    pub distance: &'a Image,
    /// How much the scattering under skin changed each pixel.
    pub scatter: Option<&'a Image>,
    pub jitter: [f32; 2],
    /// Row major, for a row vector on the left.
    pub world_to_view: [f32; 16],
    pub view_to_clip: [f32; 16],
    pub milliseconds: f32,
    /// Forget the earlier pictures, for a cut.
    pub reset: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Picture {
    view: u64,
    image: u64,
    format: u32,
    width: u32,
    height: u32,
    written: u32,
}

#[repr(C)]
struct Eval {
    pictures: [Picture; 9],
    jitter: [f32; 2],
    world_to_view: [f32; 16],
    view_to_clip: [f32; 16],
    milliseconds: f32,
    reset: u32,
}

#[cfg(dlss)]
unsafe extern "C" {
    fn heaven_dlss_open(
        instance: u64,
        physical: u64,
        device: u64,
        gipa: *const c_void,
        gdpa: *const c_void,
        project_id: *const c_char,
        data: *const Letter,
        library: *const Letter,
        error: *mut u32,
    ) -> *mut c_void;
    fn heaven_dlss_size(it: *mut c_void, which: u32, commands: u64, width: u32, height: u32, out_width: u32, out_height: u32, quality: i32, preset: u32)
    -> u32;
    fn heaven_dlss_run(it: *mut c_void, which: u32, commands: u64, eval: *const Eval) -> u32;
    fn heaven_dlss_drop(it: *mut c_void, which: u32);
    fn heaven_dlss_close(it: *mut c_void);
}

#[cfg(not(dlss))]
mod absent {
    use super::*;
    pub unsafe fn heaven_dlss_open(
        _: u64,
        _: u64,
        _: u64,
        _: *const c_void,
        _: *const c_void,
        _: *const c_char,
        _: *const Letter,
        _: *const Letter,
        _: *mut u32,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn heaven_dlss_size(_: *mut c_void, _: u32, _: u64, _: u32, _: u32, _: u32, _: u32, _: i32, _: u32) -> u32 {
        0
    }
    pub unsafe fn heaven_dlss_run(_: *mut c_void, _: u32, _: u64, _: *const Eval) -> u32 {
        0
    }
    pub unsafe fn heaven_dlss_drop(_: *mut c_void, _: u32) {}
    pub unsafe fn heaven_dlss_close(_: *mut c_void) {}
}
#[cfg(not(dlss))]
use absent::*;

/// What the network remembers of one camera.
#[derive(Clone, Copy, Default)]
struct Past {
    made: Option<([u32; 4], Quality)>,
    bytes: u64,
}

pub struct Dlss {
    raw: *mut c_void,
    pasts: [Past; 2],
    /// Which of the two [`Dlss::run`] goes on with.
    front: usize,
    /// The network to use, for both cameras: 0 for its own choice, 4 to 6 for D, E and F.
    pub preset: u32,
    init_bytes: u64,
}

// SAFETY: the library asks that one thread at a time calls it, not which one, and every call goes through whoever owns this.
unsafe impl Send for Dlss {}

#[cfg(not(windows))]
fn wide(path: &std::path::Path) -> Vec<Letter> {
    path.to_string_lossy().chars().map(|letter| letter as Letter).chain([0]).collect()
}

#[cfg(windows)]
fn wide(path: &std::path::Path) -> Vec<Letter> {
    std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain([0]).collect()
}

fn check(code: u32) -> Result<()> {
    if code != 0 && code != 1 {
        bail!("DLSS says {code:#x}");
    }
    Ok(())
}

impl Dlss {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        if !cfg!(dlss) {
            bail!("this build has no DLSS. Run tools/setup.py --dlss and rebuild");
        }
        if !gpu.network {
            bail!("{} with {} does not offer what DLSS builds on", gpu.name, gpu.driver);
        }
        let data = kept().join("dlss");
        std::fs::create_dir_all(&data)?;
        let project_id = CString::new(gpu.dlss_project_id())?;
        let before = gpu.memory();
        let mut error = 0;
        // SAFETY: all handles belong to a live device, and the texts outlive the call.
        let raw = unsafe {
            heaven_dlss_open(
                gpu.instance().handle().as_raw(),
                gpu.physical.as_raw(),
                gpu.core.raw.handle().as_raw(),
                gpu.core.entry().static_fn().get_instance_proc_addr as *const c_void,
                gpu.instance().fp_v1_0().get_device_proc_addr as *const c_void,
                project_id.as_ptr(),
                wide(&data).as_ptr(),
                wide(&packed().map_or_else(|| sdk().join("dlss/lib"), |it| it.join("dlss"))).as_ptr(),
                &mut error,
            )
        };
        if raw.is_null() {
            bail!("this card or driver has no DLSS Ray Reconstruction ({error:#x})");
        }
        let init_bytes = gpu.memory().saturating_sub(before);
        Ok(Self { raw, pasts: Default::default(), front: 0, preset: 0, init_bytes })
    }

    /// Bytes DLSS holds on the card, measured across init and feature creation (`init + features`).
    pub fn memory(&self) -> u64 {
        self.init_bytes + self.pasts.iter().map(|it| it.bytes).sum::<u64>()
    }

    pub fn run(&mut self, cmd: &Cmd, inputs: &Inputs, quality: Quality) -> Result<()> {
        self.run_on(self.front, cmd, inputs, quality)
    }

    /// The same for a second camera, which has a history of its own. That one is made on its first picture.
    pub fn run_aside(&mut self, cmd: &Cmd, inputs: &Inputs, quality: Quality) -> Result<()> {
        self.run_on(1 - self.front, cmd, inputs, quality)
    }

    /// The two cameras trade histories.
    pub fn swap(&mut self) {
        self.front = 1 - self.front;
    }

    /// Give back the memory of the second camera. Waits for the card.
    pub fn drop_aside(&mut self, gpu: &Gpu) {
        let which = 1 - self.front;
        if self.pasts[which].made.take().is_some() {
            gpu.idle();
            self.pasts[which].bytes = 0;
            // SAFETY: nothing uses it, because the card is idle.
            unsafe { heaven_dlss_drop(self.raw, which as u32) };
        }
    }

    /// Drop both camera feature histories while keeping the initialized NGX handle warm.
    pub fn reset(&mut self, gpu: &Gpu) {
        if self.pasts.iter().any(|it| it.made.is_some()) {
            gpu.idle();
            for (which, past) in self.pasts.iter_mut().enumerate() {
                if past.made.take().is_some() {
                    past.bytes = 0;
                    // SAFETY: nothing uses it, because the card is idle.
                    unsafe { heaven_dlss_drop(self.raw, which as u32) };
                }
            }
        }
        self.front = 0;
    }

    fn run_on(&mut self, which: usize, cmd: &Cmd, inputs: &Inputs, quality: Quality) -> Result<()> {
        let size = [inputs.color.width(), inputs.color.height(), inputs.output.width(), inputs.output.height()];
        let past = &mut self.pasts[which];
        if past.made != Some((size, quality)) {
            if past.made.is_some() {
                cmd.gpu.core.raw_idle();
            }
            let base = cmd.gpu.memory().saturating_sub(past.bytes);
            // The old one goes first, so when the new one is refused there is none.
            *past = Past::default();
            // SAFETY: the old network is not in use, because the card is idle.
            check(unsafe { heaven_dlss_size(self.raw, which as u32, cmd.raw.as_raw(), size[0], size[1], size[2], size[3], quality.code(), self.preset) })?;
            *past = Past { made: Some((size, quality)), bytes: cmd.gpu.memory().saturating_sub(base) };
        }
        let see = |image: &Image, written: bool| Picture {
            view: image.view.as_raw(),
            image: image.raw.as_raw(),
            format: image.kind.format.as_raw() as u32,
            width: image.width(),
            height: image.height(),
            written: written.into(),
        };
        let none = Picture { view: 0, image: 0, format: 0, width: 0, height: 0, written: 0 };
        let mut read = vec![inputs.color, inputs.depth, inputs.motion, inputs.diffuse, inputs.specular, inputs.normal, inputs.distance];
        read.extend(inputs.scatter);
        let eval = Eval {
            pictures: [
                see(inputs.color, false),
                see(inputs.output, true),
                see(inputs.depth, false),
                see(inputs.motion, false),
                see(inputs.diffuse, false),
                see(inputs.specular, false),
                see(inputs.normal, false),
                see(inputs.distance, false),
                inputs.scatter.map_or(none, |it| see(it, false)),
            ],
            jitter: inputs.jitter,
            world_to_view: inputs.world_to_view,
            view_to_clip: inputs.view_to_clip,
            milliseconds: inputs.milliseconds,
            reset: inputs.reset.into(),
        };
        let (general, reading) = (vk::ImageLayout::GENERAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        cmd.layout(&read, general, reading);
        // SAFETY: the pictures live until this one is finished.
        let code = unsafe { heaven_dlss_run(self.raw, which as u32, cmd.raw.as_raw(), &eval) };
        cmd.layout(&read, reading, general);
        // NGX binds sets of its own.
        cmd.bind();
        check(code)
    }

    /// Before the card closes.
    pub fn close(self, gpu: &Gpu) {
        gpu.idle();
        // SAFETY: the card is idle and nothing uses it after this.
        unsafe { heaven_dlss_close(self.raw) };
    }
}
