//! Native GPU-rendered scene direction workspace for Heaven Engine games, built with Rune.
#![forbid(unsafe_code)]

pub mod app;
pub mod audio;
mod bench;
pub mod engine;
pub mod fixes;
pub mod mocap;
pub mod model;
pub mod view;

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    path::Path,
};

use anyhow::{Context, Result, bail};
use heaven_play::Host;
use rune::native_surface::NativeSurface;
use rune::{App, AppSpec, WindowEvent};

pub use model::{Adjustment, Config, Note, PlanSummary, Preview, SceneInfo, ShotInfo};

use crate::{app::RegieApp, audio::AudioPlayer, engine::GpuBackend};

/// Discover scenes containing `BuildData/Story/<Scene>/montage.json`.
pub fn discover_scenes(root: &Path) -> Vec<SceneInfo> {
    let story = root.join("BuildData/Story");
    let Ok(entries) = fs::read_dir(&story) else { return Vec::new() };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && path.join("montage.json").is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.into_iter().map(|name| SceneInfo { name, lines: BTreeMap::new() }).collect()
}

struct FolderLock {
    _file: File,
}

impl FolderLock {
    fn acquire(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder)?;
        let path = folder.join(".lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .context("Regie is al geopend of de map Saved/Regie is niet schrijfbaar.")?;
        file.try_lock().map_err(|_| anyhow::anyhow!("Regie is al geopend of de map Saved/Regie is niet schrijfbaar."))?;
        Ok(Self { _file: file })
    }
}

/// Launch the native Rune Regie desktop workspace in-process against `host`.
pub fn run(host: &Host, mut config: Config) -> Result<()> {
    let process_start = std::time::Instant::now();
    heaven_asset::trace::init();
    let _span_run = heaven_asset::trace::span("regie", "regie.run");
    if config.scenes.is_empty() {
        let _s = heaven_asset::trace::span("regie", "regie.discover_scenes");
        config.scenes = discover_scenes(&host.root);
    }
    if config.scenes.is_empty() {
        bail!("Geen scènes gevonden in {}", host.root.join("BuildData/Story").display());
    }
    let folder = host.root.join("Saved/Regie");
    let _lock = {
        let _s = heaven_asset::trace::span("regie", "regie.folder_lock");
        FolderLock::acquire(&folder)?
    };

    let surface = NativeSurface::new();
    let backend = {
        let _s = heaven_asset::trace::span("regie", "regie.spawn_backend");
        Box::new(GpuBackend::spawn(host.clone(), surface.clone(), config.prepare_scene.clone()))
    };
    let audio = {
        let _s = heaven_asset::trace::span("regie", "regie.audio_open");
        AudioPlayer::open()
    };
    let title = format!("Regie  /  {}", config.game);
    let rune_args = std::mem::take(&mut config.rune_args);
    let mut state = {
        let _s = heaven_asset::trace::span("regie", "regie.app_new");
        RegieApp::new(host.root.clone(), folder, config, surface, backend, audio)?
    };
    if let Some(bench_path) = std::env::var_os("HEAVEN_REGIE_BENCH").filter(|it| !it.is_empty()) {
        return bench::run_script(Path::new(&bench_path), state, process_start);
    }
    if rune_args.iter().any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--video" | "--out" | "--strip")) {
        let _s = heaven_asset::trace::span("regie", "regie.wait_initial_frame");
        state.wait_for_initial_frame(std::time::Duration::from_secs(180));
    }

    let spec = AppSpec {
        min_size: Some((1020.0, 660.0)),
        setup: Some(|s: &mut RegieApp, waker| s.setup(waker)),
        poll: Some(|s: &mut RegieApp, now, tx| s.poll(now, tx)),
        on_key: Some(|s: &mut RegieApp, ev, tx| s.on_key_down(ev, tx)),
        ..AppSpec::without_init(title, (1320.0, 820.0), view::view)
    };
    let mut app = App::new(spec)
        .with_state(state)
        .on_window_event(|s: &mut RegieApp, ev, _| {
            match ev {
                WindowEvent::Focused(false) => {
                    s.stop_flight();
                    s.monitor_drag = None;
                }
                WindowEvent::ModifiersChanged(mods) => {
                    s.live_mods = *mods;
                }
                _ => {}
            }
            false
        })
        .on_close(|s: &mut RegieApp, _| {
            if s.dirty {
                s.persist();
            }
            s.mocap.quit(s.frame);
            s.audio.clear();
            s.backend.shutdown();
            heaven_asset::trace::flush();
        });
    if !rune_args.is_empty() {
        let mut argv = vec!["regie".to_string()];
        argv.extend(rune_args);
        app = app.args(argv);
    }
    app.run();
    heaven_asset::trace::flush();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Arc;

    use rune::native_surface::{ByteFrame, ColorInfo, Format};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;
    use crate::{
        engine::{DrawRequest, RenderBackend, RenderEvent},
        model::{BeatSummary, BridgeSummary, CameraPose, CutSummary, LensPose},
    };

    struct MockBackend {
        surface: NativeSurface,
        plan: PlanSummary,
        events: VecDeque<RenderEvent>,
        requests: Vec<DrawRequest>,
        seq: u64,
    }

    impl MockBackend {
        fn new(surface: NativeSurface) -> Self {
            Self {
                surface,
                plan: PlanSummary {
                    scene: "Take".into(),
                    key: "version".into(),
                    fps: 30,
                    frames: 130,
                    beats: vec![
                        BeatSummary { id: "hello".into(), start: 0, end: 30, kind: "Line".into() },
                        BeatSummary { id: "door".into(), start: 32, end: 116, kind: "Cue".into() },
                    ],
                    bridges: vec![BridgeSummary { from: 1, to: 0, start: 118, end: 130 }],
                    people: vec!["A".into(), "B".into()],
                    cuts: vec![
                        CutSummary { frame: 0, directed: true, fov: 75.0, eyes: false },
                        CutSummary { frame: 40, directed: true, fov: 50.0, eyes: false },
                        CutSummary { frame: 90, directed: false, fov: 75.0, eyes: true },
                    ],
                },
                events: VecDeque::new(),
                requests: Vec::new(),
                seq: 0,
            }
        }
    }

    impl RenderBackend for MockBackend {
        fn open_scene(&mut self, generation: u64, scene: &str) {
            let mut plan = self.plan.clone();
            plan.scene = scene.to_string();
            self.events.push_back(RenderEvent::Ready { generation, plan, audio: None, audio_error: Some("silent".into()), audio_pending: false });
        }

        fn request_draw(&mut self, req: DrawRequest) {
            self.requests.push(req.clone());
            self.seq += 1;
            let [w, h] = [160u32, 90u32];
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            for px in pixels.chunks_exact_mut(4) {
                px.copy_from_slice(&[35, 65, 95, 255]);
            }
            let _ = self.surface.push_bytes(
                ByteFrame { width: w, height: h, format: Format::Rgbx, color: ColorInfo::default(), planes: [pixels.clone(), Vec::new()] },
                self.seq,
            );
            let orig =
                CameraPose { eye: [1.0, 2.0, 3.0], forward: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 75.0, lens: Some(LensPose { fstop: 8.0, focus: 2.0 }) };
            let view = CameraPose { eye: [orig.eye[0] + req.camera.right, orig.eye[1] + req.camera.forward, orig.eye[2] + req.camera.up], ..orig };
            self.events.push_back(RenderEvent::Frame {
                generation: req.generation,
                request: Box::new(req.clone()),
                shot: ShotInfo { frame: req.frame, size: [w, h], place: "Studio".into(), original: orig, view },
                pixels: Arc::from(pixels),
                distance: req.measure.map(|at| 4.0 + at[0]),
                more_settle: 0,
            });
        }

        fn drain_events(&mut self) -> Vec<RenderEvent> {
            self.events.drain(..).collect()
        }

        fn set_waker(&mut self, _waker: rune::Waker) {}
        fn shutdown(&mut self) {}
    }

    #[test]
    fn rune_runtime_drives_camera_notes_and_focus_isolation() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let surface = NativeSurface::new();
        let backend = Box::new(MockBackend::new(surface.clone()));
        let config = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::from([("hello".into(), "A   Hello there".into())]) }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        let state = RegieApp::new(dir.clone(), dir.clone(), config, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        rt.frame(0.0);
        rt.frame(0.016);
        assert!(rt.state.is_ready());
        assert_eq!(rt.state.frame, 0);

        // Press C -> Camera mode; pan right; hold W -> moves in turned direction.
        rt.key(KeyEvent { key: Key::Text("c".into()), mods: Mods::default() });
        rt.frame(0.048);
        assert_eq!(rt.state.tab, app::SidebarTab::Camera);
        rt.state.nudge_camera(Adjustment { pan: 90.0, ..Default::default() }, None);
        rt.key(KeyEvent { key: Key::Text("w".into()), mods: Mods::default() });
        rt.frame(0.080);
        rt.frame(0.120);
        assert!(rt.state.camera().right > 0.02, "W after +90 pan should move along original right");
        assert!(rt.state.camera().forward.abs() < 0.02);

        // Press M -> creates note with camera proposal and focuses note-editor.
        rt.state.stop_flight();
        rt.key(KeyEvent { key: Key::Text("m".into()), mods: Mods::default() });
        rt.frame(0.160);
        rt.frame(0.180);
        assert_eq!(rt.state.entries().len(), 1);
        assert_eq!(rt.state.tab, app::SidebarTab::Feedback);

        // Typing 'c' and 'w' while note-editor is focused does NOT switch to Camera mode.
        rt.key(KeyEvent { key: Key::Text("c".into()), mods: Mods::default() });
        rt.key(KeyEvent { key: Key::Text("w".into()), mods: Mods::default() });
        rt.frame(0.232);
        assert_eq!(rt.state.tab, app::SidebarTab::Feedback);
        assert_eq!(rt.state.entries()[0].text, "cw");

        // Escape blurs editor so C works again.
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.266);
        rt.key(KeyEvent { key: Key::Text("c".into()), mods: Mods::default() });
        rt.frame(0.296);
        assert_eq!(rt.state.tab, app::SidebarTab::Camera);

        // Camera cut navigation with ] and [ jumps across detected cuts.
        rt.key(KeyEvent { key: Key::Text("]".into()), mods: Mods::default() });
        rt.frame(0.320);
        assert_eq!(rt.state.frame, 40);
        assert_eq!(rt.state.current_cut_index(), Some(1));
        rt.key(KeyEvent { key: Key::Text("]".into()), mods: Mods::default() });
        rt.frame(0.340);
        assert_eq!(rt.state.frame, 90);
        assert_eq!(rt.state.current_cut_index(), Some(2));
        rt.key(KeyEvent { key: Key::Text("[".into()), mods: Mods::default() });
        rt.frame(0.360);
        assert_eq!(rt.state.frame, 40);

        let _ = fs::remove_dir_all(&dir);
    }

    fn open_app(name: &str) -> (std::path::PathBuf, Runtime<RegieApp>) {
        let dir = std::env::temp_dir().join(format!("heaven-regie-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let surface = NativeSurface::new();
        let backend = Box::new(MockBackend::new(surface.clone()));
        let config = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::new() }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        let state = RegieApp::new(dir.clone(), dir.clone(), config, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        rt.frame(0.0);
        rt.frame(0.016);
        assert!(rt.state.is_ready());
        (dir, rt)
    }

    #[test]
    fn a_camera_belongs_to_one_shot() {
        let (dir, mut rt) = open_app("shots");
        rt.state.seek(20, true);
        rt.frame(0.032);
        rt.state.step_camera_field(Adjustment { right: 0.25, ..Default::default() });
        rt.frame(0.048);
        let first = rt.state.camera();
        assert_eq!(rt.state.displayed_camera, first);

        // The next shot is as it was staged, gets a camera of its own, and leaves the first one alone.
        rt.state.next_cut();
        rt.frame(0.064);
        assert_eq!((rt.state.frame, rt.state.camera(), rt.state.displayed_camera), (40, Adjustment::default(), Adjustment::default()));
        rt.state.step_camera_field(Adjustment { up: 0.5, ..Default::default() });
        rt.frame(0.080);
        rt.state.seek(39, true);
        rt.frame(0.096);
        assert_eq!((rt.state.camera(), rt.state.displayed_camera), (first, first));
        rt.state.reset_camera();
        rt.frame(0.104);
        rt.state.seek(89, true);
        rt.frame(0.112);
        assert_eq!(rt.state.displayed_camera.up, 0.5);

        // Played across the cut, no picture of the next shot has the camera of this one.
        rt.state.playing = true;
        rt.state.play_origin_frame = 89;
        rt.state.play_origin_clock = rt.state.clock_now;
        rt.frame(1.5 / 30.0);
        rt.frame(0.001);
        assert_eq!((rt.state.frame, rt.state.displayed_camera), (90, Adjustment::default()));
        rt.state.pause(false);

        // A range from one shot to another is seen with the camera of the one it begins in.
        let x = |rt: &Runtime<RegieApp>, frame: f32| rt.state.timeline_x(frame, 1252.0) + 14.0;
        rt.state.ranging_armed = true;
        let (from, to) = (x(&rt, 60.0), x(&rt, 100.0));
        rt.pointer_down(from, 700.0);
        rt.frame(0.2);
        rt.pointer_move(to, 700.0);
        rt.frame(0.216);
        rt.pointer_up(to, 700.0);
        rt.frame(0.232);
        rt.frame(0.248);
        let note = &rt.state.entries()[0];
        assert!(note.start < 90 && note.end >= 90, "{} to {}", note.start, note.end);
        assert_eq!(note.camera.up, 0.5);

        // A step right after a jump counts from the shot that one sees then, and a key held across the cut does not fly on.
        rt.state.set_tab(app::SidebarTab::Camera);
        rt.state.reset_camera();
        rt.frame(0.016);
        rt.state.held_keys.insert('w');
        rt.state.next_cut();
        assert!(rt.state.held_keys.is_empty());
        rt.state.step_camera_field(Adjustment { fov: 2.0, ..Default::default() });
        for _ in 0..4 {
            rt.frame(0.016);
        }
        assert_eq!(rt.state.camera(), Adjustment { fov: 77.0, ..Default::default() });

        // What was still being played when somebody took hold of the picture does not replace the frame that it stopped at.
        rt.state.seek(20, true);
        rt.frame(0.016);
        rt.state.send_draw(22, false);
        rt.state.monitor_drag = Some(app::MonitorDrag {
            camera_mode: false,
            truck: false,
            dragged: true,
            focuses: false,
            start_x: 0.0,
            start_y: 0.0,
            last_x: 0.0,
            last_y: 0.0,
            previous_area: None,
        });
        rt.frame(0.016);
        rt.state.monitor_drag = None;
        assert_eq!((rt.state.frame, rt.state.view.as_ref().unwrap().frame), (20, 20));

        // Something that waits for another shot is not done to this one, and asks for its picture by itself.
        rt.state.show_time(100);
        rt.state.nudge_camera(Adjustment { up: 1.0, ..Default::default() }, None);
        assert!(!rt.state.waiting.is_empty() && rt.state.in_flight);
        rt.state.show_time(20);
        assert!(rt.state.waiting.is_empty());
        rt.state.show_time(100);
        rt.state.nudge_camera(Adjustment { up: 1.0, ..Default::default() }, None);
        for _ in 0..4 {
            rt.frame(0.016);
        }
        assert_eq!(rt.state.camera().up, 1.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_camera_out_of_somebodys_eyes_stands_still_until_told_otherwise() {
        let (dir, mut rt) = open_app("eyes");
        rt.state.seek(95, true);
        rt.frame(0.032);
        // Only looking around stays in her head.
        rt.state.step_camera_field(Adjustment { pan: 5.0, ..Default::default() });
        assert_eq!(rt.state.camera().still, None);
        rt.state.step_camera_field(Adjustment { forward: -4.0, ..Default::default() });
        assert_eq!(rt.state.camera().still.map(|it| it.frame), Some(95));
        rt.frame(0.016);
        rt.state.set_still(false);
        rt.state.step_camera_field(Adjustment { forward: -1.0, ..Default::default() });
        assert_eq!((rt.state.camera().still, rt.state.camera().forward), (None, -5.0));

        // Asked again before the picture is there, it waits for that and counts from the frame that is shown then.
        rt.frame(0.016);
        rt.state.reset_camera();
        rt.state.seek(100, true);
        rt.state.set_still(true);
        rt.state.step_camera_field(Adjustment { up: 1.0, ..Default::default() });
        assert!(rt.state.camera().is_empty());
        for _ in 0..4 {
            rt.frame(0.016);
        }
        let camera = rt.state.camera();
        assert_eq!((camera.still.map(|it| it.frame), camera.up), (Some(100), 1.0));
        assert_eq!(rt.state.displayed_camera, camera);

        // A shot from outside moves along, as before.
        rt.state.seek(45, true);
        rt.frame(0.048);
        rt.state.step_camera_field(Adjustment { forward: -4.0, ..Default::default() });
        assert_eq!(rt.state.camera().still, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_in_the_picture_makes_the_lens_sharp_there() {
        let (dir, mut rt) = open_app("focus");
        rt.state.set_tab(app::SidebarTab::Camera);
        rt.frame(0.032);
        rt.pointer_down(300.0, 250.0);
        rt.frame(0.048);
        // A hand that shakes a little neither turns the camera nor loses the click.
        rt.pointer_move(301.0, 251.0);
        rt.pointer_up(301.0, 251.0);
        for step in 4..8 {
            rt.frame(0.016 * f64::from(step));
        }
        let camera = rt.state.camera();
        assert!(camera.focus > 4.0 && camera.focus < 5.0, "{camera:?}");
        assert_eq!(camera, Adjustment { focus: camera.focus, ..Default::default() });
        assert_eq!(rt.state.displayed_camera, camera);
        assert!(rt.state.measuring.is_none());

        // The buttons go on from there, and the shot gets its own focus back.
        rt.click("focus-plus");
        rt.frame(0.144);
        assert!(rt.state.camera().focus > camera.focus);
        rt.click("fstop-minus");
        rt.frame(0.160);
        assert_eq!(rt.state.camera().fstop, 6.3);
        rt.click("lens-auto");
        rt.frame(0.176);
        assert!(rt.state.camera().is_empty());

        // While the original is shown, a step still goes on from where the moved camera is sharp.
        rt.state.step_camera_field(Adjustment { forward: -8.0, ..Default::default() });
        rt.frame(0.016);
        rt.state.toggle_original();
        rt.frame(0.016);
        rt.state.step_camera_field(Adjustment { focus: 1.0, ..Default::default() });
        assert_eq!(rt.state.camera().focus, 11.0);
        rt.state.reset_camera();
        rt.frame(0.016);

        // Taken back, or played on, before the answer came.
        for take_back in [RegieApp::reset_camera, RegieApp::toggle_original, RegieApp::lens_follows_shot] {
            rt.state.focus_on([0.5, 0.5]);
            take_back(&mut rt.state);
            rt.frame(0.016);
            rt.frame(0.016);
            assert!(rt.state.camera().is_empty());
            rt.state.show_original = false;
        }

        // Asked one after the other before the picture of this shot is there, they are done in that order.
        rt.state.seek(50, true);
        rt.state.step_camera_field(Adjustment { pan: 1.0, focus: 1.0, ..Default::default() });
        rt.state.lens_follows_shot();
        rt.state.focus_on([0.5, 0.5]);
        for _ in 0..6 {
            rt.frame(0.016);
        }
        assert_eq!(rt.state.camera(), Adjustment { pan: 1.0, focus: 4.5, ..Default::default() });
        rt.state.reset_camera();
        rt.frame(0.016);

        // What was asked before the camera moved on is not an answer any more.
        rt.state.focus_on([0.5, 0.5]);
        rt.state.nudge_camera(Adjustment { pan: 10.0, ..Default::default() }, None);
        rt.frame(0.192);
        rt.frame(0.208);
        assert_eq!(rt.state.camera(), Adjustment { pan: 10.0, ..Default::default() });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quality_switch_area_hatch_range_hatch_and_clipboard_work() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-full-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let surface = NativeSurface::new();
        let backend = Box::new(MockBackend::new(surface.clone()));
        let config = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::from([("hello".into(), "A   Hello".into())]) }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        let state = RegieApp::new(dir.clone(), dir.clone(), config, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        rt.frame(0.0);
        rt.frame(0.016);
        assert!(rt.state.is_ready());

        // Switch quality while keeping frame and camera proposal intact.
        rt.state.seek(28, true);
        rt.frame(0.032);
        rt.state.step_camera_field(Adjustment { right: 0.25, ..Default::default() });
        rt.frame(0.048);
        rt.state.set_quality(Preview::Ultra);
        rt.frame(0.064);
        assert_eq!(rt.state.frame, 28);
        assert_eq!(rt.state.quality, Preview::Ultra);
        assert!((rt.state.camera().right - 0.25).abs() < 1e-4);

        // Dragging an area box on the monitor creates a note with area + PNG on disk.
        rt.pointer_down(200.0, 180.0);
        rt.frame(0.080);
        rt.pointer_move(420.0, 320.0);
        rt.frame(0.096);
        assert!(rt.state.active_area.is_some());
        rt.pointer_up(420.0, 320.0);
        rt.frame(0.112);
        rt.frame(0.128);
        assert_eq!(rt.state.entries().len(), 1);
        assert!(rt.state.entries()[0].area.is_some());
        let png_path = dir.join(format!("{}.png", rt.state.entries()[0].id));
        assert!(png_path.is_file());

        // Copying puts the instructions and the picture on the clipboard as files, with text beside them.
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.frame(0.132);
        rt.click("copy-all");
        rt.frame(0.136);
        rt.frame(0.140);
        let copied = clipboard.content().expect("a copy");
        assert_eq!(copied.files().len(), 2);
        assert!(copied.files().iter().all(|file| file.is_file()));
        assert!(copied.text().contains(copied.files()[0].parent().unwrap().to_str().unwrap()));
        let offered = String::from_utf8(clipboard.read_format("text/uri-list").expect("files other programs can read")).unwrap();
        assert_eq!(offered.lines().filter(|line| line.starts_with("file:///")).count(), 2);
        assert_eq!(rt.state.status, "Gekopieerd met 1 beeld");

        // Notes on a scene that is not open stay where they are.
        let elsewhere = Note { id: "elsewhere".into(), scene: "Other".into(), ..rt.state.entries()[0].clone() };
        rt.state.scenes.push(SceneInfo { name: "Other".into(), lines: BTreeMap::new() });
        rt.state.book.insert("Other".into(), vec![elsewhere]);
        rt.click("copy-all");
        rt.frame(0.1404);
        rt.frame(0.1408);
        let copied = clipboard.content().expect("a copy");
        assert_eq!(copied.files().len(), 2);
        assert!(copied.text().contains("## Take") && !copied.text().contains("## Other"));

        clipboard.fail_writes(Some("vol"));
        rt.click("copy-all");
        rt.frame(0.141);
        rt.frame(0.142);
        assert_eq!(rt.state.status, "Kopiëren mislukt: vol");
        clipboard.fail_writes(None);

        // Delete & undo restore.
        rt.state.delete_active_note();
        assert_eq!(rt.state.entries().len(), 0);
        rt.state.restore_deleted_note();
        rt.frame(0.144);
        assert_eq!(rt.state.entries().len(), 1);

        // Lockfile rejects a second instance while held, and releases on drop.
        let lock = FolderLock::acquire(&dir).unwrap();
        assert!(FolderLock::acquire(&dir).is_err());
        drop(lock);
        assert!(FolderLock::acquire(&dir).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_performed_face_is_on_the_character_only_while_somebody_records_motion() {
        let (dir, mut rt) = open_app("mocap");
        let home = dir.join("recordings");
        let face = |jaw: f32| mocap::livelink::Face {
            stamp: f64::from(jaw),
            names: Arc::from(["CTRL_expressions_jawOpen".to_owned()]),
            values: Arc::from([jaw]),
            head: [0.2 + jaw, 0.0, 0.0],
        };
        rt.state.mocap = mocap::Mocap::new(home.clone());
        rt.state.mocap.open_here();
        rt.key(KeyEvent { key: Key::Text("v".into()), mods: Mods::default() });
        rt.frame(0.016);
        assert_eq!((rt.state.tab, rt.state.performer.as_deref()), (app::SidebarTab::Mocap, Some("A")));

        // She stands in the studio, and the mouse goes around her there and marks nothing.
        let studio = rt.state.studio_now().unwrap();
        assert_eq!(studio.who, "A");
        rt.state.studio.color = 2;
        assert!(rt.state.studio_now().unwrap().color.min_element() > 0.99);
        for view in [app::MocapView::Scene, app::MocapView::Camera] {
            rt.state.mocap_view = view;
            assert!(rt.state.studio_now().is_none());
        }
        rt.state.mocap_view = app::MocapView::Studio;

        // With nothing new there is nothing to draw, for a while.
        let tells = |rt: &mut Runtime<RegieApp>, now: f64| {
            let (mut changed, now) = (false, rt.state.clock_now + now);
            rt.update(|s, tx| changed = s.poll(now, tx));
            changed
        };
        assert!(!tells(&mut rt, 0.01) && tells(&mut rt, 0.3));

        // The first face looks straight ahead, and the next one is turned against that.
        rt.state.mocap.sees(face(0.0));
        rt.frame(0.016);
        rt.state.mocap.sees(face(0.5));
        let live = rt.state.live_at(0).unwrap();
        let own = live.face.unwrap();
        assert_eq!((live.who.as_str(), own.values[0], own.head, live.body), ("A", 0.5, [0.5, 0.0, 0.0], None));
        rt.state.live = false;
        assert!(rt.state.live_at(0).is_none());
        rt.state.live = true;

        // While it counts down nobody can go elsewhere by accident, and Escape ends it without a folder.
        rt.key(KeyEvent { key: Key::Text("r".into()), mods: Mods::default() });
        rt.frame(0.016);
        assert!(rt.state.mocap.is_busy());
        rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
        rt.frame(0.016);
        assert_eq!(rt.state.frame, 0);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.016);
        assert!(!rt.state.mocap.is_busy() && mocap::store::takes(&home, "Take").is_empty());

        // A recording plays on the one it was made for, on the frames that it was made on.
        let about = mocap::store::Take {
            game: "Sample".into(),
            scene: "Take".into(),
            who: Some("B".into()),
            fps: 30,
            begin: 40,
            end: 70,
            seconds: 1.0,
            face: Some(mocap::store::FaceFile { file: "face.csv".into(), fps: 60, frames: 61, metahuman: true, ..Default::default() }),
            ..Default::default()
        };
        let take = mocap::store::Take::begin(&home, about).unwrap();
        let rows = (0..=60).map(|it| (Arc::from([it as f32 / 60.0]), [0.0; 3])).collect();
        mocap::store::Track { names: face(0.0).names, rows, lost: Vec::new() }.write(&take.path("face.csv")).unwrap();
        take.save().unwrap();
        rt.state.set_tab(app::SidebarTab::Mocap);
        rt.state.select_take(Some(take.id.clone()));
        // It scrolls to what one can do with it by itself.
        for _ in 0..60 {
            rt.frame(0.016);
        }
        let tap = |rt: &mut Runtime<RegieApp>, key: &str| {
            rt.click(key);
            rt.frame(0.016);
        };
        tap(&mut rt, "take-play");
        assert!(rt.state.playing && rt.state.replay.is_some());
        let half = rt.state.live_at(55).unwrap();
        assert!(half.who == "B" && (half.face.as_ref().unwrap().values[0] - 0.5).abs() < 1e-3, "{half:?}");
        rt.frame(2.0);
        rt.frame(0.016);
        assert!(!rt.state.playing && rt.state.replay.is_none());
        assert_eq!(rt.state.frame, 70);

        // What an agent has to know is on the clipboard, and what somebody writes about it is kept.
        rt.state.take_editor.text = "Only the smile.".into();
        rt.frame(0.016);
        tap(&mut rt, "take-copy");
        let copied = rt.state.last_clipboard.clone().unwrap();
        assert!(copied.contains("Only the smile.") && copied.contains(&*take.folder.to_string_lossy()));
        assert_eq!(mocap::store::takes(&home, "Take")[0].note, "Only the smile.");

        // Somewhere else she has her own face again.
        rt.state.set_tab(app::SidebarTab::Camera);
        assert!(rt.state.live_at(0).is_none());
        rt.state.mocap.quit(0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bulk_delete_and_batch_undo_work_with_select_mode_and_modifiers() {
        let (dir, mut rt) = open_app("bulk-delete");
        for (frame, text) in [(10, "Eerste"), (40, "Tweede"), (80, "Derde"), (110, "Vierde")] {
            rt.state.seek(frame, true);
            rt.frame(0.016);
            rt.key(KeyEvent { key: Key::Text("m".into()), mods: Mods::default() });
            rt.frame(0.016);
            rt.frame(0.016);
            rt.state.editor.text = text.into();
            rt.frame(0.016);
            rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
            rt.frame(0.016);
        }
        assert_eq!(rt.state.entries().len(), 4);
        let notes = rt.state.entries().to_vec();

        // Enter select mode, Ctrl+click first, Shift+click third -> selects 0..=2 without seeking.
        rt.state.seek(110, true);
        rt.frame(0.016);
        rt.state.click_note(&notes[0], Mods { ctrl: true, ..Mods::default() });
        rt.state.click_note(&notes[2], Mods { shift: true, ..Mods::default() });
        rt.frame(0.016);
        assert!(rt.state.is_selecting());
        assert_eq!(rt.state.selected_notes.len(), 3);
        assert_eq!(rt.state.frame, 110, "selecting notes must not seek or render");

        // Delete selected notes via UI button -> removes 3 at once, leaves 1.
        rt.click("btn-delete-selected");
        rt.frame(0.016);
        assert_eq!(rt.state.entries().len(), 1);
        assert_eq!(rt.state.entries()[0].text, "Vierde");
        assert!(!rt.state.is_selecting());

        // Single Undo restores all 3 deleted notes at once.
        rt.click("btn-undo");
        rt.frame(0.016);
        assert_eq!(rt.state.entries().len(), 4);

        // Select all via button and delete with Delete key.
        rt.click("btn-select-mode");
        rt.frame(0.016);
        rt.click("btn-select-all");
        rt.frame(0.016);
        assert_eq!(rt.state.selected_notes.len(), 4);
        rt.key(KeyEvent { key: Key::Delete, mods: Mods::default() });
        rt.frame(0.016);
        assert_eq!(rt.state.entries().len(), 0);
        rt.state.restore_deleted_note();
        rt.frame(0.016);
        assert_eq!(rt.state.entries().len(), 4);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixes_jump_across_scenes_avoid_old_camera_override_paste_and_reply() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-fixes-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let surface = NativeSurface::new();
        let backend = Box::new(MockBackend::new(surface.clone()));
        let config = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::new() }, SceneInfo { name: "Second".into(), lines: BTreeMap::new() }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        let state = RegieApp::new(dir.clone(), dir.clone(), config, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.frame(0.0);
        rt.frame(0.016);
        assert!(rt.state.is_ready());

        // Create a note with a camera override on shot 2 (frame 40 -> beat `door` starts at 32, so +10f = 42).
        rt.state.seek(42, true);
        rt.frame(0.016);
        rt.state.step_camera_field(Adjustment { right: 0.75, ..Default::default() });
        rt.frame(0.016);
        rt.key(KeyEvent { key: Key::Text("m".into()), mods: Mods::default() });
        rt.frame(0.016);
        rt.frame(0.016);
        rt.state.editor.text = "Camera staat te ver links.".into();
        rt.frame(0.016);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.016);
        let orig_note_id = rt.state.entries()[0].id.clone();

        // Paste two fixes via clipboard (one linked to orig_note_id in Take, one in Second).
        let clip_text = format!(
            "Regie-Fix: Take | door +10f | Camera 20 cm naar rechts gezet [note:{orig_note_id}]\n\
             Regie-Fix: Second | hello +12f | Licht op het gezicht verhoogd"
        );
        clipboard.set_text(&clip_text);
        rt.click("subtab-fixes");
        rt.frame(0.016);
        rt.click("btn-paste-fixes");
        rt.frame(0.032);
        rt.frame(0.048);
        assert_eq!(rt.state.open_fix_count(), 2);
        assert_eq!(rt.state.open_fix_count_for_scene("Take"), 1);
        assert_eq!(rt.state.open_fix_count_for_scene("Second"), 1);

        // Linked note can be bulk-selected via `Selecteer gefixte`.
        assert!(rt.state.fixed_note_ids_in_scene().contains(&orig_note_id));
        rt.state.select_fixed_notes();
        assert_eq!(rt.state.selected_notes.len(), 1);
        rt.state.clear_selection();

        // Jump to fix in Take: resolves `door +10f` = 42 and shows original camera (NOT the old 0.75m override).
        let take_fix_id = rt.state.fixes.iter().find(|f| f.scene == "Take").unwrap().id.clone();
        let second_fix_id = rt.state.fixes.iter().find(|f| f.scene == "Second").unwrap().id.clone();
        rt.state.jump_to_fix(&take_fix_id);
        rt.frame(0.064);
        assert_eq!(rt.state.frame, 42);
        assert_eq!(rt.state.displayed_camera, Adjustment::default(), "jumping to a fix must show the new build's camera");

        // Reply to fix: marks fix Replied, creates a follow-up note with `reply_to` context.
        rt.click(&format!("fix-reply-{take_fix_id}"));
        rt.frame(0.080);
        rt.frame(0.096);
        assert_eq!(rt.state.fix_status(&take_fix_id), Some(fixes::FixStatus::Replied));
        assert_eq!(rt.state.entries().len(), 2);
        let reply_note = rt.state.active_note().expect("reply note active");
        let reply = reply_note.reply_to.as_ref().expect("reply_to set");
        assert_eq!(reply.summary, "Camera 20 cm naar rechts gezet");
        assert_eq!(reply.original_note.as_deref(), Some("Camera staat te ver links."));
        rt.state.editor.text = "Nog iets te ver rechts.".into();
        rt.frame(0.112);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.128);

        // `Kopieer alles` includes the reply context and note_id.
        rt.click("copy-all");
        rt.frame(0.144);
        rt.frame(0.160);
        let copied = rt.state.last_clipboard.as_deref().unwrap();
        assert!(copied.contains("Reactie op eerdere fix: \"Camera 20 cm naar rechts gezet\""));
        assert!(copied.contains("Nog iets te ver rechts."));

        // Jump to fix in Second: automatically switches scene and seeks to `hello +12f` = 12.
        rt.state.jump_to_fix(&second_fix_id);
        rt.frame(0.176);
        rt.frame(0.192);
        assert_eq!(rt.state.scene_name(), "Second");
        assert_eq!(rt.state.frame, 12);

        // Accept and reopen persist to `.seen_fixes.json`.
        rt.state.accept_fix(&second_fix_id);
        assert_eq!(rt.state.open_fix_count(), 0);
        let reloaded = fixes::read_fix_store(&dir.join(fixes::FIX_STORE_FILE)).unwrap();
        assert_eq!(reloaded.statuses.get(&second_fix_id), Some(&fixes::FixStatus::Accepted));
        rt.state.reopen_fix(&second_fix_id);
        assert_eq!(rt.state.open_fix_count(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn review_regressions_empty_selection_delete_overlapping_pin_direct_reply_interrupted_reply_and_store_errors() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-review-reg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 1. Unsupported fix-store version must fail loudly instead of silently overwriting on startup.
        fs::write(dir.join(fixes::FIX_STORE_FILE), r#"{"version":99,"statuses":{},"pasted":[]}"#).unwrap();
        let surface = NativeSurface::new();
        let bad_cfg = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::new() }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        assert!(
            RegieApp::new(dir.clone(), dir.clone(), bad_cfg.clone(), surface.clone(), Box::new(MockBackend::new(surface.clone())), AudioPlayer::silent())
                .is_err()
        );
        fs::remove_file(dir.join(fixes::FIX_STORE_FILE)).unwrap();

        // 2. Build runtime with ProgressiveMockBackend so captures can be interrupted mid-settle.
        let backend = Box::new(ProgressiveMockBackend { inner: MockBackend::new(surface.clone()), settle_step: 0, total_extra: 2 });
        let state = RegieApp::new(dir.clone(), dir.clone(), bad_cfg, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        for i in 0..8 {
            rt.frame(i as f64 * 0.016);
        }
        assert!(rt.state.is_ready() && rt.state.displayed_settled);

        // Create two notes sharing the exact same start frame (frame 20), plus a range note covering 20..80 with camera+area.
        rt.state.seek(20, true);
        for i in 8..16 {
            rt.frame(i as f64 * 0.016);
        }
        rt.state.step_camera_field(Adjustment { right: 0.9, ..Default::default() });
        for i in 16..24 {
            rt.frame(i as f64 * 0.016);
        }
        rt.update(|s, tx| s.add_note(20, 80, Some([0.1, 0.1, 0.5, 0.5]), tx));
        for i in 24..32 {
            rt.frame(i as f64 * 0.016);
        }
        rt.state.editor.text = "Alpha".into();
        rt.frame(0.55);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.57);
        rt.update(|s, tx| s.add_note(20, 20, None, tx));
        for i in 36..44 {
            rt.frame(i as f64 * 0.016);
        }
        rt.state.editor.text = "Beta".into();
        rt.frame(0.75);
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.77);
        let original_order: Vec<String> = rt.state.entries().iter().map(|n| n.text.clone()).collect();
        assert_eq!(original_order, vec!["Alpha", "Beta"]);

        // Empty selection mode: Selecteer -> Alles -> Geen -> Delete must NOT delete the active note.
        rt.click("btn-select-mode");
        rt.frame(0.80);
        rt.click("btn-select-all");
        rt.frame(0.82);
        rt.click("btn-select-all");
        rt.frame(0.84);
        assert!(rt.state.select_mode && rt.state.selected_notes.is_empty());
        rt.key(KeyEvent { key: Key::Delete, mods: Mods::default() });
        rt.frame(0.86);
        assert_eq!(rt.state.entries().len(), 2, "Delete in empty select mode must not remove the active note");

        // Batch delete & undo preserves exact order of notes sharing the same start frame.
        rt.click("btn-select-all");
        rt.frame(0.88);
        rt.click("btn-delete-selected");
        rt.frame(0.90);
        assert_eq!(rt.state.entries().len(), 0);
        rt.click("btn-undo");
        rt.frame(0.92);
        let restored_order: Vec<String> = rt.state.entries().iter().map(|n| n.text.clone()).collect();
        assert_eq!(restored_order, original_order);

        // Select the first range note (20..80, has camera + area), then paste a fix at `door +10f` (= 42, inside 20..80!).
        let first_note = rt.state.entries()[0].clone();
        rt.state.select_note(&first_note);
        for i in 60..68 {
            rt.frame(i as f64 * 0.016);
        }
        assert!(rt.state.active_area.is_some());
        assert_eq!(rt.state.import_pasted_fixes("Regie-Fix: Take | door +10f | Camera bijgesteld"), 1);
        let fix_id = rt.state.fixes[0].id.clone();
        rt.frame(1.10);

        // Direct reply immediately after paste (without jumping first): must target frame 42, clear old area, and NOT mark Replied if interrupted!
        rt.click(&format!("fix-reply-{fix_id}"));
        assert!(rt.state.pending_note.is_some());
        let pending = rt.state.pending_note.as_ref().unwrap();
        assert_eq!(pending.start, 42, "direct reply after paste must target the fix frame, not the previous frame");
        assert_eq!(pending.camera, Adjustment::default(), "direct reply must use the new build's camera");
        assert!(pending.area.is_none(), "direct reply must not inherit the previous note's area");
        assert_eq!(rt.state.fix_status(&fix_id), None, "fix must not be marked Replied before capture finishes");

        // Interrupt capture with Escape -> fix stays Open and no note is added.
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(1.15);
        assert!(rt.state.pending_note.is_none());
        assert_eq!(rt.state.fix_status(&fix_id), None);
        assert_eq!(rt.state.entries().len(), 2);

        // Timeline click on mint fix diamond at frame 42 (inside note's 20..80 range!) opens the fix, not the note.
        let fix_x = rt.state.timeline_x(42.0, 1252.0) + 14.0;
        rt.pointer_down(fix_x, 660.0);
        rt.pointer_up(fix_x, 660.0);
        for i in 75..83 {
            rt.frame(i as f64 * 0.016);
        }
        assert_eq!(rt.state.feedback_view, app::FeedbackView::Fixes);
        assert_eq!(rt.state.active_fix_id.as_deref(), Some(fix_id.as_str()));
        assert_eq!(rt.state.frame, 42);
        assert_eq!(rt.state.displayed_camera, Adjustment::default());

        // Overlapping fix jump while a scene is still loading replaces the queued jump instead of leaving the old one.
        rt.state.import_pasted_fixes("Regie-Fix: Take | hello +5f | Tweede fix");
        let second_fix_id = rt.state.fixes[0].id.clone();
        rt.state.plan = None;
        rt.state.autoplay = true;
        rt.state.pending_fix_jump = Some(app::PendingFixJump { fix_id: fix_id.clone(), reply: false });
        rt.state.jump_to_fix(&second_fix_id);
        assert_eq!(rt.state.pending_fix_jump.as_ref().map(|j| j.fix_id.as_str()), Some(second_fix_id.as_str()));
        assert!(!rt.state.autoplay, "navigating to a fix must clear pending autoplay");

        // Escape cancels a queued fix jump and clears active_fix_id so a subsequent reply resolves the anchor instead of frame 0.
        rt.state.active_fix_id = Some(second_fix_id.clone());
        rt.state.pending_fix_jump = Some(app::PendingFixJump { fix_id: second_fix_id.clone(), reply: true });
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(1.50);
        assert!(rt.state.pending_fix_jump.is_none(), "Escape must cancel a queued fix jump or reply");
        assert!(rt.state.active_fix_id.is_none(), "cancelling a queued jump must clear active_fix_id");

        // Now restore plan at frame 0 and reply directly to `second_fix_id` (`hello +5f` = 5): must capture frame 5, not 0.
        rt.state.open_current_scene();
        for i in 0..8 {
            rt.frame(1.60 + i as f64 * 0.016);
        }
        assert_eq!(rt.state.frame, 0);
        rt.update(|s, tx| s.reply_to_fix(&second_fix_id, tx));
        assert_eq!(rt.state.pending_note.as_ref().map(|p| p.start), Some(5));
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(1.80);

        // Entering Mocap also cancels any queued fix jump and clears active_fix_id.
        rt.state.active_fix_id = Some(second_fix_id.clone());
        rt.state.pending_fix_jump = Some(app::PendingFixJump { fix_id: second_fix_id, reply: true });
        rt.state.set_tab(app::SidebarTab::Mocap);
        assert!(rt.state.pending_fix_jump.is_none(), "entering Mocap must cancel a queued fix jump or reply");
        assert!(rt.state.active_fix_id.is_none(), "entering Mocap must clear active_fix_id for cancelled jump");

        let _ = fs::remove_dir_all(&dir);
    }

    struct ProgressiveMockBackend {
        inner: MockBackend,
        settle_step: u8,
        total_extra: u8,
    }

    impl RenderBackend for ProgressiveMockBackend {
        fn open_scene(&mut self, generation: u64, scene: &str) {
            self.settle_step = 0;
            self.inner.open_scene(generation, scene);
        }

        fn request_draw(&mut self, req: DrawRequest) {
            self.inner.requests.push(req.clone());
            self.inner.seq += 1;
            let more_settle = if req.still {
                self.settle_step = 0;
                self.total_extra
            } else {
                self.settle_step = self.settle_step.saturating_add(1);
                0
            };
            // Encode settle step in the pixel color so the test can verify which frame was captured.
            let shade = 40u8.saturating_add(self.settle_step.saturating_mul(80));
            let [w, h] = [160u32, 90u32];
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            for px in pixels.chunks_exact_mut(4) {
                px.copy_from_slice(&[shade, shade, shade, 255]);
            }
            let _ = self.inner.surface.push_bytes(
                ByteFrame { width: w, height: h, format: Format::Rgbx, color: ColorInfo::default(), planes: [pixels.clone(), Vec::new()] },
                self.inner.seq,
            );
            let orig =
                CameraPose { eye: [1.0, 2.0, 3.0], forward: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 75.0, lens: Some(LensPose { fstop: 8.0, focus: 2.0 }) };
            self.inner.events.push_back(RenderEvent::Frame {
                generation: req.generation,
                request: Box::new(req.clone()),
                shot: ShotInfo { frame: req.frame, size: [w, h], place: "Studio".into(), original: orig, view: orig },
                pixels: Arc::from(pixels),
                distance: None,
                more_settle,
            });
        }

        fn drain_events(&mut self) -> Vec<RenderEvent> {
            self.inner.drain_events()
        }

        fn set_waker(&mut self, waker: rune::Waker) {
            self.inner.set_waker(waker);
        }

        fn shutdown(&mut self) {
            self.inner.shutdown();
        }
    }

    #[test]
    fn add_note_waits_for_progressive_settle_before_capturing_png() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-settle-note-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let surface = NativeSurface::new();
        let backend = Box::new(ProgressiveMockBackend { inner: MockBackend::new(surface.clone()), settle_step: 0, total_extra: 2 });
        let config = Config {
            game: "Sample".into(),
            film_command: "sample film".into(),
            scenes: vec![SceneInfo { name: "Take".into(), lines: BTreeMap::new() }],
            initial: Some("Take".into()),
            prepare_scene: Vec::new(),
            rune_args: Vec::new(),
        };
        let state = RegieApp::new(dir.clone(), dir.clone(), config, surface, backend, AudioPlayer::silent()).unwrap();
        let mut rt = Runtime::new(state, view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        // Frame 1: Ready arrives and dispatches initial still draw (step 0, shade = 40, more_settle = 2).
        rt.frame(0.0);
        // Frame 2: Initial noisy draw arrives; displayed_settled must be false and refinement step 1 is in flight.
        rt.frame(0.016);
        assert!(rt.state.view.is_some());
        assert!(!rt.state.displayed_settled);
        // Add a note right during progressive refinement! Must NOT commit the noisy step-0 frame immediately.
        rt.update(|s, tx| s.add_note(0, 0, None, tx));
        assert!(rt.state.entries().is_empty(), "note must wait for settled pixels instead of capturing step 0");
        assert!(rt.state.pending_note.is_some());
        // Next frame drains the superseded step-1 draw (shade = 120); it must STILL not commit.
        rt.frame(0.032);
        assert!(rt.state.entries().is_empty(), "superseded refinement draw must not commit pending note");
        assert!(rt.state.pending_note.is_some());

        // Pump frames until the re-requested still draw and its 2 refinement steps complete.
        for i in 3..12 {
            rt.frame(i as f64 * 0.016);
        }
        assert!(rt.state.displayed_settled);
        assert!(rt.state.pending_note.is_none());
        assert_eq!(rt.state.entries().len(), 1);
        let note_id = rt.state.entries()[0].id.clone();
        let file = File::open(dir.join(format!("{note_id}.png"))).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let px = &buf[..3.min(info.buffer_size())];
        // Step 2 (final settled refinement) has shade = 40 + 2 * 80 = 200 (step 0 was 40, step 1 was 120).
        assert_eq!(px, &[200, 200, 200], "saved note PNG must capture the final settled frame, not an intermediate refinement frame");

        // Blur note-editor before testing further keyboard shortcuts.
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.250);

        // Starting another capture during refinement: timeline drag must not strand pending_note,
        // and explicit Escape / seek cancels pending_note and restores is_ready().
        rt.state.seek(20, true);
        rt.frame(0.300);
        assert!(!rt.state.displayed_settled);
        rt.update(|s, tx| s.add_note(20, 20, None, tx));
        assert!(rt.state.pending_note.is_some());
        assert!(!rt.state.is_ready());
        // Attempting a timeline drag while capture is pending is ignored so the capture isn't stranded.
        let drag_x = rt.state.timeline_x(60.0, 1252.0) + 14.0;
        rt.pointer_down(drag_x, 700.0);
        rt.pointer_up(drag_x, 700.0);
        assert_eq!(rt.state.frame, 20, "timeline drag during note capture must not supersede target frame");
        assert!(rt.state.pending_note.is_some(), "note capture must still be pending before Escape");
        // Pressing Escape cancels the pending capture without creating a note and restores readiness.
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.332);
        assert!(rt.state.pending_note.is_none());
        assert!(rt.state.is_ready());
        assert_eq!(rt.state.entries().len(), 1);
        // Explicit seek also cancels a pending capture cleanly.
        rt.update(|s, tx| s.add_note(30, 30, None, tx));
        assert!(rt.state.pending_note.is_some());
        assert!(!rt.state.is_ready());
        rt.state.seek(40, true);
        assert!(rt.state.pending_note.is_none());
        assert!(rt.state.is_ready());
        assert_eq!(rt.state.entries().len(), 1);

        // Starting note capture while already holding a timeline or monitor drag clears both drags
        // so progressive refinement completes instead of stranding the editor.
        rt.state.seek(50, false);
        rt.frame(0.400);
        assert!(!rt.state.displayed_settled);
        rt.state.timeline_drag = Some(app::TimelineDrag { first_frame: 50, ranging: false });
        rt.state.monitor_drag = Some(app::MonitorDrag {
            camera_mode: false,
            truck: false,
            dragged: true,
            focuses: false,
            start_x: 0.0,
            start_y: 0.0,
            last_x: 10.0,
            last_y: 10.0,
            previous_area: None,
        });
        rt.key(KeyEvent { key: Key::Text("m".into()), mods: Mods::default() });
        rt.frame(0.416);
        assert!(rt.state.timeline_drag.is_none());
        assert!(rt.state.monitor_drag.is_none());
        assert!(rt.state.pending_note.is_some());
        rt.pointer_up(drag_x, 700.0);
        for i in 0..8 {
            rt.frame(0.432 + i as f64 * 0.016);
        }
        assert!(rt.state.pending_note.is_none());
        assert!(rt.state.is_ready());
        assert_eq!(rt.state.entries().len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
