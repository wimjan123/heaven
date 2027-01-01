//! Application state, scene lifecycle, playback clock, and render event dispatch.

mod camera;
mod input;
mod mocap;
mod notes;
mod review;

pub use input::{fit_16_9, key_letter};

use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use heaven_scene::Studio;
use rune::native_surface::NativeSurface;
use rune::{Mods, TextEdit, Tx, Waker};

use crate::{
    audio::AudioPlayer,
    engine::{DrawRequest, RenderBackend, RenderEvent},
    fixes::{FIX_STORE_FILE, FixEntry, FixStore, read_fix_store},
    mocap::{
        Mocap,
        body::Moves,
        store::{self, Take, Track},
    },
    model::{Adjustment, Config, FixReply, Note, PlanSummary, Preview, SceneInfo, ShotInfo, read_notes},
};

pub const PLAYBACK_RATES: [f32; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Feedback,
    Camera,
    Mocap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedbackView {
    #[default]
    Notes,
    Fixes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixesScope {
    #[default]
    All,
    Scene,
}

#[derive(Clone, Debug)]
pub struct PendingFixJump {
    pub fix_id: String,
    pub reply: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMenu {
    Scene,
    Quality,
    Rate,
    Beat,
    Performer,
}

/// What the big picture shows while somebody records motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MocapView {
    Scene,
    /// Her alone and whole, before a plain background.
    #[default]
    Studio,
    Camera,
}

/// The backgrounds of the studio, as somebody sees them, and the way that he looks at her there.
pub const BACKDROPS: [(&str, [u8; 3]); 4] = [("Zwart", [0, 0, 0]), ("Grijs", [104, 108, 114]), ("Wit", [255, 255, 255]), ("Groen", [0, 160, 70])];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioView {
    /// One of [`BACKDROPS`].
    pub color: usize,
    pub around: f32,
    pub above: f32,
    pub away: f32,
}

impl Default for StudioView {
    fn default() -> Self {
        let own = Studio::of("");
        Self { color: 1, around: own.around, above: own.above, away: own.away }
    }
}

/// A recording that plays on its character.
pub struct Replay {
    pub id: String,
    begin: u32,
    end: u32,
    track: Option<Track>,
    moves: Option<Moves>,
    solved: Option<Arc<heaven_clip::Seen>>,
}

#[derive(Clone, Debug)]
pub struct PendingNote {
    pub start: u32,
    pub end: u32,
    pub camera: Adjustment,
    pub area: Option<[f32; 4]>,
    pub reply_to: Option<FixReply>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measuring {
    pub frame: u32,
    pub camera: Adjustment,
    pub at: [f32; 2],
}

/// Something that was asked about the camera while the picture that it counts from was still on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Waiting {
    Step(Adjustment),
    Still,
    Focus([f32; 2]),
}

pub struct RegieApp {
    pub root: PathBuf,
    pub folder: PathBuf,
    pub game: String,
    pub film_command: String,
    pub scenes: Vec<SceneInfo>,
    pub scene_index: usize,
    pub book: BTreeMap<String, Vec<Note>>,
    pub deleted: Vec<Vec<(usize, Note)>>,
    pub active_note_id: Option<String>,
    pub select_mode: bool,
    pub selected_notes: HashSet<String>,
    pub selection_anchor: Option<String>,
    pub feedback_view: FeedbackView,
    pub fixes: Vec<FixEntry>,
    pub fix_store: FixStore,
    pub active_fix_id: Option<String>,
    pub fixes_scope: FixesScope,
    pub show_handled_fixes: bool,
    pub pending_fix_jump: Option<PendingFixJump>,
    pub editor: TextEdit,
    pub last_editor_text: String,

    pub surface: NativeSurface,
    pub backend: Box<dyn RenderBackend>,
    pub audio: AudioPlayer,
    pub generation: u64,

    pub plan: Option<PlanSummary>,
    pub view: Option<ShotInfo>,
    pub last_pixels: Option<Arc<[u8]>>,
    pub displayed_camera: Adjustment,
    /// Somebody in the picture has a face that is performed.
    displayed_face: bool,
    /// Whether `last_pixels` came from a fully settled frame (not an interactive or mid-refinement draw).
    pub displayed_settled: bool,
    pub loading_message: String,
    pub status: String,
    pub dirty: bool,
    pub audio_available: bool,
    pub audio_pending: bool,
    pub audio_tip: String,

    pub frame: u32,
    pub quality: Preview,
    pub playing: bool,
    pub autoplay: bool,
    pub continuous: bool,
    pub looping: bool,
    pub muted: bool,
    pub rate_index: usize,
    pub play_origin_frame: u32,
    pub play_origin_clock: f64,
    pub clock_now: f64,
    pub in_flight: bool,
    pub queued_draw: Option<DrawRequest>,

    pub tab: SidebarTab,
    /// What was changed about the camera, for each shot by its first frame. A shot that is not in here is as it was staged.
    pub cameras: BTreeMap<u32, Adjustment>,
    /// A point in the picture that the lens has to be sharp at, while the worker finds out how far away that is.
    pub measuring: Option<Measuring>,
    pub waiting: Vec<Waiting>,
    pub show_original: bool,
    pub speed_exp: i32,
    pub held_keys: HashSet<char>,
    pub live_mods: Mods,
    pub flight_last_clock: Option<f64>,
    pub refine_due: Option<f64>,
    pub settle_left: u8,
    /// Whether we are currently receiving progressive refinement draws toward a settled frame.
    settling: bool,

    pub ranging_armed: bool,
    pub active_area: Option<[f32; 4]>,
    pub monitor_drag: Option<MonitorDrag>,
    around_drag: Option<[f32; 2]>,
    pub timeline_left: f32,
    pub timeline_length: f32,
    pub timeline_drag: Option<TimelineDrag>,
    pub pending_note: Option<PendingNote>,
    pub open_menu: Option<OpenMenu>,
    pub last_clipboard: Option<String>,

    pub mocap: Mocap,
    pub mocap_view: MocapView,
    pub studio: StudioView,
    /// Who of the cast has the live face.
    pub performer: Option<String>,
    /// The live face is on her in the picture.
    pub live: bool,
    /// And so is the body, as far as the camera sees it.
    pub live_body: bool,
    /// She walks along, and does not stay on her spot.
    pub live_steps: bool,
    /// Shows a recording as it was live, also when somebody solved it.
    pub rough: bool,
    /// The scene plays while somebody records.
    pub along: bool,
    pub takes: Vec<Take>,
    pub active_take: Option<String>,
    pub take_editor: TextEdit,
    pub phone_editor: TextEdit,
    pub replay: Option<Replay>,
    /// Another recording was picked, and what one can do with it may lie below the edge of the panel.
    picked: bool,
    /// When the face came in that the last picture was asked with.
    drawn_face: f64,
    /// The same for what the panel shows, and when it did.
    shown_mocap: (f64, f64),
    /// Whether the scene plays along with this recording, and the frame that it ends at.
    recorded: (bool, u32),
}

#[derive(Clone, Copy, Debug)]
pub struct MonitorDrag {
    pub camera_mode: bool,
    pub truck: bool,
    pub dragged: bool,
    /// A click without a drag makes the lens sharp there.
    pub focuses: bool,
    pub start_x: f32,
    pub start_y: f32,
    pub last_x: f32,
    pub last_y: f32,
    pub previous_area: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug)]
pub struct TimelineDrag {
    pub first_frame: u32,
    pub ranging: bool,
}

impl RegieApp {
    pub fn new(
        root: PathBuf,
        folder: PathBuf,
        config: Config,
        surface: NativeSurface,
        backend: Box<dyn RenderBackend>,
        audio: AudioPlayer,
    ) -> anyhow::Result<Self> {
        let mut book = BTreeMap::new();
        for scene in &config.scenes {
            book.insert(scene.name.clone(), read_notes(&folder.join(format!("{}.json", scene.name)))?);
        }
        let fix_store = read_fix_store(&folder.join(FIX_STORE_FILE))?;
        let scene_index = config.initial.as_deref().and_then(|name| config.scenes.iter().position(|s| s.name == name)).unwrap_or(0);
        let initial_name = config.scenes.get(scene_index).map(|s| s.name.clone()).unwrap_or_default();
        let audio_available = audio.is_available();
        let audio_tip = audio.device_error().unwrap_or("Geluid aan of uit").to_string();

        let mut app = Self {
            root,
            folder,
            game: config.game,
            film_command: config.film_command,
            scenes: config.scenes,
            scene_index,
            book,
            deleted: Vec::new(),
            active_note_id: None,
            select_mode: false,
            selected_notes: HashSet::new(),
            selection_anchor: None,
            feedback_view: FeedbackView::Notes,
            fixes: Vec::new(),
            fix_store,
            active_fix_id: None,
            fixes_scope: FixesScope::All,
            show_handled_fixes: false,
            pending_fix_jump: None,
            editor: TextEdit::default(),
            last_editor_text: String::new(),
            surface,
            backend,
            audio,
            generation: 0,
            plan: None,
            view: None,
            last_pixels: None,
            displayed_camera: Adjustment::default(),
            displayed_face: false,
            displayed_settled: false,
            loading_message: format!("{initial_name} wordt voorbereid…"),
            status: "Scène laden…".into(),
            dirty: false,
            audio_available,
            audio_pending: false,
            audio_tip,
            frame: 0,
            quality: Preview::Fast,
            playing: false,
            autoplay: false,
            continuous: false,
            looping: false,
            muted: false,
            rate_index: 2,
            play_origin_frame: 0,
            play_origin_clock: 0.0,
            clock_now: 0.0,
            in_flight: false,
            queued_draw: None,
            tab: SidebarTab::Feedback,
            cameras: BTreeMap::new(),
            measuring: None,
            waiting: Vec::new(),
            show_original: false,
            speed_exp: 1,
            held_keys: HashSet::new(),
            live_mods: Mods::default(),
            flight_last_clock: None,
            refine_due: None,
            settle_left: 0,
            settling: false,
            ranging_armed: false,
            active_area: None,
            monitor_drag: None,
            around_drag: None,
            timeline_left: 0.0,
            timeline_length: 1.0,
            timeline_drag: None,
            pending_note: None,
            open_menu: None,
            last_clipboard: None,
            mocap: Mocap::new(store::home()),
            mocap_view: MocapView::default(),
            studio: StudioView::default(),
            performer: None,
            live: true,
            live_body: true,
            live_steps: true,
            rough: false,
            along: true,
            takes: Vec::new(),
            active_take: None,
            take_editor: TextEdit::default(),
            phone_editor: TextEdit::default(),
            replay: None,
            picked: false,
            drawn_face: 0.0,
            shown_mocap: (0.0, f64::NEG_INFINITY),
            recorded: (false, 0),
        };
        app.reload_fixes();
        app.open_current_scene();
        Ok(app)
    }

    pub fn setup(&mut self, waker: Waker) {
        self.surface.set_waker(waker.clone());
        self.mocap.set_waker(waker.clone());
        self.backend.set_waker(waker);
    }

    pub fn scene_name(&self) -> &str {
        self.scenes.get(self.scene_index).map_or("", |s| s.name.as_str())
    }

    pub fn entries(&self) -> &[Note] {
        self.book.get(self.scene_name()).map_or(&[], Vec::as_slice)
    }

    pub fn active_note(&self) -> Option<&Note> {
        let id = self.active_note_id.as_deref()?;
        self.entries().iter().find(|n| n.id == id)
    }

    pub fn speed_mps(&self) -> f32 {
        2.0_f32.powi(self.speed_exp)
    }

    pub fn playback_rate(&self) -> f32 {
        PLAYBACK_RATES[self.rate_index]
    }

    /// Whether somebody may go elsewhere in the scene. Not while it plays for a recording.
    pub fn is_free(&self) -> bool {
        self.is_ready() && !self.mocap.is_busy()
    }

    pub fn is_ready(&self) -> bool {
        self.plan.is_some() && self.view.is_some() && self.pending_note.is_none()
    }

    pub fn current_line_text(&self) -> String {
        let Some(plan) = &self.plan else { return String::new() };
        let Some(beat) = plan.beats.iter().find(|b| b.start <= self.frame && self.frame < b.end) else {
            return "Overgang".into();
        };
        self.scenes.get(self.scene_index).and_then(|s| s.lines.get(&beat.id)).cloned().unwrap_or_else(|| beat.id.replace('_', " "))
    }

    pub fn prev_cut(&mut self) {
        let Some(plan) = &self.plan else { return };
        if let Some(cut) = plan.cuts.iter().rev().find(|c| c.frame < self.frame) {
            self.seek(cut.frame, true);
        }
    }

    pub fn next_cut(&mut self) {
        let Some(plan) = &self.plan else { return };
        if let Some(cut) = plan.cuts.iter().find(|c| c.frame > self.frame) {
            self.seek(cut.frame, true);
        }
    }

    pub fn current_cut_index(&self) -> Option<usize> {
        let plan = self.plan.as_ref()?;
        plan.cuts.iter().rposition(|c| c.frame <= self.frame)
    }

    pub fn current_beat_index(&self) -> Option<usize> {
        let plan = self.plan.as_ref()?;
        plan.beats.iter().position(|b| b.start <= self.frame && self.frame < b.end)
    }

    pub fn open_scene(&mut self, index: usize) {
        if index >= self.scenes.len() || self.mocap.is_busy() || !self.flush_notes() {
            return;
        }
        self.cancel_pending_fix_jump();
        self.scene_index = index;
        self.open_current_scene();
    }

    /// Reload both the current scene and the build's fix list from Git.
    pub fn reload_current_scene(&mut self) {
        if self.mocap.is_busy() {
            return;
        }
        // Reload keeps the same in-memory book, so a failed save needn't prevent a render retry.
        self.flush_notes();
        self.cancel_pending_fix_jump();
        self.reload_fixes();
        self.open_current_scene();
    }

    pub fn open_current_scene(&mut self) {
        self.finish_recording();
        self.stop_flight();
        self.stop_settle();
        self.pause(false);
        self.audio.clear();
        self.audio_pending = false;
        self.generation += 1;
        self.deleted.clear();
        self.clear_selection();
        self.pending_note = None;
        self.view = None;
        self.last_pixels = None;
        self.displayed_settled = false;
        self.plan = None;
        self.frame = 0;
        self.in_flight = false;
        self.queued_draw = None;
        self.monitor_drag = None;
        self.timeline_drag = None;
        self.open_menu = None;
        self.replay = None;
        self.performer = None;
        // Somebody who records goes on with that in the next scene.
        if self.tab != SidebarTab::Mocap {
            self.tab = SidebarTab::Feedback;
        }
        self.select_take(None);
        self.ranging_armed = false;
        self.cameras.clear();
        self.measuring = None;
        self.waiting.clear();
        self.show_original = false;
        if self.pending_fix_jump.is_none() {
            self.active_fix_id = None;
        }
        self.set_active_note(None);
        let name = self.scene_name().to_string();
        self.loading_message = format!("{name} wordt voorbereid…");
        if !self.dirty {
            self.status = "Scène laden…".into();
        }
        self.read_takes();
        self.backend.open_scene(self.generation, &name);
    }

    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.clock_now = now;
        // 1. Autosave new edits. Retry a failed save on the next edit or scene switch.
        let mut changed = self.sync_note_editor();
        if changed {
            self.persist();
        }

        // 2. Drain events from the background render worker.
        for event in self.backend.drain_events() {
            if self.handle_render_event(event, Some(tx)) {
                changed = true;
            }
        }

        // 2b. Take in what the phone and the camera sent.
        if self.poll_mocap(tx) {
            changed = true;
        }

        // 3. Advance continuous WASD / Q E flight.
        if !self.held_keys.is_empty() {
            if self.tab != SidebarTab::Camera || !self.is_ready() || self.editor.focused {
                self.stop_flight();
            } else {
                let dt = match self.flight_last_clock {
                    Some(prev) => (now - prev).clamp(0.0, 0.05) as f32,
                    None => 0.016,
                };
                self.flight_last_clock = Some(now);
                if dt > 0.0 && self.step_flight(dt) {
                    changed = true;
                }
                tx.wake_after(Duration::from_millis(16));
            }
        }

        // 4. Fire idle progressive refine after camera drag/flight stops.
        if let Some(due) = self.refine_due {
            if now >= due {
                self.refine_due = None;
                if self.plan.is_some()
                    && !self.playing
                    && self.pending_note.is_none()
                    && self.held_keys.is_empty()
                    && self.monitor_drag.is_none()
                    && self.timeline_drag.is_none()
                {
                    self.settling = true;
                    if !self.in_flight {
                        self.settle_left = 3;
                        self.send_draw(self.frame, false);
                    } else {
                        self.settle_left = 4;
                    }
                }
            } else {
                tx.wake_after(Duration::from_secs_f64((due - now).max(0.005)));
            }
        }

        // 5. Advance playback clock.
        if self.playing {
            if self.tick_playback(now) {
                changed = true;
            }
            if self.playing {
                tx.wake_after(Duration::from_millis(10));
            }
        }

        changed
    }

    /// Block until the initial scene finishes loading and renders its settled first frame (for headless captures).
    pub fn wait_for_initial_frame(&mut self, timeout: Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            let mut failed = false;
            for event in self.backend.drain_events() {
                if matches!(event, RenderEvent::Failed { .. }) {
                    failed = true;
                }
                self.handle_render_event(event, None);
            }
            if failed || (self.view.is_some() && !self.in_flight && self.queued_draw.is_none() && self.settle_left == 0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn handle_render_event(&mut self, event: RenderEvent, mut tx: Option<&mut Tx>) -> bool {
        match event {
            RenderEvent::Progress { generation, text } => {
                if generation != self.generation || self.plan.is_some() {
                    return false;
                }
                self.loading_message = format!("{}\n\n{text}", self.scene_name());
                true
            }
            RenderEvent::Ready { generation, plan, audio, audio_error, audio_pending } => {
                if generation != self.generation {
                    return false;
                }
                self.timeline_left = 0.0;
                self.timeline_length = plan.frames.max(1) as f32;
                self.performer = self.performer.take().filter(|it| plan.people.contains(it)).or_else(|| plan.people.first().cloned());
                self.plan = Some(plan);
                self.audio_pending = audio_pending;
                if let Some(samples) = audio
                    && self.audio.is_available()
                {
                    self.audio.set_track(samples);
                    self.audio_available = true;
                    self.audio_tip = "Geluid aan of uit".into();
                } else if audio_pending {
                    self.audio.clear();
                    self.audio_available = false;
                    self.audio_tip = "Geluid laden…".into();
                } else {
                    self.audio.clear();
                    self.audio_available = false;
                    self.audio_tip =
                        audio_error.or_else(|| self.audio.device_error().map(ToString::to_string)).unwrap_or_else(|| "Geluid niet beschikbaar".into());
                }
                self.frame = 0;
                self.draw_fix_or_start(tx);
                true
            }
            RenderEvent::AudioReady { generation, audio, audio_error } => {
                if generation != self.generation {
                    return false;
                }
                self.audio_pending = false;
                if let Some(samples) = audio
                    && self.audio.is_available()
                {
                    self.audio.set_track(samples);
                    self.audio_available = true;
                    self.audio_tip = "Geluid aan of uit".into();
                    if self.playing
                        && let Some(plan) = &self.plan
                    {
                        let fps = plan.fps.max(1) as f64;
                        self.audio.set_rate(self.playback_rate());
                        self.audio.set_muted(self.muted);
                        self.audio.seek_seconds(f64::from(self.frame) / fps);
                        self.audio.set_playing(true);
                    }
                    if self.view.is_some() && self.status == "Geluid niet beschikbaar" {
                        self.status = if !self.entries().is_empty() { "Lokaal opgeslagen".into() } else { "Klaar".into() };
                    }
                } else {
                    self.audio.clear();
                    self.audio_available = false;
                    self.audio_tip =
                        audio_error.or_else(|| self.audio.device_error().map(ToString::to_string)).unwrap_or_else(|| "Geluid niet beschikbaar".into());
                }
                true
            }
            RenderEvent::Frame { generation, request, shot, pixels, distance, more_settle } => {
                if generation != self.generation {
                    return false;
                }
                self.in_flight = false;
                if let Some(next) = self.queued_draw.take() {
                    self.dispatch_draw(next);
                }
                if self.plan.is_none() || request.quality != self.quality {
                    return false;
                }
                if self.playing {
                    self.show_time(shot.frame);
                } else {
                    // Only somebody who drags along the timeline looks at another frame than the one that is asked for.
                    if shot.frame != self.frame && self.timeline_drag.is_none() {
                        return false;
                    }
                    let dragging = self.timeline_drag.is_some()
                        || self.monitor_drag.is_some()
                        || self.refine_due.is_some()
                        || self.settle_left > 0
                        || !self.held_keys.is_empty();
                    let current = self.frame == shot.frame && self.active_camera() == request.camera;
                    if !current && (self.pending_note.is_some() || !dragging) {
                        return false;
                    }
                }
                if self.view.is_none() && !self.dirty {
                    self.status = if !self.audio_available && !self.audio_pending {
                        "Geluid niet beschikbaar".into()
                    } else if !self.entries().is_empty() {
                        "Lokaal opgeslagen".into()
                    } else {
                        "Klaar".into()
                    };
                }
                let shot_frame = shot.frame;
                self.loading_message.clear();
                self.view = Some(shot);
                self.last_pixels = Some(pixels);
                self.displayed_camera = request.camera;
                self.displayed_face = request.live.is_some();
                if request.still {
                    if more_settle > 0 {
                        self.displayed_settled = false;
                        self.settling = true;
                        self.settle_left = more_settle;
                    } else {
                        self.displayed_settled = true;
                        self.settling = false;
                        self.settle_left = 0;
                    }
                } else if self.settling && self.settle_left == 0 && more_settle == 0 {
                    self.displayed_settled = true;
                    self.settling = false;
                } else {
                    self.displayed_settled = false;
                }
                if let Some(distance) = distance {
                    self.focus_at(&request, distance);
                }
                self.catch_up();

                if self.displayed_settled
                    && let Some(pending) = self.pending_note.as_ref()
                    && shot_frame == pending.start
                    && request.camera == pending.camera
                    && request.live.is_none()
                    && let Some(tx) = tx.as_deref_mut()
                {
                    self.commit_pending_note(tx);
                }
                if self.autoplay && self.pending_note.is_none() {
                    self.autoplay = false;
                    self.stop_settle();
                    if let Some(tx) = tx {
                        self.toggle_play(tx);
                    }
                } else if self.settle_left > 0 {
                    if !self.playing && self.held_keys.is_empty() && self.monitor_drag.is_none() && self.timeline_drag.is_none() {
                        if !self.in_flight && self.queued_draw.is_none() {
                            self.settle_left -= 1;
                            self.send_draw(self.frame, false);
                        }
                    } else {
                        self.stop_settle();
                    }
                }
                true
            }
            RenderEvent::Failed { generation, message } => {
                if generation != self.generation {
                    return false;
                }
                self.stop_flight();
                self.stop_settle();
                self.pause(false);
                self.autoplay = false;
                self.in_flight = false;
                self.queued_draw = None;
                self.pending_note = None;
                self.cancel_pending_fix_jump();
                self.plan = None;
                self.view = None;
                self.last_pixels = None;
                self.displayed_settled = false;
                let tail_start = message.char_indices().rev().nth(499).map_or(0, |(idx, _)| idx);
                let tail = &message[tail_start..];
                self.loading_message = format!("De scène kon niet worden getoond. Probeer opnieuw met de herlaadknop.\n\n{tail}");
                self.status = "Laden mislukt".into();
                true
            }
        }
    }

    pub fn send_draw(&mut self, frame: u32, still: bool) {
        if still {
            self.stop_settle();
        }
        let camera = self.camera_at(frame);
        // The point is only where it was in the picture that somebody clicked in.
        self.measuring = self.measuring.filter(|it| it.frame == frame && it.camera == camera);
        let measure = self.measuring.map(|it| it.at);
        let req = DrawRequest {
            generation: self.generation,
            frame,
            camera,
            still,
            quality: self.quality,
            measure,
            live: self.live_at(frame),
            studio: self.studio_now(),
        };
        if self.in_flight {
            self.queued_draw = Some(req);
        } else {
            self.dispatch_draw(req);
        }
    }

    fn dispatch_draw(&mut self, req: DrawRequest) {
        self.in_flight = true;
        self.backend.request_draw(req);
    }

    pub fn show_time(&mut self, frame: u32) {
        let Some(plan) = &self.plan else { return };
        let to = frame.min(plan.frames.saturating_sub(1));
        if self.shot_start(to) != self.shot_start(self.frame) {
            self.waiting.clear();
        }
        self.frame = to;
        let f = self.frame as f32;
        if f < self.timeline_left || f >= self.timeline_left + self.timeline_length {
            let max_left = (plan.frames as f32 - self.timeline_length).max(0.0);
            self.timeline_left = (f - self.timeline_length * 0.25).clamp(0.0, max_left);
        }
        self.active_area = self.active_note().filter(|n| n.start <= self.frame && self.frame <= n.end).and_then(|n| n.area);
    }

    pub fn set_frame(&mut self, frame: u32, still: bool) {
        self.show_time(frame);
        self.send_draw(self.frame, still);
    }

    pub fn seek(&mut self, frame: u32, still: bool) {
        self.cancel_pending_note();
        self.stop_flight();
        self.stop_settle();
        self.waiting.clear();
        self.replay = None;
        self.pause(false);
        if let Some(note) = self.active_note()
            && (frame < note.start || frame > note.end)
        {
            self.set_active_note(None);
        }
        self.set_frame(frame, still);
    }

    pub fn set_quality(&mut self, quality: Preview) {
        self.open_menu = None;
        if self.quality == quality || self.mocap.is_busy() {
            return;
        }
        self.quality = quality;
        if self.plan.is_none() {
            return;
        }
        self.stop_settle();
        if self.playing {
            self.autoplay = true;
            self.pause(false);
        }
        self.view = None;
        self.displayed_settled = false;
        if !self.dirty {
            self.status = "Kwaliteit aanpassen…".into();
        }
        self.send_draw(self.frame, true);
    }

    pub fn limits(&self) -> (u32, u32) {
        let last = self.plan.as_ref().map_or(0, |p| p.frames.saturating_sub(1));
        if let Some(replay) = &self.replay {
            return (replay.begin.min(last), replay.end.min(last));
        }
        if self.looping
            && let Some(note) = self.active_note()
            && note.start < note.end
            && note.end <= last
        {
            return (note.start, note.end);
        }
        (0, last)
    }

    pub fn toggle_play(&mut self, tx: &mut Tx) {
        if self.playing {
            self.pause(true);
            return;
        }
        self.cancel_pending_note();
        let Some(plan) = &self.plan else { return };
        let fps = plan.fps.max(1) as f64;
        let (start, end) = self.limits();
        if self.frame < start || self.frame >= end {
            self.set_frame(start, false);
        }
        self.stop_settle();
        self.measuring = None;
        self.waiting.clear();
        self.playing = true;
        self.play_origin_frame = self.frame;
        self.play_origin_clock = self.clock_now;
        self.audio.set_rate(self.playback_rate());
        self.audio.set_muted(self.muted);
        self.audio.seek_seconds(f64::from(self.frame) / fps);
        if self.audio_available {
            self.audio.set_playing(true);
        }
        tx.wake_after(Duration::from_millis(10));
    }

    pub fn pause(&mut self, refine: bool) {
        if self.playing {
            self.playing = false;
            self.audio.set_playing(false);
            if refine && let Some(v) = &self.view {
                self.set_frame(v.frame, true);
            }
        }
    }

    fn tick_playback(&mut self, now: f64) -> bool {
        let Some(plan) = &self.plan else { return false };
        let fps = plan.fps.max(1) as f64;
        let rate = f64::from(self.playback_rate());
        // Sync against audio sample clock when audio is active.
        if let Some(audio_sec) = self.audio.position_seconds() {
            let audio_frame = (audio_sec * fps).round();
            let est = f64::from(self.play_origin_frame) + (now - self.play_origin_clock) * fps * rate;
            if (audio_frame - est).abs() > 2.0 {
                self.play_origin_frame = audio_frame.max(0.0) as u32;
                self.play_origin_clock = now;
            }
        }
        let target = self.play_origin_frame + ((now - self.play_origin_clock).max(0.0) * fps * rate) as u32;
        let (start, end) = self.limits();
        if target > end {
            self.pause(false);
            if self.looping && !self.mocap.is_busy() {
                self.set_frame(start, false);
                self.playing = true;
                self.play_origin_frame = start;
                self.play_origin_clock = now;
                self.audio.seek_seconds(f64::from(start) / fps);
                if self.audio_available {
                    self.audio.set_playing(true);
                }
            } else if self.continuous && self.replay.is_none() && !self.mocap.is_busy() && self.scene_index + 1 < self.scenes.len() {
                self.autoplay = true;
                self.open_scene(self.scene_index + 1);
            } else {
                self.set_frame(end, true);
                self.replay = None;
            }
            return true;
        }
        if (target > self.frame || self.camera_at(target) != self.displayed_camera) && !self.in_flight {
            self.send_draw(target, false);
            return true;
        }
        false
    }

    pub fn set_rate(&mut self, index: usize, tx: &mut Tx) {
        self.open_menu = None;
        if index >= PLAYBACK_RATES.len() {
            return;
        }
        self.rate_index = index;
        if self.playing {
            self.pause(false);
            self.toggle_play(tx);
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.audio.set_muted(self.muted);
    }

    pub fn set_tab(&mut self, tab: SidebarTab) {
        self.stop_flight();
        self.monitor_drag = None;
        self.finish_recording();
        let faces = self.tab == SidebarTab::Mocap && tab != self.tab;
        if self.replay.is_some() {
            self.pause(false);
        }
        self.tab = tab;
        self.ranging_armed = false;
        if tab == SidebarTab::Mocap {
            self.cancel_pending_note();
            self.cancel_pending_fix_jump();
            self.open_mocap();
            // The studio is another picture than the scene that was there.
            self.show_studio();
        } else if faces {
            // She has her own face again.
            self.replay = None;
            if self.plan.is_some() && !self.playing {
                self.send_draw(self.frame, true);
            }
        }
    }

    fn leave_mocap(&mut self) {
        if self.tab == SidebarTab::Mocap {
            self.set_tab(SidebarTab::Feedback);
        }
    }

    pub fn stop_settle(&mut self) {
        self.refine_due = None;
        self.settle_left = 0;
        self.settling = false;
    }

    pub(super) fn schedule_refine(&mut self, tx: Option<&mut Tx>) {
        self.settle_left = 0;
        self.settling = false;
        self.refine_due = Some(self.clock_now + 0.12);
        if let Some(tx) = tx {
            tx.wake_after(Duration::from_millis(125));
        }
    }
}
