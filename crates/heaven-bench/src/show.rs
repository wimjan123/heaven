//! Pictures, a sheet, a film and a list of numbers of one scene.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use glam::vec2;
use heaven_anim::{
    grasp,
    handling::{HandlingLimits, HandlingReport, METRICS, Moments, pad_gap, pad_on_skin},
    hold::{Finger, Grip},
};
use heaven_clip::scene::Moment;
use serde_json::json;

use crate::{
    case::Case,
    gate,
    paint::{BLUE, GREEN, GREY, Ink, LINE, Picture, RED, WHITE},
    png,
    stage::Stage,
    view::{On, Shot, View, Way, holds},
};

#[derive(Clone, Debug)]
pub struct Wanted {
    pub out: PathBuf,
    pub from: f32,
    pub until: Option<f32>,
    /// A picture of every so many frames, in every view, beside the sheet.
    pub every: Option<usize>,
    pub film: bool,
    /// Shows how far each pad is off or in.
    pub heat: bool,
    /// Holds that get a view of their own, by their number.
    pub grasps: Vec<usize>,
    pub size: [u32; 2],
    pub patience: u32,
}

impl Default for Wanted {
    fn default() -> Self {
        Self { out: PathBuf::from("shown"), from: 0.0, until: None, every: None, film: false, heat: false, grasps: Vec::new(), size: [960, 720], patience: 40 }
    }
}

/// A still picture is drawn this many times larger in quarters, and made small again, because the lens leaves ragged edges.
const LARGER: u32 = 6;

/// Pictures of a film in a second.
const FILM: u32 = 30;

/// Pictures that lie on each other in a film. A film moves, so it needs fewer.
const FILM_PATIENCE: u32 = 36;

pub fn show(case: &Case, wanted: &Wanted) -> Result<()> {
    let played = &case.played;
    let until = wanted.until.unwrap_or(played.seconds).min(played.seconds);
    ensure!((0.0..until).contains(&wanted.from), "there is nothing between {} and {until} s", wanted.from);
    ensure!(wanted.grasps.iter().all(|it| *it < holds(played).len()), "there are only {} holds", holds(played).len());
    std::fs::create_dir_all(&wanted.out)?;
    let (report, moments) = case.measure()?;
    std::fs::write(wanted.out.join("numbers.json"), serde_json::to_string_pretty(&numbers(case, &report)?)? + "\n")?;
    println!("{report}");
    for fault in report.faults(&HandlingLimits::default()) {
        println!("  {fault}");
    }

    let views: Vec<View> = [View::Hands, View::Side, View::Whole].into_iter().chain(wanted.grasps.iter().map(|it| View::Grasp(*it))).collect();
    let ways: Vec<(View, Way)> = views.iter().map(|it| (*it, Way::of(played, *it, wanted.size))).collect();
    let mut stage = Stage::open(played, wanted.size.map(|it| it * LARGER / 4), wanted.patience)?;
    let draw = |stage: &mut Stage, view: usize, second: f32| -> Result<Picture> {
        let (view, way) = &ways[view];
        let (moment, shot) = (played.at(second), way.at(second));
        let mut picture = stage.draw(played, &moment, &shot)?;
        if picture.size != wanted.size {
            picture = picture.shrunk(wanted.size);
        }
        write_over(&mut picture, case, &moments, &moment, &shot, *view, wanted.heat);
        Ok(picture)
    };

    let seconds = worth_seeing(&report, wanted.from, until);
    let small = [wanted.size[0] / 2, wanted.size[1] / 2];
    let mut sheet = Picture::blank([small[0] * views.len() as u32, small[1] * seconds.len() as u32], [0; 3]);
    for (row, second) in seconds.iter().enumerate() {
        for view in 0..views.len() {
            let picture = draw(&mut stage, view, *second)?;
            png::save(&wanted.out.join(format!("{}_{:05.2}s.png", views[view].name(), second)), picture.size, &picture.pixels)?;
            sheet.lay(&picture.shrunk(small), [small[0] * view as u32, small[1] * row as u32]);
        }
    }
    png::save(&wanted.out.join("sheet.png"), sheet.size, &sheet.pixels)?;
    if let Some(every) = wanted.every {
        let frames = ((until - wanted.from) * played.fps) as usize;
        for frame in (0..=frames).step_by(every.max(1)) {
            let second = wanted.from + frame as f32 / played.fps;
            for view in 0..views.len() {
                let picture = draw(&mut stage, view, second)?;
                png::save(&wanted.out.join(format!("{}_f{frame:05}.png", views[view].name())), picture.size, &picture.pixels)?;
            }
        }
    }
    stage.close();
    if wanted.film {
        let mut stage = Stage::open(played, wanted.size, FILM_PATIENCE)?;
        let done = film(&wanted.out.join("film.mp4"), wanted.size, wanted.from, until, |view, second| draw(&mut stage, view, second));
        stage.close();
        done?;
    }
    println!("{}", wanted.out.display());
    Ok(())
}

/// Moments all through it, and those at which something is worst.
fn worth_seeing(report: &HandlingReport, from: f32, until: f32) -> Vec<f32> {
    let mut all: Vec<f32> = (0..6).map(|it| from + (until - from) * (it as f32 + 0.5) / 6.0).collect();
    let mut faults = report.faults(&HandlingLimits::default());
    faults.sort_by(|a, b| (b.value / b.limit.max(0.1)).total_cmp(&(a.value / a.limit.max(0.1))));
    let mut more = 0;
    for fault in faults.iter().filter(|it| (from..=until).contains(&it.at)) {
        if more < 3 && all.iter().all(|it| (it - fault.at).abs() > 0.08) {
            all.push(fault.at);
            more += 1;
        }
    }
    all.sort_by(f32::total_cmp);
    all
}

/// The close view large, and beside it the one from the side and the one of everybody.
fn film(path: &Path, size: [u32; 2], from: f32, until: f32, mut draw: impl FnMut(usize, f32) -> Result<Picture>) -> Result<()> {
    let small = [size[0] / 2, size[1] / 2];
    let whole = [size[0] + small[0], size[1]];
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-s", &format!("{}x{}", whole[0], whole[1]), "-r", &FILM.to_string(), "-i", "-"])
        .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-crf", "18", "-preset", "medium", "-pix_fmt", "yuv420p"])
        .args(["-movflags", "+faststart"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .context("a film needs ffmpeg")?;
    let mut to = child.stdin.take().context("ffmpeg takes nothing")?;
    let frames = ((until - from) * FILM as f32) as u32 + 1;
    let mut give = || -> Result<()> {
        for frame in 0..frames {
            let second = from + frame as f32 / FILM as f32;
            let mut all = Picture::blank(whole, [0; 3]);
            all.lay(&draw(0, second)?, [0, 0]);
            for (view, top) in [(1, 0), (2, small[1])] {
                all.lay(&draw(view, second)?.shrunk(small), [size[0], top]);
            }
            to.write_all(&all.pixels)?;
        }
        Ok(())
    };
    let given = give();
    drop(to);
    ensure!(child.wait()?.success(), "ffmpeg could not make {}", path.display());
    given
}

fn grip(it: Grip) -> String {
    let all = |fingers: Vec<Finger>| fingers.into_iter().map(Finger::name).collect::<Vec<_>>().join(" ");
    match it {
        Grip::Palm(fingers) if fingers.iter().count() == 5 => "palm and all fingers".into(),
        Grip::Palm(fingers) => format!("palm, {}", all(fingers.into())),
        Grip::Tip(one) => format!("tip of {}", one.name()),
        Grip::Pinch(one, other) => format!("pinch {}", all(vec![one, other])),
    }
}

/// The second, who has what, and what is worst right now.
fn write_over(picture: &mut Picture, case: &Case, moments: &Moments, moment: &Moment, shot: &Shot, view: View, heat: bool) {
    let played = &case.played;
    let large = (picture.size[0] / 480).max(1);
    let step = (LINE * large) as i32;
    let edge = 5 * large as i32;
    let second = moment.second;
    if heat && view.is_near() {
        pads(picture, case, moment, shot);
    }
    let mut lines: Vec<(String, Ink)> = vec![(format!("{second:.2} s  {}  {}", case.name, view.name()), WHITE)];
    if view != View::Side {
        for it in holds(played).iter().filter(|it| it.is_on(second)) {
            let who = &played.people[it.who].name;
            let side = ["left", "right"][it.side.min(1)];
            let what = match it.on {
                On::Thing(at) => format!("{} by its {}", played.names[played.grasps[at].prop], case.anchor(&played.grasps[at])),
                On::Somebody(at) => format!("{} by the {}", played.people[played.clasps[at].whose].name, played.clasps[at].spot.name()),
            };
            lines.push((format!("{who} {side}: {what}, {}", grip(it.grip)), GREY));
        }
    }
    let shade = |picture: &mut Picture, top: i32, lines: &[(String, Ink)]| {
        let wide = lines.iter().map(|it| Picture::wide(&it.0, large)).max().unwrap_or(0);
        picture.plain([0, top - edge / 2], [wide + 2 * edge as u32, lines.len() as u32 * step as u32 + edge as u32 / 2], [8, 9, 12], 0.62);
        for (row, (text, ink)) in lines.iter().enumerate() {
            picture.words(text, [edge, top + row as i32 * step], large, *ink);
        }
    };
    shade(picture, edge, &lines);
    if view == View::Side {
        return;
    }

    // What is beyond its limit comes first, and then what is nearest to it.
    let limits = HandlingLimits::default();
    let mut worst: Vec<(f32, String, Ink)> = METRICS
        .iter()
        .filter_map(|it| {
            let (value, limit) = (moments.at(it.name, second), it.limit(&limits)?);
            let share = value / limit.max(0.05);
            let ink = if value > limit { RED } else { GREY };
            (value > limit || share > 0.25).then(|| (share, format!("{} {value:.1} {} ({limit:.1})", it.name.replace('_', " "), it.unit), ink))
        })
        .collect();
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    worst.truncate(6);
    let rows: Vec<(String, Ink)> =
        if worst.is_empty() { vec![("nothing near a limit".into(), GREEN)] } else { worst.into_iter().map(|it| (it.1, it.2)).collect() };
    let top = picture.size[1] as i32 - edge - rows.len() as i32 * step;
    shade(picture, top, &rows);
}

/// A ring on every pad that holds something: green where it touches, red where it is off, and blue where it is in.
fn pads(picture: &mut Picture, case: &Case, moment: &Moment, shot: &Shot) {
    let played = &case.played;
    let large = (picture.size[0] / 480).max(1);
    for it in holds(played).iter().filter(|it| it.is_on(moment.second)) {
        let mut spots = Vec::new();
        for finger in it.grip.fingers().iter() {
            let pad = grasp::pad(&played.people[it.who].human, &moment.people[it.who], it.side, finger);
            let off = 1000.0
                * match it.on {
                    On::Thing(at) => {
                        let it = &played.grasps[at];
                        pad_gap(&pad, played.props.sheet(it.prop), &moment.props[it.prop], it.anchor)
                    }
                    On::Somebody(at) => {
                        let it = &played.clasps[at];
                        let (her, worn) = (&played.people[it.whose], |who: usize| played.worn.get(who).copied().unwrap_or_default());
                        let skin = it.spot.skin(&her.human, &moment.people[it.whose], her.marks, &worn(it.whose));
                        pad_on_skin(&pad, worn(it.who).hands[it.side], &skin)
                    }
                };
            if let Some([x, y]) = shot.see(pad.at, picture.size) {
                spots.push((vec2(x * picture.size[0] as f32, y * picture.size[1] as f32), off));
            }
        }
        // Two pads are close together, so their numbers go away from each other.
        spots.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        for (index, (at, off)) in spots.iter().enumerate() {
            let share = (off.abs() / 2.0).min(1.0);
            let far = if *off > 0.0 { RED } else { BLUE };
            let ink: Ink = std::array::from_fn(|k| (f32::from(GREEN[k]) + (f32::from(far[k]) - f32::from(GREEN[k])) * share) as u8);
            picture.ring(*at, 5.0 * large as f32, 1.5 * large as f32, ink, 1.0);
            // Never a zero with a sign.
            let says = if off.abs() < 0.05 { "0.0".to_owned() } else { format!("{off:+.1}") };
            let room = 7 * large as i32;
            let aside = if 2 * index < spots.len() - 1 { -room - Picture::wide(&says, large) as i32 } else { room };
            picture.words(&says, [at.x as i32 + aside, at.y as i32 - 3 * large as i32], large, ink);
        }
    }
}

/// Everything that is measured, for a program to read.
fn numbers(case: &Case, report: &HandlingReport) -> Result<serde_json::Value> {
    let limits = HandlingLimits::default();
    let row = |it: &heaven_anim::handling::Metric| {
        let found = it.of(report);
        (
            it.name.to_owned(),
            json!({ "worst": found.worst, "median": found.median, "unit": it.unit, "limit": it.limit(&limits), "what": found.what, "at": found.at }),
        )
    };
    let faults: Vec<String> = report.faults(&limits).iter().map(ToString::to_string).collect();
    let people: serde_json::Map<String, serde_json::Value> = case.played.people.iter().map(|it| (it.name.clone(), json!(it.report.to_string()))).collect();
    Ok(json!({
        "case": case.name,
        "about": case.played.about,
        "seconds": case.played.seconds,
        "numbers": METRICS.iter().map(row).collect::<serde_json::Map<_, _>>(),
        "all": gate::numbers(case)?,
        "faults": faults,
        "people": people,
    }))
}
