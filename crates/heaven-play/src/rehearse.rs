//! Plays scenes without a window and without the card, but on the real floor: somebody walks to every place where a cue waits for him,
//! through the doors that open and around whatever stands there. It finds a cue that nobody can come to, before it locks the story.
//!
//! `--from 160` begins at that second, as `play` does. `--keeps 158,176` keeps the game at those seconds and goes on in another one that
//! has nothing but what was kept, and it finds a player who does not come back where he was.

use std::{path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_game::{
    Game, Roam, StandIn, Story,
    game::{Files, around, scenes},
    saves::Saved,
    way::Search,
};
use heaven_render::Camera;
use heaven_scene::{Atlas, plan::Plan};

use crate::{Host, Words};

/// Steps in a second, and seconds that a cue may take from the player before nobody believes in it any more.
const STEPS: f64 = 30.0;
const MOST: f64 = 150.0;
/// Scenes at the same time.
const ABREAST: usize = 3;
/// Metres that he may stand away from where a game was kept.
const AWAY: f32 = 0.5;

struct How {
    answer: usize,
    tells: bool,
    from: f64,
    /// The seconds of the strip at which it goes on in a kept game, the last one first.
    keeps: Vec<f64>,
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let mut keeps =
        words.option("--keeps").map_or(Ok(Vec::new()), |it| it.split(',').map(str::parse).collect::<Result<Vec<f64>, _>>()).context("--keeps needs seconds")?;
    keeps.sort_by(|a, b| b.total_cmp(a));
    let answer = words.number("--answer")?.map_or(1, |it| it as usize);
    let how = How { answer, tells: words.flag("--tells"), from: words.number("--from")?.unwrap_or(0.0), keeps };
    let atlas = Atlas::open(&host.root.join("BuildData"))?;
    let (all, wrong) = scenes(&host.root, &atlas);
    let mut names: Vec<String> = std::iter::from_fn(|| words.next()).collect();
    ensure!(!names.iter().any(|it| it.starts_with("--")), "nobody knows what to do with {}", names.join(" "));
    if names.is_empty() || names == ["all"] {
        ensure!(wrong.is_empty(), "{}", wrong.join("\n"));
        names = all.keys().cloned().collect();
    }
    let found: Vec<(String, Result<Walked>)> = names
        .chunks(ABREAST)
        .flat_map(|some| {
            std::thread::scope(|all| {
                let running: Vec<_> = some.iter().map(|name| (name, all.spawn(|| walks(host, name, &how)))).collect();
                let ends = |it: std::thread::ScopedJoinHandle<Result<Walked>>| it.join().unwrap_or_else(|_| Err(anyhow::anyhow!("it fell over")));
                running.into_iter().map(|(name, it)| (name.clone(), ends(it))).collect::<Vec<_>>()
            })
        })
        .collect();
    let mut bad = 0;
    for (name, walked) in &found {
        match walked {
            Ok(it) => {
                bad += it.stuck.len();
                println!("{name}: {:.0} s, {} places where he has to come, {} that he cannot come to", it.seconds, it.waits, it.stuck.len());
                it.stuck.iter().for_each(|it| println!("  {it}"));
            }
            Err(why) => {
                bad += 1;
                println!("{name}: {why:#}");
            }
        }
    }
    ensure!(bad == 0, "{bad} places lock the story, or only a cut through black gets him there");
    Ok(())
}

struct Walked {
    seconds: f64,
    waits: usize,
    stuck: Vec<String>,
}

/// The view that the staging has, as whoever draws it makes it.
pub(crate) fn staged(plan: &Plan, second: f64) -> Camera {
    plan.at(second).view.map_or_else(Camera::default, |it| Camera {
        eye: it.at,
        turn: it.turn * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
        width: it.fov.to_radians(),
        lens: None,
    })
}

/// How far a way leads from where he stood, and what is there, when nothing leads all the way.
fn ends(roam: &Roam, feet: Vec3, (at, within): (Vec3, f32)) -> Option<String> {
    let solids = &roam.ground.solids;
    let to = solids.floor(at, 0.1, 3.0, 0.1).map_or(at.with_z(feet.z), |it| at.with_z(it.high));
    solids.fetch((feet + to) / 2.0, feet.distance(to) / 2.0 + 8.0);
    let doors = roam.opens(true);
    let mut search = Search::new(feet, to, within, &[]);
    let began = std::time::Instant::now();
    if let Some(Some(way)) = search.goes(solids, usize::MAX, &|it| doors.contains(&it)) {
        let long: f32 = way.windows(2).map(|it| it[0].distance(it[1])).sum();
        return Some(format!(". There is a way of {long:.0} m, found after {} spots in {:.0} ms", search.seen(), began.elapsed().as_secs_f32() * 1000.0));
    }
    let last = search.nearest()?;
    let next = last + (to - last).with_z(0.0).normalize_or_zero() * 0.2;
    let what = solids.against(next, &heaven_game::walker::BODY, &|_| false).map_or("nothing", |it| solids.name(it.0));
    Some(format!(". On foot he comes to {last:.2}, and {} is behind it", what.rsplit('/').next().unwrap_or(what)))
}

/// A game in this scene, from its beginning or as it was kept.
fn begins(host: &Host, own: &Path, name: &str, kept: Option<&Saved>, now: f64) -> Result<Game> {
    let mut game = Game::new(Files::new(&host.root, &host.home), own, host.fonts()?, name, Story::default())?;
    if let Some(kept) = kept {
        game.enter(name, kept.story.clone(), now)?;
    }
    ensure!(game.stuck.is_none(), "{}", game.stuck.clone().unwrap_or_default());
    if let Some(rides) = host.rides.filter(|_| game.staging.vehicles.values().next().is_some()) {
        game.ride = Some(rides(&host.root)?);
    }
    game.takes_up(name, host.handles.map(|it| it(&host.root)).transpose()?);
    if let Some(kept) = kept {
        game.stands_again(kept);
    }
    Ok(game)
}

fn walks(host: &Host, name: &str, how: &How) -> Result<Walked> {
    let tells = how.tells;
    let store = Files::new(&host.root, &host.home).store;
    let plan = Plan::open(&host.root.join(format!("Saved/Scenes/{name}/plan.json")), |line| store.clip(line).map(Arc::new))
        .with_context(|| format!("{name} has no plan yet. The command `plan {name}` makes it"))?;
    // Nothing that he keeps here is of any use to somebody who plays.
    let own = std::env::temp_dir().join(format!("heaven-rehearse-{}-{name}", std::process::id()));
    let mut game = begins(host, &own, name, None, 0.0)?;
    if how.from > 0.0 {
        ensure!(game.play.seek(&Story::default(), &plan, how.from), "no way through {name} leads to {} s", how.from);
    }
    let mut keeps = how.keeps.clone();
    let mut told = 0;
    let mut sits = StandIn { otherwise: Some(how.answer), ..StandIn::default() };
    let (mut now, mut waits, mut cue, mut since) = (0.0, 0, String::new(), 0.0);
    let step = 1.0 / STEPS;
    while !game.play.is_over() {
        now += step;
        let there = around(&plan, game.play.second(&plan));
        let wants = sits.heads_for(&game.play, &plan);
        sits.walks = !game.leads(&plan, wants.as_deref(), &there, step as f32) && wants.is_some();
        game.until(&plan, now, &there);
        sits.until(&mut game.play, &plan, now, &mut game.happened)?;
        game.view(&plan, staged(&plan, game.play.second(&plan)), &there, step as f32);
        if keeps.last().is_some_and(|it| game.play.second(&plan) >= *it) {
            let second = keeps.pop().unwrap_or_default();
            let kept: Saved = serde_json::from_str(&serde_json::to_string(&game.save())?)?;
            let was = game.roam.as_ref().map(|it| it.walker.feet);
            let notes = std::mem::take(&mut game.notes);
            game = begins(host, &own, name, Some(&kept), now)?;
            game.notes = notes;
            sits = StandIn { otherwise: Some(how.answer), ..StandIn::default() };
            // The first picture puts him back, and no time passes in it.
            let there = around(&plan, game.play.second(&plan));
            game.until(&plan, now, &there);
            game.view(&plan, staged(&plan, game.play.second(&plan)), &there, 0.0);
            let is = game.roam.as_ref().map(|it| it.walker.feet);
            if tells {
                println!("{name}: kept at {second} s with him at {was:.2?}, and he is at {is:.2?}");
            }
            if let (Some(was), Some(is)) = (was, is) {
                if was.distance(is) > AWAY {
                    game.notes.push(format!("a game kept at {second} s has him at {is:.2}, and he was at {was:.2}"));
                }
            }
        }
        let at = game.play.story.now.as_ref().map(|it| it.at.clone()).unwrap_or_default();
        if at != cue {
            if tells {
                println!("{name}: {now:.1} s, {at}");
            }
            waits += usize::from(game.staging.waits.contains_key(&at));
            (cue, since) = (at, now);
        }
        let feet = game.roam.as_ref().map_or(Vec3::ZERO, |it| it.walker.feet);
        let goal = game.waits_at(&there).map(|it| (it.0, it.1));
        if tells && (now * STEPS) as u64 % 15 == 0 {
            let yaw = game.roam.as_ref().map_or(0.0, |it| it.walker.yaw.to_degrees());
            println!(
                "{now:7.1} {:7.1} {cue} at {feet:.2} turned {yaw:.0}, wants {goal:.2?}{}",
                game.play.second(&plan),
                if game.is_directed(&plan) { ", staged" } else { "" }
            );
            if let Some(roam) = game.roam.as_ref().filter(|_| !game.is_directed(&plan)) {
                let ajar: Vec<_> = roam.ajar().map(|(name, open)| format!("{name} {open:.2}")).collect();
                println!(
                    "          next {:.2?}, way {:?}, quiet {:.1}, jams {:.1?}, walks {} {:.1}, ajar {}",
                    game.guide.next(),
                    game.guide.has_way(),
                    game.guide.stalls(),
                    roam.jams,
                    roam.held.ahead,
                    roam.held.way,
                    ajar.join(" ")
                );
                let near = there.people.iter().filter(|it| it.1.distance(feet) < 3.0).map(|it| format!("{} {:.1}", it.0, it.1));
                println!("          near {}, looks for {wants:?}", near.collect::<Vec<_>>().join(", "));
            }
        }
        if game.notes.len() > told {
            told = game.notes.len();
            if let Some(why) = game.roam.as_ref().zip(goal).and_then(|(roam, goal)| ends(roam, feet, goal)) {
                game.notes[told - 1] += &why;
            }
            if let (true, Some(roam)) = (tells, &game.roam) {
                for (index, it) in roam.ground.controls.iter().enumerate() {
                    let state = [(it.locked, "locked"), (roam.held_open(index), "of the scene"), (roam.door(index).1, "open")];
                    let state: Vec<_> = state.iter().filter(|it| it.0).map(|it| it.1).collect();
                    println!("  door {} at {:.1}: {}", it.name, it.middle, state.join(", "));
                }
            }
        }
        ensure!(now - since < MOST, "it stands still for ever at {cue}, with him at {feet:.2}. {}", game.notes.join(". "));
    }
    let _ = std::fs::remove_dir_all(&own);
    Ok(Walked { seconds: now, waits, stuck: game.notes })
}
