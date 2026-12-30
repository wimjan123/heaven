use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
};

use anyhow::{Context, Result, bail};
use ash::{
    khr,
    vk::{self, Handle},
};
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};

use crate::{
    dlss,
    memory::{AllocationEntry, AllocationKind, BlockSummary, Buffer, Image, ImageKind, Memory, MemoryReport, Reach, Retired, Table},
};

/// How many pictures the processor may be ahead of the card.
pub(crate) const AHEAD: usize = 2;

/// What a driver wants to find back the next time.
pub(crate) fn kept() -> PathBuf {
    let folder = if heaven_asset::packed().is_some() { heaven_asset::cache().join("played") } else { heaven_asset::home() };
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Bytes of a block in the memory of the computer, where things lie that travel to the card.
const TRAVELS: u64 = 64 << 20;

/// What the thread that gives memory back is sent.
enum Back {
    Memory(vk::DeviceMemory),
    /// Say when everything before this is with the driver again.
    Tell(Sender<()>),
}

struct Returns {
    to: Sender<Back>,
    /// Includes the driver's current free until it has actually finished.
    pending: Arc<AtomicU32>,
}

impl Returns {
    fn send(&self, memory: vk::DeviceMemory) -> bool {
        self.pending.fetch_add(1, Ordering::Relaxed);
        if self.to.send(Back::Memory(memory)).is_err() {
            self.pending.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        true
    }

    fn fence(&self) -> Option<Receiver<()>> {
        if self.pending.load(Ordering::Acquire) == 0 {
            return None;
        }
        let (tell, told) = channel();
        self.to.send(Back::Tell(tell)).ok()?;
        Some(told)
    }
}

/// The part that buffers and pictures keep alive, so they can give their memory back whenever they are dropped.
pub struct Core {
    pub(crate) allocator: Mutex<Option<Allocator>>,
    /// Separate pool for short-lived buffers (uncompacted BLASes and build scratch) so their 3-frame lifetime never fragments persistent blocks.
    pub(crate) ephemeral: Mutex<Option<Allocator>>,
    pub(crate) ledger: Mutex<HashMap<(u64, u64), AllocationEntry>>,
    /// Takes memory back to the driver. That takes many milliseconds now and then, and a picture would wait for it.
    returns: Mutex<Option<(Returns, JoinHandle<()>)>>,
    /// The kinds of memory of this card.
    pub(crate) kinds: vk::PhysicalDeviceMemoryProperties,
    /// How many things have memory of their own. Down again once the driver has it back.
    pub(crate) alone: Arc<AtomicU32>,
    /// Buffers and pictures that the driver keeps for us.
    pub(crate) handles: AtomicU32,
    /// Bytes of the card that are in use, and how many there may be: see [`Gpu::limit`].
    pub(crate) taken: AtomicU64,
    pub(crate) limit: AtomicU64,
    /// How often there was no room.
    pub(crate) refused: AtomicU32,
    /// Whether the card says how much of it is in use.
    budget: bool,
    pub(crate) retired: Mutex<Vec<(u64, Retired)>>,
    pub(crate) table: Mutex<Table>,
    pub(crate) set: vk::DescriptorSet,
    pub(crate) time: Mutex<u64>,
    /// Only one thread at a time may hand the card something or wait until it has nothing left to do.
    pub(crate) turn: Mutex<()>,
    /// The [`Gpu`] is gone, so nothing is drawn any more.
    closed: AtomicBool,
    pub raw: ash::Device,
    pub accel: khr::acceleration_structure::Device,
    pub(crate) meshes: ash::ext::mesh_shader::Device,
    pool: vk::DescriptorPool,
    pub(crate) set_layout: vk::DescriptorSetLayout,
    samplers: Vec<vk::Sampler>,
    pub(crate) instance: ash::Instance,
    messenger: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    entry: ash::Entry,
}

impl Core {
    pub(crate) fn entry(&self) -> &ash::Entry {
        &self.entry
    }

    pub(crate) fn record(&self, memory: &Memory, name: &str, kind: AllocationKind) {
        let (raw, at) = memory.at();
        let entry = AllocationEntry { name: name.into(), kind, size: memory.size(), device_local: memory.is_on_card(), dedicated: memory.is_alone() };
        self.taken.fetch_add(if entry.device_local { entry.size } else { 0 }, Ordering::Relaxed);
        self.ledger.lock().unwrap().insert((raw.as_raw(), at), entry);
    }

    pub(crate) fn unrecord(&self, memory: &Memory) {
        let (raw, at) = memory.at();
        self.taken.fetch_sub(if memory.is_on_card() { memory.size() } else { 0 }, Ordering::Relaxed);
        self.ledger.lock().unwrap().remove(&(raw.as_raw(), at));
    }

    /// Whatever lay in it is gone already.
    pub(crate) fn give_back(&self, memory: vk::DeviceMemory) {
        let sent = self.returns.lock().unwrap().as_ref().is_some_and(|(queue, _)| queue.send(memory));
        if !sent {
            // SAFETY: nothing is bound to it any more, and the card is done with it.
            unsafe { self.raw.free_memory(memory, None) };
            self.alone.fetch_sub(1, Ordering::Release);
        }
    }

    /// Wait until the driver has everything back that was let go of so far.
    pub(crate) fn settle(&self) {
        let fence = self.returns.lock().unwrap().as_ref().and_then(|(queue, _)| queue.fence());
        if let Some(told) = fence {
            let _ = told.recv();
        }
    }

    pub(crate) fn raw_idle(&self) {
        let _ = self.rests();
    }

    /// Waits until the card has nothing left to do, while nobody gives it anything new.
    pub(crate) fn rests(&self) -> std::result::Result<(), vk::Result> {
        let _turn = self.turn.lock().unwrap();
        // SAFETY: the device is alive as long as `self`, and no other thread uses its queue now.
        unsafe { self.raw.device_wait_idle() }
    }

    /// Keep it until the card is done with it. That can be the picture that is being written down now and gets the next number,
    /// because somebody may drop a buffer right after using it.
    pub(crate) fn retire(&self, what: Retired) {
        // Something that waits can hold on to the card, and nobody comes to let go of it any more.
        if self.closed.load(Ordering::Acquire) {
            return what.free(self);
        }
        let next = *self.time.lock().unwrap() + 1;
        self.retired.lock().unwrap().push((next, what));
    }

    pub(crate) fn free(&self, until: u64) {
        let mut waiting = self.retired.lock().unwrap();
        let mut index = 0;
        while index < waiting.len() {
            if waiting[index].0 <= until {
                let (_, what) = waiting.swap_remove(index);
                what.free(self);
            } else {
                index += 1;
            }
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: nothing else holds the device any more, and it is idle.
        unsafe {
            let _ = self.raw.device_wait_idle();
            self.free(u64::MAX);
            // The thread goes when nobody can send any more, and has everything back by then.
            if let Some((to, thread)) = self.returns.lock().unwrap().take() {
                drop(to);
                let _ = thread.join();
            }
            for sampler in &self.samplers {
                self.raw.destroy_sampler(*sampler, None);
            }
            self.raw.destroy_descriptor_pool(self.pool, None);
            self.raw.destroy_descriptor_set_layout(self.set_layout, None);
            drop(self.ephemeral.lock().unwrap().take());
            drop(self.allocator.lock().unwrap().take());
            self.raw.destroy_device(None);
            if let Some((debug, messenger)) = &self.messenger {
                debug.destroy_debug_utils_messenger(*messenger, None);
            }
            // The instance stays until the program ends. Without it the driver is taken out of memory, and threads of its own that
            // still improve shaders fall through the floor. All memory of the card went with the device.
            std::mem::forget(self.entry.clone());
        }
    }
}

pub(crate) struct Slot {
    pub pool: vk::CommandPool,
    pub commands: vk::CommandBuffer,
    pub queries: vk::QueryPool,
    pub names: Vec<&'static str>,
    pub done: u64,
    /// Memory for what changes every picture. It starts over when the card is done with it.
    pub scratch: Vec<Buffer>,
    pub used: usize,
    /// In how many pictures after each other half of it was enough.
    pub idle: u32,
}

pub struct Gpu {
    pub(crate) slots: Vec<Slot>,
    pub(crate) slot: usize,
    pub core: Arc<Core>,
    pub physical: vk::PhysicalDevice,
    pub queue: vk::Queue,
    pub family: u32,
    pub(crate) timeline: vk::Semaphore,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) pipelines: vk::PipelineCache,
    pub(crate) push: khr::swapchain::Device,
    pub surface: khr::surface::Instance,
    pub name: String,
    /// The driver, as it calls itself.
    pub driver: String,
    /// Whether the driver has what DLSS builds on.
    pub(crate) network: bool,
    dlss_project_id: String,
    /// Nanoseconds in one tick of the clock of the card, or 0 when it has none.
    pub(crate) tick: f32,
    pub(crate) scratch_align: u64,
    /// A shader that did not compile when a picture wanted to draw with it.
    pub(crate) wrong: Mutex<Option<String>>,
    /// Device-local memory reported by Vulkan right after opening the device.
    pub(crate) baseline_device: u64,
    /// See [`Gpu::make_ready`].
    ready: Vec<Buffer>,
    pub(crate) kept: crate::keep::Kept,
}

/// A shader does not compile. Whoever plays can go on with the picture before.
#[derive(Debug)]
pub struct Mistake(String);

impl std::fmt::Display for Mistake {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl std::error::Error for Mistake {}

pub(crate) const SAMPLED: u32 = 8192;
pub(crate) const STORAGE: u32 = 1024;
pub(crate) const TOPS: u32 = 4;
/// The most that every card has to take.
pub(crate) const PUSH: u32 = 128;
pub(crate) const MARKS: u32 = 128;

unsafe extern "system" fn told(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _: *mut c_void,
) -> vk::Bool32 {
    // SAFETY: the layer hands over a valid message for the length of this call.
    let text = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    // DLSS names its own pictures and commands. Its mistakes are not ours to repair.
    if text.contains("nv.ngx") {
        return vk::FALSE;
    }
    eprintln!("vulkan {severity:?}: {text}");
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) && std::env::var_os("HEAVEN_STRICT").is_some() {
        std::process::abort();
    }
    vk::FALSE
}

/// The checks were unpacked without installing them. Their file names a library that the system would have to know, so the loader
/// gets a copy with the whole path in it.
fn find_layer() -> Result<()> {
    let base = heaven_asset::sdk().join("validation/usr");
    let Ok(text) = std::fs::read_to_string(base.join("share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json")) else { return Ok(()) };
    let library = "libVkLayer_khronos_validation.so";
    let folder = heaven_asset::sdk().join("validation/layers");
    std::fs::create_dir_all(&folder)?;
    let whole = base.join("lib").join(library);
    let start = text.find(library).and_then(|at| text[..at].rfind('"')).context("a layer file without its library")? + 1;
    let end = start + text[start..].find('"').context("a layer file that is cut off")?;
    let beside = folder.join(format!(".{}", std::process::id()));
    std::fs::write(&beside, format!("{}{}{}", &text[..start], whole.display(), &text[end..]))?;
    std::fs::rename(beside, folder.join("validation.json"))?;
    // SAFETY: nothing else in the engine reads or writes the environment while it starts.
    unsafe { std::env::set_var("VK_ADD_LAYER_PATH", folder) };
    Ok(())
}

const NVIDIA: u32 = 0x10de;

/// The first words of the error when no card will do. The game shows them in a window.
pub const NO_CARD: &str = "No graphics card in this computer can draw the game. It needs one that traces rays: an NVIDIA RTX, an AMD Radeon RX 6000 or an Intel Arc, or a newer one, with a recent driver.";

/// What every card has to bring, and how to say it when it does not.
const NEEDED: [(&CStr, &str); 4] = [
    (khr::ray_query::NAME, "ray tracing"),
    (khr::acceleration_structure::NAME, "structures for rays"),
    (khr::deferred_host_operations::NAME, "deferred host operations"),
    (ash::ext::mesh_shader::NAME, "mesh shaders"),
];

/// Every kind of picture that a shader writes to. Vulkan promises only some of them.
pub(crate) const WRITTEN: [vk::Format; 9] = [
    vk::Format::R8_UNORM,
    vk::Format::R8G8B8A8_UNORM,
    vk::Format::R16_SFLOAT,
    vk::Format::R16G16_SFLOAT,
    vk::Format::R16G16B16A16_SFLOAT,
    vk::Format::R32G32_SFLOAT,
    vk::Format::R32G32B32A32_SFLOAT,
    vk::Format::R32G32_UINT,
    vk::Format::R32G32B32A32_UINT,
];

/// `HEAVEN_WITHOUT=VK_NV,VK_KHR_ray_query` hides everything of a card that begins like that, to see what the game does on one that
/// has less: extensions, and the features and formats of the lists here.
fn hidden(name: &str) -> bool {
    std::env::var("HEAVEN_WITHOUT").unwrap_or_default().split(',').any(|start| !start.is_empty() && name.starts_with(start))
}

/// The extensions of a card.
fn extensions_of(instance: &ash::Instance, card: vk::PhysicalDevice) -> Result<Vec<CString>> {
    // SAFETY: the card belongs to this instance.
    let all = unsafe { instance.enumerate_device_extension_properties(card)? };
    let names = all.iter().map(|it| it.extension_name_as_c_str().unwrap_or_default().to_owned());
    Ok(names.filter(|name| !hidden(&name.to_string_lossy())).collect())
}

/// Everything the shaders and the engine use of a card, and nothing more, because every line shuts out the cards that lack it. One
/// list, for asking what is there and for turning it on. `geometry_shader` is what lets a fragment know its triangle.
#[derive(Default)]
struct Features {
    basic: vk::PhysicalDeviceFeatures,
    one: vk::PhysicalDeviceVulkan11Features<'static>,
    two: vk::PhysicalDeviceVulkan12Features<'static>,
    three: vk::PhysicalDeviceVulkan13Features<'static>,
    structures: vk::PhysicalDeviceAccelerationStructureFeaturesKHR<'static>,
    query: vk::PhysicalDeviceRayQueryFeaturesKHR<'static>,
    meshes: vk::PhysicalDeviceMeshShaderFeaturesEXT<'static>,
}

impl Features {
    fn each(&mut self, mut say: impl FnMut(&'static str, &mut vk::Bool32)) {
        macro_rules! list {
            ($($from:ident: $($name:ident)*;)*) => { $($(say(stringify!($name), &mut self.$from.$name);)*)* };
        }
        list! {
            basic: shader_int64 shader_int16 sampler_anisotropy fragment_stores_and_atomics dual_src_blend geometry_shader texture_compression_bc shader_storage_image_read_without_format shader_storage_image_write_without_format shader_sampled_image_array_dynamic_indexing shader_storage_image_array_dynamic_indexing;
            one: storage_buffer16_bit_access shader_draw_parameters;
            two: buffer_device_address descriptor_indexing runtime_descriptor_array descriptor_binding_partially_bound descriptor_binding_sampled_image_update_after_bind descriptor_binding_storage_image_update_after_bind descriptor_binding_update_unused_while_pending shader_sampled_image_array_non_uniform_indexing shader_storage_image_array_non_uniform_indexing timeline_semaphore scalar_block_layout shader_int8 storage_buffer8_bit_access shader_buffer_int64_atomics host_query_reset;
            three: dynamic_rendering synchronization2 maintenance4 shader_demote_to_helper_invocation;
            structures: acceleration_structure descriptor_binding_acceleration_structure_update_after_bind;
            query: ray_query;
            meshes: mesh_shader;
        }
    }

    /// What this card cannot do, in words for a player where there are any.
    fn missing(instance: &ash::Instance, card: vk::PhysicalDevice, about: &vk::PhysicalDeviceProperties, has: &[CString], window: bool) -> Vec<String> {
        let mut out = Vec::new();
        if about.api_version < vk::API_VERSION_1_3 {
            out.push("Vulkan 1.3 (a newer driver may bring it)".into());
        }
        let window = window.then_some((khr::swapchain::NAME, "pictures for a window"));
        out.extend(
            NEEDED
                .into_iter()
                .chain(window)
                .filter(|(name, _)| !has.iter().any(|it| it.as_c_str() == *name))
                .map(|(name, what)| format!("{what} ({})", name.to_string_lossy())),
        );
        if about.limits.max_push_constants_size < PUSH {
            out.push(format!("room for {PUSH} bytes of push constants"));
        }
        // Without those the driver does not know the questions below.
        if out.is_empty() {
            let mut found = Self::default();
            let Self { basic, one, two, three, structures, query, meshes } = &mut found;
            let mut ask =
                vk::PhysicalDeviceFeatures2::default().push_next(one).push_next(two).push_next(three).push_next(structures).push_next(query).push_next(meshes);
            // SAFETY: the card is of Vulkan 1.3 and has the extensions these structs belong to.
            unsafe { instance.get_physical_device_features2(card, &mut ask) };
            *basic = ask.features;
            found.each(|name, on| {
                if *on == vk::FALSE || hidden(name) {
                    out.push(name.replace('_', " "));
                }
            });
            for format in WRITTEN {
                // SAFETY: as above.
                let about = unsafe { instance.get_physical_device_format_properties(card, format) };
                if !about.optimal_tiling_features.contains(vk::FormatFeatureFlags::STORAGE_IMAGE) || hidden(&format!("{format:?}")) {
                    out.push(format!("pictures of {format:?} to write"));
                }
            }
            let (mut room, mut rays) = (vk::PhysicalDeviceVulkan12Properties::default(), vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default());
            // SAFETY: as above.
            unsafe { instance.get_physical_device_properties2(card, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut room).push_next(&mut rays)) };
            // The one table that everything is in, and all of it can be seen by one shader.
            let most = room.max_per_stage_update_after_bind_resources;
            for (what, wanted, there) in [
                (
                    "textures",
                    SAMPLED,
                    room.max_descriptor_set_update_after_bind_sampled_images.min(room.max_per_stage_descriptor_update_after_bind_sampled_images),
                ),
                (
                    "pictures to write",
                    STORAGE,
                    room.max_descriptor_set_update_after_bind_storage_images.min(room.max_per_stage_descriptor_update_after_bind_storage_images),
                ),
                (
                    "scenes for rays",
                    TOPS,
                    rays.max_descriptor_set_update_after_bind_acceleration_structures
                        .min(rays.max_per_stage_descriptor_update_after_bind_acceleration_structures),
                ),
                ("things in one shader", SAMPLED + STORAGE + TOPS, most),
            ] {
                if there < wanted {
                    out.push(format!("room for {wanted} {what} (only {there})"));
                }
            }
        }
        out
    }
}

impl Gpu {
    /// `window` asks for what a swapchain needs. `HEAVEN_CHECK=1` turns Vulkan's own checks on, and 2 the ones that watch every address.
    pub fn new(window: Option<raw_window_handle::RawDisplayHandle>) -> Result<Self> {
        Self::with_app(window, heaven_asset::app())
    }

    /// Open Vulkan using an explicit [`heaven_asset::App`] identity (Vulkan application name and DLSS project UUID).
    /// Cache and SDK paths still come from `heaven_asset::configure` and `heaven_asset::sdk`.
    pub fn with_app(window: Option<raw_window_handle::RawDisplayHandle>, app_info: &heaven_asset::App) -> Result<Self> {
        let checked = std::env::var_os("HEAVEN_CHECK").is_some();
        if checked {
            find_layer()?;
        }
        let app_name = CString::new(app_info.name.as_str()).context("application name contains a NUL byte")?;
        // SAFETY: plain Vulkan start-up. Every handle made here is destroyed once, by `Core` or by `Gpu`.
        unsafe {
            let entry = ash::Entry::load().context("no Vulkan driver")?;
            let app = vk::ApplicationInfo::default().application_name(&app_name).engine_name(c"Heaven").api_version(vk::API_VERSION_1_3);
            let mut wanted: Vec<*const c_char> = dlss::instance_extensions();
            if let Some(display) = window {
                wanted.extend(ash_window::enumerate_required_extensions(display)?);
            }
            if checked {
                wanted.push(ash::ext::debug_utils::NAME.as_ptr());
            }
            let names = [c"VK_LAYER_KHRONOS_validation".as_ptr()];
            // Watching every address a shader touches is slow, and does not go together with watching the order of things.
            let deep = std::env::var("HEAVEN_CHECK").is_ok_and(|it| it == "2");
            let enabled = if deep {
                vec![vk::ValidationFeatureEnableEXT::GPU_ASSISTED, vk::ValidationFeatureEnableEXT::GPU_ASSISTED_RESERVE_BINDING_SLOT]
            } else {
                vec![vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION]
            };
            let mut features = vk::ValidationFeaturesEXT::default().enabled_validation_features(&enabled);
            let mut info = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&wanted);
            if checked {
                info = info.enabled_layer_names(&names).push_next(&mut features);
            }
            let _span_instance = heaven_asset::trace::span("gpu", "gpu.create_instance");
            let instance = entry.create_instance(&info, None).context("starting Vulkan")?;
            drop(_span_instance);
            let messenger = checked.then(|| {
                let debug = ash::ext::debug_utils::Instance::new(&entry, &instance);
                let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
                    .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING)
                    .message_type(vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION)
                    .pfn_user_callback(Some(told));
                let messenger = debug.create_debug_utils_messenger(&info, None).expect("a messenger");
                (debug, messenger)
            });

            // The strongest card that can do everything.
            let mut best: Option<(u32, vk::PhysicalDevice, vk::PhysicalDeviceProperties, Vec<CString>)> = None;
            let mut short = Vec::new();
            for card in instance.enumerate_physical_devices().unwrap_or_default() {
                let about = instance.get_physical_device_properties(card);
                let has = extensions_of(&instance, card)?;
                let missing = Features::missing(&instance, card, &about, &has, window.is_some());
                if !missing.is_empty() {
                    short.push(format!("{} has no {}", about.device_name_as_c_str().unwrap_or_default().to_string_lossy(), missing.join(", ")));
                    continue;
                }
                let score = match about.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                    _ => 1,
                };
                if best.as_ref().is_none_or(|(old, ..)| score > *old) {
                    best = Some((score, card, about, has));
                }
            }
            let Some((_, physical, about, has)) = best else {
                if let Some((debug, messenger)) = messenger {
                    debug.destroy_debug_utils_messenger(messenger, None);
                }
                instance.destroy_instance(None);
                bail!(
                    "{NO_CARD}\n{}",
                    if short.is_empty() { "This computer shows no graphics card to Vulkan at all. A newer driver may help.".into() } else { short.join("\n") }
                );
            };
            let families = instance.get_physical_device_queue_family_properties(physical);
            let family =
                families.iter().position(|it| it.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)).context("no queue for graphics")?;
            let (clock, family) = (families[family].timestamp_valid_bits > 0, family as u32);

            let mut extensions = NEEDED.map(|(name, _)| name).to_vec();
            if window.is_some() {
                extensions.push(khr::swapchain::NAME);
            }
            let budget = has.iter().any(|it| it.as_c_str() == ash::ext::memory_budget::NAME);
            if budget {
                extensions.push(ash::ext::memory_budget::NAME);
            }
            // DLSS brings some of its own. Nothing else needs them, so a card without them does the rest itself.
            let network = about.vendor_id == NVIDIA && dlss::DEVICE_EXTENSIONS.iter().all(|name| has.iter().any(|it| it.as_c_str() == *name));
            if network {
                extensions.extend(dlss::DEVICE_EXTENSIONS);
            }
            let extensions: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
            let mut wanted = Features::default();
            wanted.each(|_, on| *on = vk::TRUE);
            let Features { basic, one, two, three, structures, query, meshes } = &mut wanted;
            let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&[1.0])];
            let info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&extensions)
                .enabled_features(basic)
                .push_next(one)
                .push_next(two)
                .push_next(three)
                .push_next(structures)
                .push_next(query)
                .push_next(meshes);
            let _span_dev = heaven_asset::trace::span("gpu", "gpu.create_device");
            let raw = instance.create_device(physical, &info, None).context("opening the graphics card")?;
            drop(_span_dev);
            let queue = raw.get_device_queue(family, 0);
            // Small blocks on the card (4 MB is gpu-allocator's minimum), because what comes and goes leaves holes in them.
            // Uncompacted BLASes and build scratch live in a separate ephemeral allocator so their 3-frame lifetime never fragments persistent blocks.
            let sizes = gpu_allocator::AllocationSizes::new(4 << 20, TRAVELS);
            let allocator = Allocator::new(&AllocatorCreateDesc {
                instance: instance.clone(),
                device: raw.clone(),
                physical_device: physical,
                debug_settings: Default::default(),
                buffer_device_address: true,
                allocation_sizes: sizes,
            })?;
            let ephemeral = Allocator::new(&AllocatorCreateDesc {
                instance: instance.clone(),
                device: raw.clone(),
                physical_device: physical,
                debug_settings: Default::default(),
                buffer_device_address: true,
                allocation_sizes: gpu_allocator::AllocationSizes::new(4 << 20, 4 << 20),
            })?;

            let every = vk::ShaderStageFlags::ALL;
            let bindings = [
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(SAMPLED)
                    .stage_flags(every),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .descriptor_count(STORAGE)
                    .stage_flags(every),
                vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(5).stage_flags(every),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(3)
                    .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
                    .descriptor_count(TOPS)
                    .stage_flags(every),
            ];
            let loose = vk::DescriptorBindingFlags::PARTIALLY_BOUND
                | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND
                | vk::DescriptorBindingFlags::UPDATE_UNUSED_WHILE_PENDING;
            let flags = [loose, loose, vk::DescriptorBindingFlags::empty(), loose];
            let mut flags = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
            let set_layout = raw.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default()
                    .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
                    .bindings(&bindings)
                    .push_next(&mut flags),
                None,
            )?;
            let sizes = bindings.map(|it| vk::DescriptorPoolSize { ty: it.descriptor_type, descriptor_count: it.descriptor_count });
            let pool = raw.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default().flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND).max_sets(1).pool_sizes(&sizes),
                None,
            )?;
            let set = raw.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[set_layout]))?[0];

            // In the order of `Sampler` in shaders/table.slang.
            let (repeat, clamp) = (vk::SamplerAddressMode::REPEAT, vk::SamplerAddressMode::CLAMP_TO_EDGE);
            let (linear, nearest) = (vk::Filter::LINEAR, vk::Filter::NEAREST);
            let kinds = [(repeat, linear, 8.0), (clamp, linear, 0.0), (clamp, nearest, 0.0), (repeat, nearest, 0.0), (clamp, linear, 8.0)];
            let mut samplers = Vec::new();
            for (index, (wrap, filter, sharp)) in kinds.into_iter().enumerate() {
                let mode = if filter == linear { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST };
                let info = vk::SamplerCreateInfo::default()
                    .mag_filter(filter)
                    .min_filter(filter)
                    .mipmap_mode(mode)
                    .address_mode_u(wrap)
                    .address_mode_v(wrap)
                    .address_mode_w(wrap)
                    .anisotropy_enable(sharp > 0.0)
                    .max_anisotropy(f32::max(sharp, 1.0).min(about.limits.max_sampler_anisotropy.max(1.0)))
                    .max_lod(vk::LOD_CLAMP_NONE);
                let sampler = raw.create_sampler(&info, None)?;
                let image = [vk::DescriptorImageInfo::default().sampler(sampler)];
                raw.update_descriptor_sets(
                    &[vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(2)
                        .dst_array_element(index as u32)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(&image)],
                    &[],
                );
                samplers.push(sampler);
            }

            let push = [vk::PushConstantRange { stage_flags: every, offset: 0, size: PUSH }];
            let layout = raw.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&[set_layout]).push_constant_ranges(&push), None)?;
            let mut kind = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
            let timeline = raw.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut kind), None)?;
            let _span_pc_read = heaven_asset::trace::span("gpu", "gpu.pipelines_bin_read");
            let kept = crate::keep::there();
            drop(_span_pc_read);
            let _span_pc_create = heaven_asset::trace::span_detail("gpu", "gpu.create_pipeline_cache", || format!("{} KiB", kept.len() >> 10));
            let pipelines = raw.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default().initial_data(&kept), None)?;
            drop(_span_pc_create);

            let mut limits = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
            let mut driver = vk::PhysicalDeviceDriverProperties::default();
            instance.get_physical_device_properties2(physical, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut limits).push_next(&mut driver));
            let text = |it: std::result::Result<&CStr, _>| it.map(|it: &CStr| it.to_string_lossy().into_owned()).unwrap_or_default();
            let driver = format!("{} {}", text(driver.driver_name_as_c_str()), text(driver.driver_info_as_c_str()));
            let scratch_align = u64::from(limits.min_acceleration_structure_scratch_offset_alignment);

            let (to, back) = channel::<Back>();
            let (device, alone) = (raw.clone(), Arc::new(AtomicU32::new(0)));
            let count = alone.clone();
            let pending = Arc::new(AtomicU32::new(0));
            let returns = Returns { to, pending: pending.clone() };
            // SAFETY: each was taken from this device, and nothing uses it any more. `Core` waits for the thread before the device goes.
            let thread = std::thread::Builder::new().name("memory".into()).spawn(move || {
                for it in back {
                    match it {
                        Back::Memory(it) => {
                            device.free_memory(it, None);
                            count.fetch_sub(1, Ordering::Release);
                            pending.fetch_sub(1, Ordering::Release);
                        }
                        Back::Tell(who) => drop(who.send(())),
                    }
                }
            })?;

            let core = Arc::new(Core {
                returns: Mutex::new(Some((returns, thread))),
                allocator: Mutex::new(Some(allocator)),
                ephemeral: Mutex::new(Some(ephemeral)),
                ledger: Mutex::default(),
                kinds: instance.get_physical_device_memory_properties(physical),
                alone,
                handles: AtomicU32::new(0),
                taken: AtomicU64::new(0),
                limit: AtomicU64::new(u64::MAX),
                refused: AtomicU32::new(0),
                budget,
                retired: Mutex::default(),
                table: Mutex::new(Table::default()),
                set,
                time: Mutex::new(0),
                turn: Mutex::default(),
                closed: AtomicBool::new(false),
                accel: khr::acceleration_structure::Device::new(&instance, &raw),
                meshes: ash::ext::mesh_shader::Device::new(&instance, &raw),
                raw,
                pool,
                set_layout,
                samplers,
                messenger,
                instance,
                entry,
            });
            let mut slots = Vec::new();
            for _ in 0..AHEAD {
                let pool = core
                    .raw
                    .create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::TRANSIENT), None)?;
                let commands = core.raw.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))?[0];
                let queries = core.raw.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(MARKS), None)?;
                slots.push(Slot { pool, commands, queries, names: Vec::new(), done: 0, scratch: Vec::new(), used: 0, idle: 0 });
            }
            crate::command::part();
            let mut gpu = Self {
                push: khr::swapchain::Device::new(&core.instance, &core.raw),
                surface: khr::surface::Instance::new(core.entry(), &core.instance),
                name: about.device_name_as_c_str().unwrap_or_default().to_string_lossy().into_owned(),
                driver,
                network,
                dlss_project_id: app_info.dlss_id().to_owned(),
                tick: if clock { about.limits.timestamp_period } else { 0.0 },
                slots,
                slot: 0,
                physical,
                queue,
                family,
                timeline,
                layout,
                pipelines,
                scratch_align,
                wrong: Mutex::default(),
                baseline_device: 0,
                ready: Vec::new(),
                kept: Default::default(),
                core,
            };
            gpu.baseline_device = gpu.memory();
            gpu.ready = gpu.make_ready();
            Ok(gpu)
        }
    }

    pub(crate) fn dlss_project_id(&self) -> &str {
        &self.dlss_project_id
    }

    /// Two blocks of the memory that things travel through, held open by a crumb in each. The first quick turn onto a face sends for
    /// textures of 21 MB, and for as long as the driver takes to find another block, 20 ms, no picture gets through either.
    fn make_ready(&self) -> Vec<Buffer> {
        let (mut whole, mut crumbs) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            // One that fills a block, so that the next one begins another. A computer without room for this has other worries.
            whole.extend(self.buffer("ready", TRAVELS - (4 << 20), Reach::Travel));
            crumbs.extend(self.buffer("ready", 16, Reach::Travel));
        }
        drop(whole);
        // The card never saw those.
        self.core.free(u64::MAX);
        crumbs
    }

    /// `None` when it was told already and is not tried again yet.
    pub(crate) fn mistaken(&self, what: Option<String>) {
        let mut wrong = self.wrong.lock().unwrap();
        *wrong = what.or(wrong.take()).or(Some("a shader still does not compile".into()));
    }

    /// Whether something was left out of the last picture, because its shader does not compile.
    pub fn mistake(&self) -> Result<()> {
        self.wrong.lock().unwrap().take().map_or(Ok(()), |it| Err(Mistake(it).into()))
    }

    pub fn instance(&self) -> &ash::Instance {
        &self.core.instance
    }

    /// Bytes this program holds on the card, with what the driver and the network take for themselves.
    pub fn memory(&self) -> u64 {
        if !self.core.budget {
            // Then only our own count is left.
            return self.core.taken.load(Ordering::Relaxed);
        }
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut about = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: the card is alive as long as `self`, and the extension is on.
        unsafe { self.core.instance.get_physical_device_memory_properties2(self.physical, &mut about) };
        let heaps = about.memory_properties;
        (0..heaps.memory_heap_count as usize)
            .filter(|it| heaps.memory_heaps[*it].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|it| budget.heap_usage[it])
            .sum()
    }

    /// Total device-local memory budget reported by Vulkan (`EXT_memory_budget`), or 0 when unavailable.
    pub fn memory_budget(&self) -> u64 {
        if !self.core.budget {
            return 0;
        }
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut about = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: the card is alive as long as `self`, and the extension is on.
        unsafe { self.core.instance.get_physical_device_memory_properties2(self.physical, &mut about) };
        let heaps = about.memory_properties;
        (0..heaps.memory_heap_count as usize)
            .filter(|it| heaps.memory_heaps[*it].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|it| budget.heap_budget[it])
            .sum()
    }

    /// Full breakdown of live allocations, allocator block capacity/empty space, and Vulkan heap usage.
    pub fn memory_report(&self) -> MemoryReport {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut about = vk::PhysicalDeviceMemoryProperties2::default();
        if self.core.budget {
            about = about.push_next(&mut budget);
        }
        // SAFETY: the card is alive as long as `self`, and the extension is on.
        unsafe { self.core.instance.get_physical_device_memory_properties2(self.physical, &mut about) };
        let heaps = about.memory_properties;
        let (mut vk_device_usage, mut vk_device_budget, mut vk_host_usage) = (0u64, 0u64, 0u64);
        for i in 0..heaps.memory_heap_count as usize {
            if heaps.memory_heaps[i].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
                vk_device_usage += budget.heap_usage[i];
                vk_device_budget += budget.heap_budget[i];
            } else {
                vk_host_usage += budget.heap_usage[i];
            }
        }
        if !self.core.budget {
            vk_device_usage = self.memory();
        }

        let entries: Vec<AllocationEntry> = self.core.ledger.lock().unwrap().values().cloned().collect();
        // Map allocation name -> (seen_on_device, seen_on_host) so each allocator block can be classified cleanly.
        let mut by_name: HashMap<&str, (bool, bool)> = HashMap::new();
        for entry in &entries {
            let flags = by_name.entry(entry.name.as_str()).or_default();
            if entry.device_local {
                flags.0 = true;
            } else {
                flags.1 = true;
            }
        }

        let mut blocks = BlockSummary::default();
        for (pool, general_dev, general_host) in [(&self.core.allocator, 4u64 << 20, TRAVELS), (&self.core.ephemeral, 4u64 << 20, 4u64 << 20)] {
            if let Some(allocator) = pool.lock().unwrap().as_ref() {
                let report = allocator.generate_report();
                for block in &report.blocks {
                    let slice = &report.allocations[block.allocations.clone()];
                    let alloc_sum: u64 = slice.iter().map(|it| it.size).sum();
                    let is_device = if slice.is_empty() {
                        block.size != general_host || general_dev == general_host
                    } else {
                        let mut saw_dev_only = false;
                        let mut saw_host_only = false;
                        for a in slice {
                            if let Some(&(dev, host)) = by_name.get(a.name.as_str()) {
                                if dev && !host {
                                    saw_dev_only = true;
                                }
                                if host && !dev {
                                    saw_host_only = true;
                                }
                            }
                        }
                        if saw_dev_only {
                            true
                        } else if saw_host_only {
                            false
                        } else {
                            block.size != general_host
                        }
                    };
                    if is_device {
                        blocks.device_blocks += 1;
                        if slice.len() == 1 && block.size == slice[0].size && block.size != general_dev {
                            blocks.device_dedicated += 1;
                        }
                        blocks.device_allocated += alloc_sum;
                        blocks.device_capacity += block.size;
                    } else {
                        blocks.host_blocks += 1;
                        blocks.host_allocated += alloc_sum;
                        blocks.host_capacity += block.size;
                    }
                }
            }
        }
        for it in entries.iter().filter(|it| it.dedicated) {
            blocks.device_blocks += 1;
            blocks.device_dedicated += 1;
            blocks.device_allocated += it.size;
            blocks.device_capacity += it.size;
        }
        blocks.device_empty = blocks.device_capacity.saturating_sub(blocks.device_allocated);
        {
            let retired = self.core.retired.lock().unwrap();
            blocks.retired_count = retired.len();
            blocks.retired_device_bytes = retired.iter().map(|(_, it)| it.device_bytes()).sum();
        }
        MemoryReport { entries, blocks, vk_device_usage, vk_device_budget, vk_host_usage, baseline_device: self.baseline_device }
    }

    /// What takes that memory, by name, the largest first: how many there are and their bytes together.
    pub fn holds(&self) -> Vec<(String, usize, u64)> {
        let mut sums = std::collections::BTreeMap::<String, (usize, u64)>::new();
        for pool in [&self.core.allocator, &self.core.ephemeral] {
            if let Some(allocator) = pool.lock().unwrap().as_ref() {
                for it in allocator.generate_report().allocations {
                    let sum = sums.entry(if it.name.contains('/') { "out of files".into() } else { it.name }).or_default();
                    *sum = (sum.0 + 1, sum.1 + it.size);
                }
            }
        }
        for it in self.core.ledger.lock().unwrap().values().filter(|it| it.dedicated) {
            let sum = sums.entry(if it.name.contains('/') { "out of files".into() } else { it.name.clone() }).or_default();
            *sum = (sum.0 + 1, sum.1 + it.size);
        }
        let mut out: Vec<_> = sums.into_iter().map(|(name, (count, size))| (name, count, size)).collect();
        out.sort_by_key(|it| std::cmp::Reverse(it.2));
        out
    }

    /// Somebody who asks for memory from another thread, because the driver may take ten milliseconds to give it.
    pub fn maker(&self) -> Maker {
        Maker(self.core.clone())
    }

    pub fn buffer(&self, name: &str, size: u64, reach: Reach) -> Result<Buffer> {
        Buffer::new(&self.core, name, size, reach)
    }

    /// Wait until the card has nothing left to do.
    pub fn idle(&self) {
        heaven_asset::trace::count(heaven_asset::trace::Metric::GpuIdle);
        let _span = heaven_asset::trace::span("gpu", "gpu.idle");
        if let Err(error) = self.core.rests() {
            eprintln!("the graphics card stopped: {error}");
            crate::command::gone();
        }
        self.core.free(u64::MAX);
        self.core.settle();
    }

    /// Act as if the card had room for only so many bytes more than what is in use now. For tests of a full card.
    pub fn limit(&self, more: u64) {
        self.core.limit.store(self.core.taken.load(Ordering::Relaxed).saturating_add(more), Ordering::Relaxed);
    }

    /// How often something found no room so far.
    pub fn refused(&self) -> u32 {
        self.core.refused.load(Ordering::Relaxed)
    }

    /// Buffers and pictures that are not given back yet, and how many things have memory of their own.
    pub fn holding(&self) -> (u32, u32) {
        (self.core.handles.load(Ordering::Acquire), self.core.alone.load(Ordering::Acquire))
    }
}

#[derive(Clone)]
pub struct Maker(Arc<Core>);

impl Maker {
    pub fn buffer(&self, name: &str, size: u64, reach: Reach) -> Result<Buffer> {
        Buffer::new(&self.0, name, size, reach)
    }

    /// As [`Gpu::blank`].
    pub fn blank(&self, name: &str, kind: ImageKind) -> Result<Image> {
        Image::new(&self.0, name, kind)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        self.core.raw_idle();
        // SAFETY: the device is idle before anything goes.
        unsafe {
            self.core.closed.store(true, Ordering::Release);
            self.ready.clear();
            self.core.free(u64::MAX);
            self.lets_go_of_pipelines();
            for slot in self.slots.drain(..) {
                self.core.raw.destroy_query_pool(slot.queries, None);
                self.core.raw.destroy_command_pool(slot.pool, None);
            }
            self.core.raw.destroy_pipeline_cache(self.pipelines, None);
            self.core.raw.destroy_pipeline_layout(self.layout, None);
            self.core.raw.destroy_semaphore(self.timeline, None);
        }
        crate::command::part();
    }
}

#[test]
fn idle_only_contacts_the_memory_thread_for_unfinished_frees() {
    let (to, back) = channel();
    let queue = Returns { to, pending: Arc::default() };
    assert!(queue.fence().is_none());
    assert!(back.try_recv().is_err());

    assert!(queue.send(vk::DeviceMemory::null()));
    assert!(matches!(back.try_recv(), Ok(Back::Memory(_))));
    // The thread has taken the message, but the driver is still freeing the memory.
    let waiting = queue.fence().unwrap();
    let Back::Tell(tell) = back.try_recv().unwrap() else { panic!("expected a fence") };
    queue.pending.fetch_sub(1, Ordering::Release);
    tell.send(()).unwrap();
    waiting.recv().unwrap();
    assert!(queue.fence().is_none());
    assert!(back.try_recv().is_err());

    drop(back);
    assert!(!queue.send(vk::DeviceMemory::null()));
    assert_eq!(queue.pending.load(Ordering::Acquire), 0);
}
