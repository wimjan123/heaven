//! Background render worker driving `heaven_play::Session` + `heaven_render::Readbacks`
//! and pushing rendered RGBA8 frames directly to Rune's `NativeSurface`.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_game::sound;
use heaven_gpu::Gpu;
use heaven_play::{Host, Session, Shot};
use heaven_render::{Frame, Readbacks};
use heaven_scene::Atlas;
use rune::Waker;
use rune::native_surface::{ByteFrame, ColorInfo, Format, NativeSurface};

use crate::model::{Adjustment, CameraPose, CutSummary, PlanSummary, Preview, ShotInfo, camera_jumped};

const MAX_SIZE: [u32; 2] = [1920, 1080];
const READBACK_SLOTS: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct DrawRequest {
    pub generation: u64,
    pub frame: u32,
    pub camera: Adjustment,
    pub still: bool,
    pub quality: Preview,
}

#[derive(Clone, Debug)]
pub enum RenderEvent {
    Progress { generation: u64, text: String },
    Ready { generation: u64, plan: PlanSummary, audio: Option<Arc<Vec<[f32; 2]>>>, audio_error: Option<String> },
    Frame { generation: u64, request: DrawRequest, shot: ShotInfo, pixels: Arc<[u8]> },
    Failed { generation: u64, message: String },
}

/// Abstract backend so the Rune UI can be driven both by the real GPU worker and by headless tests.
pub trait RenderBackend {
    fn open_scene(&mut self, generation: u64, scene: &str);
    fn request_draw(&mut self, req: DrawRequest);
    fn drain_events(&mut self) -> Vec<RenderEvent>;
    fn set_waker(&mut self, waker: Waker);
    fn shutdown(&mut self);
}

#[derive(Default)]
struct Mailbox {
    open: Option<(u64, String)>,
    draw: Option<DrawRequest>,
    quit: bool,
}

struct SharedWorker {
    mailbox: Mutex<Mailbox>,
    wake_worker: Condvar,
    events: Mutex<VecDeque<RenderEvent>>,
    waker: Mutex<Option<Waker>>,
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

fn worker_main(host: Host, surface: NativeSurface, prepare_scene: Vec<String>, shared: Arc<SharedWorker>) {
    let mut session: Option<Session> = None;
    let mut atlas: Option<Atlas> = None;
    let mut active_scene: Option<String> = None;
    let mut active_gen: u64 = 0;
    let mut frame_buf = Frame::default();
    let mut previous_at: Option<f64> = None;
    let mut last_camera = None;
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
            active_scene = None;
            previous_at = None;
            last_camera = None;
            if let Some((program, args)) = prepare_scene.split_first() {
                shared.push_event(RenderEvent::Progress { generation, text: "De bewegingen en de tijdlijn voorbereiden…".into() });
                match std::process::Command::new(program).args(args).arg(&scene).current_dir(&host.root).output() {
                    Ok(out) if out.status.success() => {}
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let message = if stderr.is_empty() { format!("Voorbereiden van {scene} mislukt (exit {}).", out.status) } else { stderr };
                        shared.push_event(RenderEvent::Failed { generation, message });
                        continue;
                    }
                    Err(why) => {
                        shared.push_event(RenderEvent::Failed { generation, message: format!("Kan {program} niet starten: {why}") });
                        continue;
                    }
                }
            }
            shared.push_event(RenderEvent::Progress { generation, text: "Scène en geluid laden. De eerste keer kan dit enkele minuten duren.".into() });
            match open_scene_on_session(&host, &mut session, &mut atlas, &scene) {
                Ok((plan, audio, audio_error)) => {
                    active_scene = Some(scene);
                    shared.push_event(RenderEvent::Ready { generation, plan, audio, audio_error });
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
            match draw_one(sess, atlas_ref, scene, &req, &mut frame_buf, &mut previous_at, &mut last_camera) {
                Ok((shot, pixels)) => {
                    let seq = surface_seq.fetch_add(1, Ordering::Relaxed);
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
                    shared.push_event(RenderEvent::Frame { generation: req.generation, request: req, shot, pixels });
                }
                Err(why) => {
                    shared.push_event(RenderEvent::Failed { generation: req.generation, message: format!("{why:#}") });
                }
            }
        }
    }
}

fn open_scene_on_session(
    host: &Host,
    session: &mut Option<Session>,
    atlas: &mut Option<Atlas>,
    scene: &str,
) -> Result<(PlanSummary, Option<Arc<Vec<[f32; 2]>>>, Option<String>)> {
    if session.is_none() {
        let (size, settle) = Preview::Fast.settings();
        let shot = Shot { size, settle, asked: true, sized: true, times: false, out: None };
        *session = Some(Session::new_with_sharpest(host, Gpu::new(None)?, &shot, 1024)?);
    }
    if atlas.is_none() {
        *atlas = Some(Atlas::open(&host.root.join("BuildData"))?);
    }
    let sess = session.as_mut().context("missing render session")?;
    let open = sess.stage(scene)?;
    if open.renderer.readbacks.available() + open.renderer.readbacks.pending() < READBACK_SLOTS {
        open.renderer.readbacks = Readbacks::new(open.gpu, MAX_SIZE, READBACK_SLOTS)?;
    }
    let plan_path = host.root.join(format!("Saved/Scenes/{scene}/plan.json"));
    let mut summary = PlanSummary::read_file(&plan_path)?;
    ensure!(summary.key == open.stage.plan.key(), "Het scèneplan is veranderd. Open de scène opnieuw.");
    summary.cuts = detect_camera_cuts(&open.stage.plan);
    let duration = f64::from(open.stage.plan.frames()) / open.stage.plan.fps();
    let (audio, audio_error) = match sound::film(&open.stage.plan, 0.0..duration) {
        Ok(samples) => (Some(Arc::new(samples)), None),
        Err(why) => (None, Some(format!("{why:#}"))),
    };
    Ok((summary, audio, audio_error))
}

/// Scan the planned camera strip to find every camera cut and directed/first-person transition.
fn detect_camera_cuts(plan: &heaven_scene::plan::Plan) -> Vec<CutSummary> {
    let fps = plan.fps();
    let frames = plan.frames();
    let mut cuts = Vec::new();
    let mut prev_view: Option<heaven_scene::plan::View> = None;
    let mut prev_directed: Option<bool> = None;
    let mut prev_place: Option<String> = None;
    for frame in 0..frames {
        let at = f64::from(frame) / fps;
        let directed = plan.directs(at);
        let place = plan.place_at(at);
        let view = plan.at(at).view;
        let is_cut = frame == 0
            || prev_directed != Some(directed)
            || prev_place.as_deref() != Some(place)
            || match (prev_view.as_ref(), view.as_ref()) {
                (Some(prev), Some(curr)) => curr.cuts(prev),
                (None, Some(_)) | (Some(_), None) => true,
                (None, None) => false,
            };
        if is_cut {
            cuts.push(CutSummary { frame, directed, fov: view.as_ref().map_or(0.0, |v| v.fov) });
        }
        prev_view = view;
        prev_directed = Some(directed);
        if prev_place.as_deref() != Some(place) {
            prev_place = Some(place.to_string());
        }
    }
    cuts
}

fn draw_one(
    session: &mut Session,
    atlas: &Atlas,
    scene: &str,
    req: &DrawRequest,
    frame: &mut Frame,
    previous_at: &mut Option<f64>,
    last_camera: &mut Option<heaven_render::Camera>,
) -> Result<(ShotInfo, Arc<[u8]>)> {
    let mut open = session.stage(scene)?;
    let (fps, frames) = (open.stage.plan.fps(), open.stage.plan.frames());
    ensure!(req.frame < frames, "frame {} outside {scene}", req.frame);
    let (size, settle) = req.quality.settings();
    let resized = size != open.renderer.size();
    let changed = resized || settle != open.renderer.settle;
    if resized {
        open.gpu.idle();
        open.renderer.resize(open.gpu, size)?;
    }
    open.renderer.settle = settle;
    let at = f64::from(req.frame) / fps;
    let delta = previous_at.map_or(0.0, |before| at - before);
    let first = previous_at.is_none();
    *previous_at = Some(at);
    let plan = &open.stage.plan;
    open.stage.alone = !plan.directs(at);
    open.stage.lens = if !open.stage.alone && req.camera.offset() != Vec3::ZERO {
        plan.at(at).view.map(|view| {
            let turn = view.turn * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
            let eye = view.at + turn * req.camera.offset();
            atlas.across(plan.place_at(at), plan.place_at(0.0)).map_or(eye, |axes| axes.point(eye))
        })
    } else {
        None
    };
    open.stage.frame(at, frame);
    frame.words.clear();
    let original = frame.camera;
    frame.camera = req.camera.apply(original);
    let jumped = camera_jumped(*last_camera, frame.camera);
    let cut = first || changed || !(0.0..=0.15).contains(&delta) || jumped;
    frame.cut |= cut;
    *last_camera = Some(frame.camera);
    open.weather(at, if cut { 0.0 } else { delta as f32 }, frame)?;

    let draws = if req.still { if frame.cut { 8 } else { 4 } } else { 1 };
    for draw_index in 0..draws {
        frame.readbacks.clear();
        if draw_index + 1 == draws {
            frame.readbacks.push(None);
        }
        open.renderer.draw(open.gpu, frame)?;
        frame.cut = false;
    }
    frame.readbacks.clear();
    let readback = open.renderer.readbacks.take_wait(open.gpu)?.context("missing regie readback")?;
    let expected = (size[0] as usize) * (size[1] as usize) * 4;
    ensure!(readback.pixels().len() == expected, "readback size mismatch");
    let pixels: Arc<[u8]> = Arc::from(readback.pixels());
    open.renderer.readbacks.recycle(readback);

    let shot = ShotInfo {
        frame: req.frame,
        size,
        place: open.stage.plan.place_at(at).to_string(),
        original: CameraPose::from_camera(original),
        view: CameraPose::from_camera(frame.camera),
    };
    Ok((shot, pixels))
}
