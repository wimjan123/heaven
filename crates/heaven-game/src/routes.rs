//! Ways through a scene that show every line and every answer, for trying all of it.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

use crate::{
    facts::{Facts, HESITATED},
    scene::{Scene, Step},
    story::Story,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Route {
    pub answers: Vec<String>,
    /// What is remembered from earlier scenes when it begins.
    pub knows: Facts,
    /// The player hesitates before every answer.
    pub slow: bool,
}

/// The names of all lines and answers.
pub fn shows(scene: &Scene) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for step in &scene.steps {
        match step {
            Step::Line { id, .. } => drop(out.insert(id.clone())),
            Step::Choice { answers, .. } => out.extend(answers.iter().map(|it| it.id.clone())),
            _ => {}
        }
    }
    out
}

/// Routes that together show everything somebody can see. Each goes on to the nearest thing that nobody saw yet.
pub fn cover(scene: &Scene) -> Vec<Route> {
    let mut left = shows(scene);
    let mut out = Vec::new();
    for (knows, slow) in beginnings(scene) {
        loop {
            let mut walk = Walk::new(scene, &knows, slow);
            let mut found = false;
            while let Some(next) = walk.nearest(|name| left.contains(name)) {
                walk = next;
                left.retain(|name| !walk.saw.contains(name));
                found = true;
            }
            if !found {
                break;
            }
            // And from there to an end.
            let walk = walk.to_the_end().unwrap_or(walk);
            left.retain(|name| !walk.saw.contains(name));
            out.push(Route { answers: walk.answers, knows: knows.clone(), slow });
        }
        if left.is_empty() {
            break;
        }
    }
    out
}

/// The story of somebody who is put at a line, a choice or a cue. `before` is what it was when the scene began. None when no
/// way leads there.
pub fn jump(scene: &Scene, before: &Story, id: &str, since: f64) -> Option<Story> {
    let mut out = way_to(scene, &before.facts, id)?;
    if let Some(moment) = &mut out.now {
        // It begins there, and not with what leads to it.
        let cue = moment.passed.iter().position(|cue| cue == id).unwrap_or(moment.passed.len());
        moment.from = None;
        moment.past.extend(moment.passed.drain(..cue));
        moment.since = since;
    }
    out.finished.clone_from(&before.finished);
    Some(out)
}

/// So many memories give in one by one before all of them do that a scene asks for.
const GIVES: usize = 3;

/// A story that has come to a line, a choice or a cue from the beginning of the scene. It takes the first answer
/// wherever that one leads there too, as the strip was staged. When nothing he remembers leads there, as little of it as
/// possible gives in.
pub fn way_to(scene: &Scene, knows: &Facts, id: &str) -> Option<Story> {
    let from = |knows: &Facts| {
        let begin = Walk::new(scene, knows, false);
        let found = if begin.stands_at(id) { Some(begin) } else { begin.search(true, |walk| walk.stands_at(id)) };
        found.map(|walk| walk.story)
    };
    // A name that is not there would be looked for in every way.
    if !scene.steps.iter().any(|step| step.id() == Some(id)) {
        return None;
    }
    let asked: Vec<String> = scene.asks().into_iter().filter(|tag| !tag.starts_with("Talk.")).collect();
    let below = |knows: &Facts, tag: &str| -> Vec<String> { knows.seen_by(&BTreeSet::from([tag.to_owned()])).iter().map(str::to_owned).collect() };
    let mut tries = vec![(knows.clone(), 0)];
    for _ in 0..=GIVES {
        if let Some(found) = tries.iter().find_map(|(knows, _)| from(knows)) {
            return Some(found);
        }
        let mut more = Vec::new();
        for (known, first) in &tries {
            for (index, tag) in asked.iter().enumerate().skip(*first) {
                let mut other = known.clone();
                match below(known, tag) {
                    none if none.is_empty() => other.learn(tag),
                    all => all.iter().for_each(|it| other.forget(it)),
                }
                more.push((other, index + 1));
            }
        }
        tries = more;
    }
    let rest: Facts = knows.iter().filter(|it| !asked.iter().any(|tag| tag == it)).collect();
    beginnings(scene).into_iter().find_map(|(set, _)| from(&rest.iter().chain(set.iter()).collect()))
}

/// What has to be over before a scene, by its text, the earliest first.
pub fn before(scenes: &BTreeMap<String, Arc<Scene>>, name: &str) -> Vec<String> {
    fn add(scenes: &BTreeMap<String, Arc<Scene>>, name: &str, seen: &mut BTreeSet<String>, out: &mut Vec<String>) {
        for earlier in scenes.get(name).iter().flat_map(|it| &it.after) {
            if seen.insert(earlier.clone()) && scenes.contains_key(earlier) {
                add(scenes, earlier, seen, out);
                out.push(earlier.clone());
            }
        }
    }
    let mut out = Vec::new();
    add(scenes, name, &mut BTreeSet::from([name.to_owned()]), &mut out);
    out
}

/// The story of somebody who comes to this scene: everything before it was played and nothing after it. What he really played
/// stays as he played it.
pub fn pretend(scenes: &BTreeMap<String, Arc<Scene>>, story: &Story, name: &str) -> Story {
    let mut out = Story { now: None, ..story.clone() };
    let brings = |scene: &Scene| -> BTreeSet<String> {
        scene.steps.iter().filter_map(|step| if let Step::Remember { tag, .. } = step { Some(tag.clone()) } else { None }).collect()
    };
    let gone: Vec<&Arc<Scene>> = scenes.values().filter(|it| it.name == name || before(scenes, &it.name).iter().any(|it| it == name)).collect();
    for scene in &gone {
        out.finished.remove(&scene.name);
    }
    // Two scenes can teach him the same name. It stays when one of them is still behind him.
    let stays: BTreeSet<String> = scenes.values().filter(|it| out.finished.contains(&it.name)).flat_map(|it| brings(it)).collect();
    for tag in gone.iter().flat_map(|it| brings(it)).filter(|it| !stays.contains(it)) {
        out.facts.forget(&tag);
    }
    for earlier in before(scenes, name) {
        let scene = &scenes[&earlier];
        if out.finished.contains(&earlier) {
            continue;
        }
        if let Some(end) = Walk::new(scene, &out.facts, false).search(true, |walk| walk.story.now.is_none()) {
            out.facts = end.story.facts;
        }
        out.finished.insert(earlier);
    }
    out
}

/// What can be true before a scene begins: nothing, or some of what it asks for, or a player who hesitates.
fn beginnings(scene: &Scene) -> Vec<(Facts, bool)> {
    let asked = scene.asks();
    let tags: Vec<&String> = asked.iter().filter(|tag| !tag.starts_with("Talk.")).collect();
    let mut sets = vec![Facts::default()];
    sets.extend(tags.iter().map(|tag| [tag.as_str()].into_iter().collect()));
    for (index, one) in tags.iter().enumerate() {
        sets.extend(tags[index + 1..].iter().map(|two| [one.as_str(), two.as_str()].into_iter().collect::<Facts>()));
    }
    let slow = if asked.contains(HESITATED) { &[false, true][..] } else { &[false] };
    sets.into_iter().flat_map(|knows| slow.iter().map(move |slow| (knows.clone(), *slow))).collect()
}

/// A story on its way, and what it has shown.
#[derive(Clone)]
struct Walk<'a> {
    scene: &'a Scene,
    asked: BTreeSet<String>,
    story: Story,
    slow: bool,
    answers: Vec<String>,
    saw: Vec<String>,
}

impl<'a> Walk<'a> {
    fn new(scene: &'a Scene, knows: &Facts, slow: bool) -> Self {
        let mut story = Story { facts: knows.clone(), ..Story::default() };
        story.begin(scene, 0.0);
        let mut made = Self { scene, asked: scene.asks(), story, slow, answers: Vec::new(), saw: Vec::new() };
        made.look();
        made
    }

    fn look(&mut self) {
        if let Some(Step::Line { id, .. }) = self.story.step(self.scene) {
            self.saw.push(id.clone());
        }
    }

    fn stands_at(&self, id: &str) -> bool {
        self.story.now.as_ref().is_some_and(|now| now.at == id || now.passed.iter().any(|cue| cue == id))
    }

    /// Two walks at the same place that remember the same go on in the same way.
    fn place(&self) -> (Option<String>, Facts) {
        (self.story.now.as_ref().map(|now| now.at.clone()), self.story.facts.seen_by(&self.asked))
    }

    fn steps(&self) -> Vec<Self> {
        let Some(Step::Choice { .. }) = self.story.step(self.scene) else {
            let mut next = self.clone();
            next.story.go_on(self.scene, 0.0);
            next.look();
            return vec![next];
        };
        let answers = self.story.open(self.scene).into_iter().map(|it| (it, self.slow)).chain(self.story.late(self.scene).map(|it| (it, true)));
        let give = |(answer, slow): (&crate::scene::Answer, bool)| {
            let mut next = self.clone();
            next.story.answer(self.scene, answer, slow, 0.0);
            next.answers.push(answer.id.clone());
            next.saw.push(answer.id.clone());
            next.look();
            next
        };
        answers.map(give).collect()
    }

    /// A way to somewhere that never comes to the same place twice: the shortest one, or with `first` the one that takes the
    /// first answer as long as it can.
    fn search(&self, first: bool, found: impl Fn(&Self) -> bool) -> Option<Self> {
        let (mut seen, mut waiting) = (BTreeSet::new(), VecDeque::from([self.clone()]));
        while let Some(walk) = if first { waiting.pop_back() } else { waiting.pop_front() } {
            if found(&walk) {
                return Some(walk);
            }
            if walk.story.now.is_none() || !seen.insert(walk.place()) {
                continue;
            }
            let mut next = walk.steps();
            if first {
                next.reverse();
            }
            waiting.extend(next);
        }
        None
    }

    fn nearest(&self, wanted: impl Fn(&str) -> bool) -> Option<Self> {
        let had = self.saw.len();
        // What it saw on its first step counts too, for a walk that has only begun.
        if had == 1 && self.answers.is_empty() && wanted(&self.saw[0]) {
            return Some(self.clone());
        }
        self.search(false, |walk| walk.saw[had..].iter().any(|name| wanted(name)))
    }

    fn to_the_end(&self) -> Option<Self> {
        if self.story.now.is_none() { None } else { self.search(false, |walk| walk.story.now.is_none()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_little_as_possible_gives_in() {
        let text = r#"title: Probe
---
<<if remembers("Memory.A")>>
    One: A. #line:a
<<elseif remembers("Memory.B")>>
    One: B. #line:b
<<endif>>
<<if remembers("Memory.C")>>
    One: C. #line:c
<<endif>>
===
"#;
        let scene = Scene::read("Probe", text, &BTreeSet::new()).unwrap();
        let knows: Facts = ["Memory.A.Deep", "Memory.C", "Memory.D"].into_iter().collect();
        let known = |id: &str| way_to(&scene, &knows, id).map(|it| it.facts.iter().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(known("a").unwrap(), ["Memory.A.Deep", "Memory.C", "Memory.D"]);
        // C has nothing to do with it, so he keeps that.
        assert_eq!(known("b").unwrap(), ["Memory.B", "Memory.C", "Memory.D"]);
        assert_eq!(known("nowhere"), None);
    }
}
