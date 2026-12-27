//! Seconds of a scene as pictures, as its staging has them.

use std::time::Instant;

use anyhow::{Context, Result, ensure};
use heaven_gpu::Gpu;
use heaven_render::Frame;

use crate::{
    Host, Shot, Words, picture,
    session::{Open, Session, early},
    times,
};

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let shot = Shot::read(&mut words, false)?;
    let scene = words.next().context("which scene, and which seconds of it?")?;
    let mut seconds = Vec::new();
    while let Some(word) = words.next() {
        seconds.push(word.parse::<f64>().with_context(|| format!("{word} is not a second"))?);
    }
    ensure!(!seconds.is_empty(), "which second of {scene}?");
    let start = Instant::now();
    let mut session = Session::new(host, Gpu::new(None)?, &shot)?;
    let mut open = session.stage(&scene)?;
    println!("{:.1} s until everything stood", start.elapsed().as_secs_f32());
    let mut frame = Frame::default();
    let whole = f64::from(open.stage.plan.frames()) / open.stage.plan.fps();
    for second in seconds {
        ensure!((0.0..=whole).contains(&second), "{scene} has {whole:.1} s, and {second} is not one of them");
        let before = early(shot.settle);
        for step in (0..=before).rev() {
            let at = (second - f64::from(step) / 60.0).max(0.0);
            open.stage.alone = !open.stage.plan.directs(at);
            open.stage.frame(at, &mut frame);
            frame.cut = step == before;
            frame.words.clear();
            open.weather(at, 1.0 / 60.0, &mut frame)?;
            open.renderer.draw(open.gpu, &frame)?;
        }
        let Open { gpu, renderer, .. } = &mut open;
        let pixels = renderer.read(gpu)?;
        let path = shot.out(host, &format!("{scene}/{scene}-{second:06.2}.png"));
        picture::save(&path, renderer.size(), &pixels)?;
        println!("{} ({} things, {} lamps, {} MB on the card)", path.display(), frame.things.len(), frame.lamps.len(), gpu.memory() >> 20);
        if shot.times {
            let mut times = times::Times::default();
            for step in 1..=times::PICTURES {
                let at = (second + f64::from(step) / 60.0).min(whole);
                open.stage.frame(at, &mut frame);
                frame.cut = false;
                frame.words.clear();
                open.weather(at, 1.0 / 60.0, &mut frame)?;
                times.add(&open.renderer.draw(open.gpu, &frame)?.1);
            }
            println!("{}", times.says());
        }
    }
    let renderer = session.renderer()?.1;
    println!("{}. {}", renderer.settles(), renderer.crowd());
    session.wrong().iter().for_each(|it| eprintln!("{it}"));
    Ok(())
}
