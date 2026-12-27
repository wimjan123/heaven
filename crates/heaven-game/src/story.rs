//! Where a story is. It is plain data, so it can be saved, compared, and played again from any point.
//!
//! It knows names and seconds and nothing else. The names of lines never change, so new words or another order keep a
//! saved story working.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    facts::{Facts, HESITATED, TOOK},
    scene::{Answer, Holds, Next, Scene, Step},
};

/// Everything about the story that changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Story {
    pub facts: Facts,
    /// Scenes that were played to the end.
    pub finished: BTreeSet<String>,
    /// None between two scenes.
    pub now: Option<Moment>,
}

/// A line, a choice or a cue at which the story stands still.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub scene: String,
    pub at: String,
    /// The second of the clock at which it began.
    pub since: f64,
    /// Where the story stood before this. None when it was put here.
    pub from: Option<String>,
    /// The cues on the way from there.
    pub passed: Vec<String>,
    /// Every line, choice and cue before this one that was really played, each once, the last one at the end.
    pub past: Vec<String>,
}

impl Story {
    /// Whether the order of the story and its conditions let this scene begin.
    pub fn may(&self, scene: &Scene) -> bool {
        scene.after.iter().all(|name| self.finished.contains(name))
            && scene.when.as_ref().is_none_or(|when| when.holds(&self.facts))
            && (scene.repeat || !self.finished.contains(&scene.name))
    }

    /// Gives every tag that was remembered on the way, also one that was known already. So do [`Self::go_on`] and [`Self::answer`].
    pub fn begin(&mut self, scene: &Scene, at: f64) -> Vec<String> {
        self.now = None;
        self.forget_talk();
        self.run(scene, scene.first, at)
    }

    /// Put the story at a line without playing what comes before it. `past` is what counts as played.
    pub fn place(&mut self, scene: &Scene, at: &str, past: Vec<String>, since: f64) -> bool {
        let found = scene.find(at).is_some();
        if found {
            self.now = Some(Moment { scene: scene.name.clone(), at: at.into(), since, from: None, passed: Vec::new(), past });
        }
        found
    }

    pub fn step<'a>(&self, scene: &'a Scene) -> Option<&'a Step> {
        scene.step(&self.now.as_ref()?.at)
    }

    /// The answers he can pick now, in the order he sees them.
    pub fn open<'a>(&self, scene: &'a Scene) -> Vec<&'a Answer> {
        match self.step(scene) {
            Some(Step::Choice { answers, .. }) => answers
                .iter()
                .filter(|it| !it.timeout && it.when.as_ref().is_none_or(|when| when.holds(&self.facts)))
                .filter(|it| !it.once || !self.facts.know(&format!("{TOOK}{}", it.id)))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The answer the player gives when he waits too long. A choice without one waits forever.
    pub fn late<'a>(&self, scene: &'a Scene) -> Option<&'a Answer> {
        match self.step(scene) {
            Some(Step::Choice { answers, .. }) => answers.iter().find(|it| it.timeout),
            _ => None,
        }
    }

    /// A line or a cue is over.
    pub fn go_on(&mut self, scene: &Scene, at: f64) -> Vec<String> {
        match self.step(scene) {
            Some(Step::Line { next, .. } | Step::Cue { next, .. }) => self.run(scene, *next, at),
            _ => Vec::new(),
        }
    }

    /// He gives an answer. `hesitated` says that he took long over it.
    pub fn answer(&mut self, scene: &Scene, answer: &Answer, hesitated: bool, at: f64) -> Vec<String> {
        self.facts.forget(HESITATED);
        if hesitated {
            self.facts.learn(HESITATED);
        }
        if answer.once {
            self.facts.learn(&format!("{TOOK}{}", answer.id));
        }
        self.run(scene, answer.next, at)
    }

    /// What only counts within a scene.
    fn forget_talk(&mut self) {
        self.facts.forget(HESITATED);
        let took: Vec<String> = self.facts.iter().filter(|it| it.starts_with(TOOK)).map(str::to_owned).collect();
        took.iter().for_each(|it| self.facts.forget(it));
    }

    /// Go on to the next step at which the story stands still, and remember everything on the way.
    fn run(&mut self, scene: &Scene, mut next: Next, at: f64) -> Vec<String> {
        let before = self.now.take();
        let (from, past) = before.map_or((None, Vec::new()), |was| {
            let mut past = was.past;
            for name in was.passed.into_iter().chain([was.at.clone()]) {
                past.retain(|known| *known != name);
                past.push(name);
            }
            (Some(was.at), past)
        });
        let (mut passed, mut learned) = (Vec::new(), Vec::new());
        // The story check refuses a ring without a way out. This only keeps the game alive when somebody did not ask it.
        for _ in 0..2 * scene.steps.len() {
            let Some(step) = next.map(|index| &scene.steps[index]) else { break };
            next = match step {
                Step::Cue { id, holds: Holds::No, next } => {
                    passed.push(id.clone());
                    *next
                }
                Step::Line { id, .. } | Step::Choice { id, .. } | Step::Cue { id, .. } => {
                    self.now = Some(Moment { scene: scene.name.clone(), at: id.clone(), since: at, from, passed, past });
                    return learned;
                }
                Step::Remember { tag, next } => {
                    self.facts.learn(tag);
                    learned.push(tag.clone());
                    *next
                }
                Step::Forget { tag, next } => {
                    self.facts.forget(tag);
                    *next
                }
                Step::Branch { when, then, otherwise } => {
                    if when.holds(&self.facts) {
                        *then
                    } else {
                        *otherwise
                    }
                }
            };
        }
        self.forget_talk();
        self.finished.insert(scene.name.clone());
        learned
    }
}
