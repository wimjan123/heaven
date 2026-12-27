//! The views of a place as pictures, without anybody in it.

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Lens};
use heaven_scene::{Climate, Mood, place};
use std::collections::HashMap;

use crate::{
    Host, Shot, Words, picture,
    session::{Session, early},
    times,
};

fn point(text: &str) -> Result<Vec3> {
    let all = text.split(',').map(str::parse).collect::<Result<Vec<f32>, _>>().with_context(|| format!("{text} is no point such as 1,-2,1.6"))?;
    anyhow::ensure!(all.len() == 3, "{text} is no point such as 1,-2,1.6");
    Ok(Vec3::from_slice(&all))
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let shot = Shot::read(&mut words, false)?;
    let mood = words.option("--mood").map_or(Mood::default(), |it| Mood::of(&it));
    let (eye, to, wide) = (words.option("--eye"), words.option("--to"), words.number("--wide")?.unwrap_or(74.0) as f32);
    // As through a lens: how far it is open, and how many metres away it is sharp. Without it everything is.
    let (fstop, focus) = (words.number("--fstop")?, words.number("--focus")?);
    anyhow::ensure!(fstop.is_none_or(|it| it > 0.0) && focus.is_none_or(|it| it > 0.0), "--fstop and --focus are more than 0");
    anyhow::ensure!(fstop.is_some() || focus.is_none(), "--focus says where it is sharp, and only --fstop makes the rest soft");
    let lens = fstop.map(|fstop| Lens { fstop: fstop as f32, focus: focus.unwrap_or(3.0) as f32 });
    let grain = words.number("--grain")?;
    let title = words.option("--name").unwrap_or_else(|| "Free".into());
    let name = words.next().context("which place?")?;
    let data = host.root.join("BuildData");
    let mut views: Vec<(String, Camera)> = Vec::new();
    if let (Some(eye), Some(to)) = (eye, to) {
        views.push((title, Camera::looking(point(&eye)?, point(&to)?, wide.to_radians())));
    } else {
        let mut asked: Vec<String> = std::iter::from_fn(|| words.next()).collect();
        if asked.is_empty() {
            asked = place::views(&data, &name)?;
        }
        for view in asked {
            views.push((view.clone(), place::shot(&data, &name, &view)?));
        }
    }
    let mut session = Session::new(host, Gpu::new(None)?, &shot)?;
    let (gpu, renderer, it) = session.place(&name)?;
    let (things, lamps) = it.count();
    let mut frame = Frame::default();
    for (view, camera) in views {
        let before = early(shot.settle);
        for step in 0..=before {
            (frame.things.clear(), frame.lamps.clear(), frame.hazes.clear());
            it.stand(&HashMap::new(), |_| true, &Climate::default(), &mood, &mut frame);
            (frame.camera, frame.cut, frame.seconds) = (camera, step == 0, step as f32 / 60.0);
            frame.camera.lens = lens.or(camera.lens);
            frame.finish.grain = grain.map_or(frame.finish.grain, |it| it as f32);
            renderer.draw(gpu, &frame)?;
        }
        let pixels = renderer.read(gpu)?;
        let tail = if mood.to.is_empty() { String::new() } else { format!("-{}", mood.to) };
        let path = shot.out(host, &format!("{name}/{name}-{view}{tail}.png"));
        picture::save(&path, renderer.size(), &pixels)?;
        println!("{} ({things} things, {lamps} lamps, {} MB on the card)", path.display(), gpu.memory() >> 20);
        if shot.times {
            let mut times = times::Times::default();
            frame.cut = false;
            for _ in 0..times::PICTURES {
                frame.seconds += 1.0 / 60.0;
                times.add(&renderer.draw(gpu, &frame)?.1);
            }
            println!("{}", times.says());
        }
    }
    session.library.notes.iter().for_each(|it| eprintln!("{it}"));
    Ok(())
}
