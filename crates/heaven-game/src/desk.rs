//! Data queries for the F10 debug screen: scenes in campaign order, their moments, reachable spots, and known memory tags.
//! Everything comes from the game's own BuildData and Config folders.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use heaven_scene::{Atlas, plan::Plan};

use crate::{
    front::{Act, Front, Row},
    game::Scenes,
    keys::spaced,
    scene::{Scene, Step},
    staging::Begins,
    story::Story,
};

pub fn tick(on: bool) -> &'static str {
    if on { "[x]" } else { "[  ]" }
}

/// All gameplay tags declared in `Config/Tags/*.ini`.
pub fn tags(root: &Path) -> BTreeSet<String> {
    let files = heaven_asset::live::folder(&root.join("Config/Tags")).into_iter();
    files
        .filter_map(|it| heaven_asset::trail::text(it).ok())
        .flat_map(|text| text.split("Tag=\"").skip(1).filter_map(|it| it.split('"').next().map(str::to_owned)).collect::<Vec<_>>())
        .collect()
}

/// Builds a map of scene names to `Arc<Scene>` with combined predecessor links from `.yarn` `after` and `montage.json` `starts.after`.
pub fn scene_map(scenes: &Scenes) -> BTreeMap<String, Arc<Scene>> {
    scenes
        .iter()
        .map(|(name, (scene, staging))| {
            let extra = match &staging.begins {
                Some(Begins::After(other)) if !scene.after.contains(other) => Some(other.clone()),
                _ => None,
            };
            let scene = match extra {
                Some(other) => {
                    let mut combined = (**scene).clone();
                    combined.after.push(other);
                    Arc::new(combined)
                }
                None => scene.clone(),
            };
            (name.clone(), scene)
        })
        .collect()
}

/// Scenes that currently have a solved `plan.json` on disk.
pub fn planned_scenes(root: &Path, scenes: &Scenes) -> BTreeSet<String> {
    scenes.keys().filter(|name| root.join(format!("Saved/Scenes/{name}/plan.json")).exists()).cloned().collect()
}

/// All predecessor scene names before `name`, combining `.yarn` `after` and `montage.json` `starts.after`.
fn predecessors(scenes: &Scenes, name: &str) -> Vec<String> {
    fn add(scenes: &Scenes, name: &str, seen: &mut BTreeSet<String>, out: &mut Vec<String>) {
        let Some((scene, staging)) = scenes.get(name) else { return };
        let staged = match &staging.begins {
            Some(Begins::After(other)) => Some(other.as_str()),
            _ => None,
        };
        for earlier in scene.after.iter().map(String::as_str).chain(staged) {
            if seen.insert(earlier.to_owned()) && scenes.contains_key(earlier) {
                add(scenes, earlier, seen, out);
                out.push(earlier.to_owned());
            }
        }
    }
    let mut out = Vec::new();
    add(scenes, name, &mut BTreeSet::from([name.to_owned()]), &mut out);
    out
}

/// Scenes in story order: the main campaign chain starting at `first`, followed by standalone or everyday scenes.
pub fn in_order<'a>(scenes: &'a Scenes, first: &str) -> Vec<(&'a Arc<Scene>, bool)> {
    let mut depth: BTreeMap<&str, usize> = BTreeMap::new();
    let mut referenced = BTreeSet::new();
    for name in scenes.keys() {
        let before = predecessors(scenes, name);
        depth.insert(name.as_str(), before.len());
        referenced.extend(before);
    }
    let mut out: Vec<(&Arc<Scene>, bool)> = scenes
        .values()
        .map(|(scene, _)| {
            let main = !scene.everyday && (scene.name == first || depth[scene.name.as_str()] > 0 || referenced.contains(&scene.name));
            (scene, main)
        })
        .collect();
    out.sort_by_key(|(scene, main)| (!*main, depth[scene.name.as_str()], scene.everyday, scene.name.clone()));
    out
}

/// The next scene in story order after `current`, if any.
pub fn next_scene(scenes: &Scenes, first: &str, current: &str) -> Option<String> {
    let ordered = in_order(scenes, first);
    let at = ordered.iter().position(|(scene, _)| scene.name == current)?;
    ordered.get(at + 1).filter(|(_, main)| *main).map(|(scene, _)| scene.name.clone())
}

/// Every scene, and the moments of the selected one. `plan` is the strip of the scene that plays.
pub fn moments(scenes: &Scenes, first: &str, story: &Story, plays: &str, front: &Front, plan: Option<&Plan>) -> Vec<Row> {
    let ordered = in_order(scenes, first);
    let mut out = Vec::new();
    let mut number = 0u32;
    if front.search.is_empty() {
        for (scene, main) in &ordered {
            let name = &scene.name;
            let has_plan = name == plays || front.planned.contains(name);
            let note = if name == plays {
                "plays now"
            } else if story.finished.contains(name) {
                "over"
            } else if !has_plan {
                "no plan"
            } else {
                "-"
            };
            let called = if *main {
                number += 1;
                format!("{number}. {}", spaced(name))
            } else {
                spaced(name)
            };
            out.push(Row { here: *name == front.scene, ..Row::new(called, note, Act::Show(name.clone())) });
        }
    }
    // What somebody types is searched in every scene, starting with the selected one.
    let (own, others): (Vec<_>, Vec<_>) = ordered.into_iter().partition(|(it, _)| it.name == front.scene);
    for (scene, _) in own.into_iter().chain(others.into_iter().filter(|_| !front.search.is_empty())) {
        let name = &scene.name;
        let label = format!("Play {} from the start", spaced(name));
        if front.fits(&format!("{label} {name}")) {
            out.push(Row::new(label, "0:00", Act::Go { scene: name.clone(), at: None }));
        }
        moments_of(name, scene, story, front, plan.filter(|plan| plan.name() == name), !front.search.is_empty() && *name != front.scene, &mut out);
    }
    out
}

/// Every line, choice and cue of a scene, ordered by its strip timestamp when `plan` is loaded.
fn moments_of(name: &str, scene: &Scene, story: &Story, front: &Front, plan: Option<&Plan>, prefix_scene: bool, out: &mut Vec<Row>) {
    let mut rows: Vec<(f64, &Step)> = scene
        .steps
        .iter()
        .filter_map(|step| {
            let beat = plan.and_then(|plan| Some(f64::from(plan.beats()[plan.beat(step.id()?)?].from) / plan.fps()));
            (step.id().is_some() && (beat.is_some() || step.stops())).then(|| (beat.unwrap_or(-1.0), step))
        })
        .collect();
    if plan.is_none() {
        rows.reverse();
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let here = story.now.as_ref().filter(|now| now.scene == name).map(|now| now.at.as_str());
    for (second, step) in rows {
        let body = match step {
            Step::Line { speaker, text, .. } => format!("{speaker}: {text}"),
            Step::Choice { answers, .. } => format!("Choice: {}", answers.iter().map(|it| it.text.as_str()).collect::<Vec<_>>().join(" / ")),
            _ => format!("({})", step.id().unwrap_or_default().replace('_', " ")),
        };
        let text = if prefix_scene { format!("[{}] {body}", spaced(name)) } else { body };
        let id = step.id().unwrap_or_default();
        if front.fits(&format!("{text} {id} {name}")) {
            let note = if second < 0.0 { "-".into() } else { format!("{}:{:02}", second as u32 / 60, second as u32 % 60) };
            out.push(Row { here: here == Some(id), ..Row::new(text, note, Act::Go { scene: name.into(), at: Some(id.into()) }) });
        }
    }
}

/// Named spots in the current place and any places connected to it via `atlas.across`.
pub fn spots(atlas: &Atlas, here: &str, front: &Front) -> Vec<Row> {
    let mut places: Vec<_> = atlas.places.iter().filter(|(name, _)| name.as_str() == here || atlas.across(here, name).is_some()).collect();
    places.sort_by_key(|(name, _)| (name.as_str() != here, name.as_str()));
    let mut out: Vec<Row> = places
        .into_iter()
        .flat_map(|(place, home)| home.spots.keys().map(move |spot| (place, spot)))
        .filter(|(place, spot)| front.fits(&format!("{place} {spot}")))
        .map(|(place, spot)| Row::new(spot, spaced(place), Act::Spot { place: place.clone(), spot: spot.clone() }))
        .collect();
    if out.is_empty() && front.search.is_empty() {
        out.push(Row::new(format!("No named spots in {}", spaced(here)), "", Act::None));
    }
    out
}

/// Everything somebody can remember, and which scenes count as finished.
pub fn memories(scenes: &Scenes, first: &str, known_tags: &BTreeSet<String>, story: &Story, front: &Front) -> Vec<Row> {
    let mut out = Vec::new();
    if front.fits("Forget everything") {
        out.push(Row::new("Forget everything", "", Act::Forget));
    }
    out.extend(
        in_order(scenes, first)
            .into_iter()
            .map(|(it, _)| &it.name)
            .filter(|it| front.fits(&format!("{it} {} scene over", spaced(it))))
            .map(|name| Row::new(format!("{} is over", spaced(name)), tick(story.finished.contains(name)), Act::Over(name.clone()))),
    );
    let mut all_tags: BTreeSet<&str> = story.facts.iter().chain(known_tags.iter().map(String::as_str)).collect();
    all_tags.extend(scenes.values().flat_map(|(scene, _)| &scene.steps).filter_map(|step| match step {
        Step::Remember { tag, .. } | Step::Forget { tag, .. } => Some(tag.as_str()),
        _ => None,
    }));
    for tag in all_tags.into_iter().filter(|it| !it.starts_with("Talk.")) {
        let label = says(tag);
        if front.fits(&format!("{label} {tag}")) {
            let known = story.facts.iter().any(|it| it == tag);
            out.push(Row::new(label, tick(known), Act::Fact(tag.into())));
        }
    }
    out
}

/// `Memory.Chapter.MetKeeper` or `World.BridgeOpen` as readable words.
fn says(tag: &str) -> String {
    let parts: Vec<&str> = tag.split('.').collect();
    match parts[..] {
        ["World", ..] => format!("World: {}", join_spaced(&parts[1..])),
        ["Memory", group, ..] if parts.len() > 2 => format!("{}: {}", spaced(group), join_spaced(&parts[2..])),
        _ => join_spaced(&parts),
    }
}

fn join_spaced(parts: &[&str]) -> String {
    parts.iter().map(|it| spaced(it)).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_memory_and_world_tags_generically() {
        assert_eq!(says("Memory.ChapterOne.MetKeeper"), "Chapter One: Met Keeper");
        assert_eq!(says("World.BridgeOpen"), "World: Bridge Open");
        assert_eq!(says("Custom.FlagName"), "Custom, Flag Name");
    }
}
