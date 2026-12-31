//! Headless/live UI preview for `heaven-regie` without requiring game assets.
//! Run `-- --snap /tmp/regie-feedback.png --settle` or `-- --scene camera --snap /tmp/regie-camera.png --settle`.
//! `-- --scene mocap` looks for a real phone and offers the real page for a camera, with recordings in a folder that is gone afterwards.
#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    sync::Arc,
};

use heaven_regie::{
    Adjustment, Config, PlanSummary, SceneInfo, ShotInfo,
    app::{FeedbackView, RegieApp, SidebarTab},
    audio::AudioPlayer,
    engine::{DrawRequest, RenderBackend, RenderEvent},
    fixes::{FixAnchor, FixEntry, FixSource, FixStatus},
    mocap::{
        Mocap,
        store::{FaceFile, Take},
    },
    model::{BeatSummary, BridgeSummary, CameraPose, CutSummary, LensPose, make_note, save_annotated_png},
    view,
};
use rune::native_surface::{ByteFrame, ColorInfo, Format, NativeSurface};
use rune::{App, AppSpec};

struct SyntheticBackend {
    surface: NativeSurface,
    plan: PlanSummary,
    events: VecDeque<RenderEvent>,
    seq: u64,
}

impl SyntheticBackend {
    fn new(surface: NativeSurface) -> Self {
        Self {
            surface,
            plan: PlanSummary {
                scene: "Opening".into(),
                key: "preview-v1".into(),
                fps: 30,
                frames: 3600,
                beats: vec![
                    BeatSummary { id: "establishing".into(), start: 0, end: 420, kind: "Cue".into() },
                    BeatSummary { id: "approach".into(), start: 420, end: 980, kind: "Cue".into() },
                    BeatSummary { id: "greeting".into(), start: 980, end: 1500, kind: "Line".into() },
                    BeatSummary { id: "decision".into(), start: 1500, end: 2100, kind: "Choice".into() },
                    BeatSummary { id: "departure".into(), start: 2100, end: 3600, kind: "Cue".into() },
                ],
                people: vec!["Ann".into(), "Bo".into()],
                bridges: vec![BridgeSummary { from: 3, to: 4, start: 2050, end: 2100 }],
                cuts: vec![
                    CutSummary { frame: 0, directed: true, fov: 75.0, eyes: false },
                    CutSummary { frame: 480, directed: true, fov: 50.0, eyes: false },
                    CutSummary { frame: 1050, directed: true, fov: 85.0, eyes: false },
                    CutSummary { frame: 1850, directed: false, fov: 75.0, eyes: true },
                    CutSummary { frame: 2700, directed: true, fov: 65.0, eyes: false },
                ],
            },
            events: VecDeque::new(),
            seq: 0,
        }
    }

    fn push_synthetic(&mut self, req: &DrawRequest) -> (ShotInfo, Arc<[u8]>) {
        self.seq += 1;
        let [w, h] = [640u32, 360u32];
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let fy = y as f32 / h as f32;
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let idx = ((y * w + x) * 4) as usize;
                // Scenic twilight gradient + horizon band for visual verification.
                let horizon = (0.58 - (fx - 0.5).abs() * 0.14).clamp(0.3, 0.7);
                let (r, g, b) = if fy < horizon {
                    let t = (fy / horizon).clamp(0.0, 1.0);
                    (40.0 + 95.0 * t, 68.0 + 100.0 * t, 115.0 + 95.0 * t)
                } else {
                    let t = ((fy - horizon) / (1.0 - horizon)).clamp(0.0, 1.0);
                    (175.0 - 70.0 * t, 190.0 - 65.0 * t, 215.0 - 55.0 * t)
                };
                pixels[idx] = r as u8;
                pixels[idx + 1] = g as u8;
                pixels[idx + 2] = b as u8;
                pixels[idx + 3] = 255;
            }
        }
        let _ = self
            .surface
            .push_bytes(ByteFrame { width: w, height: h, format: Format::Rgbx, color: ColorInfo::default(), planes: [pixels.clone(), Vec::new()] }, self.seq);
        let orig =
            CameraPose { eye: [0.0, -4.0, 1.7], forward: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 60.0, lens: Some(LensPose { fstop: 4.0, focus: 4.0 }) };
        let view = CameraPose {
            eye: [req.camera.right, -4.0 + req.camera.forward, 1.7 + req.camera.up],
            fov: if req.camera.fov == 0.0 { 60.0 } else { req.camera.fov },
            ..orig
        };
        (ShotInfo { frame: req.frame, size: [w, h], place: "Stage".into(), original: orig, view }, Arc::from(pixels))
    }
}

impl RenderBackend for SyntheticBackend {
    fn open_scene(&mut self, generation: u64, _scene: &str) {
        self.events.push_back(RenderEvent::Ready {
            generation,
            plan: self.plan.clone(),
            audio: None,
            audio_error: Some("Voorvertoning".into()),
            audio_pending: false,
        });
    }

    fn request_draw(&mut self, req: DrawRequest) {
        let (shot, pixels) = self.push_synthetic(&req);
        self.events.push_back(RenderEvent::Frame { generation: req.generation, request: Box::new(req), shot, pixels, distance: None, more_settle: 0 });
    }

    fn drain_events(&mut self) -> Vec<RenderEvent> {
        self.events.drain(..).collect()
    }

    fn set_waker(&mut self, _waker: rune::Waker) {}
    fn shutdown(&mut self) {}
}

fn build_state() -> RegieApp {
    let dir = std::env::temp_dir().join("heaven-regie-preview");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    let surface = NativeSurface::new();
    let mut backend = SyntheticBackend::new(surface.clone());
    let plan = backend.plan.clone();
    let (shot, pixels) = backend.push_synthetic(&DrawRequest {
        generation: 1,
        frame: 600,
        camera: Adjustment::default(),
        still: true,
        quality: heaven_regie::Preview::Normal,
        measure: None,
        live: None,
        studio: None,
    });
    let config = Config {
        game: "Heaven Preview".into(),
        film_command: "film".into(),
        scenes: vec![
            SceneInfo { name: "Opening".into(), lines: BTreeMap::from([("greeting".into(), "A   Welcome to the stage.".into())]) },
            SceneInfo { name: "Courtyard".into(), lines: BTreeMap::new() },
        ],
        initial: Some("Opening".into()),
        prepare_scene: Vec::new(),
        rune_args: Vec::new(),
    };
    let mut app = RegieApp::new(dir.clone(), dir.clone(), config, surface, Box::new(backend), AudioPlayer::silent()).unwrap();
    app.plan = Some(plan.clone());
    app.timeline_length = plan.frames as f32;
    app.view = Some(shot.clone());
    app.last_pixels = Some(pixels.clone());
    app.loading_message.clear();
    app.status = "Lokaal opgeslagen".into();
    app.show_time(600);
    let mut note = make_note(&plan, 600, 900, shot.clone(), Adjustment::default(), Some([0.22, 0.24, 0.34, 0.32]));
    note.text = "Licht iets warmer en camera iets lager.".into();
    let id = note.id.clone();
    save_annotated_png(&dir.join(format!("{id}.png")), note.shot.size, &pixels, note.area).unwrap();
    let mut note2 = make_note(&plan, 1120, 1120, shot, Adjustment::default(), None);
    note2.text = "Ze kijkt net naast de camera tijdens de begroeting.".into();
    let id2 = note2.id.clone();
    save_annotated_png(&dir.join(format!("{id2}.png")), note2.shot.size, &pixels, None).unwrap();
    app.book.insert("Opening".into(), vec![note, note2]);
    app.fixes = vec![
        FixEntry {
            id: "git:9a3f12b:0".into(),
            scene: "Opening".into(),
            anchor: FixAnchor { beat: Some("approach".into()), offset: 180, frame: Some(600), timecode: None, label: "approach +180f".into() },
            summary: "Licht op het gezicht iets warmer gezet en camera 15 cm lager geplaatst.".into(),
            note_id: Some(id.clone()),
            commit: Some("9a3f12b44e01".into()),
            date: Some("2026-12-31T09:40:00+01:00".into()),
            source: FixSource::Trailer,
        },
        FixEntry {
            id: "git:7c01de4:0".into(),
            scene: "Courtyard".into(),
            anchor: FixAnchor { beat: Some("gate".into()), offset: 24, frame: Some(240), timecode: None, label: "gate +24f".into() },
            summary: "Hand zakt niet meer door de leuning bij het openen.".into(),
            note_id: None,
            commit: Some("7c01de481122".into()),
            date: Some("2026-12-31T09:15:00+01:00".into()),
            source: FixSource::Trailer,
        },
        FixEntry {
            id: "git:4f10aa9:0".into(),
            scene: "Opening".into(),
            anchor: FixAnchor { beat: Some("establishing".into()), offset: 30, frame: Some(30), timecode: None, label: "establishing +30f".into() },
            summary: "Overgang van openingsshot vloeiender gemaakt.".into(),
            note_id: None,
            commit: Some("4f10aa998877".into()),
            date: Some("2026-12-30T18:10:00+01:00".into()),
            source: FixSource::Trailer,
        },
    ];
    app.fix_store.statuses.insert("git:4f10aa9:0".into(), FixStatus::Accepted);
    app.set_active_note(Some(id));
    app
}

fn scene_select(app: &mut RegieApp) {
    app.feedback_view = FeedbackView::Notes;
    app.select_fixed_notes();
}

fn scene_fixes(app: &mut RegieApp) {
    app.feedback_view = FeedbackView::Fixes;
    app.active_fix_id = Some("git:9a3f12b:0".into());
    app.active_area = None;
}

fn scene_camera(app: &mut RegieApp) {
    app.set_tab(SidebarTab::Camera);
    app.active_area = None;
    app.show_time(0);
    app.set_camera(Adjustment { right: 0.45, forward: 1.72, up: 0.06, pan: 15.0, tilt: 1.8, focus: 3.2, ..Adjustment::default() });
}

fn scene_mocap(app: &mut RegieApp) {
    let home = app.folder.join("MotionCapture");
    for (seconds, note) in [(4.2, ""), (12.6, "Neem vooral de glimlach aan het eind over.")] {
        let face = Some(FaceFile { file: "face.csv".into(), fps: 60, frames: 1, metahuman: true, ..FaceFile::default() });
        let about = Take { scene: "Opening".into(), who: Some("Ann".into()), seconds, fps: 30, begin: 600, face, note: note.into(), ..Take::default() };
        let take = Take::begin(&home, about).unwrap();
        take.save().unwrap();
    }
    app.mocap = Mocap::new(home);
    app.active_area = None;
    app.performer = Some("Ann".into());
    app.set_tab(SidebarTab::Mocap);
    app.select_take(app.takes.first().map(|it| it.id.clone()));
}

fn main() {
    let spec = AppSpec {
        min_size: Some((1020.0, 660.0)),
        scenes: &[("select", scene_select), ("fixes", scene_fixes), ("camera", scene_camera), ("mocap", scene_mocap)],
        setup: Some(|s: &mut RegieApp, waker| s.setup(waker)),
        poll: Some(|s: &mut RegieApp, now, tx| s.poll(now, tx)),
        on_key: Some(|s: &mut RegieApp, ev, tx| s.on_key_down(ev, tx)),
        ..AppSpec::without_init("Regie  /  Heaven Preview", (1320.0, 820.0), view::view)
    };
    App::new(spec).with_state(build_state()).run();
}
