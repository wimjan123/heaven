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
            s.flush_notes();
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
mod tests;
