//! Plays a scene without a window and without the card, and says what happens when.

use std::{collections::BTreeSet, sync::Arc};

use anyhow::{Context, Result, ensure};
use heaven_game::{
    About, Play, StandIn, Story, What,
    game::{Files, scenes},
    routes,
    scene::{Scene, Step},
    staging::Where,
};
use heaven_scene::{Atlas, plan::Plan};

use crate::{Host, Words};

/// Nobody waits longer than this for a scene to end, in seconds of the scene.
const MOST: f64 = 3600.0;

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let (every, quiet) = (words.flag("--every-answer"), words.flag("--quiet"));
    let route = words.option("--route").unwrap_or_default();
    let name = words.next().context("which scene?")?;
    words.done()?;
    let files = Files::new(&host.root, &host.home);
    let atlas = Atlas::open(&host.root.join("BuildData"))?;
    let (all, wrong) = scenes(&host.root, &atlas);
    if let Some(it) = wrong.iter().find(|it| it.starts_with(&format!("{name}:"))) {
        anyhow::bail!("{it}");
    }
    let (scene, staging) = all.get(&name).with_context(|| format!("there is no scene {name}"))?;
    let store = files.store.clone();
    let plan = Plan::open(&host.root.join(format!("Saved/Scenes/{name}/plan.json")), |line| store.clip(line).map(Arc::new))
        .with_context(|| format!("{name} has no plan yet. The command `plan {name}` makes it"))?;
    let about = About::open(&host.root)?;
    let ways = if every { routes::cover(scene) } else { vec![routes::Route { answers: Vec::new(), ..Default::default() }] };
    let mut left = routes::shows(scene);
    let whole = left.len();
    for way in &ways {
        let sits =
            if every { StandIn { answers: way.answers.clone().into(), ..StandIn::default() } } else { StandIn { otherwise: Some(1), ..StandIn::new(&route) } };
        left = go(scene, &plan, &about, sits, Story { facts: way.knows.clone(), ..Story::default() }, left, quiet)?;
    }
    for (look, it) in &staging.looks {
        if let Where::Point(at) = it.at {
            println!("  {look} is at {:.2}, {:.2}, {:.2}", at.x, at.y, at.z);
        }
    }
    ensure!(!every || left.is_empty(), "no way shows {}", left.into_iter().collect::<Vec<_>>().join(", "));
    println!("{name}: {} ways show {} of {whole} lines and answers, and each of them ends", ways.len(), whole - left.len());
    if let Some(next) = all.values().find(|(it, _)| it.after.last() == Some(&name)) {
        println!("{} comes after it", next.0.name);
    }
    Ok(())
}

fn go(scene: &Arc<Scene>, plan: &Plan, about: &About, mut sits: StandIn, story: Story, mut left: BTreeSet<String>, quiet: bool) -> Result<BTreeSet<String>> {
    let mut play = Play::new(scene.clone(), about.talk, story, 0.0);
    let (mut told, mut now) = (Vec::new(), 0.0);
    while !play.is_over() {
        now += 1.0;
        sits.until(&mut play, plan, now, &mut told)?;
        ensure!(now < MOST, "{} never ends. It stands at {:?}", scene.name, play.story.now.as_ref().map(|it| &it.at));
    }
    let answers = |id: &str| {
        scene
            .steps
            .iter()
            .find_map(|it| if let Step::Choice { answers, .. } = it { answers.iter().find(|it| it.id == id).map(|it| it.text.clone()) } else { None })
    };
    for event in &told {
        let text = match &event.what {
            What::Begins(id) => {
                left.remove(id);
                match scene.step(id) {
                    Some(Step::Line { speaker, text, .. }) => format!("{speaker}: {text}"),
                    Some(Step::Choice { .. }) => continue,
                    _ => format!("<<{id}>>"),
                }
            }
            What::Answers { answer, .. } => {
                left.remove(answer);
                format!("-> {}", answers(answer).unwrap_or_default())
            }
            What::Ends(name) => format!("{name} is over"),
        };
        if !quiet {
            println!("  {:6.1}  {text}", event.at);
        }
    }
    println!();
    Ok(left)
}
