//! Renders multiple film stretches or stand-in playthroughs inside one warm [`Session`], reusing the Vulkan device, compiled shaders,
//! DLSS context, and loaded scene/place assets across jobs with zero cold-start overhead between clips.
//!
//! Usage:
//!   films [--size 1280x720] [--quality balanced] [--fps 30] [--sharpest 1024] [--final] <Scene:from:until:out.mp4>...
//!   films [--spec jobs.json|-]

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, bail, ensure};
use heaven_game::StandIn;
use heaven_gpu::Gpu;
use serde::Deserialize;

use crate::{Host, Shot, Words, film, session::Session, table::Table};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Film,
    Route,
}

fn default_kind() -> Kind {
    Kind::Film
}

#[derive(Clone, Debug, Deserialize)]
struct JobSpec {
    #[serde(default = "default_kind")]
    kind: Kind,
    scene: String,
    #[serde(default)]
    from: f64,
    until: Option<f64>,
    out: PathBuf,
    fps: Option<f64>,
    route: Option<String>,
    answer: Option<usize>,
    think: Option<f64>,
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let (shot, options) = Shot::read_film(&mut words)?;
    ensure!(options.jobs == 1, "--jobs is only supported on `film`, not `films`");
    let default_fps = words.number("--fps")?.unwrap_or(30.0);
    ensure!(default_fps.is_finite() && default_fps > 0.0, "--fps must be positive");
    let spec_path = words.option("--spec");
    let mut jobs = Vec::new();
    if let Some(spec) = spec_path {
        let text = if spec == "-" {
            let mut buf = String::new();
            std::io::stdin().read_to_string(&mut buf)?;
            buf
        } else {
            std::fs::read_to_string(&spec).with_context(|| format!("cannot read {spec}"))?
        };
        let parsed: Vec<JobSpec> = serde_json::from_str(&text).context("invalid JSON job list for --spec")?;
        jobs.extend(parsed);
    }
    while let Some(word) = words.next() {
        jobs.push(parse_cli_job(&word)?);
    }
    ensure!(!jobs.is_empty(), "films needs at least one clip (`Scene:from:until:out.mp4` or `--spec jobs.json`)");
    for job in &jobs {
        let fps = job.fps.unwrap_or(default_fps);
        ensure!(fps.is_finite() && fps > 0.0, "fps must be positive for {}", job.scene);
        if job.kind == Kind::Film {
            let until = job.until.with_context(|| format!("film job for {} needs `until`", job.scene))?;
            ensure!(until > job.from, "film job for {} must end after it begins", job.scene);
        }
    }

    let began = Instant::now();
    let mut session = Some(Session::new_with_sharpest(host, Gpu::new(None)?, &shot, options.sharpest)?);
    let mut last_scene = String::new();
    let total = jobs.len();
    for (index, job) in jobs.into_iter().enumerate() {
        let fps = job.fps.unwrap_or(default_fps);
        let out = resolve_out(&host.root, &job.out)?;
        let mut s = session.take().context("session missing")?;
        if !last_scene.is_empty() && last_scene != job.scene {
            s.only(&job.scene);
        }
        last_scene.clone_from(&job.scene);
        match job.kind {
            Kind::Film => {
                let until = job.until.context("film job needs `until`")?;
                film::record_stretch(&mut s, &job.scene, &shot, options, job.from, until, fps, &out, true)?;
                session = Some(s);
            }
            Kind::Route => {
                let sits = StandIn { otherwise: job.answer.or(Some(1)), think: job.think, ..StandIn::new(job.route.as_deref().unwrap_or_default()) };
                let mut table = Table::from_session(s, host, shot.clone(), &job.scene, sits)?;
                film::record_route(&mut table, options, &out, fps, job.from, job.until)?;
                session = Some(table.into_session());
            }
        }
        println!("  [{}/{}] finished {}", index + 1, total, out.display());
    }
    println!("films: {total} clip(s) rendered in {:.1} s", began.elapsed().as_secs_f32());
    Ok(())
}

fn resolve_out(root: &Path, path: &Path) -> Result<PathBuf> {
    Ok(if path.is_absolute() { path.to_owned() } else { std::path::absolute(root.join(path))? })
}

/// Parses `Scene:from:until:out.mp4` or `route:Scene:until:out.mp4` or `route:Scene:from..until:out.mp4`.
fn parse_cli_job(spec: &str) -> Result<JobSpec> {
    if let Some(rest) = spec.strip_prefix("route:") {
        let mut parts = rest.splitn(3, ':');
        let scene = parts.next().filter(|s| !s.is_empty()).context("route spec needs scene")?.to_owned();
        let range = parts.next().context("route spec needs until or from..until")?;
        let out = PathBuf::from(parts.next().filter(|s| !s.is_empty()).context("route spec needs output path")?);
        let (from, until) = if let Some((a, b)) = range.split_once("..") {
            let from = if a.is_empty() { 0.0 } else { a.parse().context("invalid route start second")? };
            let until = if b.is_empty() { None } else { Some(b.parse().context("invalid route end second")?) };
            (from, until)
        } else if range.is_empty() {
            (0.0, None)
        } else {
            (0.0, Some(range.parse().context("invalid route until second")?))
        };
        return Ok(JobSpec { kind: Kind::Route, scene, from, until, out, fps: None, route: None, answer: None, think: None });
    }
    let mut parts = spec.splitn(4, ':');
    let scene = parts.next().filter(|s| !s.is_empty()).context("clip spec looks like Scene:from:until:out.mp4")?.to_owned();
    let from: f64 = parts.next().context("clip spec needs from second")?.parse().context("invalid from second")?;
    let until: f64 = parts.next().context("clip spec needs until second")?.parse().context("invalid until second")?;
    let out = PathBuf::from(parts.next().filter(|s| !s.is_empty()).context("clip spec needs output path")?);
    if until <= from {
        bail!("clip spec for {scene} must have until > from");
    }
    Ok(JobSpec { kind: Kind::Film, scene, from, until: Some(until), out, fps: None, route: None, answer: None, think: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_job_specs_parse_film_and_route_forms() {
        let f = parse_cli_job("Hall:10:25.5:Saved/a.mp4").unwrap();
        assert_eq!(f.kind, Kind::Film);
        assert_eq!(f.scene, "Hall");
        assert_eq!((f.from, f.until), (10.0, Some(25.5)));
        assert_eq!(f.out, PathBuf::from("Saved/a.mp4"));

        let r = parse_cli_job("route:Hall:12..30:Saved/r.mp4").unwrap();
        assert_eq!(r.kind, Kind::Route);
        assert_eq!((r.from, r.until), (12.0, Some(30.0)));

        let r2 = parse_cli_job("route:Hall:20:Saved/r2.mp4").unwrap();
        assert_eq!((r2.from, r2.until), (0.0, Some(20.0)));

        assert!(parse_cli_job("Hall:25:10:Saved/bad.mp4").is_err());
    }
}
