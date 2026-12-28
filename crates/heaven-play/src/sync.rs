//! What comes out of the game of every spoken line, without a window and without the card: the voice as the mixer gives it and the face as each
//! picture has it, step by step as [`crate::film::route`] makes a film. Whoever wants to know whether lips and voice go together holds both
//! against the recordings.

use std::{io::Write, path::Path, sync::Arc};

use anyhow::{Context, Result};
use heaven_game::{
    Game, StandIn, Story,
    game::{Files, around},
    sound::{Mixer, RATE, Score},
};
use heaven_scene::plan::Plan;

use crate::{Host, Words, rehearse::staged};

/// Seconds that a line may stand still before nobody waits for it any more.
const MOST: f64 = 150.0;

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let fps = words.number("--fps")?.unwrap_or(30.0);
    let out = words.option("-o").context("which folder do the voices and the faces go into? Give -o")?;
    let names: Vec<String> = std::iter::from_fn(|| words.next()).collect();
    std::fs::create_dir_all(&out)?;
    for name in &names {
        scene(host, name, fps, Path::new(&out)).with_context(|| name.clone())?;
    }
    Ok(())
}

fn scene(host: &Host, name: &str, fps: f64, out: &Path) -> Result<()> {
    let files = Files::new(&host.root, &host.home);
    let store = files.store.clone();
    let plan = Plan::open(&host.root.join(format!("Saved/Scenes/{name}/plan.json")), |line| store.clip(line).map(Arc::new)).context("it has no plan yet")?;
    let own = std::env::temp_dir().join(format!("heaven-sync-{}-{name}", std::process::id()));
    let mut game = Game::new(files, &own, host.fonts()?, name, Story::default())?;
    if let Some(rides) = host.rides.filter(|_| game.staging.vehicles.values().next().is_some()) {
        game.ride = Some(rides(&host.root)?);
    }
    game.takes_up(name, host.handles.map(|it| it(&host.root)).transpose()?);
    let mut sits = StandIn { otherwise: Some(1), ..StandIn::default() };
    // One mixer for each line, so that nothing else is heard in it.
    let whole = 0.0..f64::from(plan.frames()) / plan.fps() + 1.0;
    let lines: Vec<String> = plan.sounds(whole).iter().filter(|it| !it.speaker.is_empty() && !it.file.is_empty()).map(|it| it.asset.clone()).collect();
    let score = Score::open(&plan)?;
    let mut mixers: Vec<_> = lines.iter().map(|it| (Mixer::new(Arc::new(score.only(it)), 0.0), Vec::<f32>::new(), None)).collect();
    let mut faces = std::io::BufWriter::new(std::fs::File::create(out.join(format!("{name}.faces")))?);
    let who: Vec<&str> = plan.cast().map(|it| it.name.as_str()).collect();
    writeln!(faces, "{}", serde_json::json!({ "fps": fps, "cast": who, "controls": plan.controls(), "rate": RATE, "lines": lines }))?;
    let (mut length, mut cue, mut since) = (0u32, String::new(), 0.0);
    let step = (1.0 / fps) as f32;
    let mut filled = 0usize;
    loop {
        let now = f64::from(length) / fps;
        let before = game.happened.len();
        let there = around(&plan, game.play.second(&plan));
        if !game.play.is_over() {
            let wants = sits.heads_for(&game.play, &plan);
            sits.walks = !game.leads(&plan, wants.as_deref(), &there, step) && wants.is_some();
        }
        game.until(&plan, now, &there);
        sits.until(&mut game.play, &plan, now, &mut game.happened)?;
        if game.play.is_over() {
            break;
        }
        let happened = game.happened.len() != before || game.play.cut || game.play.drifted || length == 0;
        game.play.cut = false;
        let until = (f64::from(length + 1) / fps * f64::from(RATE)).round() as usize;
        let ahead = if happened { Some(game.play.ahead(&plan, now + 600.0)) } else { None };
        let mut heard = vec![[0.0; 2]; until - filled];
        for (mixer, sound, first) in &mut mixers {
            if let Some(way) = &ahead {
                mixer.follow(way);
            }
            mixer.fill(&mut heard);
            // Silence before the line takes no room, and its end is known by the last sample that is there.
            for (index, [left, right]) in heard.iter().enumerate() {
                let value = (left + right) / 2.0;
                if value != 0.0 || first.is_some() {
                    first.get_or_insert(filled + index);
                    sound.push(value);
                }
            }
        }
        filled = until;
        let second = game.play.second(&plan);
        let moment = plan.at(second);
        faces.write_all(&(second as f32).to_le_bytes())?;
        for person in &moment.people {
            // Whoever is not there has a face of nothing.
            for index in 0..plan.controls().len() {
                faces.write_all(&person.face.get(index).copied().unwrap_or(0.0).to_le_bytes())?;
            }
        }
        game.view(&plan, staged(&plan, second), &there, step);
        let at = game.play.story.now.as_ref().map(|it| it.at.clone()).unwrap_or_default();
        if at != cue {
            (cue, since) = (at, now);
        }
        anyhow::ensure!(now - since < MOST, "it stands still at {cue}");
        length += 1;
    }
    let _ = std::fs::remove_dir_all(&own);
    for (line, (_, sound, first)) in lines.iter().zip(mixers) {
        let Some(first) = first else { continue };
        let end = sound.iter().rposition(|it| *it != 0.0).map_or(0, |it| it + 1);
        let mut file = std::io::BufWriter::new(std::fs::File::create(out.join(format!("{}.voice", line.rsplit('/').next().unwrap_or(line))))?);
        file.write_all(&(first as u64).to_le_bytes())?;
        for value in &sound[..end] {
            file.write_all(&value.to_le_bytes())?;
        }
    }
    println!("{name}: {:.0} s, {} lines", f64::from(length) / fps, lines.len());
    Ok(())
}
