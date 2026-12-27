//! A scene as steps that point at each other. This never changes while it plays, and what does is in [`crate::story`].

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::{
    facts::{Condition, TOOK},
    yarn::{self, Item, Part, Problem, problem},
};

/// The step that follows. None is the end of the scene.
pub type Next = Option<usize>;

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Line { id: String, speaker: String, text: String, next: Next },
    Choice { id: String, answers: Vec<Answer> },
    Cue { id: String, holds: Holds, next: Next },
    Remember { tag: String, next: Next },
    Forget { tag: String, next: Next },
    Branch { when: Condition, then: Next, otherwise: Next },
}

/// Whether the story stands still at a cue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// It is only on the way to what comes next.
    No,
    /// Until the player is where the staging wants him.
    ForPlayer,
    /// It is the last thing of the scene, so somebody has to give it its time.
    ToTheEnd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub id: String,
    pub text: String,
    /// The player says nothing on purpose.
    pub silent: bool,
    /// The player freezes. Nobody sees this answer, and it gives the choice a deadline.
    pub timeout: bool,
    /// It stands on this thing in the world and not in the list on the screen. The staging says where that is.
    pub look: Option<String>,
    /// He can give it one time only, until the scene is over.
    pub once: bool,
    pub when: Option<Condition>,
    pub next: Next,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    pub cast: Vec<String>,
    pub after: Vec<String>,
    pub when: Option<Condition>,
    pub repeat: bool,
    /// The staging directs every look, so nobody can go past a line.
    pub directed: bool,
    /// The player can walk and look around while people talk.
    pub free: bool,
    /// Something in passing. It never holds the player.
    pub everyday: bool,
    /// Where it plays, as in BuildData/Places.
    pub place: String,
    pub steps: Vec<Step>,
    pub first: Next,
}

impl Step {
    /// The name of a line, a choice or a cue.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Line { id, .. } | Self::Choice { id, .. } | Self::Cue { id, .. } => Some(id),
            _ => None,
        }
    }

    /// Whether the story stands still here until time or the player moves it on.
    pub fn stops(&self) -> bool {
        match self {
            Self::Line { .. } | Self::Choice { .. } => true,
            Self::Cue { holds, .. } => *holds != Holds::No,
            _ => false,
        }
    }

    fn exits(&mut self) -> Vec<&mut Next> {
        match self {
            Self::Line { next, .. } | Self::Cue { next, .. } | Self::Remember { next, .. } | Self::Forget { next, .. } => vec![next],
            Self::Choice { answers, .. } => answers.iter_mut().map(|answer| &mut answer.next).collect(),
            Self::Branch { then, otherwise, .. } => vec![then, otherwise],
        }
    }
}

/// The part of `montage.json` that the story needs.
#[derive(Default, Deserialize)]
struct Staging {
    #[serde(default)]
    cues: BTreeMap<String, serde_json::Value>,
}

/// Where the text of a scene lies.
pub fn file(root: &Path, scene: &str) -> PathBuf {
    root.join(format!("BuildData/Story/{scene}/{scene}.yarn"))
}

impl Scene {
    /// `root` is the checkout.
    pub fn open(root: &Path, name: &str) -> Result<Self> {
        let path = file(root, name);
        let text = heaven_asset::trail::text(&path).with_context(|| format!("there is no scene {name} in BuildData/Story"))?;
        let staging = path.with_file_name("montage.json");
        let staging: Staging = if heaven_asset::trail::exists(&staging) {
            serde_json::from_slice(&heaven_asset::trail::read(&staging)?).with_context(|| staging.display().to_string())?
        } else {
            Staging::default()
        };
        // A cue also holds for something that a vehicle has to do first.
        let holds = |cue: &serde_json::Value| cue.get("waits").is_some() || cue["vehicle"].get("goes_on").is_some();
        let waits = staging.cues.iter().filter(|(_, cue)| holds(cue)).map(|(name, _)| name.as_str()).collect();
        let scene = Self::read(name, &text, &waits).map_err(|wrong| anyhow::anyhow!("{}:{wrong}", path.display()))?;
        ensure!(scene.first.is_some(), "{} has nothing to play", path.display());
        Ok(scene)
    }

    /// `waits` names the cues that hold until the player is there.
    pub fn read(name: &str, text: &str, waits: &BTreeSet<&str>) -> Result<Self, Problem> {
        let parts = yarn::read(text)?;
        let head = &parts[0];
        let header = |key: &str| head.headers.get(key).map_or("", String::as_str);
        let names = |key: &str| header(key).split(',').map(str::trim).filter(|it| !it.is_empty()).map(str::to_owned).collect();
        if header("title") != name {
            return problem(head.line, format!("the first part has to be called {name}"));
        }
        let when = match header("when") {
            "" => None,
            text => Some(Condition::read(text).or_else(|why| problem(head.line, why))?),
        };
        let mut maker = Maker { waits, steps: Vec::new(), doors: BTreeMap::new(), names: BTreeSet::new() };
        let first = maker.parts(&parts)?;
        let mut scene = Self {
            name: name.into(),
            cast: names("cast"),
            after: names("after"),
            when,
            repeat: header("repeat") == "yes",
            directed: header("control") == "none",
            free: matches!(header("control"), "" | "free") || header("kind") == "everyday",
            everyday: header("kind") == "everyday",
            place: header("place").into(),
            steps: maker.steps,
            first,
        };
        scene.close();
        Ok(scene)
    }

    /// A last cue stands still, because nothing after it would give it its time.
    fn close(&mut self) {
        let last: Vec<usize> =
            (0..self.steps.len()).filter(|&at| matches!(&self.steps[at], Step::Cue { holds: Holds::No, next, .. } if self.fades_out(*next))).collect();
        for at in last {
            if let Step::Cue { holds, .. } = &mut self.steps[at] {
                *holds = Holds::ToTheEnd;
            }
        }
    }

    /// Whether the scene can be over before anybody speaks, chooses or plays another cue.
    fn fades_out(&self, from: Next) -> bool {
        let (mut seen, mut waiting) = (BTreeSet::new(), vec![from]);
        while let Some(at) = waiting.pop() {
            let Some(at) = at else { return true };
            match &self.steps[at] {
                _ if !seen.insert(at) => {}
                Step::Remember { next, .. } | Step::Forget { next, .. } => waiting.push(*next),
                Step::Branch { then, otherwise, .. } => waiting.extend([*then, *otherwise]),
                _ => {}
            }
        }
        false
    }

    /// The step at which the story can stand still under this name.
    pub fn find(&self, id: &str) -> Next {
        self.steps.iter().position(|step| step.stops() && step.id() == Some(id))
    }

    pub fn step(&self, id: &str) -> Option<&Step> {
        self.find(id).map(|at| &self.steps[at])
    }

    /// Every tag its conditions ask for.
    pub fn asks(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for step in &self.steps {
            match step {
                Step::Branch { when, .. } => when.asks(&mut out),
                Step::Choice { answers, .. } => {
                    answers.iter().filter_map(|answer| answer.when.as_ref()).for_each(|when| when.asks(&mut out));
                    out.extend(answers.iter().filter(|it| it.once).map(|it| format!("{TOOK}{}", it.id)));
                }
                _ => {}
            }
        }
        out
    }
}

/// Every part is made before all of them are known, so a jump first points at a door: a step that only leads on.
struct Maker<'a> {
    waits: &'a BTreeSet<&'a str>,
    steps: Vec<Step>,
    /// Where the jumps to a part go until its first step is known.
    doors: BTreeMap<String, usize>,
    names: BTreeSet<String>,
}

/// Numbers from here on are doors and not steps.
const DOOR: usize = 1 << 32;

impl Maker<'_> {
    fn parts(&mut self, parts: &[Part]) -> Result<Next, Problem> {
        for (at, part) in parts.iter().enumerate() {
            let title = part.headers.get("title").map_or("", String::as_str);
            if title.is_empty() || self.doors.insert(title.into(), DOOR + at).is_some() {
                return problem(part.line, "every part needs a title of its own");
            }
        }
        let begins = parts.iter().map(|part| self.body(&part.body, None)).collect::<Result<Vec<Next>, _>>()?;
        // A part can begin with a jump to another one. Two that only jump to each other lead nowhere.
        let walk = |mut to: Next| {
            for _ in 0..=begins.len() {
                match to {
                    Some(door) if door >= DOOR => to = begins[door - DOOR],
                    _ => return to,
                }
            }
            None
        };
        self.steps.iter_mut().flat_map(Step::exits).for_each(|exit| *exit = walk(*exit));
        Ok(walk(begins[0]))
    }

    fn add(&mut self, step: Step) -> Next {
        self.steps.push(step);
        Some(self.steps.len() - 1)
    }

    fn name(&mut self, id: &str) -> Result<String, Problem> {
        if self.names.insert(id.into()) { Ok(id.into()) } else { problem(1, format!("#line:{id} is used twice")) }
    }

    /// From the last item to the first, so each one already knows what follows it.
    fn body(&mut self, items: &[Item], mut next: Next) -> Result<Next, Problem> {
        for item in items.iter().rev() {
            next = match item {
                Item::Line { speaker, text, id } => {
                    let id = self.name(id)?;
                    self.add(Step::Line { id, speaker: speaker.clone(), text: text.clone(), next })
                }
                Item::Choice(answers) => {
                    let mut made = Vec::new();
                    for answer in answers {
                        let id = self.name(&answer.id)?;
                        made.push(Answer {
                            id,
                            text: answer.text.clone(),
                            silent: answer.silent,
                            timeout: answer.timeout,
                            look: answer.look.clone(),
                            once: answer.once,
                            when: answer.when.clone(),
                            next: self.body(&answer.body, next)?,
                        });
                    }
                    self.add(Step::Choice { id: made[0].id.clone(), answers: made })
                }
                Item::If { arms, otherwise } => {
                    let mut last = self.body(otherwise, next)?;
                    for (when, inside) in arms.iter().rev() {
                        let then = self.body(inside, next)?;
                        last = self.add(Step::Branch { when: when.clone(), then, otherwise: last });
                    }
                    last
                }
                Item::Cue(name) => {
                    let holds = if self.waits.contains(name.as_str()) { Holds::ForPlayer } else { Holds::No };
                    self.add(Step::Cue { id: name.clone(), holds, next })
                }
                Item::Remember(tag) => self.add(Step::Remember { tag: tag.clone(), next }),
                Item::Forget(tag) => self.add(Step::Forget { tag: tag.clone(), next }),
                Item::Jump { to, line } => match self.doors.get(to) {
                    Some(door) => Some(*door),
                    None => return problem(*line, format!("no part is called {to}")),
                },
                Item::Stop => None,
            };
        }
        Ok(next)
    }
}
