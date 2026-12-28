//! Somebody of the scene who leads the player along what she was staged to do, and heeds him: she looks back when he falls behind, goes
//! slower, waits and goes on, and makes room when he stands in her way.
//!
//! She never leaves her strip. All that changes is how fast it goes on, so her way, the stairs, her hands and what comes next stay as they
//! were staged. It stands still only where both her feet are down, and it goes at its own speed while anybody speaks. A scene whose staging
//! has no `companion` never comes here.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use anyhow::{Result, ensure};
use glam::{Vec3, Vec3Swizzles};
use heaven_scene::{
    Around, Lies, Reacts,
    plan::{Kind, Plan, Tread},
};
use serde::Deserialize;

use crate::{
    Game,
    scene::{Scene, Step},
    walker::BODY,
};

/// `companion` in the staging: who leads him, in which cues, and how she heeds him. Metres, seconds, and shares of the speed that she was
/// staged with.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Leads {
    /// Her name in the cast.
    pub who: String,
    pub cues: BTreeSet<String>,
    /// So far behind her he is still with her, and from so far on she waits for him.
    #[serde(default = "near")]
    pub near: f32,
    #[serde(default = "far")]
    pub far: f32,
    /// How fast she goes when he falls behind, and when he is ahead of her.
    #[serde(default = "slow")]
    pub slow: f32,
    #[serde(default = "fast")]
    pub fast: f32,
    /// Seconds that she waits before she goes on without him.
    #[serde(default = "patience")]
    pub patience: f32,
    /// Seconds that she lets him make room when he is in her way and she cannot go round him.
    #[serde(default = "yields")]
    pub yields: f32,
}

fn near() -> f32 {
    3.0
}

fn far() -> f32 {
    6.0
}

fn slow() -> f32 {
    0.75
}

fn fast() -> f32 {
    1.1
}

fn patience() -> f32 {
    20.0
}

fn yields() -> f32 {
    2.0
}

impl Leads {
    /// Whether this can be played in a scene.
    pub fn check(&self, scene: &Scene) -> Result<()> {
        ensure!(scene.cast.contains(&self.who), "`companion` is {}, who is not in the cast of {}", self.who, scene.name);
        for cue in &self.cues {
            ensure!(
                scene.steps.iter().any(|it| matches!(it, Step::Cue { id, .. } if id == cue)),
                "`companion` leads in {cue}, which is no cue of {}",
                scene.name
            );
        }
        ensure!(0.0 < self.near && self.near < self.far && self.far.is_finite(), "`companion` needs 0 < near < far");
        ensure!((0.5..=1.0).contains(&self.slow) && (1.0..=1.3).contains(&self.fast), "`companion` needs `slow` from 0.5 to 1 and `fast` from 1 to 1.3");
        let waits = |it: f32| it.is_finite() && it >= 0.0;
        ensure!(waits(self.patience) && waits(self.yields), "`patience` and `yields` of `companion` are seconds");
        Ok(())
    }

    /// How fast she goes for somebody this far behind her.
    fn pace(&self, lag: f32) -> f32 {
        let share = ((lag.abs() - self.near) / (self.far - self.near)).clamp(0.0, 1.0);
        1.0 + (if lag > 0.0 { self.slow } else { self.fast } - 1.0) * share
    }
}

/// How fast she sets off and stops, in shares of her speed a second. A voice is this many seconds of the strip away when she has to be back
/// at her own speed.
const HASTE: f32 = 2.5;
const VOICE: f32 = 0.35;
/// The slowest she goes to where she can stand, and how many seconds of the strip that may be away.
const CREEPS: f32 = 0.3;
const STOPS: f32 = 1.5;
/// Seconds of the strip that she looks ahead for him, and how near to her way he stands in it.
const SEES: f32 = 1.2;
const CLOSE: f32 = 0.45;
/// Metres between both when she goes past him, the most that she goes aside, and the seconds of level, free way that she needs for it.
const PASSES: f32 = 0.62;
const ASIDE: f32 = 0.55;
const ROOM: f32 = 2.2;
/// Metres up or down that are still a level floor.
const LEVEL: f32 = 0.05;
/// Seconds that she sees him come back before she goes on.
const NOTICES: f32 = 0.5;
/// How often she looks round for somebody who falls behind, and for how long.
const GLANCES: (f32, f32) = (4.5, 1.6);
/// Seconds that he looks at her before she looks back, how long that is, and until she does so again.
const ATTENDS: f32 = 0.5;
const ANSWERS: f32 = 1.8;
const AGAIN: f32 = 6.0;
/// He looks at her from this near, within this many radians of the middle of her head.
const HAILS: (f32, f32) = (5.0, 0.2);
/// Metres over her feet.
const HEAD: f32 = 1.55;

/// Her way through one cue.
pub(crate) struct Track {
    from: f64,
    fps: f32,
    treads: Vec<Tread>,
    /// Metres that she has walked at each frame.
    long: Vec<f32>,
    /// Somebody can be heard to speak in it.
    told: Vec<bool>,
}

impl Track {
    fn of(plan: &Plan, cue: &str, who: &str) -> Option<Self> {
        let beat = plan.beats().iter().find(|it| it.kind == Kind::Cue && it.id == cue)?;
        // In its loop the strip waits by itself.
        let frames = beat.from..beat.again.unwrap_or(beat.until).max(beat.from + 1);
        let treads = plan.treads(who, frames.clone())?;
        let told = frames.map(|it| plan.speaks(f64::from(it) / plan.fps()..f64::from(it + 1) / plan.fps())).collect();
        Some(Self::new(f64::from(beat.from), plan.fps() as f32, treads, told))
    }

    fn new(from: f64, fps: f32, treads: Vec<Tread>, told: Vec<bool>) -> Self {
        let mut gone = 0.0;
        let long = (0..treads.len()).map(|it| {
            gone += if it > 0 { treads[it].lies.at.distance(treads[it - 1].lies.at) } else { 0.0 };
            gone
        });
        Self { long: long.collect(), from, fps, treads, told }
    }

    fn at(&self, here: f32) -> Vec3 {
        let last = self.treads.len() - 1;
        let (first, next) = ((here as usize).min(last), (here as usize + 1).min(last));
        self.treads[first].lies.at.lerp(self.treads[next].lies.at, here.fract())
    }

    /// The frames from here until so many seconds of the strip later, as far as there are any.
    fn next(&self, here: f32, seconds: f32) -> std::ops::Range<usize> {
        here as usize..((here + seconds * self.fps) as usize + 1).min(self.treads.len())
    }

    /// Metres along her way that he is behind her. Less than nothing is ahead of her.
    fn behind(&self, feet: Vec3, here: f32) -> f32 {
        // Another floor is far, however near it is over the ground.
        let off = |it: usize| {
            let way = self.treads[it].lies.at - feet;
            way.xy().length() + 2.0 * (way.z.abs() - 0.4).max(0.0)
        };
        let nearest = (0..self.treads.len()).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(0);
        let (own, far) = (off(nearest), self.long[nearest] - self.long[here as usize]);
        let last = self.long[nearest] >= self.long.last().copied().unwrap_or(0.0) - 0.1;
        // Whoever left her way to the side is not with her either, but whoever is past its end went on alone.
        if far > 0.1 && (last || own < 2.0) { -far - own } else { own + (-far).max(0.0) }
    }

    fn is_level(&self, here: f32, seconds: f32) -> bool {
        let floor = self.at(here).z;
        self.treads[self.next(here, seconds)].iter().all(|it| (it.lies.at.z - floor).abs() < LEVEL)
    }

    /// The next frame at which she can come to a stand from this pace, without a word on the way there or right after it.
    fn halt(&self, here: f32, pace: f32) -> Option<f32> {
        // A little sooner than she can brake, because she is halfway through a frame of it already.
        let least = here + pace * pace / (2.0 * HASTE) * self.fps - 1.5;
        let after = (VOICE * self.fps) as usize;
        let first = here.ceil() as usize;
        if self.told[self.next(here, VOICE)].contains(&true) {
            return None;
        }
        (first..self.next(here, STOPS).end)
            .take_while(|it| !self.told.get(it + after).copied().unwrap_or(false))
            .find(|it| *it as f32 >= least && self.treads[*it].halts)
            .map(|it| it as f32)
    }

    /// How far to the left of her way he stands in it, when he does.
    fn in_way(&self, feet: Vec3, moves: Vec3, here: f32, pace: f32) -> Option<f32> {
        let (at, ahead) = (self.at(here), self.next(here, SEES));
        let way = self.treads.get(ahead.end - 1)?.lies.at - at;
        let to = (feet - at).xy();
        if way.xy().length() < 0.2 || to.dot(way.xy()) <= 0.0 {
            return None;
        }
        // Somebody who walks on before her is not in her way.
        if to.length() > 0.8 && moves.xy().dot(way.xy().normalize()) > 0.6 * pace.max(0.5) * way.xy().length() / SEES {
            return None;
        }
        let off = |it: &Tread| (it.lies.at - feet).xy().length();
        let nearest = self.treads[ahead].iter().filter(|it| (it.lies.at.z - feet.z).abs() < 1.2).min_by(|a, b| off(a).total_cmp(&off(b)))?;
        (off(nearest) < CLOSE).then(|| left(&nearest.lies).dot(feet - nearest.lies.at))
    }

    /// Whether she can walk this far beside her way for a while: a level floor with room, and nothing to do for her hands.
    fn has_room(&self, here: f32, aside: f32, room: &dyn Fn(Vec3) -> bool) -> bool {
        let ahead = self.next(here, ROOM);
        ahead.len() as f32 >= ROOM * self.fps
            && self.is_level(here, ROOM)
            && self.treads[ahead.clone()].iter().all(|it| !it.busy)
            && ahead.step_by(5).all(|it| room(self.treads[it].lies.at + left(&self.treads[it].lies) * aside))
    }
}

fn left(lies: &Lies) -> Vec3 {
    lies.ahead().xy().perp().extend(0.0)
}

/// What she sees of him, on the axes of the place where the strip begins.
pub(crate) struct Sees<'a> {
    feet: Vec3,
    /// He looks at her from close by.
    attends: bool,
    /// Whether she fits on a spot.
    room: &'a dyn Fn(Vec3) -> bool,
}

/// Where she is with him.
#[derive(Clone, Debug)]
struct Mind {
    /// How fast her strip goes on.
    pace: f32,
    waits: bool,
    waited: f32,
    /// She waited long enough, and goes on until he is with her again.
    gone: bool,
    /// Seconds that she still stands because he just came back.
    notices: f32,
    blocked: f32,
    free: f32,
    aside: f32,
    lags: f32,
    attended: f32,
    answers: f32,
    rests: f32,
    looks: bool,
    was: Option<Vec3>,
    moves: Vec3,
}

impl Default for Mind {
    fn default() -> Self {
        Self {
            pace: 1.0,
            waits: false,
            waited: 0.0,
            gone: false,
            notices: 0.0,
            blocked: 0.0,
            free: 0.0,
            aside: 0.0,
            lags: 0.0,
            attended: 0.0,
            answers: 0.0,
            rests: 0.0,
            looks: false,
            was: None,
            moves: Vec3::ZERO,
        }
    }
}

impl Mind {
    /// Lets so many seconds pass and gives how many of them her strip goes on.
    fn tick(&mut self, leads: &Leads, track: &Track, frame: f64, sees: &Sees, seconds: f32) -> f32 {
        let here = (frame - track.from) as f32;
        if seconds <= 0.0 {
            return seconds;
        }
        if here < 0.0 || here as usize + 1 >= track.treads.len() || track.told[here as usize] {
            // Whoever speaks does so at her own speed, and with the look that she was staged with.
            *self = Self { gone: self.gone, was: Some(sees.feet), ..Self::default() };
            return seconds;
        }
        let moves = self.was.replace(sees.feet).map_or(Vec3::ZERO, |was| (sees.feet - was) / seconds);
        self.moves += (moves - self.moves) * (8.0 * seconds).min(1.0);
        let lag = track.behind(sees.feet, here);
        let stands = self.waits(leads, lag, seconds) | self.yields(leads, track, here, sees, seconds);
        self.sees_him(leads, track, here, lag, sees.attends, stands, seconds);
        self.goes(leads, track, here, lag, stands, seconds)
    }

    /// Whether she wants to stand still because he is not with her.
    fn waits(&mut self, leads: &Leads, lag: f32, seconds: f32) -> bool {
        self.gone &= lag > leads.near;
        self.notices = (self.notices - seconds).max(0.0);
        if self.waits && lag < (leads.near + leads.far) / 2.0 {
            (self.waits, self.waited) = (false, 0.0);
            self.notices = if self.pace == 0.0 { NOTICES } else { 0.0 };
        } else if !self.waits && !self.gone && lag >= leads.far {
            (self.waits, self.waited) = (true, 0.0);
        }
        // Where she cannot stand still this counts as well, so that she does not try for ever.
        self.waited += if self.waits { seconds } else { 0.0 };
        if self.waits && self.waited > leads.patience {
            (self.waits, self.gone) = (false, true);
        }
        self.waits || self.notices > 0.0
    }

    /// Goes round him when he is in her way, or else wants to stand still for a moment. Then she goes on, and he is the one who gives way.
    fn yields(&mut self, leads: &Leads, track: &Track, here: f32, sees: &Sees, seconds: f32) -> bool {
        let blocks = track.in_way(sees.feet, self.moves, here, self.pace);
        if self.aside != 0.0 {
            let to = (sees.feet - track.at(here)).xy();
            let past = blocks.is_none() && (to.length() > 1.2 || to.dot(track.treads[here as usize].lies.ahead().xy()) < -0.3);
            let ahead = track.next(here, 1.0);
            let ends = ahead.end == track.treads.len() || !track.is_level(here, 1.0) || track.treads[ahead].iter().any(|it| it.busy);
            if past || ends {
                self.aside = 0.0;
            }
        }
        self.free = if blocks.is_some() { 0.0 } else { self.free + seconds };
        if self.free > 0.5 {
            self.blocked = 0.0;
        }
        let Some(side) = blocks else { return false };
        self.blocked += seconds;
        if self.aside == 0.0 {
            // Away from him first, and past his other side when there is no room.
            let own = if side > 0.0 { side - PASSES } else { side + PASSES };
            let other = if side > 0.0 { side + PASSES } else { side - PASSES };
            self.aside = [own, other]
                .into_iter()
                .map(|by| by.clamp(-ASIDE, ASIDE))
                .find(|by| (side - by).abs() >= ASIDE && track.has_room(here, *by, sees.room))
                .unwrap_or(0.0);
        }
        self.aside == 0.0 && self.blocked < leads.yields
    }

    #[allow(clippy::too_many_arguments)]
    fn sees_him(&mut self, leads: &Leads, track: &Track, here: f32, lag: f32, attends: bool, stands: bool, seconds: f32) {
        self.lags = if lag > leads.near { self.lags + seconds } else { 0.0 };
        self.attended = if attends { self.attended + seconds } else { 0.0 };
        self.answers = (self.answers - seconds).max(0.0);
        self.rests = (self.rests - seconds).max(0.0);
        if self.attended > ATTENDS && self.rests == 0.0 {
            (self.answers, self.rests) = (ANSWERS, AGAIN);
        }
        let glances = self.lags > 0.0 && !self.gone && self.lags % GLANCES.0 < GLANCES.1;
        // On a stair she looks where she goes.
        self.looks = (stands || glances || self.answers > 0.0) && (self.pace == 0.0 || track.is_level(here, 0.7));
    }

    fn goes(&mut self, leads: &Leads, track: &Track, here: f32, lag: f32, stands: bool, seconds: f32) -> f32 {
        if stands && self.pace == 0.0 {
            return 0.0;
        }
        if let Some(halt) = track.halt(here, self.pace).filter(|_| stands) {
            let left = (halt - here) / track.fps;
            self.pace = self.pace.max(CREEPS).min((2.0 * HASTE * left).sqrt());
            if self.pace * seconds >= left - 1e-4 {
                self.pace = 0.0;
                return left;
            }
            return self.pace * seconds;
        }
        let speaks = track.told[track.next(here, VOICE)].contains(&true);
        let slow = stands || self.gone || self.blocked > 0.0 || self.aside != 0.0;
        let goal = if speaks {
            1.0
        } else if slow {
            leads.slow
        } else {
            leads.pace(lag)
        };
        self.pace += (goal - self.pace).clamp(-HASTE * seconds, HASTE * seconds);
        self.pace * seconds
    }
}

/// Whoever leads him in the scene that is on.
#[derive(Default)]
pub struct Companion {
    mind: Mind,
    /// What she does on top of her strip in the next picture. None while she leads nobody.
    pub reacts: Option<Reacts>,
    /// The plan that these belong to, and her way through each cue that was on. None for a plan that does not have her.
    key: String,
    tracks: BTreeMap<String, Option<Arc<Track>>>,
}

impl Companion {
    /// Two flights of a stair can be near one another across the rail and far apart on foot.
    /// While she waits for him along the way, the stand-in must keep closing that gap.
    pub(crate) fn reach(&self, who: &str, within: f32) -> f32 {
        if self.mind.waits && self.reacts.as_ref().is_some_and(|it| it.who == who) { within.min(1.0) } else { within }
    }

    /// She leads nobody now, and later she begins again.
    pub(crate) fn rests(&mut self) {
        (self.mind, self.reacts) = (Mind::default(), None);
    }

    /// How fast her strip goes on, as a share of its own speed. 0 while she waits.
    pub fn pace(&self) -> f32 {
        self.mind.pace
    }

    fn track(&mut self, plan: &Plan, cue: &str, who: &str) -> Option<Arc<Track>> {
        if self.key != plan.key() {
            (self.key, self.tracks) = (plan.key().into(), BTreeMap::new());
        }
        if let Some(known) = self.tracks.get(cue) {
            return known.clone();
        }
        let made = Track::of(plan, cue, who).map(Arc::new);
        if made.is_none() {
            eprintln!("{who} does not walk in {cue} of {}, so nobody leads there", plan.name());
        }
        self.tracks.insert(cue.into(), made.clone());
        made
    }
}

impl Game {
    /// The cue that is on, when somebody leads him in it.
    fn led_in<'a>(&self, plan: &'a Plan) -> Option<&'a str> {
        let leads = self.staging.companion.as_ref()?;
        let on = self.play.on(plan).filter(|it| leads.cues.contains(*it))?;
        self.play.held(plan).is_none().then_some(on)
    }

    /// Where somebody who stands in for a player goes when nothing else asks for him: along with whoever leads.
    pub(crate) fn company(&self, plan: &Plan, around: &Around) -> Option<(Vec3, f32)> {
        self.led_in(plan)?;
        let leads = self.staging.companion.as_ref()?;
        let at = around.people.iter().find(|it| it.0 == leads.who)?.1;
        Some((at + Vec3::Z * HEAD, self.companion.reach(&leads.who, leads.near * 0.8)))
    }

    /// Lets whoever leads him heed where he is, before the story goes on for so many seconds.
    pub(crate) fn heeds(&mut self, plan: &Plan, around: &Around, now: f64, seconds: f32) {
        if self.staging.companion.is_none() {
            return;
        }
        if self.heeded(plan, around, now, seconds).is_none() {
            self.companion.rests();
        }
    }

    fn heeded(&mut self, plan: &Plan, around: &Around, now: f64, seconds: f32) -> Option<()> {
        let staging = self.staging.clone();
        let leads = staging.companion.as_ref()?;
        let track = self.companion.track(plan, self.led_in(plan)?, &leads.who)?;
        let roam = self.roam.as_ref()?;
        // The strip counts on the axes of its first place, and he walks on those of the one that is on.
        let (first, here) = (plan.place_at(0.0), roam.ground.name.as_str());
        let axes = |of: &str, on: &str| if of == on { Some(Lies::default()) } else { self.atlas.across(on, of) };
        let (to, back) = (axes(here, first)?, axes(first, here)?);
        let (eye, solids) = (roam.walker.eye(), &roam.ground.solids);
        let head = around.people.iter().find(|it| it.0 == leads.who).map(|it| it.1 + Vec3::Z * HEAD);
        let attends = head.is_some_and(|head| {
            let way = head - eye;
            way.length() < HAILS.0 && way.angle_between(roam.walker.aim()) < HAILS.1 && solids.clear(eye, head, &|_| false)
        });
        let others: Vec<Vec3> = around.people.iter().filter(|it| it.0 != leads.who).map(|it| it.1).collect();
        let room = |at: Vec3| {
            let at = back.point(at);
            let Some(floor) = solids.floor(at, 0.1, 0.1, 0.1) else { return false };
            solids.push(at.with_z(floor.high), &BODY, &|_| false).is_none() && others.iter().all(|it| it.distance(at) > PASSES)
        };
        let sees = Sees { feet: to.point(roam.walker.feet), attends, room: &room };
        let went = self.companion.mind.tick(leads, &track, self.play.second(plan) * plan.fps(), &sees, seconds);
        let mind = &self.companion.mind;
        let reacts = Reacts { who: leads.who.clone(), looks: mind.looks.then_some(eye), aside: mind.aside, waits: mind.pace == 0.0 };
        self.companion.reacts = Some(reacts);
        // A walk advances at most a quarter second per picture. When she stops, hold her
        // feet for the whole time on the clock, even if a picture came later than that.
        let elapsed = if mind.pace == 0.0 { (now - self.play.now()).max(0.0) } else { f64::from(seconds) };
        self.play.drifts(elapsed - f64::from(went));
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f32 = 1.0 / 60.0;

    fn leads() -> Leads {
        serde_json::from_str(r#"{"who": "Guide", "cues": ["walks"]}"#).unwrap()
    }

    /// Twenty seconds along +Y at a metre and a half a second. Both feet are down every half second.
    fn track(change: impl Fn(usize, &mut Tread), told: std::ops::Range<usize>) -> Track {
        let treads = (0..600).map(|frame| {
            let mut out = Tread { lies: Lies::new(Vec3::Y * 0.05 * frame as f32, 0.0), busy: false, halts: frame % 15 == 0 };
            change(frame, &mut out);
            out
        });
        Track::new(0.0, 30.0, treads.collect(), (0..600).map(|it| told.contains(&it)).collect())
    }

    /// Lets seconds pass with him where `feet` says, for where she is.
    fn go(mind: &mut Mind, track: &Track, frame: &mut f64, seconds: f32, room: bool, feet: impl Fn(Vec3) -> Vec3) -> f32 {
        let from = *frame;
        for _ in 0..(seconds / STEP).round() as usize {
            let sees = Sees { feet: feet(track.at(*frame as f32)), attends: false, room: &|_| room };
            let went = mind.tick(&leads(), track, *frame, &sees, STEP);
            assert!((0.0..=STEP * 1.11).contains(&went), "the strip never goes back: {went}");
            *frame += f64::from(went * track.fps);
        }
        ((*frame - from) / f64::from(track.fps)) as f32
    }

    #[test]
    fn she_goes_as_staged_with_him_and_slower_when_he_falls_behind() {
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut frame) = (Mind::default(), 0.0);
        assert!((go(&mut mind, &track, &mut frame, 2.0, true, |at| at - Vec3::Y * 1.5) - 2.0).abs() < 1e-3);
        assert!(mind.pace == 1.0 && !mind.looks, "nothing is other than in the staging");
        let went = go(&mut mind, &track, &mut frame, 1.0, true, |at| at - Vec3::Y * 5.0);
        assert!((0.8..0.92).contains(&went) && mind.looks, "she looks round and lets him come: {went}");
        let went = go(&mut mind, &track, &mut frame, 2.0, true, |at| at + Vec3::Y * 8.0);
        assert!(went > 2.1, "he is ahead, so she hurries: {went}");
    }

    #[test]
    fn she_waits_with_both_feet_down_and_goes_on_when_he_is_back() {
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        go(&mut mind, &track, &mut frame, 2.0, true, |_| Vec3::Y * -4.0);
        assert!(mind.pace == 0.0 && (frame / 15.0).fract().abs() < 1e-3, "she stands at {frame}");
        assert_eq!(go(&mut mind, &track, &mut frame, 5.0, true, |_| Vec3::Y * -4.0), 0.0);
        assert!(mind.looks);
        assert_eq!(go(&mut mind, &track, &mut frame, 0.3, true, |at| at - Vec3::Y * 2.0), 0.0, "she sees him come first");
        assert!(go(&mut mind, &track, &mut frame, 2.0, true, |at| at - Vec3::Y * 2.0) > 1.5 && mind.pace == 1.0);
    }

    #[test]
    fn nobody_waits_for_ever() {
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        go(&mut mind, &track, &mut frame, 60.0, true, |_| Vec3::Y * -4.0);
        assert!(frame > 598.0, "after her patience she goes on to the end, and is at {frame}");
        // Somebody who went past the end of her way holds nobody up either.
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        assert!(go(&mut mind, &track, &mut frame, 5.0, true, |_| Vec3::Y * 60.0) > 5.0);
    }

    #[test]
    fn a_voice_is_never_slowed_down() {
        let track = track(|_, _| (), 200..260);
        let (mut mind, mut frame) = (Mind::default(), 150.0);
        while frame < 270.0 && mind.waited < 60.0 {
            let before = frame;
            go(&mut mind, &track, &mut frame, STEP, true, |_| Vec3::Y * -4.0);
            if (200.0..260.0).contains(&before) {
                assert!((frame - before - 0.5).abs() < 1e-3, "at {before} it went {}", frame - before);
            }
        }
        assert!(frame >= 260.0);
        let stands = (150..260).filter(|it| track.halt(*it as f32, 0.0).is_some_and(|it| (190.0..260.0).contains(&it))).count();
        assert_eq!(stands, 0, "and she never stops in it, or so close before it that she would be late");
    }

    #[test]
    fn she_goes_round_him_where_there_is_room() {
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        // A little to the left of her way.
        let him = track.at(130.0) + Vec3::new(-0.1, 0.0, 0.0);
        let mut most = 0.0_f32;
        for _ in 0..180 {
            go(&mut mind, &track, &mut frame, STEP, true, |_| him);
            most = most.min(mind.aside);
            assert!(mind.pace > 0.7);
        }
        assert!((most + PASSES - 0.1).abs() < 1e-3, "she passes on her right: {most}");
        assert!(frame > 150.0 && mind.aside == 0.0, "and is on her way again behind him");
    }

    #[test]
    fn without_room_on_a_stair_or_with_busy_hands_she_stands_a_moment_and_then_goes_on() {
        let stair = |frame: usize, it: &mut Tread| it.lies.at.z = 0.02 * frame as f32;
        let holds = |_: usize, it: &mut Tread| it.busy = true;
        for (track, room) in [(track(|_, _| (), 0..0), false), (track(stair, 0..0), true), (track(holds, 0..0), true)] {
            let (mut mind, mut frame) = (Mind::default(), 100.0);
            let him = track.at(135.0);
            go(&mut mind, &track, &mut frame, 1.5, room, |_| him);
            assert!(mind.pace == 0.0 && mind.aside == 0.0 && mind.looks && frame < 131.0, "she stands before him at {frame}");
            go(&mut mind, &track, &mut frame, 4.0, room, |_| him);
            assert!(frame > 160.0, "he stands there for ever, and she is only at {frame}");
        }
        // Whoever walks on before her is in nobody's way.
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        go(&mut mind, &track, &mut frame, 0.5, false, |at| at + Vec3::Y * 3.0);
        go(&mut mind, &track, &mut frame, 3.0, false, |at| at + Vec3::Y * 1.2);
        assert!(mind.pace > 0.9, "{}", mind.pace);
    }

    #[test]
    fn she_goes_around_somebody_exactly_in_the_middle_if_one_side_is_clear() {
        let track = track(|_, _| (), 0..0);
        for side in [-1.0, 1.0] {
            let mut mind = Mind::default();
            let sees = Sees { feet: track.at(130.0), attends: false, room: &|at| at.x * side > 0.0 };
            mind.tick(&leads(), &track, 100.0, &sees, STEP);
            assert!((mind.aside + ASIDE * side).abs() < 1e-4);
        }
    }

    #[test]
    fn she_watches_the_stairs_until_both_feet_are_down() {
        let track = track(|frame, it| it.lies.at.z = -0.02 * frame as f32, 0..0);
        let (mut mind, mut frame) = (Mind::default(), 100.0);
        go(&mut mind, &track, &mut frame, STEP, false, |_| Vec3::Y * -5.0);
        assert!(mind.pace > 0.0 && !mind.looks);
        go(&mut mind, &track, &mut frame, 1.5, false, |_| Vec3::Y * -5.0);
        assert!(mind.pace == 0.0 && mind.looks);
    }

    #[test]
    fn she_answers_a_look_once_in_a_while() {
        let track = track(|_, _| (), 0..0);
        let (mut mind, mut looks) = (Mind::default(), 0);
        for step in 0..300 {
            let sees = Sees { feet: track.at(step as f32 / 2.0) - Vec3::Y * 2.0, attends: true, room: &|_| true };
            assert!((mind.tick(&leads(), &track, f64::from(step) / 2.0, &sees, STEP) - STEP).abs() < 1e-6, "a look costs no time");
            looks += usize::from(mind.looks);
        }
        assert!((100..115).contains(&looks), "{looks}");
    }

    #[test]
    fn a_slip_in_the_staging_is_said() {
        assert!(serde_json::from_str::<Leads>(r#"{"who": "Guide", "cues": [], "speed": 2}"#).is_err());
        let scene = Scene {
            name: "Path".into(),
            cast: vec!["One".into(), "Guide".into()],
            after: Vec::new(),
            when: None,
            repeat: false,
            directed: false,
            free: true,
            everyday: false,
            place: "Path".into(),
            steps: vec![Step::Cue { id: "walks".into(), holds: crate::scene::Holds::No, next: None }],
            first: Some(0),
        };
        leads().check(&scene).unwrap();
        let wrong = [
            Leads { who: "Nobody".into(), ..leads() },
            Leads { cues: ["runs".to_owned()].into(), ..leads() },
            Leads { near: 7.0, ..leads() },
            Leads { slow: 0.0, ..leads() },
            Leads { patience: f32::INFINITY, ..leads() },
        ];
        assert!(wrong.iter().all(|it| it.check(&scene).is_err()));
    }
}
