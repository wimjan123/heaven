//! Background render worker driving `heaven_play::Session` + `heaven_render::Readbacks`
//! and pushing rendered RGBA8 frames directly to Rune's `NativeSurface`.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, ensure};
use glam::{EulerRot, Quat, Vec3};
use heaven_asset::{seen::Seen, trace};
use heaven_clip::Controls;
use heaven_game::sound;
use heaven_gpu::Gpu;
use heaven_play::{Host, Session, Shot};
use heaven_render::{Camera, Frame, Readbacks};
use heaven_scene::{
    Acted, Atlas, Performed, Studio, Watched,
    plan::{Plan, View},
};
use rune::Waker;
use rune::native_surface::{ByteFrame, ColorInfo, Format, NativeSurface};

use crate::model::{Adjustment, CameraPose, CutSummary, PlanSummary, Preview, ShotInfo, camera_jumped};

const MAX_SIZE: [u32; 2] = [1920, 1080];
const READBACK_SLOTS: usize = 2;
/// Maximum VRAM kept warm across cached scenes in Regie (6 GiB, capped to 75% of device budget).
const VRAM_BUDGET_CAP: u64 = 6 * 1024 * 1024 * 1024;
/// Maximum number of mixed scene PCM tracks kept in memory across scene switches.
const MAX_CACHED_AUDIO: usize = 4;
/// Somebody who comes no further than this many metres within a shot stays about where she is.
const STAYS: f32 = 3.0;

/// The face of somebody who performs.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveFace {
    /// Controls of a MetaHuman or shapes of ARKit, each with its value.
    pub names: Arc<[String]>,
    pub values: Arc<[f32]>,
    /// Radians to her left, up, and over, from straight ahead.
    pub head: [f32; 3],
}

/// Somebody who performs, on one of the cast.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub who: String,
    pub face: Option<LiveFace>,
    pub body: Option<Arc<Watched>>,
    /// The second of the scene at which she began, when it is known.
    pub from: Option<f64>,
    /// A recording that was solved, which the engine works out as a whole.
    pub acted: Option<Acted>,
}

impl Live {
    fn performed(&self, controls: &Controls) -> Performed {
        let curves = self.face.as_ref().map(|face| {
            let mut curves = std::collections::BTreeMap::new();
            for (name, value) in face.names.iter().zip(face.values.iter()) {
                controls.add(name, *value, 0, 1, &mut curves);
            }
            curves.into_iter().map(|(name, row)| (name, row[0])).collect()
        });
        // The same way around as the reader of recordings has it.
        let head = self.face.as_ref().map(|it| Quat::from_euler(EulerRot::ZXY, it.head[0], -it.head[1], it.head[2]));
        Performed { who: self.who.clone(), curves, head, body: self.body.as_deref().copied(), from: self.from, acted: self.acted.clone() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawRequest {
    pub generation: u64,
    pub frame: u32,
    pub camera: Adjustment,
    pub still: bool,
    pub quality: Preview,
    /// A point in the picture, in shares of it from the top left, that somebody wants to know the distance to.
    pub measure: Option<[f32; 2]>,
    /// Somebody who performs instead of the staging.
    pub live: Option<Live>,
    /// Only her, whole, before a plain background.
    pub studio: Option<Studio>,
}

#[derive(Clone, Debug)]
pub enum RenderEvent {
    Progress { generation: u64, text: String },
    Ready { generation: u64, plan: PlanSummary, audio: Option<Arc<Vec<[f32; 2]>>>, audio_error: Option<String>, audio_pending: bool },
    AudioReady { generation: u64, audio: Option<Arc<Vec<[f32; 2]>>>, audio_error: Option<String> },
    Frame { generation: u64, request: Box<DrawRequest>, shot: ShotInfo, pixels: Arc<[u8]>, distance: Option<f32>, more_settle: u8 },
    Failed { generation: u64, message: String },
}

/// Abstract backend so the Rune UI can be driven both by the real GPU worker and by headless tests.
pub trait RenderBackend {
    fn open_scene(&mut self, generation: u64, scene: &str);
    fn request_draw(&mut self, req: DrawRequest);
    fn drain_events(&mut self) -> Vec<RenderEvent>;
    fn set_waker(&mut self, waker: Waker);
    /// Last observed GPU device memory usage in bytes (for diagnostics/benchmarks).
    fn vram_bytes(&self) -> u64 {
        0
    }
    fn shutdown(&mut self);
}

#[derive(Default)]
struct Mailbox {
    open: Option<(u64, String)>,
    draw: Option<DrawRequest>,
    quit: bool,
}

/// The last picture that was drawn, to know whether the next one goes on from it.
#[derive(Clone)]
struct Drawn {
    at: f64,
    camera: Camera,
    /// The first frame of its shot.
    shot: u32,
    studio: bool,
    /// Snapshot of the request that populated `frame_buf`, so progressive settle refinement
    /// can reuse `frame_buf` directly without re-running `Stage::frame`.
    scene: String,
    frame: u32,
    adj: Adjustment,
    quality: Preview,
    live: Option<Live>,
    studio_req: Option<Studio>,
    shot_info: ShotInfo,
}

struct AudioEntry {
    scene: String,
    plan_key: String,
    plan_seen: Seen,
    samples: Arc<Vec<[f32; 2]>>,
}

struct PendingAudio {
    scene: String,
    plan_key: String,
    plan_seen: Seen,
    plan_path: PathBuf,
    score: Arc<sound::Score>,
    duration: f64,
}

#[derive(Default)]
struct AudioMailbox {
    job: Option<(u64, PendingAudio)>,
    quit: bool,
}

/// Single reusable background audio mixer (latest-wins, bounded to at most one active mix).
struct AudioMixer {
    mailbox: Arc<(Mutex<AudioMailbox>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl AudioMixer {
    fn spawn(shared: Arc<SharedWorker>) -> std::io::Result<Self> {
        let mailbox = Arc::new((Mutex::new(AudioMailbox::default()), Condvar::new()));
        let worker_box = Arc::clone(&mailbox);
        let handle = thread::Builder::new().name("heaven-regie-audio".into()).spawn(move || {
            loop {
                let job = {
                    let (lock, wake) = &*worker_box;
                    let mut guard = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    while !guard.quit && guard.job.is_none() {
                        guard = match wake.wait(guard) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    if guard.quit {
                        return;
                    }
                    guard.job.take()
                };
                if let Some((generation, job)) = job {
                    let _s = trace::span_detail("audio", "audio.mix_film", || job.scene.clone());
                    if shared.active_audio_gen.load(Ordering::Acquire) != generation {
                        continue;
                    }
                    let samples = Arc::new(sound::mix_film(&job.score, 0.0..job.duration));
                    shared.cache_audio(generation, job.scene, job.plan_key, job.plan_seen, &job.plan_path, Arc::clone(&samples));
                    if shared.active_audio_gen.load(Ordering::Acquire) == generation {
                        trace::instant("audio", "audio.event_ready", "");
                        shared.push_event(RenderEvent::AudioReady { generation, audio: Some(samples), audio_error: None });
                    }
                }
            }
        })?;
        Ok(Self { mailbox, handle: Some(handle) })
    }

    fn submit(&self, generation: u64, job: PendingAudio) {
        let (lock, wake) = &*self.mailbox;
        if let Ok(mut guard) = lock.lock() {
            guard.job = Some((generation, job));
            wake.notify_one();
        }
    }
}

impl Drop for AudioMixer {
    fn drop(&mut self) {
        let (lock, wake) = &*self.mailbox;
        if let Ok(mut guard) = lock.lock() {
            guard.quit = true;
            guard.job = None;
            wake.notify_one();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct SharedWorker {
    mailbox: Mutex<Mailbox>,
    wake_worker: Condvar,
    events: Mutex<VecDeque<RenderEvent>>,
    waker: Mutex<Option<Waker>>,
    vram_bytes: AtomicU64,
    active_audio_gen: AtomicU64,
    cached_audio: Mutex<VecDeque<AudioEntry>>,
}

impl SharedWorker {
    fn push_event(&self, event: RenderEvent) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(event);
        }
        if let Ok(guard) = self.waker.lock()
            && let Some(waker) = guard.as_ref()
        {
            waker();
        }
    }

    fn take_cached_audio(&self, scene: &str, plan_key: &str, stage_seen: &Seen, plan_path: &Path) -> Option<Arc<Vec<[f32; 2]>>> {
        let mut q = self.cached_audio.lock().ok()?;
        let pos = q.iter().position(|e| e.scene == scene && e.plan_key == plan_key && e.plan_seen.same(stage_seen) && e.plan_seen.is_still(plan_path))?;
        let entry = q.remove(pos)?;
        let samples = Arc::clone(&entry.samples);
        q.push_back(entry);
        Some(samples)
    }

    fn cache_audio(&self, generation: u64, scene: String, plan_key: String, plan_seen: Seen, plan_path: &Path, samples: Arc<Vec<[f32; 2]>>) -> bool {
        let Ok(mut q) = self.cached_audio.lock() else {
            return false;
        };
        if self.active_audio_gen.load(Ordering::Acquire) != generation || !plan_seen.is_still(plan_path) {
            return false;
        }
        q.retain(|e| e.scene != scene);
        while q.len() >= MAX_CACHED_AUDIO {
            q.pop_front();
        }
        q.push_back(AudioEntry { scene, plan_key, plan_seen, samples });
        true
    }
}

pub struct GpuBackend {
    shared: Arc<SharedWorker>,
    handle: Option<JoinHandle<()>>,
}

impl GpuBackend {
    pub fn spawn(host: Host, surface: NativeSurface, prepare_scene: Vec<String>) -> Self {
        let shared = Arc::new(SharedWorker {
            mailbox: Mutex::new(Mailbox::default()),
            wake_worker: Condvar::new(),
            events: Mutex::new(VecDeque::new()),
            waker: Mutex::new(None),
            vram_bytes: AtomicU64::new(0),
            active_audio_gen: AtomicU64::new(0),
            cached_audio: Mutex::new(VecDeque::new()),
        });
        let worker_shared = shared.clone();
        let handle = thread::Builder::new()
            .name("heaven-regie-render".into())
            .spawn(move || worker_main(host, surface, prepare_scene, worker_shared))
            .expect("spawn regie render worker");
        Self { shared, handle: Some(handle) }
    }
}

impl RenderBackend for GpuBackend {
    fn open_scene(&mut self, generation: u64, scene: &str) {
        if let Ok(mut box_) = self.shared.mailbox.lock() {
            box_.open = Some((generation, scene.to_string()));
            box_.draw = None;
            self.shared.wake_worker.notify_one();
        }
    }

    fn request_draw(&mut self, req: DrawRequest) {
        if let Ok(mut box_) = self.shared.mailbox.lock() {
            box_.draw = Some(req);
            self.shared.wake_worker.notify_one();
        }
    }

    fn drain_events(&mut self) -> Vec<RenderEvent> {
        self.shared.events.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default()
    }

    fn set_waker(&mut self, waker: Waker) {
        if let Ok(mut guard) = self.shared.waker.lock() {
            *guard = Some(waker);
        }
    }

    fn vram_bytes(&self) -> u64 {
        self.shared.vram_bytes.load(Ordering::Relaxed)
    }

    fn shutdown(&mut self) {
        if let Ok(mut box_) = self.shared.mailbox.lock() {
            box_.quit = true;
            box_.open = None;
            box_.draw = None;
            self.shared.wake_worker.notify_one();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GpuBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// RAII handle for an in-flight `prepare_scene` child process and its temporary stderr log file.
/// Ensures the child is terminated and the temporary log is removed on every exit path.
struct PrepChild {
    child: std::process::Child,
    log_path: PathBuf,
    program: String,
    reaped: bool,
}

enum PrepOutcome {
    Ready,
    Failed(String),
    Cancelled { quit: bool },
}

impl PrepChild {
    fn spawn(program: &str, args: &[String], scene: &str, root: &Path, generation: u64) -> std::result::Result<Self, String> {
        let log_path = std::env::temp_dir().join(format!("heaven-regie-prepare-{}-{generation}.log", std::process::id()));
        let stderr_cfg = match std::fs::File::create(&log_path) {
            Ok(file) => std::process::Stdio::from(file),
            Err(_) => std::process::Stdio::null(),
        };
        match std::process::Command::new(program).args(args).arg(scene).current_dir(root).stdout(std::process::Stdio::null()).stderr(stderr_cfg).spawn() {
            Ok(child) => Ok(Self { child, log_path, program: program.to_owned(), reaped: false }),
            Err(why) => {
                let _ = std::fs::remove_file(&log_path);
                Err(format!("Kan {program} niet starten: {why}"))
            }
        }
    }

    fn wait_for(mut self, scene: &str, shared: &SharedWorker) -> PrepOutcome {
        let _s_prep = trace::span_detail("worker", "worker.prepare_scene_wait", || scene.to_owned());
        let mut polls = 0u32;
        loop {
            let (quit, superseded) = shared.mailbox.lock().map_or((true, false), |b| (b.quit, b.open.is_some()));
            if quit || superseded {
                return PrepOutcome::Cancelled { quit };
            }
            match self.child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    self.reaped = true;
                    return PrepOutcome::Ready;
                }
                Ok(Some(status)) => {
                    self.reaped = true;
                    let raw = std::fs::read_to_string(&self.log_path).unwrap_or_default();
                    let stderr = raw.trim();
                    let message = if stderr.is_empty() { format!("Voorbereiden van {scene} mislukt (exit {status}).") } else { stderr.to_string() };
                    return PrepOutcome::Failed(message);
                }
                Ok(None) => {
                    polls += 1;
                    let ms = if polls < 25 { 2 } else { 10 };
                    thread::sleep(std::time::Duration::from_millis(ms));
                }
                Err(why) => {
                    return PrepOutcome::Failed(format!("Wachten op {} mislukt: {why}", self.program));
                }
            }
        }
    }
}

impl Drop for PrepChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let _ = std::fs::remove_file(&self.log_path);
    }
}

fn worker_main(host: Host, surface: NativeSurface, prepare_scene: Vec<String>, shared: Arc<SharedWorker>) {
    let mut session: Option<Session> = None;
    let mut atlas: Option<Atlas> = None;
    let mut active_scene: Option<String> = None;
    let mut active_gen: u64 = 0;
    let mut frame_buf = Frame::default();
    // What each shape of a phone does to a face. Without the table only the controls of a MetaHuman count.
    let controls = {
        let _s = trace::span("worker", "worker.controls_read");
        Controls::read(&host.root.join("BuildData/Motion/arkit.json")).unwrap_or_default()
    };
    let mut last: Option<Drawn> = None;
    let mut summary: Option<PlanSummary> = None;
    let mut cached_summaries: std::collections::HashMap<String, (Seen, PlanSummary)> = std::collections::HashMap::new();
    let mut audio_mixer: Option<AudioMixer> = None;
    let surface_seq = AtomicU64::new(1);

    loop {
        let (open_job, draw_job) = {
            let mut box_ = match shared.mailbox.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            while !box_.quit && box_.open.is_none() && box_.draw.is_none() {
                box_ = match shared.wake_worker.wait(box_) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if box_.quit {
                return;
            }
            (box_.open.take(), box_.draw.take())
        };

        if let Some((generation, scene)) = open_job {
            active_gen = generation;
            shared.active_audio_gen.store(generation, Ordering::Release);
            active_scene = None;
            last = None;
            summary = None;
            // Start prepare_scene immediately as an asynchronous OS child process so Vulkan/Session/DLSS
            // initialization runs concurrently while prepare_scene checks or updates scene inputs.
            let mut prep_child: Option<PrepChild> = None;
            if let Some((program, args)) = prepare_scene.split_first() {
                shared.push_event(RenderEvent::Progress { generation, text: "De bewegingen en de tijdlijn voorbereiden…".into() });
                match PrepChild::spawn(program, args, &scene, &host.root, generation) {
                    Ok(child) => prep_child = Some(child),
                    Err(message) => {
                        shared.push_event(RenderEvent::Failed { generation, message });
                        continue;
                    }
                }
            }
            if (session.is_none() || atlas.is_none())
                && let Err(why) = ensure_session_and_atlas(&host, &mut session, &mut atlas)
            {
                shared.push_event(RenderEvent::Failed { generation, message: format!("{why:#}") });
                continue;
            }
            if let Some(child) = prep_child.take() {
                match child.wait_for(&scene, &shared) {
                    PrepOutcome::Ready => {}
                    PrepOutcome::Failed(message) => {
                        shared.push_event(RenderEvent::Failed { generation, message });
                        continue;
                    }
                    PrepOutcome::Cancelled { quit: true } => return,
                    PrepOutcome::Cancelled { quit: false } => continue,
                }
            }
            shared.push_event(RenderEvent::Progress { generation, text: "Scène en geluid laden. De eerste keer kan dit enkele minuten duren.".into() });
            let open_res = {
                let _s_open = trace::span_detail("worker", "worker.open_scene", || scene.clone());
                open_scene_on_session(&host, &mut session, &mut atlas, &mut cached_summaries, &shared, &scene)
            };
            if let Some(sess) = session.as_ref() {
                let vram = sess.gpu.memory();
                shared.vram_bytes.store(vram, Ordering::Relaxed);
                trace::counter("vram_mib", vram >> 20);
            }
            match open_res {
                Ok((plan, audio, audio_error, pending_audio)) => {
                    let audio_pending = pending_audio.is_some();
                    active_scene = Some(scene);
                    summary = Some(plan.clone());
                    trace::instant("worker", "worker.event_ready", "");
                    shared.push_event(RenderEvent::Ready { generation, plan, audio, audio_error, audio_pending });
                    if let Some(job) = pending_audio {
                        if audio_mixer.is_none() {
                            match AudioMixer::spawn(Arc::clone(&shared)) {
                                Ok(mixer) => audio_mixer = Some(mixer),
                                Err(why) => {
                                    shared.push_event(RenderEvent::AudioReady {
                                        generation,
                                        audio: None,
                                        audio_error: Some(format!("Geluidsthread kon niet starten: {why}")),
                                    });
                                    continue;
                                }
                            }
                        }
                        if let Some(mixer) = audio_mixer.as_ref() {
                            mixer.submit(generation, job);
                        }
                    }
                }
                Err(why) => {
                    shared.push_event(RenderEvent::Failed { generation, message: format!("{why:#}") });
                }
            }
            continue;
        }

        if let Some(req) = draw_job {
            if req.generation != active_gen {
                continue;
            }
            let Some(scene) = active_scene.as_deref() else { continue };
            let Some(sess) = session.as_mut() else { continue };
            let Some(atlas_ref) = atlas.as_ref() else { continue };
            let shot_start = summary.as_ref().map_or(0, |it| it.shot_start(req.frame));
            let draw_res = {
                let _s_draw = trace::span_detail("worker", "worker.draw_one", || format!("{scene}:f{}:still={}", req.frame, req.still));
                draw_one(sess, atlas_ref, scene, &req, shot_start, &controls, &mut frame_buf, &mut last)
            };
            if matches!(draw_res, Ok((_, _, _, _, true))) {
                let budget = vram_budget(sess);
                sess.evict_lru_over(scene, budget);
            }
            let vram = sess.gpu.memory();
            shared.vram_bytes.store(vram, Ordering::Relaxed);
            trace::counter("vram_mib", vram >> 20);
            match draw_res {
                Ok((shot, pixels, distance, more_settle, _loaded_place)) => {
                    let seq = surface_seq.fetch_add(1, Ordering::Relaxed);
                    {
                        let _s_push = trace::span("worker", "draw.surface_push");
                        let _ = surface.push_bytes(
                            ByteFrame {
                                width: shot.size[0],
                                height: shot.size[1],
                                format: Format::Rgbx,
                                color: ColorInfo::default(),
                                planes: [pixels.to_vec(), Vec::new()],
                            },
                            seq,
                        );
                    }
                    trace::instant("worker", "worker.event_frame", "");
                    shared.push_event(RenderEvent::Frame { generation: req.generation, request: Box::new(req), shot, pixels, distance, more_settle });
                }
                Err(why) => {
                    shared.push_event(RenderEvent::Failed { generation: req.generation, message: format!("{why:#}") });
                }
            }
        }
    }
}

fn ensure_session_and_atlas(host: &Host, session: &mut Option<Session>, atlas: &mut Option<Atlas>) -> Result<()> {
    let _span = trace::span("open", "open.ensure_session");
    if session.is_none() {
        let (size, settle) = Preview::Fast.settings();
        let shot = Shot { size, settle, asked: true, sized: true, times: false, out: None };
        let gpu = {
            let _s = trace::span("open", "open.gpu_new");
            Gpu::new(None)?
        };
        let mut sess = {
            let _s = trace::span("open", "open.session_new");
            Session::new_with_sharpest(host, gpu, &shot, 1024)?
        };
        sess.set_lazy_places(true);
        if let Ok((gpu, renderer)) = sess.renderer() {
            if renderer.readbacks.available() + renderer.readbacks.pending() < READBACK_SLOTS {
                let _s = trace::span("open", "open.readbacks_alloc");
                renderer.readbacks = Readbacks::new(gpu, MAX_SIZE, READBACK_SLOTS)?;
            }
            // Pre-initialize tracing + DLSS during startup overlap (when shaders are already warm).
            renderer.warm_trace(gpu, true)?;
        }
        *session = Some(sess);
    }
    if atlas.is_none() {
        let _s = trace::span("open", "open.atlas_open");
        *atlas = Some(Atlas::open(&host.root.join("BuildData"))?);
    }
    Ok(())
}

fn vram_budget(sess: &Session) -> u64 {
    let device_budget = sess.gpu.memory_budget();
    if device_budget > 0 { VRAM_BUDGET_CAP.min(device_budget * 3 / 4) } else { VRAM_BUDGET_CAP }
}

fn open_scene_on_session(
    host: &Host,
    session: &mut Option<Session>,
    atlas: &mut Option<Atlas>,
    cached_summaries: &mut std::collections::HashMap<String, (Seen, PlanSummary)>,
    shared: &Arc<SharedWorker>,
    scene: &str,
) -> Result<(PlanSummary, Option<Arc<Vec<[f32; 2]>>>, Option<String>, Option<PendingAudio>)> {
    ensure_session_and_atlas(host, session, atlas)?;
    let sess = session.as_mut().context("missing render session")?;
    let vram_budget = vram_budget(sess);
    {
        let _s = trace::span("open", "open.sess_evict_lru");
        sess.evict_lru_over(scene, vram_budget);
    }
    sess.check_plan(scene);
    let open = {
        let _s = trace::span_detail("open", "open.sess_stage", || scene.to_owned());
        sess.stage(scene)?
    };
    if open.renderer.readbacks.available() + open.renderer.readbacks.pending() < READBACK_SLOTS {
        let _s = trace::span("open", "open.readbacks_alloc");
        open.renderer.readbacks = Readbacks::new(open.gpu, MAX_SIZE, READBACK_SLOTS)?;
    }
    let plan_path = host.root.join(format!("Saved/Scenes/{scene}/plan.json"));
    let stage_seen = open.plan_seen.clone();
    ensure!(stage_seen.is_still(&plan_path), "Het scèneplan is veranderd. Open de scène opnieuw.");
    let summary = if let Some((_, cached)) =
        cached_summaries.get(scene).filter(|(seen, it)| seen.same(&stage_seen) && seen.is_still(&plan_path) && it.key == open.stage.plan.key())
    {
        cached.clone()
    } else {
        let mut summary = {
            let _s = trace::span("open", "open.plan_summary");
            PlanSummary::read_file(&plan_path)?
        };
        ensure!(summary.key == open.stage.plan.key() && stage_seen.is_still(&plan_path), "Het scèneplan is veranderd. Open de scène opnieuw.");
        summary.cuts = {
            let _s = trace::span("open", "open.detect_camera_cuts");
            detect_camera_cuts(&open.stage.plan)
        };
        summary.people = open.stage.plan.cast().map(|it| it.name.clone()).collect();
        cached_summaries.insert(scene.to_owned(), (stage_seen.clone(), summary.clone()));
        summary
    };
    let (audio, audio_error, pending_audio) = if let Some(cached_audio) = shared.take_cached_audio(scene, &summary.key, &stage_seen, &plan_path) {
        (Some(cached_audio), None, None)
    } else {
        let duration = f64::from(open.stage.plan.frames()) / open.stage.plan.fps();
        let score_res = {
            let _s = trace::span("open", "open.sound_score");
            sound::Score::open_film(&open.stage.plan)
        };
        ensure!(stage_seen.is_still(&plan_path), "Het scèneplan is veranderd. Open de scène opnieuw.");
        match score_res {
            Ok(score) => (
                None,
                None,
                Some(PendingAudio {
                    scene: scene.to_owned(),
                    plan_key: summary.key.clone(),
                    plan_seen: stage_seen,
                    plan_path,
                    score: Arc::new(score),
                    duration,
                }),
            ),
            Err(why) => (None, Some(format!("{why:#}")), None),
        }
    };
    sess.evict_lru_over(scene, vram_budget);
    Ok((summary, audio, audio_error, pending_audio))
}

/// Compare consecutive camera views using velocity continuity so smooth high-speed
/// motion (like downhill movement) is not misclassified as a sequence of cuts.
fn is_view_cut(prev: &View, curr: &View, prev_delta: Option<glam::Vec3>) -> bool {
    let delta = curr.at - prev.at;
    let position_jump = match prev_delta {
        Some(before) => (delta - before).length() > 0.5,
        None => delta.length() > 0.6,
    };
    position_jump || curr.turn.angle_between(prev.turn) > 0.35 || (curr.fov - prev.fov).abs() > 8.0
}

/// Two shots of the same people can lie closer together than that. Then the camera takes one step that is far larger than those around it, while
/// one that starts to move, or rides along, takes steps like its neighbours.
fn is_near_cut(before: Option<Vec3>, step: Vec3, after: Option<Vec3>) -> bool {
    let around = [before, after].into_iter().flatten().map(Vec3::length).fold(0.0, f32::max);
    step.length() > 0.15 && step.length() > 3.0 * around
}

/// Scan the planned camera strip to find every camera cut and directed/first-person transition.
fn detect_camera_cuts(plan: &Plan) -> Vec<CutSummary> {
    let fps = plan.fps();
    let frames = plan.frames();
    let mut cuts: Vec<CutSummary> = Vec::new();
    let mut from = Vec3::ZERO;
    let mut prev_view: Option<View> = None;
    let mut prev_delta: Option<Vec3> = None;
    let mut prev_directed: Option<bool> = None;
    let mut prev_place: Option<String> = None;
    let views: Vec<(Option<View>, bool)> = (0..frames).map(|frame| plan.view_and_eyes(f64::from(frame) / fps)).collect();
    let step = |to: usize| Some(views.get(to)?.0?.at - views.get(to.checked_sub(1)?)?.0?.at);
    for (frame, &(view, eyes)) in (0..frames).zip(&views) {
        let at = f64::from(frame) / fps;
        let directed = plan.directs(at);
        let place = plan.place_at(at);
        let index = frame as usize;
        let is_cut = frame == 0
            || prev_directed != Some(directed)
            || prev_place.as_deref() != Some(place)
            || match (prev_view.as_ref(), view.as_ref()) {
                (Some(prev), Some(curr)) => is_view_cut(prev, curr, prev_delta) || step(index).is_some_and(|it| is_near_cut(prev_delta, it, step(index + 1))),
                (None, Some(_)) | (Some(_), None) => true,
                (None, None) => false,
            };
        if is_cut {
            cuts.push(CutSummary { frame, directed, fov: view.as_ref().map_or(0.0, |v| v.fov), eyes });
            from = view.map_or(Vec3::ZERO, |it| it.at);
            prev_delta = None;
        } else if let (Some(prev), Some(curr)) = (prev_view.as_ref(), view.as_ref()) {
            prev_delta = Some(curr.at - prev.at);
        }
        if let (Some(cut), Some(view)) = (cuts.last_mut(), view.as_ref()) {
            cut.eyes &= view.at.distance(from) < STAYS;
        }
        prev_view = view;
        prev_directed = Some(directed);
        if prev_place.as_deref() != Some(place) {
            prev_place = Some(place.to_string());
        }
    }
    cuts
}

#[expect(clippy::too_many_arguments, reason = "one call, and each is something else of the worker")]
fn draw_one(
    session: &mut Session,
    atlas: &Atlas,
    scene: &str,
    req: &DrawRequest,
    shot_start: u32,
    controls: &Controls,
    frame: &mut Frame,
    last: &mut Option<Drawn>,
) -> Result<(ShotInfo, Arc<[u8]>, Option<f32>, u8, bool)> {
    let mut open = {
        let _s = trace::span("draw", "draw.sess_stage");
        session.stage(scene)?
    };
    let (fps, frames) = (open.stage.plan.fps(), open.stage.plan.frames());
    ensure!(req.frame < frames, "frame {} outside {scene}", req.frame);
    let (size, settle) = req.quality.settings();
    let resized = size != open.renderer.size();
    let changed = resized || settle != open.renderer.settle;
    if resized {
        let _s = trace::span("draw", "draw.resize");
        open.gpu.idle();
        open.renderer.resize(open.gpu, size)?;
    }
    open.renderer.settle = settle;

    // Fast path for progressive settle refinement of the exact same frame & camera:
    // reuse `frame` directly without re-running `Stage::frame` or `weather`.
    let same_refine = !req.still
        && !changed
        && req.measure.is_none()
        && last.as_ref().is_some_and(|prev| {
            prev.scene == scene
                && prev.frame == req.frame
                && prev.adj == req.camera
                && prev.quality == req.quality
                && prev.live == req.live
                && prev.studio_req == req.studio
        });
    if same_refine {
        frame.cut = false;
        frame.readbacks.clear();
        frame.readbacks.push(None);
        let timings = {
            let _s = trace::span("draw", "draw.gpu_draw_refine");
            open.renderer.draw(open.gpu, frame)?.1
        };
        if trace::enabled() {
            for t in &timings {
                trace::record_gpu_pass(t.name, t.ms);
            }
        }
        frame.readbacks.clear();
        let readback = {
            let _s = trace::span("draw", "draw.readback_wait");
            open.renderer.readbacks.take_wait(open.gpu)?.context("missing regie readback")?
        };
        let expected = (size[0] as usize) * (size[1] as usize) * 4;
        ensure!(readback.pixels().len() == expected, "readback size mismatch");
        let pixels: Arc<[u8]> = {
            let _s = trace::span("draw", "draw.pixels_copy");
            Arc::from(readback.pixels())
        };
        open.renderer.readbacks.recycle(readback);
        let shot = last.as_ref().expect("checked same_refine").shot_info.clone();
        return Ok((shot, pixels, None, 0, false));
    }

    let at = f64::from(req.frame) / fps;
    let before = last.take();
    let delta = before.as_ref().map_or(0.0, |it| at - it.at);
    open.stage.alone = open.stage.leaves_him(at);
    let plan = &open.stage.plan;
    // A camera that stands still counts from where the shot was in one frame, and not from where it goes.
    let stands = req.camera.still.map(|it| it.pose.camera());
    open.stage.lens = if open.stage.alone {
        None
    } else if let Some(from) = stands {
        Some(req.camera.apply(from).eye)
    } else if req.camera.offset() != Vec3::ZERO {
        plan.at(at).view.map(|view| {
            let turn = view.turn * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
            let eye = view.at + turn * req.camera.offset();
            atlas.across(plan.place_at(at), plan.place_at(0.0)).map_or(eye, |axes| axes.point(eye))
        })
    } else {
        None
    };
    open.stage.performed = req.live.as_ref().map(|it| it.performed(controls));
    open.stage.enter_studio(open.gpu, open.renderer, req.studio.clone())?;
    let loaded_place = open.stage.prepare_place(open.gpu, open.renderer, open.library, at)?;
    {
        let _s = trace::span("draw", "draw.stage_frame");
        open.stage.frame(at, frame);
    }
    frame.words.clear();
    let own = req.studio.is_some();
    let original = stands.filter(|_| !own).unwrap_or(frame.camera);
    frame.camera = if own { original } else { req.camera.apply(original) };
    let jumped = camera_jumped(before.as_ref().map(|it| it.camera), frame.camera);
    // Two shots can lie so near each other that only the plan knows of the cut between them.
    // During interactive scrubbing (`!req.still`) within the same shot, avoid triggering a full 2x-gpu.idle cut_probe on every step.
    let time_cut = if req.still { !(0.0..=0.15).contains(&delta) } else { delta.abs() > 2.0 };
    let cut = changed || before.as_ref().is_none_or(|it| it.studio != own) || time_cut || jumped || before.is_none_or(|it| it.shot != shot_start);
    frame.cut |= cut;
    if !own {
        let _s = trace::span("draw", "draw.weather");
        let dt = if cut { 0.0 } else { delta.clamp(0.0, 0.15) as f32 };
        open.weather(at, dt, frame)?;
    }

    // On still requests, present the first draw immediately and let RegieApp stream the
    // remaining temporal accumulation draws progressively (reusing `frame_buf`).
    let (draws, more_settle) = if req.still {
        let total: u8 = if frame.cut { 8 } else { 4 };
        (1usize, total - 1)
    } else {
        (1, 0)
    };
    for draw_index in 0..draws {
        frame.readbacks.clear();
        if draw_index + 1 == draws {
            frame.readbacks.push(None);
        }
        let timings = {
            let _s = trace::span_detail("draw", "draw.gpu_draw", || format!("{draw_index}/{draws}:cut={}", frame.cut));
            open.renderer.draw(open.gpu, frame)?.1
        };
        if trace::enabled() {
            for t in &timings {
                trace::record_gpu_pass(t.name, t.ms);
            }
        }
        frame.cut = false;
    }
    frame.readbacks.clear();
    let readback = {
        let _s = trace::span("draw", "draw.readback_wait");
        open.renderer.readbacks.take_wait(open.gpu)?.context("missing regie readback")?
    };
    let expected = (size[0] as usize) * (size[1] as usize) * 4;
    ensure!(readback.pixels().len() == expected, "readback size mismatch");
    let pixels: Arc<[u8]> = {
        let _s = trace::span("draw", "draw.pixels_copy");
        Arc::from(readback.pixels())
    };
    open.renderer.readbacks.recycle(readback);
    // The sky counts as the furthest that a lens can be sharp.
    let distance = req.measure.map(|at| open.renderer.read_distance(open.gpu, at)).transpose()?.map(|it| it.unwrap_or(f32::INFINITY));

    let shot = ShotInfo {
        frame: req.frame,
        size,
        place: open.stage.plan.place_at(at).to_string(),
        original: CameraPose::from_camera(original),
        view: CameraPose::from_camera(frame.camera),
    };
    *last = Some(Drawn {
        at,
        camera: frame.camera,
        shot: shot_start,
        studio: own,
        scene: scene.to_owned(),
        frame: req.frame,
        adj: req.camera,
        quality: req.quality,
        live: req.live.clone(),
        studio_req: req.studio.clone(),
        shot_info: shot.clone(),
    });
    Ok((shot, pixels, distance, more_settle, loaded_place))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view(at: Vec3, yaw_deg: f32, fov: f32) -> View {
        View { at, turn: Quat::from_rotation_z(yaw_deg.to_radians()), fov, fstop: 2.8, focus: 5.0, blur: 0.0, light: 0.0, lids: 0.0, smear: 0.0 }
    }

    #[test]
    fn fast_smooth_motion_is_not_a_cut_but_jumps_and_turns_are() {
        // 24 m/s at 30 fps = 0.8 m per frame: smooth continuous motion should not flag a cut.
        let v0 = sample_view(Vec3::new(0.0, 0.0, 1.7), 0.0, 78.0);
        let v1 = sample_view(Vec3::new(0.0, 0.8, 1.7), 0.0, 78.0);
        let v2 = sample_view(Vec3::new(0.0, 1.62, 1.7), 1.0, 78.0);
        assert!(!is_view_cut(&v1, &v2, Some(v1.at - v0.at)));

        // Discontinuous teleport jump or sharp angle/FOV switch must flag a cut.
        let cut_pos = sample_view(Vec3::new(3.0, 2.4, 1.7), 1.0, 78.0);
        assert!(is_view_cut(&v2, &cut_pos, Some(v2.at - v1.at)));

        let cut_turn = sample_view(Vec3::new(0.0, 2.42, 1.7), 35.0, 78.0);
        assert!(is_view_cut(&v2, &cut_turn, Some(v2.at - v1.at)));

        let cut_fov = sample_view(Vec3::new(0.0, 2.42, 1.7), 1.0, 50.0);
        assert!(is_view_cut(&v2, &cut_fov, Some(v2.at - v1.at)));
    }

    #[test]
    fn a_small_step_is_a_cut_only_when_nothing_around_it_moves() {
        let step = |metres: f32| Vec3::X * metres;
        assert!(is_near_cut(Some(step(0.0)), step(0.29), Some(step(0.001))));
        // Right after another cut nobody knows how fast it went before.
        assert!(is_near_cut(None, step(0.29), Some(step(0.0))));
        // A camera that starts to move, one that rides along, and a hand that shakes.
        assert!(!is_near_cut(Some(step(0.06)), step(0.36), Some(step(0.8))));
        assert!(!is_near_cut(Some(step(0.8)), step(0.82), Some(step(0.8))));
        assert!(!is_near_cut(Some(step(0.0)), step(0.02), Some(step(0.0))));
    }

    #[test]
    fn audio_cache_is_lru_bounded_and_invalidates_on_plan_change_or_stale_gen() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-audio-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shared = SharedWorker {
            mailbox: Mutex::new(Mailbox::default()),
            wake_worker: Condvar::new(),
            events: Mutex::new(VecDeque::new()),
            waker: Mutex::new(None),
            vram_bytes: AtomicU64::new(0),
            active_audio_gen: AtomicU64::new(1),
            cached_audio: Mutex::new(VecDeque::new()),
        };
        let mut paths = Vec::new();
        let mut seens = Vec::new();
        for i in 0..MAX_CACHED_AUDIO {
            let p = dir.join(format!("S{i}.json"));
            std::fs::write(&p, format!("plan-{i}")).unwrap();
            let seen = Seen::of(&p);
            assert!(shared.cache_audio(1, format!("S{i}"), "k".into(), seen.clone(), &p, Arc::new(vec![[i as f32, 0.0]])));
            paths.push(p);
            seens.push(seen);
        }
        // Touch S0 so S1 becomes the least-recently-used entry.
        assert!(shared.take_cached_audio("S0", "k", &seens[0], &paths[0]).is_some());
        let p_new = dir.join("S_new.json");
        std::fs::write(&p_new, "plan-new").unwrap();
        let seen_new = Seen::of(&p_new);
        assert!(shared.cache_audio(1, "S_new".into(), "k".into(), seen_new.clone(), &p_new, Arc::new(vec![[99.0, 0.0]])));
        assert_eq!(shared.cached_audio.lock().unwrap().len(), MAX_CACHED_AUDIO);
        assert!(shared.take_cached_audio("S0", "k", &seens[0], &paths[0]).is_some());
        assert!(shared.take_cached_audio("S1", "k", &seens[1], &paths[1]).is_none());
        assert!(shared.take_cached_audio("S_new", "k", &seen_new, &p_new).is_some());

        // Rewriting a plan file with the same plan_key must invalidate cached PCM and refuse stale stage stamps.
        std::fs::write(&paths[0], "plan-0-rewritten-with-new-audio").unwrap();
        let rewritten_seen = Seen::of(&paths[0]);
        assert!(shared.take_cached_audio("S0", "k", &seens[0], &paths[0]).is_none());
        assert!(shared.take_cached_audio("S0", "k", &rewritten_seen, &paths[0]).is_none());
        assert!(!shared.cache_audio(1, "S0".into(), "k".into(), seens[0].clone(), &paths[0], Arc::new(vec![[0.5, 0.0]])));

        // An obsolete audio mixer generation cannot overwrite the cache.
        shared.active_audio_gen.store(2, Ordering::Release);
        assert!(!shared.cache_audio(1, "S0".into(), "k".into(), rewritten_seen.clone(), &paths[0], Arc::new(vec![[1.0, 0.0]])));
        assert!(shared.take_cached_audio("S0", "k", &rewritten_seen, &paths[0]).is_none());
        assert!(shared.cache_audio(2, "S0".into(), "k".into(), rewritten_seen.clone(), &paths[0], Arc::new(vec![[2.0, 0.0]])));
        assert_eq!(shared.take_cached_audio("S0", "k", &rewritten_seen, &paths[0]).unwrap()[0][0], 2.0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
