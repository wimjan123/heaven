//! A stretch of a scene as a film, or a whole way through scenes as somebody would play them. Nothing is dropped and nothing waits for a
//! clock, so it is ready as soon as the card has drawn it.
//!
//! Each frame converts to BT.709 NV12 on the card and flows through a bounded readback ring to a writer thread, so drawing, GPU-to-CPU
//! transfer, and H.264 encoding overlap without per-frame stalls or allocations.

use std::{
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, OnceLock,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use heaven_game::{
    StandIn,
    game::Files,
    sound::{self, Air, Limit, Mixer, RATE},
};
use heaven_gpu::Gpu;
use heaven_render::{Frame, Quality, ReadbackBuffer, Readbacks, Renderer, Settle};
use heaven_scene::plan::Plan;

use crate::{Host, Shot, Words, session::Session, table::Table};

/// Ring depth: two frames in flight on the card (`AHEAD = 2`), one writing to FFmpeg, and one spare.
const SLOTS: usize = 4;

/// Encoding and quality profile for film capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmPreset {
    /// Fast default for review and iteration: 1280x720, Balanced, 1024 px texture cap, 12 warmup frames, NVENC `p2`.
    Fast,
    /// Archival capture (`--final`): 1920x1080, Whole, 4096 px textures, 40 warmup frames, NVENC `p4` HQ.
    Final,
}

impl FilmPreset {
    pub fn sharpest(self) -> u32 {
        match self {
            Self::Fast => 1024,
            Self::Final => 4096,
        }
    }

    pub fn warmup(self, settle: Settle) -> u32 {
        if matches!(settle, Settle::Patience(_)) {
            return 0;
        }
        match self {
            Self::Fast => 12,
            Self::Final => 40,
        }
    }

    fn codec(self, use_nvenc: bool) -> &'static [&'static str] {
        match (self, use_nvenc) {
            (Self::Fast, true) => &["-c:v", "h264_nvenc", "-preset", "p2", "-rc", "vbr", "-cq", "20", "-b:v", "0"],
            (Self::Final, true) => &["-c:v", "h264_nvenc", "-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", "18", "-b:v", "0"],
            (Self::Fast, false) => &["-c:v", "libx264", "-preset", "veryfast", "-crf", "19", "-threads", "4"],
            (Self::Final, false) => &["-c:v", "libx264", "-preset", "medium", "-crf", "17", "-threads", "4"],
        }
    }
}

/// Film-specific capture settings kept separate from [`Shot`] to preserve downstream compatibility.
#[derive(Clone, Copy, Debug)]
pub struct FilmOptions {
    pub preset: FilmPreset,
    pub sharpest: u32,
    pub warmup: u32,
    pub jobs: usize,
}

impl Default for FilmOptions {
    fn default() -> Self {
        Self { preset: FilmPreset::Fast, sharpest: 1024, warmup: 12, jobs: 1 }
    }
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let (shot, options) = Shot::read_film(&mut words)?;
    let fps = words.number("--fps")?.unwrap_or(30.0);
    ensure!(fps.is_finite() && fps > 0.0, "--fps must be positive");
    let segment = words.option("--segment").map(|it| parse_segment(&it)).transpose()?;
    let scene = words.next().context("which scene, from which second and until which one?")?;
    let mut second = |what: &str| -> Result<f64> { words.next().with_context(|| format!("{what} which second?"))?.parse().context("a second is a number") };
    let (from, until) = (second("from")?, second("until")?);
    ensure!(until > from, "a film ends after it begins");
    words.done()?;
    let path = shot.out(host, &format!("{scene}-{from}-{until}.mp4"));
    if let Some(frames) = segment {
        let mut session = Session::new_with_sharpest(host, Gpu::new(None)?, &shot, options.sharpest)?;
        return record_frames(&mut session, &scene, &shot, options, from, frames, fps, &path, None);
    }
    let count = ((until - from) * fps).round().max(1.0) as i64;
    if options.jobs > 1 && count >= (options.jobs as i64) * 2 {
        return run_parallel(host, &scene, &shot, options, from, until, count, fps, &path);
    }
    let mut session = Session::new_with_sharpest(host, Gpu::new(None)?, &shot, options.sharpest)?;
    record_stretch(&mut session, &scene, &shot, options, from, until, fps, &path, true)
}

fn parse_segment(text: &str) -> Result<Range<i64>> {
    let (start, end) = text.split_once("..").context("--segment looks like 0..300")?;
    let (start, end): (i64, i64) = (start.parse().context("invalid segment start")?, end.parse().context("invalid segment end")?);
    ensure!(start >= 0 && end > start, "--segment end must exceed start");
    Ok(start..end)
}

/// Splits `0..total` into `jobs` contiguous, non-empty integer frame ranges whose union is exact `0..total`.
pub(crate) fn partition_frames(total: i64, jobs: usize) -> Vec<Range<i64>> {
    let parts = jobs.max(1).min(total.max(1) as usize) as i64;
    let base = total / parts;
    let extra = total % parts;
    let mut out = Vec::with_capacity(parts as usize);
    let mut at = 0;
    for i in 0..parts {
        let len = base + i64::from(i < extra);
        out.push(at..at + len);
        at += len;
    }
    out
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TempFile(Option<PathBuf>);

impl TempFile {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn path(&self) -> Option<&Path> {
        self.0.as_deref()
    }

    fn take(&mut self) -> Option<PathBuf> {
        self.0.take()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

struct ChildGuard(Vec<(usize, Child)>);

impl ChildGuard {
    fn kill_all(&mut self) {
        for (_, child) in &mut self.0 {
            let _ = child.kill();
        }
        for (_, mut child) in self.0.drain(..) {
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_all();
    }
}

fn quality_arg(quality: Quality) -> &'static str {
    match quality {
        Quality::Whole => "whole",
        Quality::Quality => "quality",
        Quality::Balanced => "balanced",
        Quality::Performance => "performance",
    }
}

/// Renders `[from, until)` across `options.jobs` parallel child workers while mixing audio on the CPU, then losslessly concatenates.
fn run_parallel(host: &Host, scene: &str, shot: &Shot, options: FilmOptions, from: f64, until: f64, count: i64, fps: f64, path: &Path) -> Result<()> {
    let began = Instant::now();
    let exe = std::env::current_exe().context("cannot locate current executable for --jobs")?;
    let parent = path.parent().context("a film needs a folder")?;
    std::fs::create_dir_all(parent)?;
    let stem = path.file_name().and_then(|it| it.to_str()).unwrap_or("film");
    let parts_dir = TempDir(parent.join(format!(".{stem}.parts.{}", std::process::id())));
    std::fs::create_dir_all(&parts_dir.0)?;

    let segments = partition_frames(count, options.jobs);
    let mut children = ChildGuard(Vec::with_capacity(segments.len()));
    let mut seg_paths = Vec::with_capacity(segments.len());
    for (index, range) in segments.iter().enumerate() {
        let seg_path = parts_dir.0.join(format!("seg-{index:03}.mp4"));
        let mut cmd = Command::new(&exe);
        cmd.arg("film")
            .args(["--segment", &format!("{}..{}", range.start, range.end)])
            .args(["--size", &format!("{}x{}", shot.size[0], shot.size[1])])
            .args(["--sharpest", &options.sharpest.to_string()])
            .args(["--warmup", &options.warmup.to_string()])
            .args(["--fps", &fps.to_string()])
            .arg("-o")
            .arg(&seg_path);
        if options.preset == FilmPreset::Final {
            cmd.arg("--final");
        }
        match shot.settle {
            Settle::Network(q) => {
                cmd.args(["--quality", quality_arg(q)]);
            }
            Settle::Own(q) => {
                cmd.arg("--own").args(["--quality", quality_arg(q)]);
            }
            Settle::Patience(n) => {
                cmd.args(["--clean", &n.to_string()]);
            }
        }
        if shot.times {
            cmd.arg("--times");
        }
        cmd.arg(scene).arg(from.to_string()).arg(until.to_string());
        let child = cmd.spawn().with_context(|| format!("failed to spawn segment worker {index}"))?;
        children.0.push((index, child));
        seg_paths.push(seg_path);
    }

    // Mix the full audio track to the exact duration of `count` frames on CPU while GPU workers render segments.
    let video_until = from + count as f64 / fps;
    let wav = parts_dir.0.join("voice.wav");
    let audio_result: Result<()> = (|| {
        let store = Files::new(&host.root, &host.home).store;
        let plan = Plan::open(&host.root.join(format!("Saved/Scenes/{scene}/plan.json")), |line| store.clip(line).map(Arc::new))
            .with_context(|| format!("{scene} has no plan yet"))?;
        sound::write(&wav, &sound::film(&plan, from..video_until)?)?;
        Ok(())
    })();
    if let Err(error) = audio_result {
        children.kill_all();
        return Err(error);
    }

    let mut pending = std::mem::take(&mut children.0);
    while !pending.is_empty() {
        let mut i = 0;
        let mut progressed = false;
        while i < pending.len() {
            match pending[i].1.try_wait() {
                Ok(Some(status)) => {
                    let (index, _) = pending.remove(i);
                    progressed = true;
                    if !status.success() {
                        children.0 = pending;
                        children.kill_all();
                        bail!("segment worker {index} exited with {status}");
                    }
                }
                Ok(None) => i += 1,
                Err(error) => {
                    children.0 = pending;
                    children.kill_all();
                    return Err(error.into());
                }
            }
        }
        if !progressed {
            thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    concat_segments(&parts_dir.0, &seg_paths, &wav, path)?;
    let seconds = count as f64 / fps;
    let elapsed = began.elapsed().as_secs_f32();
    println!(
        "{} ({seconds:.1} s of film in {elapsed:.1} s, {:.1}x realtime across {} parallel segments)",
        path.display(),
        seconds as f32 / elapsed.max(1e-4),
        segments.len()
    );
    Ok(())
}

/// Concatenates frame-exact video segments with an audio track of matching length without `-shortest` packet truncation.
fn concat_segments(parts_dir: &Path, seg_paths: &[PathBuf], wav: &Path, out: &Path) -> Result<()> {
    let list_path = parts_dir.join("list.txt");
    let mut list = String::new();
    for seg in seg_paths {
        let name = seg.file_name().and_then(|it| it.to_str()).context("invalid segment filename")?;
        list.push_str(&format!("file '{name}'\n"));
    }
    std::fs::write(&list_path, list)?;

    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_path)
        .arg("-i")
        .arg(wav)
        .args(["-c:v", "copy", "-c:a", "aac", "-b:a", "224k", "-movflags", "+faststart"])
        .arg(out)
        .status()
        .context("ffmpeg concat does not start")?;
    ensure!(status.success(), "ffmpeg concat failed with {status}");
    Ok(())
}

/// Renders `[from, until)` of `scene` on an existing [`Session`], reusing loaded assets and shaders.
pub(crate) fn record_stretch(
    session: &mut Session,
    scene: &str,
    shot: &Shot,
    options: FilmOptions,
    from: f64,
    until: f64,
    fps: f64,
    path: &Path,
    with_sound: bool,
) -> Result<()> {
    session.ready(shot)?;
    let count = ((until - from) * fps).round().max(1.0) as i64;
    let video_until = from + count as f64 / fps;
    let open = session.stage(scene)?;
    let mut voice_guard = if with_sound {
        let wav = path.with_extension("wav");
        std::fs::create_dir_all(path.parent().context("a film needs a folder")?)?;
        sound::write(&wav, &sound::film(&open.stage.plan, from..video_until)?)?;
        TempFile::new(wav)
    } else {
        TempFile(None)
    };
    let voice_path = voice_guard.path().map(Path::to_owned);
    let result = record_frames(session, scene, shot, options, from, 0..count, fps, path, voice_path.as_deref());
    // Film took ownership of the WAV cleanup once opened; if Film::open failed, TempFile deletes it on drop.
    if result.is_ok() {
        voice_guard.take();
    }
    result
}

/// Renders exact integer frame indices `frames` relative to `origin` (seconds) at `fps`.
pub(crate) fn record_frames(
    session: &mut Session,
    scene: &str,
    shot: &Shot,
    options: FilmOptions,
    origin: f64,
    frames: std::ops::Range<i64>,
    fps: f64,
    path: &Path,
    voice: Option<&Path>,
) -> Result<()> {
    let mut open = session.stage(scene)?;
    open.stage.reset_play_state();
    let mut film = Film::open(open.gpu, open.renderer, path, shot.size, fps, voice, options.preset)?;
    let mut frame = Frame::default();
    let (began, early) = (Instant::now(), i64::from(options.warmup));
    let mut times = Vec::new();
    for index in (frames.start - early)..frames.end {
        let at = (origin + index as f64 / fps).max(0.0);
        open.stage.alone = !open.stage.plan.directs(at);
        open.stage.frame(at, &mut frame);
        frame.cut = index == frames.start - early;
        frame.words.clear();
        open.weather(at, (1.0 / fps) as f32, &mut frame)?;
        if index >= frames.start {
            film.pump(open.gpu, open.renderer)?;
            frame.readbacks.clear();
            frame.readbacks.push(None);
        } else {
            frame.readbacks.clear();
        }
        let (_, marks) = open.renderer.draw(open.gpu, &frame)?;
        if index >= frames.start && shot.times && !marks.is_empty() {
            times.push(marks.iter().map(|it| it.ms).sum::<f32>());
        }
    }
    film.finish(open.gpu, open.renderer)?;
    let seconds = (frames.end - frames.start) as f64 / fps;
    let elapsed = began.elapsed().as_secs_f32();
    println!(
        "{} ({seconds:.1} s of film in {elapsed:.1} s, {:.1}x realtime, {} MB on the card, {})",
        path.display(),
        seconds as f32 / elapsed.max(1e-4),
        open.gpu.memory() >> 20,
        open.renderer.crowd()
    );
    print_times(&mut times, fps);
    session.wrong().iter().for_each(|it| eprintln!("{it}"));
    Ok(())
}

/// One way through a scene and those after it, with captions and sound, as somebody would see it who gives these answers. The player
/// stands where the staging expects him and looks at whoever speaks.
pub fn route(host: &Host, shot: Shot, options: FilmOptions, scene: &str, sits: StandIn, path: &Path, fps: f64, from: f64, until: Option<f64>) -> Result<()> {
    ensure!(fps.is_finite() && fps > 0.0, "--fps must be positive");
    let mut table = Table::new_with_sharpest(host, Gpu::new(None)?, shot, scene, sits, options.sharpest)?;
    record_route(&mut table, options, path, fps, from, until)
}

pub(crate) fn record_route(table: &mut Table, options: FilmOptions, path: &Path, fps: f64, from: f64, until: Option<f64>) -> Result<()> {
    if from > 0.0 {
        table.seek(from)?;
    }
    let size = table.shot.size;
    let mut film = {
        let (gpu, renderer) = table.session.renderer()?;
        Film::open(gpu, renderer, path, size, fps, None, options.preset)?
    };
    let (step, began) = ((1.0 / fps) as f32, Instant::now());
    table.frame.readbacks.clear();
    for _ in 0..options.warmup {
        table.draw(0.0, 0.0, None)?;
    }
    // Together they can be too loud where each of them alone is not, as in the game itself.
    let (mut air, mut orders, mut limit) = (Air::default(), Vec::new(), Limit::default());
    let mut mixer = Mixer::new(table.score.clone(), 0.0);
    let (mut heard, mut length, mut times) = (Vec::new(), 0u32, Vec::new());
    loop {
        let now = f64::from(length) / fps;
        if until.is_some_and(|until| now >= until) {
            break;
        }
        let mut happened = table.until(now)? || length == 0;
        if table.game.play.is_over() {
            if table.follows(now)? {
                mixer = Mixer::new(table.score.clone(), now);
                happened = true;
            } else if table.game.play.ended().is_some_and(|at| now > at + 1.0) {
                break;
            }
        }
        if happened || table.game.play.drifted {
            table.hear(&mut mixer, now)?;
        }
        let from_sample = heard.len();
        heard.resize((f64::from(length + 1) / fps * f64::from(RATE)).round() as usize, [0.0; 2]);
        mixer.fill(&mut heard[from_sample..]);
        table.sounds(step, &mut orders)?;
        orders.drain(..).for_each(|it| air.hear(it));
        air.fill(&mut heard[from_sample..]);
        limit.hold(&mut heard[from_sample..]);
        {
            let (gpu, renderer) = table.session.renderer()?;
            film.pump(gpu, renderer)?;
        }
        table.frame.readbacks.clear();
        table.frame.readbacks.push(None);
        let ms = table.draw(step, step, None)?;
        if table.shot.times && ms > 0.0 {
            times.push(ms);
        }
        length += 1;
        ensure!(f64::from(length) / fps < 3600.0, "nobody answers {:?}. Give --route or --answer", table.game.play.story.now.as_ref().map(|it| &it.at));
    }
    table.frame.readbacks.clear();
    {
        let (gpu, renderer) = table.session.renderer()?;
        film.finish(gpu, renderer)?;
    }
    voice(path, &heard)?;
    let (gpu, renderer) = table.session.renderer()?;
    let (memory, crowd) = (gpu.memory() >> 20, renderer.crowd());
    let seconds = f64::from(length) / fps;
    let elapsed = began.elapsed().as_secs_f32();
    println!(
        "{} ({seconds:.1} s of film in {elapsed:.1} s, {:.1}x realtime, {memory} MB on the card, {crowd})",
        path.display(),
        seconds as f32 / elapsed.max(1e-4)
    );
    print_times(&mut times, fps);
    Ok(())
}

fn print_times(times: &mut [f32], fps: f64) {
    if times.is_empty() {
        return;
    }
    // The slowest one is a stutter that somebody who plays feels, however quick the others are.
    let (slowest, most) = times.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).expect("there are some");
    times.sort_by(f32::total_cmp);
    let [median, slow, slower] = [50, 95, 99].map(|part| times[times.len() * part / 100]);
    println!("  on the card: median {median:.2} ms, p95 {slow:.2}, p99 {slower:.2}, slowest {most:.2} at {:.1} s", slowest as f64 / fps);
}

/// Pipelined encoder: receives completed [`ReadbackBuffer`]s on a background thread and returns them for reuse.
pub struct Film {
    ffmpeg: Child,
    reaped: bool,
    send: Option<SyncSender<ReadbackBuffer>>,
    returned: Receiver<ReadbackBuffer>,
    worker: Option<JoinHandle<Result<u64>>>,
    sound: Option<PathBuf>,
    slots: usize,
}

impl Film {
    pub fn open(gpu: &Gpu, renderer: &mut Renderer, out: &Path, size: [u32; 2], fps: f64, sound: Option<&Path>, preset: FilmPreset) -> Result<Self> {
        let [width, height] = size;
        std::fs::create_dir_all(out.parent().context("a film needs a folder")?)?;
        let use_nv12 = width % 4 == 0 && height % 2 == 0;
        let use_nvenc = nvenc();
        renderer.readbacks = if use_nv12 { Readbacks::new_nv12(gpu, size, SLOTS)? } else { Readbacks::new(gpu, size, SLOTS)? };
        let codec = preset.codec(use_nvenc);
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            if use_nv12 { "nv12" } else { "rgba" },
            "-s",
            &format!("{width}x{height}"),
            "-r",
            &fps.to_string(),
            "-i",
            "-",
        ]);
        if let Some(wav) = sound {
            cmd.arg("-i").arg(wav).args(["-c:a", "aac", "-b:a", "224k"]);
        }
        cmd.args(codec);
        if use_nv12 {
            if !use_nvenc {
                cmd.args(["-pix_fmt", "yuv420p"]);
            }
            cmd.args(["-color_range", "tv", "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-movflags", "+faststart"]);
        } else {
            cmd.args([
                "-pix_fmt",
                "yuv420p",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-colorspace",
                "bt709",
                "-vf",
                "scale=out_color_matrix=bt709",
                "-movflags",
                "+faststart",
            ]);
        }
        let mut ffmpeg = cmd.arg(out).stdin(Stdio::piped()).spawn().context("ffmpeg does not start")?;
        let mut pipe = ffmpeg.stdin.take().context("ffmpeg has no input")?;
        let (send, frames) = sync_channel::<ReadbackBuffer>(SLOTS);
        let (back, returned) = sync_channel::<ReadbackBuffer>(SLOTS);
        let worker = thread::Builder::new().name("film-writer".into()).spawn(move || -> Result<u64> {
            let mut count = 0u64;
            while let Ok(buf) = frames.recv() {
                pipe.write_all(buf.pixels()).context("ffmpeg stopped")?;
                let _ = back.send(buf);
                count += 1;
            }
            drop(pipe);
            Ok(count)
        })?;
        Ok(Self { ffmpeg, reaped: false, send: Some(send), returned, worker: Some(worker), sound: sound.map(Path::to_owned), slots: SLOTS })
    }

    fn send_frame(&mut self, buf: ReadbackBuffer) -> Result<()> {
        if self.send.as_ref().context("the film is done")?.send(buf).is_err() {
            return Err(self.writer_failed());
        }
        Ok(())
    }

    fn writer_failed(&mut self) -> anyhow::Error {
        self.send = None;
        if let Some(worker) = self.worker.take() {
            match worker.join() {
                Ok(Err(error)) => return error,
                Ok(Ok(_)) => return anyhow!("film writer stopped early"),
                Err(_) => return anyhow!("film writer panicked"),
            }
        }
        anyhow!("film writer stopped")
    }

    /// Reclaims finished writer buffers, forwards completed GPU frames to the writer, and ensures at least one readback slot is free.
    pub fn pump(&mut self, gpu: &Gpu, renderer: &mut Renderer) -> Result<()> {
        while let Ok(buf) = self.returned.try_recv() {
            renderer.readbacks.recycle(buf);
        }
        while let Some(buf) = renderer.readbacks.take(gpu) {
            self.send_frame(buf)?;
        }
        while renderer.readbacks.available() == 0 {
            if let Ok(buf) = self.returned.try_recv() {
                renderer.readbacks.recycle(buf);
                continue;
            }
            if let Some(buf) = renderer.readbacks.take(gpu) {
                self.send_frame(buf)?;
                continue;
            }
            if renderer.readbacks.pending() == self.slots {
                if let Some(buf) = renderer.readbacks.take_wait(gpu)? {
                    self.send_frame(buf)?;
                }
            } else {
                let buf = self.returned.recv().map_err(|_| self.writer_failed())?;
                renderer.readbacks.recycle(buf);
            }
        }
        Ok(())
    }

    /// Drains every in-flight GPU frame to FFmpeg and waits for the file to finish.
    pub fn finish(mut self, gpu: &Gpu, renderer: &mut Renderer) -> Result<()> {
        while let Some(buf) = renderer.readbacks.take_wait(gpu)? {
            while let Ok(done) = self.returned.try_recv() {
                renderer.readbacks.recycle(done);
            }
            self.send_frame(buf)?;
        }
        self.send = None;
        let written = self.worker.take().context("film writer already closed")?.join().map_err(|_| anyhow!("film writer panicked"))??;
        let _ = written;
        // Drain returned buffers so their GPU memory is freed before resetting readbacks.
        while self.returned.try_recv().is_ok() {}
        renderer.readbacks = Readbacks::default();
        let status = self.ffmpeg.wait()?;
        self.reaped = true;
        ensure!(status.success(), "ffmpeg failed");
        if let Some(sound) = self.sound.take() {
            let _ = std::fs::remove_file(sound);
        }
        Ok(())
    }
}

/// Puts sound under a film that has none, for one whose sound is only known at the end.
pub fn voice(film: &Path, sound: &[heaven_game::sound::Sample]) -> Result<()> {
    let (beside, mixed) = (film.with_extension("wav"), film.with_extension("sound.mp4"));
    heaven_game::sound::write(&beside, sound)?;
    let done = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(film)
        .arg("-i")
        .arg(&beside)
        .args(["-c:v", "copy", "-c:a", "aac", "-b:a", "224k", "-movflags", "+faststart"])
        .arg(&mixed)
        .status()
        .context("ffmpeg does not start")?;
    std::fs::remove_file(&beside)?;
    ensure!(done.success(), "ffmpeg failed");
    Ok(std::fs::rename(&mixed, film)?)
}

/// A film that is not done stopped halfway, and nobody waits for the rest of it.
impl Drop for Film {
    fn drop(&mut self) {
        self.send = None;
        if !self.reaped {
            let _ = self.ffmpeg.kill();
            let _ = self.ffmpeg.wait();
            self.reaped = true;
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(sound) = self.sound.take() {
            let _ = std::fs::remove_file(sound);
        }
    }
}

fn nvenc() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=s=256x256:d=0.04", "-c:v", "h264_nvenc", "-f", "null", "-"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|it| it.success())
    })
}

#[cfg(test)]
mod tests {
    use heaven_render::Quality;

    use super::*;

    fn parse(args: &[&str]) -> Result<(Shot, FilmOptions, Words)> {
        let mut words = Words { words: args.iter().map(|s| (*s).to_owned()).collect() };
        let (shot, opts) = Shot::read_film(&mut words)?;
        Ok((shot, opts, words))
    }

    #[test]
    fn default_film_uses_fast_720p_balanced_low_vram_profile() {
        let (shot, opts, _) = parse(&["Scene", "0", "10"]).unwrap();
        assert_eq!(shot.size, [1280, 720]);
        assert_eq!(shot.settle, Settle::Network(Quality::Balanced));
        assert_eq!(opts.preset, FilmPreset::Fast);
        assert_eq!(opts.sharpest, 1024);
        assert_eq!(opts.warmup, 12);
        assert_eq!(opts.jobs, 1);
    }

    #[test]
    fn final_film_uses_archival_1080p_whole_profile() {
        let (shot, opts, _) = parse(&["--final", "Scene", "0", "10"]).unwrap();
        assert_eq!(shot.size, [1920, 1080]);
        assert_eq!(shot.settle, Settle::Network(Quality::Whole));
        assert_eq!(opts.preset, FilmPreset::Final);
        assert_eq!(opts.sharpest, 4096);
        assert_eq!(opts.warmup, 40);
    }

    #[test]
    fn explicit_flags_override_preset_defaults() {
        let (shot, opts, _) = parse(&["--size", "1920x1080", "--quality", "performance", "--sharpest", "512", "--warmup", "6", "--jobs", "4"]).unwrap();
        assert_eq!(shot.size, [1920, 1080]);
        assert_eq!(shot.settle, Settle::Network(Quality::Performance));
        assert_eq!(opts.sharpest, 512);
        assert_eq!(opts.warmup, 6);
        assert_eq!(opts.jobs, 4);
    }

    #[test]
    fn partition_frames_covers_exact_range_without_gaps_or_overlap() {
        assert_eq!(partition_frames(10, 3), vec![0..4, 4..7, 7..10]);
        assert_eq!(partition_frames(900, 4), vec![0..225, 225..450, 450..675, 675..900]);
        assert_eq!(partition_frames(2, 5), vec![0..1, 1..2]);
        assert_eq!(parse_segment("15..45").unwrap(), 15..45);
        assert!(parse_segment("45..15").is_err());
    }

    #[test]
    fn concat_preserves_exact_frame_count_for_fractional_duration_and_fps() {
        if Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return;
        }
        let dir = TempDir(std::env::temp_dir().join(format!("heaven-play-concat-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for (tag, fps, seconds, expected) in [("frac_dur", 30.0_f64, 10.02_f64, 301_i64), ("ntsc", 23.976_f64, 10.0_f64, 240_i64)] {
            let count = (seconds * fps).round() as i64;
            assert_eq!(count, expected);
            let segments = partition_frames(count, 2);
            let mut seg_paths = Vec::new();
            for (i, range) in segments.iter().enumerate() {
                let seg = dir.0.join(format!("{tag}-seg-{i}.mp4"));
                let frames = range.end - range.start;
                let status = Command::new("ffmpeg")
                    .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("color=c=gray:s=64x36:r={fps}"), "-frames:v", &frames.to_string()])
                    .args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"])
                    .arg(&seg)
                    .status()
                    .unwrap();
                assert!(status.success());
                seg_paths.push(seg);
            }
            let wav = dir.0.join(format!("{tag}.wav"));
            let samples = vec![[0.0_f32; 2]; ((count as f64 / fps) * f64::from(RATE)).round() as usize];
            sound::write(&wav, &samples).unwrap();
            let out = dir.0.join(format!("{tag}.mp4"));
            concat_segments(&dir.0, &seg_paths, &wav, &out).unwrap();
            let probe = Command::new("ffprobe")
                .args(["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
                .arg(&out)
                .output()
                .unwrap();
            assert!(probe.status.success());
            let got: i64 = String::from_utf8_lossy(&probe.stdout).trim().parse().unwrap();
            assert_eq!(got, expected, "{tag}: expected exact {expected} frames, got {got}");
        }
    }
}
