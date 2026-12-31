//! Application state, playback clock, free-fly WASD camera, area/range hatching, and notes CRUD.

use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use glam::Vec3;
use heaven_scene::{Acted, Studio, Watched};
use rune::native_surface::NativeSurface;
use rune::{ClipboardContent, Drag, Key, KeyEvent, Mods, Phase, PointerButton, TextEdit, Tx, Waker, WheelEvent};

use crate::{
    audio::AudioPlayer,
    engine::{DrawRequest, Live, LiveFace, RenderBackend, RenderEvent},
    fixes::{FIX_STORE_FILE, FixEntry, FixStatus, FixStore, load_git_fixes, parse_pasted_fixes, read_fix_store, save_fix_store},
    mocap::{
        Mocap, News, Piece, Sample,
        body::Moves,
        store::{self, Take, Track},
    },
    model::{
        Adjustment, CameraPose, Config, FixReply, Note, PlanSummary, Preview, SceneInfo, ShotInfo, Stand, export_bundle, make_note, read_notes,
        save_annotated_png, save_notes, world_up,
    },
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

    pub fn active_camera(&self) -> Adjustment {
        self.camera_at(self.frame)
    }

    /// The camera that a frame is shown with.
    fn camera_at(&self, frame: u32) -> Adjustment {
        if self.show_original { Adjustment::default() } else { self.proposal_at(frame) }
    }

    fn proposal_at(&self, frame: u32) -> Adjustment {
        self.cameras.get(&self.shot_start(frame)).copied().unwrap_or_default()
    }

    /// What was changed about the camera of this shot, also while the original is shown.
    pub fn camera(&self) -> Adjustment {
        self.proposal_at(self.frame)
    }

    /// Another camera for this shot. The others keep theirs.
    pub fn set_camera(&mut self, camera: Adjustment) {
        let shot = self.shot_start(self.frame);
        if camera.is_empty() {
            self.cameras.remove(&shot);
        } else {
            self.cameras.insert(shot, camera);
        }
    }

    fn shot_start(&self, frame: u32) -> u32 {
        self.plan.as_ref().map_or(0, |plan| plan.shot_start(frame))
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
        if index >= self.scenes.len() {
            return;
        }
        if self.mocap.is_busy() || self.dirty && !self.persist() {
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
        self.cancel_pending_fix_jump();
        self.reload_fixes();
        self.open_current_scene();
    }

    fn open_scene_for_fix(&mut self, index: usize) {
        if index >= self.scenes.len() {
            return;
        }
        if self.mocap.is_busy() || self.dirty && !self.persist() {
            return;
        }
        self.scene_index = index;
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
        self.status = "Scène laden…".into();
        self.read_takes();
        self.backend.open_scene(self.generation, &name);
    }

    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.clock_now = now;
        let mut changed = false;

        // 1. Sync text edits from the Rune TextEdit into the active note and autosave.
        if self.editor.text != self.last_editor_text {
            self.last_editor_text = self.editor.text.clone();
            if let Some(id) = self.active_note_id.clone() {
                let name = self.scene_name().to_string();
                if let Some(notes) = self.book.get_mut(&name)
                    && let Some(note) = notes.iter_mut().find(|n| n.id == id)
                    && note.text != self.editor.text
                {
                    note.text = self.editor.text.clone();
                    self.persist();
                    changed = true;
                }
            }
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
                if let Some(jump) = self.pending_fix_jump.take()
                    && let Some(fix) = self.fixes.iter().find(|f| f.id == jump.fix_id && f.scene == self.scene_name()).cloned()
                    && let Some(plan) = self.plan.as_ref()
                {
                    let target = fix.anchor.resolve(plan);
                    self.active_fix_id = Some(fix.id.clone());
                    self.show_time(target);
                    if jump.reply
                        && let Some(tx) = tx.as_deref_mut()
                    {
                        self.reply_to_fix(&fix.id, tx);
                    } else {
                        self.send_draw(target, true);
                    }
                } else {
                    self.send_draw(0, true);
                }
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
                if self.view.is_none() {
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
                let tail: String = message.chars().rev().take(500).collect::<String>().chars().rev().collect();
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
        self.status = "Kwaliteit aanpassen…".into();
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

    pub fn stop_flight(&mut self) {
        self.held_keys.clear();
        self.flight_last_clock = None;
    }

    pub fn stop_settle(&mut self) {
        self.refine_due = None;
        self.settle_left = 0;
        self.settling = false;
    }

    fn schedule_refine(&mut self, tx: Option<&mut Tx>) {
        self.settle_left = 0;
        self.settling = false;
        self.refine_due = Some(self.clock_now + 0.12);
        if let Some(tx) = tx {
            tx.wake_after(Duration::from_millis(125));
        }
    }

    /// What the camera of this shot counts from in this frame. None while the picture that tells is on its way.
    fn base(&self) -> Option<CameraPose> {
        if let Some(stand) = self.camera().still {
            return Some(stand.pose);
        }
        self.view.as_ref().filter(|it| it.frame == self.frame && self.displayed_camera.still.is_none()).map(|it| it.original)
    }

    /// Do what was asked before this picture was there.
    fn catch_up(&mut self) {
        if self.waiting.is_empty() || self.base().is_none() {
            return;
        }
        for asked in std::mem::take(&mut self.waiting) {
            match asked {
                Waiting::Step(step) => {
                    self.step_camera(step);
                }
                Waiting::Still => self.stand_still(),
                Waiting::Focus(at) => self.measuring = Some(Measuring { frame: self.frame, camera: self.camera(), at }),
            }
        }
        if !self.playing {
            self.set_frame(self.frame, true);
        }
    }

    /// Keep this for when the picture is there, and see to it that one comes.
    fn wait_with(&mut self, asked: Waiting) {
        self.waiting.push(asked);
        if !self.playing && !self.in_flight {
            self.send_draw(self.frame, false);
        }
    }

    fn stand_still(&mut self) {
        match self.base() {
            Some(pose) => {
                let camera = self.camera();
                self.set_camera(Adjustment { still: camera.still.or(Some(Stand { frame: self.frame, pose })), ..camera });
            }
            None => self.wait_with(Waiting::Still),
        }
    }

    /// Change something about the camera of this shot, and say whether that made a difference by now.
    fn step_camera(&mut self, step: Adjustment) -> bool {
        // A note that waits for its picture is about the camera as it was.
        if self.pending_note.is_some() {
            return false;
        }
        self.measuring = None;
        let Some(base) = self.base() else {
            self.wait_with(Waiting::Step(step));
            return false;
        };
        let before = self.camera();
        let mut to = before.moved(&step, &base);
        // Taken out of somebody's eyes, it would swing around with every turn of her head.
        let shot = self.shot_start(self.frame);
        let eyes = self.plan.as_ref().is_some_and(|plan| plan.cuts.iter().any(|it| it.frame == shot && it.eyes));
        if eyes && before.offset() == Vec3::ZERO && to.offset() != Vec3::ZERO && to.still.is_none() {
            to.still = Some(Stand { frame: self.frame, pose: base });
        }
        self.set_camera(to);
        let was_original = std::mem::take(&mut self.show_original);
        was_original || to != before
    }

    pub fn nudge_camera(&mut self, step: Adjustment, tx: Option<&mut Tx>) -> bool {
        let changed = self.step_camera(step);
        if changed && !self.playing {
            self.schedule_refine(tx);
            self.send_draw(self.frame, false);
        }
        changed
    }

    /// Everything stops for a change that is made at once, and the picture is drawn well.
    fn change_camera(&mut self, change: impl FnOnce(&mut Self)) {
        if self.pending_note.is_some() {
            return;
        }
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        change(self);
        if self.plan.is_some() {
            self.pause(false);
            self.set_frame(self.frame, true);
        }
    }

    pub fn step_camera_field(&mut self, step: Adjustment) {
        self.change_camera(|s| {
            s.step_camera(step);
        });
    }

    /// Field of view, focus and aperture are those of the shot again.
    pub fn lens_follows_shot(&mut self) {
        self.change_camera(|s| {
            s.waiting.retain(|it| !matches!(it, Waiting::Focus(_)));
            for asked in &mut s.waiting {
                if let Waiting::Step(step) = asked {
                    *step = Adjustment { fov: 0.0, focus: 0.0, fstop: 0.0, ..*step };
                }
            }
            s.set_camera(Adjustment { fov: 0.0, focus: 0.0, fstop: 0.0, ..s.camera() });
            s.show_original = false;
        });
    }

    /// Let the camera stand where it is now, or move along with the shot again.
    pub fn set_still(&mut self, still: bool) {
        self.change_camera(|s| {
            if still {
                s.stand_still();
            } else {
                s.waiting.retain(|it| *it != Waiting::Still);
                s.set_camera(Adjustment { still: None, ..s.camera() });
            }
            s.show_original = false;
        });
    }

    pub fn toggle_original(&mut self) {
        self.change_camera(|s| s.show_original = !s.show_original);
    }

    pub fn reset_camera(&mut self) {
        self.change_camera(|s| {
            s.waiting.clear();
            s.set_camera(Adjustment::default());
            s.show_original = false;
        });
    }

    /// Make the lens sharp at a point in the picture, in shares of it from the top left.
    pub fn focus_on(&mut self, at: [f32; 2]) {
        if self.show_original && !self.camera().is_empty() {
            self.status = "Zet Origineel uit om scherp te stellen".into();
            return;
        }
        self.change_camera(|s| {
            s.show_original = false;
            if s.waiting.is_empty() {
                s.measuring = Some(Measuring { frame: s.frame, camera: s.camera(), at });
            } else {
                // After the steps that were asked before it.
                s.waiting.push(Waiting::Focus(at));
            }
        });
    }

    fn focus_at(&mut self, request: &DrawRequest, distance: f32) {
        let asked = Measuring { frame: request.frame, camera: request.camera, at: request.measure.unwrap_or_default() };
        if self.measuring.take_if(|it| *it == asked).is_none() || self.frame != asked.frame || self.active_camera() != asked.camera {
            return;
        }
        let mut camera = Adjustment { focus: distance, ..asked.camera };
        camera.clamp();
        let camera = Adjustment { focus: camera.rounded().focus, ..camera };
        self.set_camera(camera);
        self.status = format!("Scherp op {:.2} m", camera.focus);
        self.set_frame(self.frame, true);
    }

    fn step_flight(&mut self, dt: f32) -> bool {
        let right = (self.held_keys.contains(&'d') as i32 - self.held_keys.contains(&'a') as i32) as f32;
        let forward = (self.held_keys.contains(&'w') as i32 - self.held_keys.contains(&'s') as i32) as f32;
        let vertical = (self.held_keys.contains(&'e') as i32 - self.held_keys.contains(&'q') as i32) as f32;
        let dir = Vec3::new(right, forward, vertical);
        if dir.length_squared() == 0.0 {
            return false;
        }
        // Without the picture that this shot counts from there is nothing to fly through yet.
        let Some(base) = self.base() else { return false };
        let dir = dir.normalize();
        let boost = if self.live_mods.ctrl || self.live_mods.cmd {
            0.2
        } else if self.live_mods.shift {
            4.0
        } else {
            1.0
        };
        let mut step = self.camera().local_motion(dir.x, dir.y, 0.0);
        if dir.z != 0.0 {
            step += world_up(&base) * dir.z;
        }
        let dist = self.speed_mps() * boost * dt;
        let move_vec = step * dist;
        self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, None)
    }

    pub fn on_key_down(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.live_mods = ev.mods;
        if ev.key == Key::Escape {
            self.cancel_pending_note();
            self.cancel_pending_fix_jump();
            self.stop_flight();
            self.finish_recording();
            self.monitor_drag = None;
            self.ranging_armed = false;
            self.open_menu = None;
            self.clear_selection();
            tx.blur();
            return true;
        }
        if matches!(tx.focused(), Some("note-editor" | "take-editor" | "phone-editor"))
            || self.editor.focused
            || self.take_editor.focused
            || self.phone_editor.focused
        {
            return false;
        }
        let no_mods = !ev.mods.shift && !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt;
        // Somebody can record without a scene, and nothing else goes on meanwhile.
        if self.tab == SidebarTab::Mocap && no_mods && key_letter(&ev.key) == Some('r') && !tx.key_repeat() {
            self.toggle_record();
            return true;
        }
        if !self.is_ready() || self.mocap.is_busy() {
            return false;
        }
        if let Some(ch) = key_letter(&ev.key) {
            if no_mods && !tx.key_repeat() {
                match ch {
                    'v' => {
                        self.set_tab(if self.tab == SidebarTab::Mocap { SidebarTab::Feedback } else { SidebarTab::Mocap });
                        return true;
                    }
                    'c' => {
                        let next = if self.tab == SidebarTab::Camera { SidebarTab::Feedback } else { SidebarTab::Camera };
                        self.set_tab(next);
                        return true;
                    }
                    'r' if self.tab == SidebarTab::Camera => {
                        self.reset_camera();
                        return true;
                    }
                    'o' if self.tab == SidebarTab::Camera => {
                        self.toggle_original();
                        return true;
                    }
                    'm' => {
                        self.add_note(self.frame, self.frame, None, tx);
                        return true;
                    }
                    '[' => {
                        self.prev_cut();
                        return true;
                    }
                    ']' => {
                        self.next_cut();
                        return true;
                    }
                    ' ' => {
                        self.toggle_play(tx);
                        return true;
                    }
                    _ => {}
                }
            }
            if self.tab == SidebarTab::Camera && !ev.mods.alt && matches!(ch, 'w' | 'a' | 's' | 'd' | 'q' | 'e') {
                if !tx.key_repeat() {
                    let was_empty = self.held_keys.is_empty();
                    self.held_keys.insert(ch);
                    if was_empty {
                        self.flight_last_clock = Some(self.clock_now);
                        self.step_flight(0.016);
                        tx.wake_after(Duration::from_millis(16));
                    }
                }
                return true;
            }
        }
        if no_mods {
            let last = self.plan.as_ref().map_or(0, |p| p.frames.saturating_sub(1));
            match ev.key {
                Key::Left => {
                    self.seek(self.frame.saturating_sub(1), true);
                    return true;
                }
                Key::Right => {
                    self.seek((self.frame + 1).min(last), true);
                    return true;
                }
                Key::Home => {
                    self.seek(0, true);
                    return true;
                }
                Key::End => {
                    self.seek(last, true);
                    return true;
                }
                Key::Delete | Key::Backspace if !tx.key_repeat() && self.tab == SidebarTab::Feedback && self.feedback_view == FeedbackView::Notes => {
                    if self.select_mode {
                        if !self.selected_notes.is_empty() {
                            self.delete_selected_notes();
                            return true;
                        }
                        return false;
                    }
                    if !self.selected_notes.is_empty() {
                        self.delete_selected_notes();
                        return true;
                    }
                    if self.active_note_id.is_some() {
                        self.delete_active_note();
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub fn on_key_up(&mut self, ev: &KeyEvent) -> bool {
        self.live_mods = ev.mods;
        if let Some(ch) = key_letter(&ev.key)
            && self.held_keys.remove(&ch)
        {
            if let Some(prev) = self.flight_last_clock {
                let dt = (self.clock_now - prev).clamp(0.0, 0.05) as f32;
                if dt > 0.001 && self.tab == SidebarTab::Camera && self.is_ready() {
                    // Apply any remaining travel since the last poll before releasing.
                    self.held_keys.insert(ch);
                    self.step_flight(dt);
                    self.held_keys.remove(&ch);
                }
            }
            if self.held_keys.is_empty() {
                self.flight_last_clock = None;
            }
            return true;
        }
        false
    }

    pub fn handle_monitor_drag(&mut self, drag: &Drag, tx: &mut Tx) {
        if self.studio_now().is_some() {
            self.turn_around(drag);
            return;
        }
        // Whoever performs does not mark anything in the picture.
        if !self.is_ready() || self.tab == SidebarTab::Mocap {
            return;
        }
        let Some((rx, ry, rw, rh)) = fit_16_9(drag.w, drag.h) else { return };
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                tx.blur();
                if drag.x < rx || drag.x > rx + rw || drag.y < ry || drag.y > ry + rh {
                    return;
                }
                let btn = tx.button();
                let cam = self.tab == SidebarTab::Camera;
                if btn != PointerButton::Primary && !(cam && matches!(btn, PointerButton::Secondary | PointerButton::Middle)) {
                    return;
                }
                let truck = btn == PointerButton::Middle || (btn == PointerButton::Primary && tx.mods().shift);
                self.monitor_drag = Some(MonitorDrag {
                    camera_mode: cam,
                    truck,
                    dragged: false,
                    start_x: drag.x,
                    start_y: drag.y,
                    focuses: cam && btn == PointerButton::Primary && !truck,
                    last_x: drag.x,
                    last_y: drag.y,
                    previous_area: self.active_area,
                });
            }
            Phase::Move => {
                let Some(mut state) = self.monitor_drag else { return };
                let dx = drag.x - state.last_x;
                let dy = drag.y - state.last_y;
                state.last_x = drag.x;
                state.last_y = drag.y;
                let travel = (drag.x - state.start_x).abs() + (drag.y - state.start_y).abs();
                if !state.dragged && travel >= 4.0 {
                    state.dragged = true;
                    if !state.camera_mode {
                        self.pause(false);
                    }
                }
                self.monitor_drag = Some(state);
                if !state.dragged {
                    return;
                }
                if state.camera_mode {
                    let scale = if tx.mods().ctrl || tx.mods().cmd { 0.2 } else { 1.0 };
                    if state.truck {
                        let move_vec = self.camera().local_motion(dx * 0.01 * scale, 0.0, -dy * 0.01 * scale);
                        self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, Some(tx));
                    } else {
                        self.nudge_camera(Adjustment { pan: dx * 0.15 * scale, tilt: -dy * 0.15 * scale, ..Adjustment::default() }, Some(tx));
                    }
                } else {
                    let x0 = state.start_x.min(drag.x).clamp(rx, rx + rw);
                    let y0 = state.start_y.min(drag.y).clamp(ry, ry + rh);
                    let x1 = state.start_x.max(drag.x).clamp(rx, rx + rw);
                    let y1 = state.start_y.max(drag.y).clamp(ry, ry + rh);
                    self.active_area = Some([(x0 - rx) / rw, (y0 - ry) / rh, (x1 - x0) / rw, (y1 - y0) / rh]);
                }
            }
            Phase::Up => {
                let Some(state) = self.monitor_drag.take() else { return };
                if state.camera_mode {
                    if state.dragged {
                        // The picture may have been due while the button was still down.
                        if !self.playing {
                            self.schedule_refine(Some(tx));
                        }
                    } else if state.focuses {
                        self.focus_on([(state.start_x - rx) / rw, (state.start_y - ry) / rh]);
                    }
                } else if !state.dragged {
                    self.active_area = state.previous_area;
                    self.toggle_play(tx);
                } else if let Some(area) = self.active_area
                    && area[2].min(area[3]) > 0.005
                {
                    self.add_note(self.frame, self.frame, Some(area), tx);
                } else {
                    self.active_area = state.previous_area;
                }
            }
        }
    }

    /// The studio, when that is what the big picture shows.
    pub fn studio_now(&self) -> Option<Studio> {
        if self.tab != SidebarTab::Mocap || self.mocap_view != MocapView::Studio {
            return None;
        }
        let StudioView { color, around, above, away } = self.studio;
        let shown = BACKDROPS[color.min(BACKDROPS.len() - 1)].1.map(|it| (f32::from(it) / 255.0).powf(2.2));
        Some(Studio { who: self.performer.clone()?, color: shown.into(), around, above, away })
    }

    /// Goes around her with the mouse.
    fn turn_around(&mut self, drag: &Drag) {
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                self.around_drag = Some([drag.x, drag.y]);
            }
            Phase::Move => {
                let Some([x, y]) = self.around_drag.replace([drag.x, drag.y]) else { return };
                self.studio.around = (self.studio.around - (drag.x - x) * 0.008).rem_euclid(std::f32::consts::TAU);
                self.studio.above = (self.studio.above + (drag.y - y) * 0.006).clamp(-0.1, 1.4);
                self.show_studio();
            }
            Phase::Up => self.around_drag = None,
        }
    }

    /// Draws again after something about the studio changed.
    pub fn show_studio(&mut self) {
        if self.is_ready() && !self.playing {
            self.send_draw(self.frame, true);
        }
    }

    pub fn handle_monitor_wheel(&mut self, ev: WheelEvent, tx: &mut Tx) -> bool {
        if self.studio_now().is_some() && self.is_ready() {
            let steps = ev.ticks.unwrap_or(-ev.dy / 40.0);
            self.studio.away = (self.studio.away * (1.0 - steps * 0.08)).clamp(1.2, 9.0);
            self.show_studio();
            return steps != 0.0;
        }
        if self.tab != SidebarTab::Camera || !self.is_ready() {
            return false;
        }
        let steps = ev.ticks.unwrap_or(-ev.dy / 40.0);
        if steps == 0.0 {
            return false;
        }
        if ev.mods.ctrl || ev.mods.cmd {
            self.nudge_camera(Adjustment { fov: -steps * 3.0, ..Adjustment::default() }, Some(tx));
        } else {
            let mult = if ev.mods.shift { 0.5 } else { 0.1 };
            let move_vec = self.camera().local_motion(0.0, steps * mult, 0.0);
            self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, Some(tx));
        }
        true
    }

    pub fn timeline_x(&self, frame: f32, width: f32) -> f32 {
        let usable = (width - 24.0).max(1.0);
        12.0 + (frame - self.timeline_left) / self.timeline_length.max(1.0) * usable
    }

    pub fn timeline_frame_at(&self, x: f32, width: f32) -> u32 {
        let Some(plan) = &self.plan else { return 0 };
        let usable = (width - 24.0).max(1.0);
        let raw = ((x - 12.0) / usable * self.timeline_length + self.timeline_left).round();
        raw.clamp(0.0, plan.frames.saturating_sub(1) as f32) as u32
    }

    pub fn zoom_timeline(&mut self, factor: f32, center_frame: Option<f32>) {
        let Some(plan) = &self.plan else { return };
        let total = plan.frames.max(1) as f32;
        let min_len = (plan.fps.max(1) as f32).min(total);
        let center = center_frame.unwrap_or(self.frame as f32);
        let old = self.timeline_length.max(1.0);
        self.timeline_length = (old * factor).clamp(min_len, total);
        let left = center - (center - self.timeline_left) * self.timeline_length / old;
        self.timeline_left = left.clamp(0.0, (total - self.timeline_length).max(0.0));
    }

    pub fn handle_timeline_drag(&mut self, drag: &Drag, tx: &mut Tx) {
        if self.plan.is_none() || self.mocap.is_busy() || self.pending_note.is_some() || tx.button() != PointerButton::Primary {
            return;
        }
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                tx.blur();
                let ranging = self.ranging_armed || tx.mods().shift;
                // Click an open fix marker or note marker in the marker band (y: 26..64).
                // Open fix diamonds are drawn on top of notes, so they take hit priority when overlapping.
                if !ranging && (26.0..=64.0).contains(&drag.y) {
                    if let Some(plan) = &self.plan {
                        let fix_hit = self
                            .fixes
                            .iter()
                            .filter(|f| f.scene == self.scene_name() && self.is_fix_open(f))
                            .find(|f| {
                                let x = self.timeline_x(f.anchor.resolve(plan) as f32, drag.w);
                                (drag.x - x).abs() <= 7.0
                            })
                            .map(|f| f.id.clone());
                        if let Some(fix_id) = fix_hit {
                            self.jump_to_fix(&fix_id);
                            return;
                        }
                    }
                    let hit = self.entries().iter().rev().find(|n| {
                        let x0 = self.timeline_x(n.start as f32, drag.w);
                        let x1 = self.timeline_x(n.end as f32, drag.w);
                        drag.x >= x0 - 7.0 && drag.x <= x1 + 7.0
                    });
                    if let Some(note) = hit.cloned() {
                        self.select_note(&note);
                        return;
                    }
                }
                let at = self.timeline_frame_at(drag.x, drag.w);
                self.timeline_drag = Some(TimelineDrag { first_frame: at, ranging });
                self.seek(at, false);
            }
            Phase::Move => {
                if self.timeline_drag.is_none() {
                    return;
                }
                let at = self.timeline_frame_at(drag.x, drag.w);
                if at != self.frame {
                    self.seek(at, false);
                }
            }
            Phase::Up => {
                let Some(state) = self.timeline_drag.take() else { return };
                let at = self.timeline_frame_at(drag.x, drag.w);
                if state.ranging {
                    let (start, end) = if state.first_frame <= at { (state.first_frame, at) } else { (at, state.first_frame) };
                    self.add_note(start, end, None, tx);
                } else {
                    self.seek(at, true);
                }
            }
        }
    }

    pub fn handle_timeline_wheel(&mut self, ev: WheelEvent, width: f32) -> bool {
        if self.plan.is_none() {
            return false;
        }
        let delta = ev.ticks.unwrap_or(-ev.dy / 40.0);
        if delta == 0.0 {
            return false;
        }
        let center = self.timeline_frame_at(ev.x, width) as f32;
        self.zoom_timeline(if delta > 0.0 { 0.65 } else { 1.5 }, Some(center));
        true
    }

    pub fn add_note(&mut self, start: u32, end: u32, area: Option<[f32; 4]>, tx: &mut Tx) {
        self.add_note_with_reply(start, end, area, None, tx);
    }

    pub fn add_note_with_reply(&mut self, start: u32, end: u32, area: Option<[f32; 4]>, reply_to: Option<FixReply>, tx: &mut Tx) {
        // A note is about the scene as it was staged, and not about a face that somebody tries.
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.autoplay = false;
        self.monitor_drag = None;
        self.timeline_drag = None;
        self.around_drag = None;
        self.pause(false);
        self.ranging_armed = false;
        self.measuring = None;
        self.waiting.clear();
        self.clear_selection();
        let cam = self.camera_at(start);
        self.pending_note = Some(PendingNote { start, end, camera: cam, area, reply_to });
        if self.displayed_settled
            && let Some(view) = &self.view
            && view.frame == start
            && self.displayed_camera == cam
            && !self.displayed_face
            && self.last_pixels.is_some()
        {
            if self.frame != start {
                self.set_frame(start, true);
            }
            self.commit_pending_note(tx);
        } else {
            self.status = "Beeld vastleggen…".into();
            self.set_frame(start, true);
        }
    }

    fn commit_pending_note(&mut self, tx: &mut Tx) {
        let Some(pending) = self.pending_note.take() else { return };
        let Some(plan) = self.plan.clone() else { return };
        let Some(shot) = self.view.clone() else { return };
        let Some(pixels) = self.last_pixels.clone() else { return };
        let mut note = make_note(&plan, pending.start, pending.end, shot.clone(), pending.camera, pending.area);
        let reply_fix_id = pending.reply_to.as_ref().map(|r| r.fix_id.clone());
        note.reply_to = pending.reply_to;
        let png_path = self.folder.join(format!("{}.png", note.id));
        if let Err(err) = save_annotated_png(&png_path, shot.size, &pixels, pending.area) {
            self.status = format!("Beeld niet opgeslagen: {err}");
            return;
        }
        let id = note.id.clone();
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name) {
            entries.push(note);
            entries.sort_by_key(|n| n.start);
        }
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Notes;
        self.set_active_note(Some(id));
        let saved = self.persist();
        if saved && let Some(fix_id) = reply_fix_id {
            let prev = self.fix_store.statuses.insert(fix_id.clone(), FixStatus::Replied);
            if !self.persist_fix_store() {
                match prev {
                    Some(st) => {
                        self.fix_store.statuses.insert(fix_id, st);
                    }
                    None => {
                        self.fix_store.statuses.remove(&fix_id);
                    }
                }
            }
        }
        tx.focus("note-editor", false);
    }

    fn cancel_pending_note(&mut self) {
        if self.pending_note.take().is_some() && self.status == "Beeld vastleggen…" {
            self.status = if !self.entries().is_empty() { "Lokaal opgeslagen".into() } else { "Klaar".into() };
        }
    }

    fn cancel_pending_fix_jump(&mut self) {
        if self.pending_fix_jump.take().is_some() {
            self.active_fix_id = None;
        }
    }

    pub fn select_note(&mut self, note: &Note) {
        if self.plan.is_none() {
            return;
        }
        self.cancel_pending_note();
        self.autoplay = false;
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        self.waiting.clear();
        self.pause(false);
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Notes;
        self.active_fix_id = None;
        self.show_original = false;
        self.set_active_note(Some(note.id.clone()));
        self.show_time(note.start);
        self.set_camera(note.camera);
        self.send_draw(self.frame, true);
        if let Some(plan) = &self.plan
            && note.plan != plan.key
        {
            self.status = "Let op, dit plan is gewijzigd".into();
        } else if !self.dirty {
            self.status = "Lokaal opgeslagen".into();
        }
    }

    pub fn set_active_note(&mut self, id: Option<String>) {
        self.active_note_id = id;
        let (text, area) = match self.active_note() {
            Some(note) => (note.text.clone(), note.area),
            None => (String::new(), None),
        };
        self.active_area = area;
        self.editor.text = text.clone();
        self.editor.anchor = text.len();
        self.editor.focus = text.len();
        self.last_editor_text = text;
    }

    pub fn is_selecting(&self) -> bool {
        self.select_mode || !self.selected_notes.is_empty()
    }

    pub fn toggle_select_mode(&mut self) {
        if self.is_selecting() {
            self.clear_selection();
        } else {
            self.select_mode = true;
        }
    }

    pub fn clear_selection(&mut self) {
        self.select_mode = false;
        self.selected_notes.clear();
        self.selection_anchor = None;
    }

    pub fn click_note(&mut self, note: &Note, mods: Mods) {
        if mods.shift {
            self.select_mode = true;
            let ids: Vec<String> = self.entries().iter().map(|n| n.id.clone()).collect();
            let target = ids.iter().position(|id| id == &note.id);
            let anchor = self.selection_anchor.as_deref().or(self.active_note_id.as_deref()).and_then(|aid| ids.iter().position(|id| id == aid)).or(target);
            if let (Some(a), Some(b)) = (anchor, target) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                for id in &ids[lo..=hi] {
                    self.selected_notes.insert(id.clone());
                }
            }
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(note.id.clone());
            }
            return;
        }
        if mods.ctrl || mods.cmd || self.select_mode {
            self.select_mode = true;
            if !self.selected_notes.remove(&note.id) {
                self.selected_notes.insert(note.id.clone());
            }
            self.selection_anchor = Some(note.id.clone());
            return;
        }
        self.selection_anchor = Some(note.id.clone());
        self.select_note(note);
    }

    pub fn toggle_select_all_notes(&mut self) {
        let all_ids: Vec<String> = self.entries().iter().map(|n| n.id.clone()).collect();
        if all_ids.is_empty() {
            return;
        }
        self.select_mode = true;
        if all_ids.iter().all(|id| self.selected_notes.contains(id)) {
            self.selected_notes.clear();
        } else {
            self.selected_notes.extend(all_ids);
        }
    }

    pub fn fixed_note_ids_in_scene(&self) -> HashSet<String> {
        let referenced: HashSet<&str> = self.fixes.iter().filter_map(|f| f.note_id.as_deref()).collect();
        self.entries().iter().filter(|n| referenced.contains(n.id.as_str())).map(|n| n.id.clone()).collect()
    }

    pub fn select_fixed_notes(&mut self) {
        let fixed = self.fixed_note_ids_in_scene();
        if fixed.is_empty() {
            return;
        }
        self.select_mode = true;
        self.selected_notes = fixed;
    }

    pub fn delete_selected_notes(&mut self) {
        if self.selected_notes.is_empty() {
            return;
        }
        let name = self.scene_name().to_string();
        let selected = std::mem::take(&mut self.selected_notes);
        let mut removed = Vec::new();
        if let Some(entries) = self.book.get_mut(&name) {
            let mut kept = Vec::with_capacity(entries.len());
            for (idx, note) in entries.drain(..).enumerate() {
                if selected.contains(&note.id) {
                    removed.push((idx, note));
                } else {
                    kept.push(note);
                }
            }
            *entries = kept;
        }
        if removed.is_empty() {
            return;
        }
        let count = removed.len();
        if self.active_note_id.as_deref().is_some_and(|id| selected.contains(id)) {
            self.set_active_note(None);
        }
        self.deleted.push(removed);
        self.select_mode = false;
        self.selection_anchor = None;
        if self.persist() {
            self.status = if count == 1 { "1 notitie verwijderd".into() } else { format!("{count} notities verwijderd") };
        }
    }

    pub fn delete_active_note(&mut self) {
        let Some(id) = self.active_note_id.clone() else { return };
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name)
            && let Some(pos) = entries.iter().position(|n| n.id == id)
        {
            let removed = entries.remove(pos);
            self.selected_notes.remove(&id);
            self.deleted.push(vec![(pos, removed)]);
            self.set_active_note(None);
            self.persist();
        }
    }

    pub fn restore_deleted_note(&mut self) {
        let Some(mut batch) = self.deleted.pop() else { return };
        if batch.is_empty() {
            return;
        }
        batch.sort_by_key(|(idx, _)| *idx);
        let count = batch.len();
        let first = batch[0].1.clone();
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name) {
            for (idx, note) in batch {
                let at = idx.min(entries.len());
                entries.insert(at, note);
            }
            // Stable sort preserves equal-frame relative order while keeping chronological order
            // if another note was added at an earlier frame before undo.
            entries.sort_by_key(|n| n.start);
        }
        self.select_note(&first);
        if self.persist() && count > 1 {
            self.status = format!("{count} notities hersteld");
        }
    }

    /// Refresh the fix list from Git (`Regie-Fix:` trailers + story diff fallback) merged with pasted fixes.
    pub fn reload_fixes(&mut self) {
        let known_scenes: Vec<String> = self.scenes.iter().map(|s| s.name.clone()).collect();
        let git_fixes = load_git_fixes(&self.root, &known_scenes);
        let mut seen = HashSet::new();
        let mut merged = Vec::new();
        for fix in self.fix_store.pasted.iter().cloned().chain(git_fixes) {
            if seen.insert(fix.id.clone()) {
                merged.push(fix);
            }
        }
        self.fixes = merged;
    }

    pub fn persist_fix_store(&mut self) -> bool {
        let path = self.folder.join(FIX_STORE_FILE);
        match save_fix_store(&path, &self.fix_store) {
            Ok(()) => true,
            Err(err) => {
                self.status = format!("Fix-status niet opgeslagen: {err}");
                false
            }
        }
    }

    pub fn fix_status(&self, id: &str) -> Option<FixStatus> {
        self.fix_store.statuses.get(id).copied()
    }

    pub fn is_fix_open(&self, fix: &FixEntry) -> bool {
        self.fix_status(&fix.id).is_none()
    }

    pub fn open_fix_count(&self) -> usize {
        self.fixes.iter().filter(|f| self.is_fix_open(f)).count()
    }

    pub fn open_fix_count_for_scene(&self, scene: &str) -> usize {
        self.fixes.iter().filter(|f| f.scene == scene && self.is_fix_open(f)).count()
    }

    pub fn visible_fixes(&self, open: bool) -> Vec<&FixEntry> {
        self.fixes
            .iter()
            .filter(|f| {
                let scope_ok = match self.fixes_scope {
                    FixesScope::All => true,
                    FixesScope::Scene => f.scene == self.scene_name(),
                };
                scope_ok && self.is_fix_open(f) == open
            })
            .collect()
    }

    pub fn note_by_id(&self, id: &str) -> Option<&Note> {
        self.book.values().flatten().find(|n| n.id == id)
    }

    pub fn open_fixes_view(&mut self) {
        self.open_menu = None;
        self.set_tab(SidebarTab::Feedback);
        self.feedback_view = FeedbackView::Fixes;
    }

    /// Jump straight to a fix: switch scene if needed, resolve `beat + offset` against the new plan,
    /// and display the new build's own camera (without re-applying any old note's camera proposal).
    pub fn jump_to_fix(&mut self, id: &str) {
        let Some(fix) = self.fixes.iter().find(|f| f.id == id).cloned() else { return };
        if self.mocap.is_busy() {
            return;
        }
        self.cancel_pending_note();
        self.autoplay = false;
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        self.waiting.clear();
        self.pause(false);
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Fixes;
        self.active_fix_id = Some(fix.id.clone());
        self.set_active_note(None);

        if fix.scene != self.scene_name() {
            if let Some(index) = self.scenes.iter().position(|s| s.name == fix.scene) {
                self.pending_fix_jump = Some(PendingFixJump { fix_id: fix.id, reply: false });
                self.open_scene_for_fix(index);
            } else {
                self.pending_fix_jump = None;
                self.status = format!("Scène {} niet gevonden", fix.scene);
            }
            return;
        }

        let Some(plan) = &self.plan else {
            // Scene is still loading: replace any earlier queued jump with this one.
            self.pending_fix_jump = Some(PendingFixJump { fix_id: fix.id, reply: false });
            return;
        };
        self.pending_fix_jump = None;
        let target = fix.anchor.resolve(plan);
        // Always show the new build's real camera, never an old note's camera override.
        self.show_original = !self.proposal_at(target).is_empty();
        self.replay = None;
        self.show_time(target);
        self.active_area = None;
        self.send_draw(target, true);
        if !self.dirty {
            self.status = format!("Fix in {}", fix.scene);
        }
    }

    pub fn step_fix(&mut self, delta: isize) {
        let ids: Vec<String> = self.visible_fixes(true).into_iter().map(|f| f.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let next = match self.active_fix_id.as_deref().and_then(|id| ids.iter().position(|it| it == id)) {
            Some(pos) => ((pos as isize + delta).rem_euclid(ids.len() as isize)) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    ids.len() - 1
                }
            }
        };
        self.jump_to_fix(&ids[next]);
    }

    pub fn accept_fix(&mut self, id: &str) {
        let prev = self.fix_store.statuses.insert(id.to_string(), FixStatus::Accepted);
        if self.persist_fix_store() {
            self.status = "Fix afgevinkt".into();
        } else {
            match prev {
                Some(st) => {
                    self.fix_store.statuses.insert(id.to_string(), st);
                }
                None => {
                    self.fix_store.statuses.remove(id);
                }
            }
        }
    }

    pub fn accept_all_open_fixes(&mut self) {
        let ids: Vec<String> = self.visible_fixes(true).into_iter().map(|f| f.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let prev = self.fix_store.statuses.clone();
        for id in ids {
            self.fix_store.statuses.insert(id, FixStatus::Accepted);
        }
        if self.persist_fix_store() {
            self.status = if count == 1 { "1 fix afgevinkt".into() } else { format!("{count} fixes afgevinkt") };
        } else {
            self.fix_store.statuses = prev;
        }
    }

    pub fn reopen_fix(&mut self, id: &str) {
        let prev = self.fix_store.statuses.remove(id);
        if self.persist_fix_store() {
            self.status = "Fix heropend".into();
        } else if let Some(st) = prev {
            self.fix_store.statuses.insert(id.to_string(), st);
        }
    }

    /// Create a follow-up note replying directly to `id`, preserving the prior fix context for `Kopieer alles`.
    /// Review status (`Replied`) is persisted only after the screenshot and note are saved.
    pub fn reply_to_fix(&mut self, id: &str, tx: &mut Tx) {
        let Some(fix) = self.fixes.iter().find(|f| f.id == id).cloned() else { return };
        if self.mocap.is_busy() {
            return;
        }
        self.cancel_pending_note();
        self.autoplay = false;
        if fix.scene != self.scene_name() {
            if let Some(index) = self.scenes.iter().position(|s| s.name == fix.scene) {
                self.tab = SidebarTab::Feedback;
                self.feedback_view = FeedbackView::Fixes;
                self.active_fix_id = Some(fix.id.clone());
                self.pending_fix_jump = Some(PendingFixJump { fix_id: fix.id, reply: true });
                self.open_scene_for_fix(index);
            } else {
                self.pending_fix_jump = None;
                self.status = format!("Scène {} niet gevonden", fix.scene);
            }
            return;
        }
        let Some(plan) = &self.plan else {
            // Scene is still loading: replace any earlier queued jump with this reply.
            self.active_fix_id = Some(fix.id.clone());
            self.pending_fix_jump = Some(PendingFixJump { fix_id: fix.id, reply: true });
            return;
        };
        self.pending_fix_jump = None;
        let already_landed = self.active_fix_id.as_deref() == Some(id) && self.active_note_id.is_none();
        let target = if already_landed { self.frame } else { fix.anchor.resolve(plan) };
        if !already_landed {
            // Never inherit a previous note's area highlight or camera override when replying directly to a fix.
            self.set_active_note(None);
            self.active_area = None;
            self.show_original = !self.proposal_at(target).is_empty();
        }
        let area = if already_landed { self.active_area } else { None };
        let original_note = fix.note_id.as_deref().and_then(|nid| self.note_by_id(nid)).map(|n| n.text.clone()).filter(|t| !t.trim().is_empty());
        let reply = FixReply { fix_id: fix.id.clone(), commit: fix.commit.clone(), summary: fix.summary.clone(), original_note };
        self.active_fix_id = Some(fix.id);
        self.add_note_with_reply(target, target, area, Some(reply), tx);
    }

    pub fn paste_fixes(&mut self, tx: &mut Tx) {
        self.status = "Klembord lezen…".into();
        tx.read_clipboard(|s: &mut Self, content, _| {
            s.import_pasted_fixes(content.text());
        });
    }

    pub fn import_pasted_fixes(&mut self, text: &str) -> usize {
        let parsed = parse_pasted_fixes(text, self.scene_name());
        if parsed.is_empty() {
            self.status = "Geen Regie-Fix regels op het klembord".into();
            return 0;
        }
        let existing: HashSet<String> = self.fixes.iter().map(|f| f.id.clone()).collect();
        let mut added = Vec::new();
        for entry in parsed {
            if !existing.contains(&entry.id) && !added.iter().any(|it: &FixEntry| it.id == entry.id) {
                added.push(entry);
            }
        }
        let count = added.len();
        if count == 0 {
            self.status = "Deze fixes staan er al in".into();
            return 0;
        }
        // Newest pasted items appear first; roll back on persistence failure.
        let prev_pasted = self.fix_store.pasted.clone();
        added.append(&mut self.fix_store.pasted);
        self.fix_store.pasted = added;
        if !self.persist_fix_store() {
            self.fix_store.pasted = prev_pasted;
            return 0;
        }
        self.reload_fixes();
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Fixes;
        self.status = if count == 1 { "1 fix geplakt".into() } else { format!("{count} fixes geplakt") };
        count
    }

    pub fn persist(&mut self) -> bool {
        let name = self.scene_name().to_string();
        let path = self.folder.join(format!("{name}.json"));
        let notes = self.book.get(&name).map_or(&[][..], Vec::as_slice);
        match save_notes(&path, notes) {
            Ok(()) => {
                self.dirty = false;
                self.status = "Lokaal opgeslagen".into();
                true
            }
            Err(err) => {
                self.dirty = true;
                self.status = format!("Opslaan mislukt: {err}");
                false
            }
        }
    }

    /// Looks for the phone and the camera from now on, and shows what was recorded for this scene.
    fn open_mocap(&mut self) {
        if !self.mocap.is_open() {
            self.mocap.open();
            self.fill_phone();
        }
        self.read_takes();
    }

    fn fill_phone(&mut self) {
        let address = self.mocap.address.clone().unwrap_or_default();
        (self.phone_editor.anchor, self.phone_editor.focus) = (address.len(), address.len());
        self.phone_editor.text = address;
    }

    pub fn connect_phone(&mut self) {
        if self.mocap.is_busy() {
            return;
        }
        let address = self.phone_editor.text.trim().to_owned();
        self.status = match self.mocap.connect(&address) {
            Ok(()) => "Verbinden met de iPhone".into(),
            Err(why) => format!("Adres niet bewaard: {why:#}"),
        };
    }

    /// Reads the recordings of this scene, as long as somebody looks at them.
    fn read_takes(&mut self) {
        self.takes = if self.mocap.is_open() { store::takes(self.mocap.home(), self.scene_name()) } else { Vec::new() };
    }

    pub fn take(&self) -> Option<&Take> {
        let id = self.active_take.as_deref()?;
        self.takes.iter().find(|it| it.id == id)
    }

    pub fn select_take(&mut self, id: Option<String>) {
        self.picked = id.is_some();
        self.active_take = id;
        let text = self.take().map(|it| it.note.clone()).unwrap_or_default();
        (self.take_editor.anchor, self.take_editor.focus) = (text.len(), text.len());
        self.take_editor.text = text;
    }

    /// The face that somebody of the cast has in this frame, when it is not her own.
    pub(crate) fn live_at(&self, frame: u32) -> Option<Live> {
        if self.tab != SidebarTab::Mocap {
            return None;
        }
        let who = self.performer.clone()?;
        let (face, body) = if let Some(replay) = &self.replay {
            let second = f64::from(frame.saturating_sub(replay.begin)) / f64::from(self.plan.as_ref()?.fps.max(1));
            let row = (second * f64::from(store::RATE)).round() as usize;
            let face = replay.track.as_ref().and_then(|track| {
                let (values, head) = track.rows.get(row).or(track.rows.last())?;
                Some(LiveFace { names: track.names.clone(), values: values.clone(), head: *head })
            });
            (face, replay.moves.as_ref().and_then(|it| it.at(second)))
        } else {
            let face = self.mocap.face().filter(|_| self.live).map(|Sample { face, .. }| {
                let (values, head) = self.mocap.off(&face);
                LiveFace { names: face.names, values, head }
            });
            (face, self.mocap.body().filter(|_| self.live_body))
        };
        let body = body.map(|it| Arc::new(Watched { at: it.at.filter(|_| self.live_steps), ..it }));
        // A recording goes on from where she was when it began.
        let from = self.replay.as_ref().and_then(|it| Some(f64::from(it.begin) / f64::from(self.plan.as_ref()?.fps.max(1))));
        let acted = self.replay.as_ref().and_then(|it| {
            let second = f64::from(frame.saturating_sub(it.begin)) / f64::from(self.plan.as_ref()?.fps.max(1));
            Some(Acted { seen: it.solved.clone()?, second, walks: self.live_steps })
        });
        (face.is_some() || body.is_some() || acted.is_some()).then_some(Live { who, face, body, from, acted })
    }

    fn poll_mocap(&mut self, tx: &mut Tx) -> bool {
        if !self.mocap.is_open() {
            return false;
        }
        // Something new of whoever performs, or numbers that go on. Every other look at this would draw the same window again, and with that
        // ask for the next one.
        let (newest, now) = (self.mocap.newest(), self.clock_now);
        let steps = if self.mocap.is_busy() { 0.03 } else { 0.25 };
        let (last, shown) = self.shown_mocap;
        let mut changed = self.tab == SidebarTab::Mocap && (newest != last || !(0.0..steps).contains(&(now - shown)));
        if changed {
            self.shown_mocap = (newest, now);
        }
        for news in self.mocap.poll() {
            changed = true;
            if news == News::Begins && self.records_along() && !self.playing {
                self.toggle_play(tx);
            }
            self.hear(news);
        }
        if self.mocap.rolling().is_some() && self.records_along() {
            let (_, end) = self.recorded;
            if !self.playing || self.frame >= end {
                self.finish_recording();
            }
        }
        if let Some(id) = &self.active_take
            && let Some(take) = self.takes.iter_mut().find(|it| it.id == *id)
            && take.note != self.take_editor.text
        {
            take.note.clone_from(&self.take_editor.text);
            self.status = match take.save() {
                Ok(()) => "Lokaal opgeslagen".into(),
                Err(why) => format!("Opslaan mislukt: {why:#}"),
            };
        }
        if std::mem::take(&mut self.picked) {
            tx.scroll_into_view_in("mocap-scroll", "take-details");
            changed = true;
        }
        if self.tab == SidebarTab::Mocap {
            // A picture with the newest face, as soon as the one before is there, and one as staged when nobody is there any more.
            let newest = self.mocap.newest();
            if newest != self.drawn_face
                && (self.live || self.live_body)
                && self.replay.is_none()
                && self.is_ready()
                && !self.playing
                && !self.in_flight
                && self.timeline_drag.is_none()
            {
                self.drawn_face = newest;
                self.send_draw(self.frame, false);
            }
            // The numbers go on counting, and a phone or a camera that is gone has to disappear.
            tx.wake_after(Duration::from_millis(if self.mocap.is_busy() { 30 } else { 250 }));
        }
        changed
    }

    fn records_along(&self) -> bool {
        self.recorded.0
    }

    /// Records from here on, or in the range of the selected note. Again stops it.
    pub fn toggle_record(&mut self) {
        if self.mocap.is_busy() {
            self.finish_recording();
            return;
        }
        if !self.mocap.can_record() {
            self.status = "Verbind eerst de iPhone of een camera".into();
            return;
        }
        let last = self.plan.as_ref().map_or(0, |it| it.frames.saturating_sub(1));
        // A note from an older version of the scene can lie behind its end.
        let note = self.active_note().map(|it| (it.start, it.end.min(last))).filter(|it| it.1 > it.0);
        let (begin, end) = note.unwrap_or((self.frame, last));
        let along = self.along && self.is_ready() && begin < end;
        self.open_menu = None;
        self.replay = None;
        self.pause(false);
        if self.plan.is_some() {
            self.set_frame(begin, true);
        }
        // Whoever performs does so at the speed of life.
        self.rate_index = PLAYBACK_RATES.iter().position(|it| *it == 1.0).unwrap_or(self.rate_index);
        self.recorded = (along, end);
        let plan = self.plan.as_ref();
        self.mocap.record(Piece {
            game: self.game.clone(),
            scene: self.scene_name().to_owned(),
            plan: plan.map(|it| it.key.clone()).unwrap_or_default(),
            fps: plan.map_or(30, |it| it.fps),
            begin,
            end: along.then_some(end),
            along,
            who: self.performer.clone(),
        });
        self.status = "Kijk recht vooruit".into();
    }

    pub fn finish_recording(&mut self) {
        if !self.mocap.is_busy() {
            return;
        }
        self.status = "Opname bewaren…".into();
        let seconds = self.mocap.rolling().unwrap_or(0.0);
        let fps = self.plan.as_ref().map_or(30, |it| it.fps);
        let end = if self.records_along() { self.frame } else { self.frame + (seconds * f64::from(fps)).round() as u32 };
        self.pause(true);
        // The new one is what somebody wants to see and say something about.
        self.select_take(None);
        for news in self.mocap.stop(end) {
            self.hear(news);
        }
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Begins => {}
            News::Takes => {
                self.read_takes();
                if self.take().is_none() {
                    self.select_take(self.takes.first().map(|it| it.id.clone()));
                }
            }
            News::Phone => self.fill_phone(),
            News::Says(text) => self.status = text,
        }
    }

    /// Plays a recording on its character, or stops that.
    pub fn play_take(&mut self, tx: &mut Tx) {
        if self.replay.take().is_some() {
            self.pause(true);
            return;
        }
        let Some(take) = self.take().cloned() else { return };
        if !self.is_free() {
            return;
        }
        let track = take.face.as_ref().map(|it| Track::read(&take.path(&it.file))).transpose();
        let solved = take.solved(self.mocap.home()).filter(|_| !self.rough);
        let moves = take.pose.as_ref().filter(|_| solved.is_none()).map(|it| Moves::read(&take.path(&it.file), it.stance())).transpose();
        let solved = solved.map(|it| crate::mocap::body::solved(&it)).transpose();
        match track.and_then(|track| Ok((track, moves?, solved?))) {
            Ok((track, moves, solved)) => {
                let frames = (take.seconds * f64::from(take.fps)).round() as u32;
                self.seek(take.begin, false);
                if let Some(who) = take.who.filter(|who| self.plan.as_ref().is_some_and(|it| it.people.contains(who))) {
                    self.performer = Some(who);
                }
                if self.mocap_view == MocapView::Camera {
                    self.mocap_view = MocapView::Studio;
                }
                self.replay = Some(Replay { id: take.id, begin: take.begin, end: take.begin + frames, track, moves, solved });
                self.toggle_play(tx);
            }
            Err(why) => self.status = format!("De opname is niet te lezen: {why:#}"),
        }
    }

    pub fn copy_take(&mut self, tx: &mut Tx) {
        let Some(take) = self.take() else { return };
        let text = take.brief(self.mocap.home());
        self.last_clipboard = Some(text.clone());
        tx.copy_then(text, |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => "Gekopieerd. Plak het bij je agent".into(),
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }

    pub fn copy_address(&mut self, tx: &mut Tx) {
        let Some(url) = self.mocap.web().and_then(|it| it.address().url().map(str::to_owned)) else { return };
        tx.copy_then(url, |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => "Adres gekopieerd. Open het in de browser van je laptop".into(),
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }

    /// Shows the files of a recording in the file manager.
    pub fn show_take(&mut self) {
        let Some(folder) = self.take().map(|it| it.folder.clone()) else { return };
        let opens = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let made = std::process::Command::new(opens)
            .arg(&folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match made {
            // Somebody has to wait for it, or it stays behind as a dead process.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(why) => self.status = format!("De map opent niet: {why}"),
        }
    }

    pub fn fetch_take(&mut self) {
        if let Some(take) = self.take().cloned() {
            self.mocap.fetch(&take);
            self.status = "De opname van de iPhone ophalen…".into();
        }
    }

    /// Copy the feedback on the open scene as files (instructions and pictures) for apps that take attachments, and as
    /// text that says where those files are for everything else.
    pub fn copy_feedback(&mut self, tx: &mut Tx) {
        let bundle = match export_bundle(&self.folder, self.entries(), &self.game, &self.film_command) {
            Ok(bundle) => bundle,
            Err(err) => {
                self.status = format!("Kopiëren mislukt: {err:#}");
                return;
            }
        };
        let text = format!("{}\n\nDeze tekst en de beelden staan in {}", bundle.text, bundle.dir.display());
        self.last_clipboard = Some(text.clone());
        let pictures = bundle.files.len() - 1;
        let copied = match (pictures, bundle.missing) {
            (1, 0) => "Gekopieerd met 1 beeld".into(),
            (_, 0) => format!("Gekopieerd met {pictures} beelden"),
            (_, 1) => format!("Gekopieerd, 1 van {} beelden ontbreekt", pictures + 1),
            (_, missing) => format!("Gekopieerd, {missing} van {} beelden ontbreken", pictures + missing),
        };
        self.status = "Kopiëren…".into();
        tx.copy_rich_then(ClipboardContent::new(text).with_files(bundle.files), |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => copied,
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }
}

pub fn key_letter(key: &Key) -> Option<char> {
    match key {
        Key::Text(s) if s.chars().count() == 1 => s.chars().next().map(|c| c.to_ascii_lowercase()),
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// 16:9 letterboxed viewport rectangle `(x, y, width, height)` inside `(w, h)`.
pub fn fit_16_9(w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
    if w <= 1.0 || h <= 1.0 {
        return None;
    }
    let scale = (w / 16.0).min(h / 9.0);
    let rw = 16.0 * scale;
    let rh = 9.0 * scale;
    Some(((w - rw) * 0.5, (h - rh) * 0.5, rw, rh))
}
