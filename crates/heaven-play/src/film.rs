//! A stretch of a scene as a film, or a whole way through scenes as somebody would play them. Nothing is dropped and nothing waits for a
//! clock, so it is ready as soon as the card has drawn it.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use heaven_game::{
    StandIn,
    sound::{self, Air, Limit, Mixer, RATE},
};
use heaven_gpu::Gpu;
use heaven_render::Frame;

use crate::{
    Host, Shot, Words,
    session::{Session, early},
    table::Table,
};

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let shot = Shot::read(&mut words, true)?;
    let fps = words.number("--fps")?.unwrap_or(30.0);
    let scene = words.next().context("which scene, from which second and until which one?")?;
    let mut second = |what: &str| -> Result<f64> { words.next().with_context(|| format!("{what} which second?"))?.parse().context("a second is a number") };
    let (from, until) = (second("from")?, second("until")?);
    ensure!(until > from, "a film ends after it begins");
    words.done()?;
    let mut session = Session::new(host, Gpu::new(None)?, &shot)?;
    let mut open = session.stage(&scene)?;
    let path = shot.out(host, &format!("{scene}-{from}-{until}.mp4"));
    // Its sound first, because ffmpeg wants to read it from a file.
    let voice = path.with_extension("wav");
    std::fs::create_dir_all(path.parent().context("a film needs a folder")?)?;
    sound::write(&voice, &sound::film(&open.stage.plan, from..until)?)?;
    let mut film = Film::new(&path, shot.size, fps, Some(&voice))?;
    let mut frame = Frame::default();
    let (began, early) = (Instant::now(), i64::from(early(shot.settle)));
    let count = ((until - from) * fps).round() as i64;
    // Light, hair and the network settle before the first picture that counts.
    for index in -early..count {
        let at = (from + index as f64 / fps).max(0.0);
        open.stage.alone = !open.stage.plan.directs(at);
        open.stage.frame(at, &mut frame);
        frame.cut = index == -early;
        frame.words.clear();
        open.weather(at, (1.0 / fps) as f32, &mut frame)?;
        open.renderer.draw(open.gpu, &frame)?;
        if index >= 0 {
            film.add(&open.renderer.read(open.gpu)?)?;
        }
    }
    film.done()?;
    println!(
        "{} ({:.1} s of film in {:.1} s, {} MB on the card, {})",
        path.display(),
        until - from,
        began.elapsed().as_secs_f32(),
        open.gpu.memory() >> 20,
        open.renderer.crowd()
    );
    session.wrong().iter().for_each(|it| eprintln!("{it}"));
    Ok(())
}

/// One way through a scene and those after it, with captions and sound, as somebody would see it who gives these answers. The player
/// stands where the staging expects him and looks at whoever speaks.
pub fn route(host: &Host, shot: Shot, scene: &str, sits: StandIn, path: &Path, fps: f64, from: f64, until: Option<f64>) -> Result<()> {
    let mut table = Table::new(host, Gpu::new(None)?, shot, scene, sits)?;
    let settle = table.shot.settle;
    if from > 0.0 {
        table.seek(from)?;
    }
    let mut film = Film::new(path, table.shot.size, fps, None)?;
    let (step, began) = ((1.0 / fps) as f32, Instant::now());
    for _ in 0..early(settle) {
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
        if happened {
            table.hear(&mut mixer, now)?;
        }
        let from = heard.len();
        heard.resize((f64::from(length + 1) / fps * f64::from(RATE)).round() as usize, [0.0; 2]);
        mixer.fill(&mut heard[from..]);
        table.sounds(step, &mut orders)?;
        orders.drain(..).for_each(|it| air.hear(it));
        air.fill(&mut heard[from..]);
        limit.hold(&mut heard[from..]);
        times.push(table.draw(step, step, None)?);
        film.add(&table.pixels()?.1)?;
        length += 1;
        ensure!(f64::from(length) / fps < 3600.0, "nobody answers {:?}. Give --route or --answer", table.game.play.story.now.as_ref().map(|it| &it.at));
    }
    film.done()?;
    voice(path, &heard)?;
    let crowd = table.session.renderer()?.1.crowd();
    println!("{} ({:.1} s of film in {:.1} s, {crowd})", path.display(), f64::from(length) / fps, began.elapsed().as_secs_f32());
    if table.shot.times && !times.is_empty() {
        // The slowest one is a stutter that somebody who plays feels, however quick the others are.
        let (slowest, most) = times.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).expect("there are some");
        times.sort_by(f32::total_cmp);
        let [median, slow, slower] = [50, 95, 99].map(|part| times[times.len() * part / 100]);
        println!("  on the card: median {median:.2} ms, p95 {slow:.2}, p99 {slower:.2}, slowest {most:.2} at {:.1} s", slowest as f64 / fps);
    }
    Ok(())
}

/// Pictures on their way to a file.
pub struct Film {
    ffmpeg: Child,
    /// None when everything was said.
    pipe: Option<ChildStdin>,
    /// Its sound, which only has to lie there while the film is made.
    sound: Option<PathBuf>,
}

impl Film {
    pub fn new(out: &Path, [width, height]: [u32; 2], fps: f64, sound: Option<&Path>) -> Result<Self> {
        std::fs::create_dir_all(out.parent().context("a film needs a folder")?)?;
        let codec: &[&str] = if nvenc() {
            &["-c:v", "h264_nvenc", "-preset", "p6", "-tune", "hq", "-rc", "vbr", "-cq", "18", "-b:v", "0"]
        } else {
            &["-c:v", "libx264", "-preset", "medium", "-crf", "17"]
        };
        let mut ffmpeg = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{width}x{height}"), "-r", &fps.to_string(), "-i", "-"])
            .args(sound.map_or(vec![], |sound| {
                vec!["-i".as_ref(), sound.as_os_str(), "-c:a".as_ref(), "aac".as_ref(), "-b:a".as_ref(), "224k".as_ref(), "-shortest".as_ref()]
            }))
            .args(codec)
            .args([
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
            ])
            .arg(out)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg does not start")?;
        let pipe = ffmpeg.stdin.take().context("ffmpeg has no input")?;
        Ok(Self { ffmpeg, pipe: Some(pipe), sound: sound.map(Path::to_owned) })
    }

    pub fn add(&mut self, pixels: &[u8]) -> Result<()> {
        self.pipe.as_mut().context("the film is done")?.write_all(pixels).context("ffmpeg stopped")
    }

    pub fn done(mut self) -> Result<()> {
        self.pipe = None;
        ensure!(self.ffmpeg.wait()?.success(), "ffmpeg failed");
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
        if self.pipe.take().is_some() {
            let _ = self.ffmpeg.kill();
            let _ = self.ffmpeg.wait();
        }
        if let Some(sound) = &self.sound {
            let _ = std::fs::remove_file(sound);
        }
    }
}

fn nvenc() -> bool {
    Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "color=s=256x256:d=0.04", "-c:v", "h264_nvenc", "-f", "null", "-"])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|it| it.success())
}
