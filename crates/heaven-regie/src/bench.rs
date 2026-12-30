//! Scripted headless benchmark driver gated by `HEAVEN_REGIE_BENCH=<spec.json>`.
//! Drives the real `RegieApp` + `GpuBackend` + `AudioPlayer` + Rune headless `Runtime`
//! to collect repeatable wall-clock, VRAM, syscall-counter, and pixel-parity data.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use heaven_asset::trace;
use rune::{Env, Runtime};
use serde::{Deserialize, Serialize};

use crate::{
    app::RegieApp,
    model::{Preview, save_annotated_png},
    view,
};

#[derive(Deserialize)]
pub struct BenchSpec {
    pub out_json: PathBuf,
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u64,
    pub steps: Vec<BenchStep>,
}

fn default_timeout_s() -> u64 {
    240
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BenchStep {
    WaitInitial {
        label: String,
        #[serde(default)]
        save_png: Option<PathBuf>,
        #[serde(default)]
        rune_boot: bool,
    },
    OpenScene {
        label: String,
        scene: String,
        #[serde(default)]
        save_png: Option<PathBuf>,
    },
    Seek {
        label: String,
        frame: u32,
        #[serde(default = "default_true")]
        still: bool,
        #[serde(default)]
        save_png: Option<PathBuf>,
    },
    SetQuality {
        label: String,
        quality: Preview,
        #[serde(default)]
        save_png: Option<PathBuf>,
    },
    Scrub {
        label: String,
        frames: Vec<u32>,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Serialize)]
struct StepReport {
    label: String,
    op: String,
    scene: String,
    time_to_ready_ms: Option<f64>,
    time_to_audio_ready_ms: Option<f64>,
    time_to_first_visible_ms: f64,
    time_to_settled_ms: f64,
    rune_boot_ms: Option<f64>,
    per_frame_ms: Option<Vec<f64>>,
    vram_mib: f64,
    frame_size: Option<[u32; 2]>,
    audio_available: bool,
    counters_delta: BTreeMap<String, u64>,
    error: Option<String>,
}

#[derive(Serialize)]
struct BenchReport {
    total_wall_ms: f64,
    peak_vram_mib: f64,
    steps: Vec<StepReport>,
    proc_end: BTreeMap<String, u64>,
    counters_total: BTreeMap<String, u64>,
}

fn diff_counters(before: &BTreeMap<&'static str, u64>, after: &BTreeMap<&'static str, u64>) -> BTreeMap<String, u64> {
    after.iter().map(|(k, &v)| ((*k).to_owned(), v.saturating_sub(before.get(k).copied().unwrap_or(0)))).filter(|(_, v)| *v > 0).collect()
}

fn save_if_asked(path: Option<&Path>, app: &RegieApp) -> Result<()> {
    let Some(path) = path else { return Ok(()) };
    if let (Some(shot), Some(pixels)) = (&app.view, &app.last_pixels) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        save_annotated_png(path, shot.size, pixels, None)?;
    }
    Ok(())
}

/// Poll `rt` until `predicate(&rt.state)` holds or `timeout` elapses, tracking intermediate milestones.
fn wait_until(
    rt: &mut Runtime<RegieApp>,
    t0: Instant,
    timeout: Duration,
    mut on_tick: impl FnMut(&RegieApp, f64),
    mut done: impl FnMut(&RegieApp) -> bool,
) -> Result<bool> {
    let deadline = Instant::now() + timeout;
    let mut clock = rt.state.clock_now;
    while Instant::now() < deadline {
        clock += 0.016;
        rt.frame(clock);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        on_tick(&rt.state, elapsed_ms);
        if rt.state.status == "Laden mislukt" {
            return Ok(false);
        }
        if done(&rt.state) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    anyhow::bail!("benchmark step timed out after {} s", timeout.as_secs())
}

pub fn run_script(spec_path: &Path, state: RegieApp, process_start: Instant) -> Result<()> {
    let raw = fs::read_to_string(spec_path).with_context(|| format!("reading bench spec {}", spec_path.display()))?;
    let spec: BenchSpec = serde_json::from_str(&raw).with_context(|| format!("parsing bench spec {}", spec_path.display()))?;
    let timeout = Duration::from_secs(spec.timeout_s);

    let rune_boot_start = Instant::now();
    let mut rt = {
        let _s = trace::span("bench", "bench.rune_runtime_new");
        let mut rt = Runtime::new(state, view::view, (1320.0, 820.0), Env::new(true, 1.0));
        rt.poll = Some(|s, now, tx| s.poll(now, tx));
        rt.on_key = Some(|s, ev, tx| s.on_key_down(ev, tx));
        rt.frame(0.0);
        rt
    };
    let rune_boot_ms = rune_boot_start.elapsed().as_secs_f64() * 1000.0;
    trace::instant("bench", "bench.window_ready", "");

    let mut reports = Vec::new();
    let mut peak_vram_mib = 0.0_f64;

    for step in &spec.steps {
        match step {
            BenchStep::WaitInitial { label, save_png, rune_boot } => {
                let c0 = trace::snapshot_counters();
                let mut ready_ms = None;
                let mut audio_ms = None;
                let mut first_vis_ms = None;
                let mut ok = wait_until(
                    &mut rt,
                    process_start,
                    timeout,
                    |app, ms| {
                        if ready_ms.is_none() && app.plan.is_some() {
                            ready_ms = Some(ms);
                        }
                        if audio_ms.is_none() && app.plan.is_some() && app.audio_available {
                            audio_ms = Some(ms);
                        }
                        if first_vis_ms.is_none() && app.view.is_some() {
                            first_vis_ms = Some(ms);
                        }
                    },
                    |app| app.view.is_some() && !app.in_flight && app.queued_draw.is_none() && app.settle_left == 0,
                )?;
                let settled_ms = process_start.elapsed().as_secs_f64() * 1000.0;
                if ok && rt.state.audio_pending {
                    ok = wait_until(
                        &mut rt,
                        process_start,
                        timeout,
                        |app, ms| {
                            if audio_ms.is_none() && app.audio_available {
                                audio_ms = Some(ms);
                            }
                        },
                        |app| !app.audio_pending,
                    )?;
                }
                let vram_mib = rt.state.backend.vram_bytes() as f64 / (1024.0 * 1024.0);
                peak_vram_mib = peak_vram_mib.max(vram_mib);
                save_if_asked(save_png.as_deref(), &rt.state)?;
                let c1 = trace::snapshot_counters();
                reports.push(StepReport {
                    label: label.clone(),
                    op: "wait_initial".into(),
                    scene: rt.state.scene_name().to_owned(),
                    time_to_ready_ms: ready_ms,
                    time_to_audio_ready_ms: audio_ms,
                    time_to_first_visible_ms: first_vis_ms.unwrap_or(settled_ms),
                    time_to_settled_ms: settled_ms,
                    rune_boot_ms: (*rune_boot).then_some(rune_boot_ms),
                    per_frame_ms: None,
                    vram_mib,
                    frame_size: rt.state.view.as_ref().map(|v| v.size),
                    audio_available: rt.state.audio_available,
                    counters_delta: diff_counters(&c0, &c1),
                    error: (!ok).then(|| rt.state.loading_message.clone()),
                });
            }
            BenchStep::OpenScene { label, scene, save_png } => {
                let idx = rt.state.scenes.iter().position(|s| s.name == *scene).with_context(|| format!("unknown scene {scene} in bench spec"))?;
                let c0 = trace::snapshot_counters();
                let t0 = Instant::now();
                let _s = trace::span_detail("bench", "bench.open_scene", || scene.clone());
                rt.state.open_scene(idx);
                let mut ready_ms = None;
                let mut audio_ms = None;
                let mut first_vis_ms = None;
                let mut ok = wait_until(
                    &mut rt,
                    t0,
                    timeout,
                    |app, ms| {
                        if ready_ms.is_none() && app.plan.is_some() {
                            ready_ms = Some(ms);
                        }
                        if audio_ms.is_none() && app.plan.is_some() && app.audio_available {
                            audio_ms = Some(ms);
                        }
                        if first_vis_ms.is_none() && app.view.is_some() {
                            first_vis_ms = Some(ms);
                        }
                    },
                    |app| app.view.is_some() && !app.in_flight && app.queued_draw.is_none() && app.settle_left == 0,
                )?;
                let settled_ms = t0.elapsed().as_secs_f64() * 1000.0;
                if ok && rt.state.audio_pending {
                    ok = wait_until(
                        &mut rt,
                        t0,
                        timeout,
                        |app, ms| {
                            if audio_ms.is_none() && app.audio_available {
                                audio_ms = Some(ms);
                            }
                        },
                        |app| !app.audio_pending,
                    )?;
                }
                let vram_mib = rt.state.backend.vram_bytes() as f64 / (1024.0 * 1024.0);
                peak_vram_mib = peak_vram_mib.max(vram_mib);
                save_if_asked(save_png.as_deref(), &rt.state)?;
                let c1 = trace::snapshot_counters();
                reports.push(StepReport {
                    label: label.clone(),
                    op: "open_scene".into(),
                    scene: scene.clone(),
                    time_to_ready_ms: ready_ms,
                    time_to_audio_ready_ms: audio_ms,
                    time_to_first_visible_ms: first_vis_ms.unwrap_or(settled_ms),
                    time_to_settled_ms: settled_ms,
                    rune_boot_ms: None,
                    per_frame_ms: None,
                    vram_mib,
                    frame_size: rt.state.view.as_ref().map(|v| v.size),
                    audio_available: rt.state.audio_available,
                    counters_delta: diff_counters(&c0, &c1),
                    error: (!ok).then(|| rt.state.loading_message.clone()),
                });
            }
            BenchStep::Seek { label, frame, still, save_png } => {
                let c0 = trace::snapshot_counters();
                let t0 = Instant::now();
                let _s = trace::span_detail("bench", "bench.seek", || format!("f{frame}:still={still}"));
                rt.state.seek(*frame, *still);
                let mut first_vis_ms = None;
                let ok = wait_until(
                    &mut rt,
                    t0,
                    timeout,
                    |app, ms| {
                        if first_vis_ms.is_none() && app.view.as_ref().is_some_and(|v| v.frame == *frame) {
                            first_vis_ms = Some(ms);
                        }
                    },
                    |app| app.view.as_ref().is_some_and(|v| v.frame == *frame) && !app.in_flight && app.queued_draw.is_none() && app.settle_left == 0,
                )?;
                let settled_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let vram_mib = rt.state.backend.vram_bytes() as f64 / (1024.0 * 1024.0);
                peak_vram_mib = peak_vram_mib.max(vram_mib);
                save_if_asked(save_png.as_deref(), &rt.state)?;
                let c1 = trace::snapshot_counters();
                reports.push(StepReport {
                    label: label.clone(),
                    op: "seek".into(),
                    scene: rt.state.scene_name().to_owned(),
                    time_to_ready_ms: None,
                    time_to_audio_ready_ms: None,
                    time_to_first_visible_ms: first_vis_ms.unwrap_or(settled_ms),
                    time_to_settled_ms: settled_ms,
                    rune_boot_ms: None,
                    per_frame_ms: None,
                    vram_mib,
                    frame_size: rt.state.view.as_ref().map(|v| v.size),
                    audio_available: rt.state.audio_available,
                    counters_delta: diff_counters(&c0, &c1),
                    error: (!ok).then(|| rt.state.loading_message.clone()),
                });
            }
            BenchStep::SetQuality { label, quality, save_png } => {
                let c0 = trace::snapshot_counters();
                let t0 = Instant::now();
                let _s = trace::span_detail("bench", "bench.set_quality", || format!("{quality:?}"));
                rt.state.set_quality(*quality);
                let mut first_vis_ms = None;
                let ok = wait_until(
                    &mut rt,
                    t0,
                    timeout,
                    |app, ms| {
                        if first_vis_ms.is_none() && app.view.is_some() {
                            first_vis_ms = Some(ms);
                        }
                    },
                    |app| app.view.is_some() && !app.in_flight && app.queued_draw.is_none() && app.settle_left == 0,
                )?;
                let settled_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let vram_mib = rt.state.backend.vram_bytes() as f64 / (1024.0 * 1024.0);
                peak_vram_mib = peak_vram_mib.max(vram_mib);
                save_if_asked(save_png.as_deref(), &rt.state)?;
                let c1 = trace::snapshot_counters();
                reports.push(StepReport {
                    label: label.clone(),
                    op: "set_quality".into(),
                    scene: rt.state.scene_name().to_owned(),
                    time_to_ready_ms: None,
                    time_to_audio_ready_ms: None,
                    time_to_first_visible_ms: first_vis_ms.unwrap_or(settled_ms),
                    time_to_settled_ms: settled_ms,
                    rune_boot_ms: None,
                    per_frame_ms: None,
                    vram_mib,
                    frame_size: rt.state.view.as_ref().map(|v| v.size),
                    audio_available: rt.state.audio_available,
                    counters_delta: diff_counters(&c0, &c1),
                    error: (!ok).then(|| rt.state.loading_message.clone()),
                });
            }
            BenchStep::Scrub { label, frames } => {
                let c0 = trace::snapshot_counters();
                let t0 = Instant::now();
                let _s = trace::span_detail("bench", "bench.scrub", || format!("{} frames", frames.len()));
                let mut per_frame = Vec::with_capacity(frames.len());
                for &f in frames {
                    let ft0 = Instant::now();
                    rt.state.set_frame(f, false);
                    let ok = wait_until(&mut rt, ft0, timeout, |_, _| {}, |app| !app.in_flight && app.queued_draw.is_none())?;
                    ensure!(ok, "scrub frame {f} failed");
                    per_frame.push(ft0.elapsed().as_secs_f64() * 1000.0);
                }
                let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let vram_mib = rt.state.backend.vram_bytes() as f64 / (1024.0 * 1024.0);
                peak_vram_mib = peak_vram_mib.max(vram_mib);
                let c1 = trace::snapshot_counters();
                reports.push(StepReport {
                    label: label.clone(),
                    op: "scrub".into(),
                    scene: rt.state.scene_name().to_owned(),
                    time_to_ready_ms: None,
                    time_to_audio_ready_ms: None,
                    time_to_first_visible_ms: total_ms,
                    time_to_settled_ms: total_ms,
                    rune_boot_ms: None,
                    per_frame_ms: Some(per_frame),
                    vram_mib,
                    frame_size: rt.state.view.as_ref().map(|v| v.size),
                    audio_available: rt.state.audio_available,
                    counters_delta: diff_counters(&c0, &c1),
                    error: None,
                });
            }
        }
    }

    rt.state.mocap.quit(rt.state.frame);
    rt.state.audio.clear();
    rt.state.backend.shutdown();

    let counters_total: BTreeMap<String, u64> = trace::snapshot_counters().into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    let report = BenchReport {
        total_wall_ms: process_start.elapsed().as_secs_f64() * 1000.0,
        peak_vram_mib,
        steps: reports,
        proc_end: trace::proc_snapshot(),
        counters_total,
    };
    if let Some(parent) = spec.out_json.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&spec.out_json, serde_json::to_string_pretty(&report)?)?;
    trace::flush();
    Ok(())
}
