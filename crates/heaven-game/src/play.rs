//! Plays a scene: the story says which line or choice is on, and the strip of the plan shows it.
//!
//! The clock is the only source of time. Whoever plays says which second it is, and everything that ended before it ends on
//! its own second. So it does not matter how often somebody asks, or how fast the clock runs.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

use heaven_scene::plan::{Leg, Plan};
use serde::Deserialize;

use crate::{
    routes,
    scene::{Holds, Scene, Step},
    story::{Moment, Story},
};

/// How conversations play. Seconds.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// Before the player freezes, in a choice that has such an answer.
    pub answer: f64,
    /// An answer later than this counts as hesitating.
    pub hesitation: f64,
}

impl Default for Rules {
    fn default() -> Self {
        Self { answer: 8.0, hesitation: 4.0 }
    }
}

/// Something that happened, at a second of the clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: f64,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A line, a choice or a cue begins.
    Begins(String),
    Answers {
        choice: String,
        answer: String,
        frozen: bool,
    },
    /// The scene is over.
    Ends(String),
}

/// A piece of the strip that plays in one go from a second of the clock on.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub at: f64,
    pub strip: Range<f64>,
}

#[derive(Clone, Debug)]
pub struct Play {
    pub scene: Arc<Scene>,
    pub story: Story,
    pub rules: Rules,
    now: f64,
    /// Where the picture stays while the strip has nothing for the story, and after the end. In frames.
    rest: f64,
    began: Option<String>,
    ended: Option<f64>,
    /// Somebody put the story elsewhere, so the picture has nothing to do with the one before.
    pub cut: bool,
    /// When he answered, and the frame that was on then.
    melts: Option<(f64, f64)>,
    /// The second of the clock since when he is where a cue waits for him, and infinity while he is elsewhere. Somebody who does not
    /// walk always is.
    pub there: f64,
    /// The cues on the way that begin with something he does. The strip waits in front of them until [`Play::goes`]. None until somebody
    /// who knows has filled it.
    pub begins: Option<BTreeSet<String>>,
    did: BTreeSet<String>,
    held: Option<Held>,
    /// Somebody plays this himself, so at every cue that begins the game says first whether it waits for him.
    asks: bool,
    /// The cue that is on just began, and `there` is still about the step before it.
    unasked: bool,
    /// The strip went on slower or faster than the clock since [`Self::asked`], so the sound has to hear again what is ahead.
    pub drifted: bool,
}

/// The strip waits for him in front of a cue.
#[derive(Clone, Copy, Debug)]
struct Held {
    since: f64,
    /// The last frame before it.
    frame: f64,
}

/// Words a second, for a line that is newer than its staging.
const WORDS: f64 = 2.6;

/// Seconds in which everybody goes from where the loop was into the answer.
const MELT: f64 = 0.35;

/// Seconds that everybody sways back over while the strip waits where it has no loop, and how long that takes.
const SWAYS: f64 = 0.4;
const SWAY: f64 = 5.0;

/// What plays from the moment on, in order.
pub(crate) fn legs(plan: &Plan, moment: &Moment) -> Vec<Leg> {
    let Some(at) = plan.beat(&moment.at) else { return Vec::new() };
    let through: Vec<usize> = moment.passed.iter().filter_map(|name| plan.beat(name)).chain([at]).collect();
    plan.legs(moment.from.as_deref().and_then(|name| plan.beat(name)), &through)
}

/// Part of a picture that is left at the end of a line or a cue.
const LAST: f64 = 1e-3;

impl Play {
    /// Begins the scene at this second of the clock.
    pub fn new(scene: Arc<Scene>, rules: Rules, mut story: Story, at: f64) -> Self {
        story.begin(&scene, at);
        Self {
            scene,
            story,
            rules,
            now: at,
            rest: 0.0,
            began: None,
            ended: None,
            cut: true,
            melts: None,
            there: f64::NEG_INFINITY,
            begins: None,
            did: BTreeSet::new(),
            held: None,
            asks: false,
            unasked: false,
            drifted: false,
        }
    }

    /// Goes on with a saved story, from the beginning of the line it was in.
    pub fn resume(scene: Arc<Scene>, rules: Rules, mut story: Story, at: f64) -> Self {
        if let Some(moment) = &mut story.now {
            moment.since = at;
        }
        Self {
            scene,
            story,
            rules,
            now: at,
            rest: 0.0,
            began: None,
            ended: None,
            cut: true,
            melts: None,
            there: f64::NEG_INFINITY,
            begins: None,
            did: BTreeSet::new(),
            held: None,
            asks: false,
            unasked: false,
            drifted: false,
        }
    }

    /// Goes to a line, a choice or a cue. `before` is the story as it was when the scene began. False when no way leads there,
    /// and then nothing changes.
    pub fn jump(&mut self, before: &Story, id: &str) -> bool {
        let Some(story) = routes::jump(&self.scene, before, id, self.now) else { return false };
        self.story = story;
        self.began = None;
        self.cut = true;
        self.melts = None;
        self.held = None;
        self.did.clear();
        true
    }

    /// Goes to a second of the strip, along the way that part was staged after.
    pub fn seek(&mut self, before: &Story, plan: &Plan, second: f64) -> bool {
        let Some(beat) = plan.beat_at(second).map(|beat| &plan.beats()[beat]) else { return false };
        let found = self.jump(before, &beat.id);
        if let Some(moment) = self.story.now.as_mut().filter(|_| found) {
            moment.since -= second - f64::from(beat.from) / plan.fps();
            // Whoever comes in here sees it, and has not to do it first.
            self.did.insert(beat.id.clone());
        }
        found
    }

    /// Goes past this line at once. A choice needs an answer.
    pub fn skip(&mut self, plan: &Plan, out: &mut Vec<Event>) {
        if matches!(self.story.step(&self.scene), Some(Step::Line { .. })) {
            self.rest = self.frame(plan);
            self.story.go_on(&self.scene, self.now);
            self.steps();
            self.tell(plan, out);
        }
    }

    /// Goes past the current line or waiting cue at once, for debugging. True when the story advanced.
    pub fn skip_step(&mut self, plan: &Plan, out: &mut Vec<Event>) -> bool {
        if self.held(plan).is_some() {
            self.goes(plan, out);
            return true;
        }
        match self.story.step(&self.scene) {
            Some(Step::Line { .. } | Step::Cue { .. }) => {
                self.rest = self.frame(plan);
                self.did.clear();
                self.held = None;
                self.melts = None;
                self.cut = true;
                self.story.go_on(&self.scene, self.now);
                self.steps();
                self.tell(plan, out);
                true
            }
            _ => false,
        }
    }

    /// The player walks away, so the scene is over, and everything that waits for it can go on.
    pub fn leave(&mut self, out: &mut Vec<Event>) {
        self.story.finished.insert(self.scene.name.clone());
        self.story.now = None;
        self.ended = Some(self.now);
        self.began = None;
        out.push(Event { at: self.now, what: What::Ends(self.scene.name.clone()) });
    }

    /// Takes over a new version of the text. False when the line that is on is not in it any more, and then nothing changes.
    pub fn reword(&mut self, scene: Arc<Scene>) -> bool {
        let fits = self.story.now.as_ref().is_none_or(|moment| scene.find(&moment.at).is_some());
        if fits {
            self.scene = scene;
        }
        fits
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    /// The game has set [`Self::there`] for the step that is on. From now on every cue waits until it did.
    pub fn asked(&mut self) {
        (self.asks, self.unasked, self.drifted) = (true, false, false);
    }

    /// The strip stays this many seconds behind the clock from now on, or less than nothing ahead of it. Say so before the time passes in
    /// which it does, and never more than that time.
    pub fn drifts(&mut self, by: f64) {
        if let Some(moment) = self.story.now.as_mut().filter(|_| by != 0.0) {
            moment.since += by;
            self.drifted = true;
        }
    }

    /// The story went on by itself or with an answer.
    fn steps(&mut self) {
        self.unasked = self.asks && matches!(self.story.step(&self.scene), Some(Step::Cue { .. }));
    }

    /// The second of the clock at which the scene was over.
    pub fn ended(&self) -> Option<f64> {
        self.ended
    }

    pub fn is_over(&self) -> bool {
        self.story.now.is_none()
    }

    /// The second of the clock at which the story goes on by itself. None while it waits for an answer without a deadline, and at a cue of
    /// which nobody knows yet whether it waits for him.
    pub fn turns(&self, plan: &Plan) -> Option<f64> {
        if self.first(plan).is_some() {
            return None;
        }
        let moment = self.story.now.as_ref().filter(|_| !self.unasked)?;
        let legs = legs(plan, moment);
        let frames: u32 = legs.iter().map(|leg| leg.frames.len() as u32).sum();
        let after = |frames: u32| Some(moment.since + f64::from(frames) / plan.fps());
        match self.story.step(&self.scene) {
            Some(Step::Choice { .. }) => self.story.late(&self.scene).map(|_| moment.since + self.rules.answer),
            Some(Step::Cue { holds: Holds::ForPlayer, .. }) => {
                after(legs.last().and_then(|leg| Some(frames - (leg.frames.end - leg.again?))).unwrap_or(frames))
                    .map(|at| at.max(self.there))
                    .filter(|at| at.is_finite())
            }
            Some(Step::Line { text, .. }) if legs.is_empty() => Some(moment.since + 0.5 + text.split_whitespace().count() as f64 / WORDS),
            // Somebody who is busy with his hands lets a cue last as well.
            Some(Step::Cue { .. }) => after(frames).map(|at| at.max(self.there)).filter(|at| at.is_finite()),
            _ => after(frames),
        }
    }

    /// The first cue on the way that he has not begun, when the strip comes to it, and the frames before it.
    fn first(&self, plan: &Plan) -> Option<(String, f64, u32)> {
        let begins = self.begins.as_ref().filter(|it| !it.is_empty())?;
        let moment = self.story.now.as_ref()?;
        let mut before = 0;
        for leg in legs(plan, moment) {
            if let Some(id) = leg.beat.map(|it| &plan.beats()[it].id).filter(|it| begins.contains(*it) && !self.did.contains(*it)) {
                return Some((id.clone(), moment.since + f64::from(before) / plan.fps(), before));
            }
            before += leg.frames.len() as u32;
        }
        None
    }

    /// The cue that the strip waits in front of, and for how long already.
    pub fn held(&self, plan: &Plan) -> Option<(String, f64)> {
        let held = self.held?;
        Some((self.first(plan)?.0, self.now - held.since))
    }

    /// The cue or line that plays now, also on the way to where the story stands.
    pub fn on<'a>(&self, plan: &'a Plan) -> Option<&'a str> {
        self.leg(plan)?.0.beat.map(|it| plan.beats()[it].id.as_str())
    }

    /// He does what the strip waits for, so it goes on.
    pub fn goes(&mut self, plan: &Plan, out: &mut Vec<Event>) {
        let Some((id, _)) = self.held(plan) else { return };
        self.melts = Some((self.now, self.frame(plan)));
        self.held = None;
        self.did.insert(id.clone());
        self.names(plan, Some(&id), out);
    }

    /// Lets the strip stand still in front of a cue that he has to begin.
    fn holds(&mut self, plan: &Plan, now: f64) {
        let Some((_, at, before)) = self.first(plan).filter(|it| it.1 <= now) else { return };
        let Some(moment) = &self.story.now else { return };
        if self.held.is_none() {
            let legs = legs(plan, moment);
            let ends = legs.iter().scan(0, |sum, it| {
                *sum += it.frames.len() as u32;
                Some((*sum, it))
            });
            let own = ends.filter(|it| it.0 <= before).last().map(|it| it.1);
            let from = moment.from.as_deref().and_then(|it| plan.beat(it)).map(|it| &plan.beats()[it]);
            let frame = match (own, from) {
                (Some(leg), _) => f64::from(leg.frames.end) - LAST,
                (None, Some(beat)) if (f64::from(beat.from)..f64::from(beat.until)).contains(&self.rest) => self.rest,
                (None, Some(beat)) => f64::from(beat.until) - LAST,
                (None, None) => legs.first().map_or(self.rest, |it| f64::from(it.frames.start)),
            };
            self.held = Some(Held { since: at, frame });
        }
        if let Some(moment) = &mut self.story.now {
            moment.since = now - f64::from(before) / plan.fps();
        }
    }

    /// The loop before it goes on meanwhile. Without one everybody sways a little, because nobody ever stands quite still.
    fn stays(&self, plan: &Plan, held: Held) -> f64 {
        let row = plan.beat_at((held.frame + 1e-6) / plan.fps()).map(|it| &plan.beats()[it]);
        let passed = (self.now - held.since).max(0.0);
        if let Some((again, end)) = row.and_then(|it| Some((f64::from(it.again?), f64::from(it.until)))).filter(|it| it.0 <= held.frame) {
            return (again + (held.frame - again + passed * plan.fps()) % (end - again).max(1.0)).min(end - LAST);
        }
        let back = (SWAYS * plan.fps()).min(held.frame - row.map_or(held.frame, |it| f64::from(it.from)));
        held.frame - back * (0.5 - 0.5 * (std::f64::consts::TAU * passed / SWAY).cos())
    }

    /// Lets time pass until this second of the clock, and adds what happened to `out`.
    pub fn until(&mut self, plan: &Plan, now: f64, out: &mut Vec<Event>) {
        self.tell(plan, out);
        while let Some(at) = self.turns(plan).filter(|at| *at <= now) {
            self.now = self.now.max(at);
            self.rest = self.frame(plan);
            match self.story.late(&self.scene).cloned() {
                Some(late) => {
                    self.melts = Some((at, self.rest));
                    out.push(Event {
                        at,
                        what: What::Answers {
                            choice: self.story.now.as_ref().map(|it| it.at.clone()).unwrap_or_default(),
                            answer: late.id.clone(),
                            frozen: true,
                        },
                    });
                    self.story.answer(&self.scene, &late, true, at);
                    self.did.clear();
                }
                None => {
                    self.story.go_on(&self.scene, at);
                    self.did.clear();
                }
            }
            self.steps();
            self.tell(plan, out);
        }
        self.now = self.now.max(now);
        self.holds(plan, self.now);
    }

    /// Says what began since the last time.
    fn tell(&mut self, plan: &Plan, out: &mut Vec<Event>) {
        let at = self.story.now.as_ref().map_or(self.now, |moment| moment.since);
        let here = self.story.now.as_ref().map(|moment| moment.at.clone());
        if here == self.began {
            return;
        }
        self.names(plan, None, out);
        self.ended = here.is_none().then_some(at);
        if here.is_none() {
            out.push(Event { at, what: What::Ends(self.scene.name.clone()) });
        }
        self.began = here;
    }

    /// Says what begins from now on, or from this cue on, until the next one that waits for him.
    fn names(&self, plan: &Plan, from: Option<&str>, out: &mut Vec<Event>) {
        let Some(moment) = &self.story.now else { return };
        // A cue on the way takes its time before the next thing begins.
        let mut begins = moment.since;
        let mut times = BTreeMap::new();
        for leg in legs(plan, moment) {
            leg.beat.map(|beat| times.insert(plan.beats()[beat].id.as_str(), begins));
            begins += leg.frames.len() as f64 / plan.fps();
        }
        let next = self.first(plan).map(|it| it.0);
        let names = moment.passed.iter().chain([&moment.at]);
        for name in names.skip_while(|it| from.is_some_and(|from| from != **it)).take_while(|it| next.as_ref() != Some(*it)) {
            out.push(Event { at: times.get(name.as_str()).copied().unwrap_or(moment.since), what: What::Begins(name.clone()) });
        }
    }

    /// He gives an answer now. Nothing happens when it is not one he can pick.
    pub fn answer(&mut self, plan: &Plan, id: &str, out: &mut Vec<Event>) {
        let Some(answer) = self.story.open(&self.scene).into_iter().find(|answer| answer.id == id).cloned() else { return };
        let Some(moment) = &self.story.now else { return };
        let hesitated = self.now - moment.since > self.rules.hesitation;
        out.push(Event { at: self.now, what: What::Answers { choice: moment.at.clone(), answer: answer.id.clone(), frozen: false } });
        self.rest = self.frame(plan);
        self.melts = Some((self.now, self.rest));
        self.story.answer(&self.scene, &answer, hesitated, self.now);
        self.did.clear();
        self.steps();
        self.tell(plan, out);
    }

    /// The leg that plays now, how many frames of it have passed, and how many legs came before it.
    fn leg(&self, plan: &Plan) -> Option<(Leg, f64, usize)> {
        let moment = self.story.now.as_ref()?;
        let legs = legs(plan, moment);
        let last = legs.len().checked_sub(1)?;
        let mut left = (self.now - moment.since).max(0.0) * plan.fps();
        for (index, leg) in legs.into_iter().enumerate() {
            let length = leg.frames.len() as f64;
            if left < length || index == last {
                return Some((leg, left, index));
            }
            left -= length;
        }
        None
    }

    fn frame(&self, plan: &Plan) -> f64 {
        if let Some(held) = self.held.filter(|_| !self.is_over()) {
            return self.stays(plan, held);
        }
        let Some((leg, left, _)) = self.leg(plan) else { return self.rest };
        let (from, end) = (f64::from(leg.frames.start), f64::from(leg.frames.end));
        let frame = match leg.again.map(f64::from) {
            Some(again) if from + left >= end => again + (from + left - again) % (end - again).max(1.0),
            _ => from + left,
        };
        // Whoever is still busy with something at its end sees its last picture, and not the first one of what comes next.
        frame.min(end - LAST).max(from)
    }

    /// The second of the strip that is on now.
    pub fn second(&self, plan: &Plan) -> f64 {
        // A hair later, because a frame that cannot be written exactly in seconds would belong to the beat before.
        // At the end it is the other way around, because behind the last beat nothing says that the picture is black.
        (self.frame(plan) + if self.is_over() { -1e-6 } else { 1e-6 }) / plan.fps()
    }

    /// The second that this one still comes from, and how much of it is left. Every answer was staged from the pose in which
    /// the loop of its choice begins, and he can give it at any moment of that loop.
    pub fn melts(&self, plan: &Plan) -> Option<(f64, f32)> {
        let (at, frame) = self.melts.filter(|_| !self.cut)?;
        let left = 1.0 - (self.now - at) / MELT;
        (left > 0.0).then(|| ((frame + 1e-6) / plan.fps(), crate::ink::soft(left as f32)))
    }

    /// Every beat that was played before the one that plays now, for what people wear.
    pub fn played(&self, plan: &Plan) -> Vec<usize> {
        let Some(moment) = &self.story.now else { return Vec::new() };
        let before = self.leg(plan).map_or(0, |(.., before)| before);
        let mut out: Vec<usize> = moment.past.iter().filter_map(|name| plan.beat(name)).collect();
        out.extend(legs(plan, moment)[..before].iter().filter_map(|leg| leg.beat));
        out
    }

    /// The second at which the loop of the choice that is on begins. Every answer was staged from there.
    pub fn settles(&self, plan: &Plan) -> Option<f64> {
        let moment = self.story.now.as_ref()?;
        let legs = legs(plan, moment);
        let before: u32 = legs.iter().rev().skip(1).map(|leg| leg.frames.len() as u32).sum();
        let leg = legs.last()?;
        Some(moment.since + f64::from(before + leg.again? - leg.frames.start) / plan.fps())
    }

    /// What will play from now until then when nobody touches anything.
    pub fn ahead(&self, plan: &Plan, until: f64) -> Vec<Stretch> {
        let (mut out, mut other) = (Vec::new(), self.clone());
        // Forecast future cues at their minimum duration. At the handover to
        // a player cue, however, 'there' still belongs to the previous step.
        // Keep its loop until the game reports the actual transition.
        other.asks = false;
        other.unasked &= matches!(other.story.step(&other.scene), Some(Step::Cue { holds: Holds::ForPlayer, .. }));
        while let Some(moment) = other.story.now.clone() {
            let asked = other.first(plan).map(|it| it.1);
            // A hair earlier, so that nothing of the cue itself is among it.
            let ends = other.turns(plan).or(asked.map(|it| it - 1e-6)).unwrap_or(f64::INFINITY).min(until);
            let mut at = moment.since;
            for leg in legs(plan, &moment) {
                let mut frames = leg.frames.clone();
                while at < ends {
                    let strip = f64::from(frames.start) / plan.fps()..f64::from(frames.end) / plan.fps();
                    let next = at + strip.end - strip.start;
                    if next > self.now {
                        out.push(Stretch { at, strip });
                    }
                    at = next;
                    match leg.again {
                        Some(again) => frames.start = again,
                        None => break,
                    }
                }
            }
            if let Some(held) = other.held.filter(|_| asked.is_some()) {
                // The loop before it goes on for as long as he waits.
                let row = plan.beat_at((held.frame + 1e-6) / plan.fps()).map(|it| &plan.beats()[it]);
                if let Some((again, end)) = row.and_then(|it| Some((f64::from(it.again?), f64::from(it.until)))) {
                    let (mut at, mut from) = (held.since, held.frame.max(again));
                    while at < until {
                        let strip = from / plan.fps()..end / plan.fps();
                        let next = at + strip.end - strip.start;
                        if next > self.now {
                            out.push(Stretch { at, strip });
                        }
                        (at, from) = (next, again);
                    }
                }
            }
            if ends >= until || asked.is_some() {
                break;
            }
            other.until(plan, ends, &mut Vec::new());
        }
        out
    }
}

/// The way that somebody took through the strip, to make its sound afterwards.
#[derive(Clone, Debug, Default)]
pub struct Trail(pub Vec<Stretch>);

impl Trail {
    /// Call this at the beginning and whenever something happened.
    pub fn note(&mut self, play: &Play, plan: &Plan) {
        let ahead = play.ahead(plan, play.now + 60.0);
        // It begins with the stretch that is on now. What was foreseen from there on no longer counts.
        let from = ahead.first().map_or(play.now, |it| it.at);
        self.0.retain(|it| it.at < from);
        self.0.extend(ahead);
    }

    /// Leaves out everything after this second of the clock.
    pub fn cut(&mut self, at: f64) {
        self.0.retain(|it| it.at < at);
        if let Some(last) = self.0.last_mut() {
            last.strip.end = last.strip.end.min(last.strip.start + at - last.at);
        }
    }
}
