//! A scene with people who handle things: who takes what, by which place on it, and where it goes. Written in words of the scene, such as
//! "her right hand has the rod by its end" and "the rod goes to her mouth", so nothing misses when a body moves a few centimetres for its
//! balance.
//!
//! What people do with their whole body stays in the [`Score`] of each of them. Everything that touches something else is an [`Act`] here.

mod clasps;
mod fingers;
mod hands;
mod motion;
mod play;
mod played;
mod script;

pub use play::{Bodies, Budget, play};

pub use played::{Acted, Moment, Played, Snapped};

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    clasp::{Spot, Worn},
    hold::{Freedom, Grip, Pivot},
};
use heaven_asset::Prop;
use serde::Deserialize;

use crate::{Score, score::Side};

/// The furthest from the middle of the world that anything may be written, in metres.
const FAR: f32 = 1e4;
/// The most pictures a second.
const QUICK: f32 = 1000.0;
/// Seconds that are the same.
const SAME: f32 = 1e-4;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub about: String,
    pub people: BTreeMap<String, Person>,
    #[serde(default)]
    pub props: BTreeMap<String, Thing>,
    /// In any order. Each has its own seconds.
    #[serde(default)]
    pub acts: Vec<Act>,
    /// What the ground is made of, by its name in `assets/grounds.json`, when it gives way.
    #[serde(default)]
    pub ground: Option<String>,
}

/// Somebody, and what her body does. All scores of a scene have the same length and pictures a second.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    /// Where the middle between her feet is, and degrees that she is turned to her left from minus Y. Her score is written as if she stood
    /// in the middle of the world.
    #[serde(default)]
    pub at: Vec3,
    #[serde(default)]
    pub faces: f32,
    pub score: Score,
    /// Degrees that her boots let her ankles go ahead, behind and aside. Without it her feet are bare.
    #[serde(default)]
    pub boots: Option<[f32; 3]>,
    /// How thick what she wears on her hands and arms is. Whoever takes hold of her, or of whom she takes hold, stays outside them.
    #[serde(default)]
    pub worn: Worn,
    /// She lies on her back. Her score is still written as if she stood: its Z goes to her head and its minus Y up. With `faces` 0 her head is
    /// at plus Y. `at` is under the middle between her feet, as high as what she lies on.
    #[serde(default)]
    pub lies: bool,
}

/// A part of somebody that a hand can take hold of.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Palm to palm, with the fingers around her hand. Her own fingers close as well.
    Palm(Side),
    /// The back of her hand.
    Back(Side),
}

impl Part {
    pub(crate) fn spot(self) -> Spot {
        match self {
            Self::Palm(side) => Spot::Palm(side.index()),
            Self::Back(side) => Spot::Back(side.index()),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thing {
    pub is: Prop,
    pub starts: Start,
}

/// Where a thing is before anybody does anything.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Start {
    /// In the world.
    Lies {
        at: Vec3,
        #[serde(default)]
        turn: Quat,
    },
    /// In a slot of another thing. Its anchor `tail` is this many metres under the mouth, and goes along the slot.
    In { prop: String, slot: String, tail: String, deep: f32 },
    /// In a hand that has it from the first moment, or between lips. An [`Act::Takes`] or [`Act::Lips`] from second 0 says how.
    Held,
}

/// A place that things go to. Never a number that somebody guessed, unless it is a place in the world.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Goal {
    /// Between somebody's lips, on the axes of her mouth: X to her left, Z up and minus Y out of it.
    Mouth {
        who: String,
        #[serde(default)]
        off: Vec3,
    },
    /// Before somebody's chest, on the axes of her chest at rest, in metres from the bone.
    Chest {
        who: String,
        off: Vec3,
    },
    /// At an anchor of another thing, on the axes of that anchor: X along it and Z out.
    Anchor {
        prop: String,
        anchor: String,
        #[serde(default)]
        off: Vec3,
    },
    World {
        at: Vec3,
    },
}

/// How a thing comes to lie after somebody let go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Lands {
    /// As it falls.
    #[default]
    Free,
    /// Here, helped by no more than this many metres and degrees.
    At {
        at: Vec3,
        #[serde(default)]
        turn: Quat,
        metres: f32,
        degrees: f32,
    },
}

/// How somebody has a small thing aslant in her palm, so that a free finger gets where it has to be.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palm {
    /// Metres that her palm is across and along the face that it lies on, from the middle of the thing.
    pub at: Vec2,
    /// Degrees that her hand is pitched, rolled and turned on the axes of that face. The same angles mirror across hands.
    pub turn: Vec3,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "does", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// A hand takes hold of a thing at one second and lets go at another. It is on its way before that and opens its fingers in time. A
    /// thing that two hands have follows the one that took it first, until that one lets go.
    Takes {
        who: String,
        hand: Side,
        prop: String,
        anchor: String,
        grip: Grip,
        /// Seconds at which the fingers are closed, and at which they open. Without the second one she keeps it.
        from: f32,
        #[serde(default)]
        until: Option<f32>,
        /// Seconds that the hand is on its way there, and back.
        #[serde(default = "comes")]
        comes: f32,
        #[serde(default = "comes")]
        goes: f32,
        #[serde(default)]
        free: Freedom,
        #[serde(default)]
        flips: bool,
        /// How a thing lies in her palm, for a grip that has one. Without it her hand chooses.
        #[serde(default)]
        palm: Option<Palm>,
        /// Which way her elbow goes, on the axes of her body.
        #[serde(default)]
        elbow: Option<Vec3>,
    },
    /// A thing that somebody has goes somewhere, and her hand goes along. It leaves at the first second, arrives at the second one and stays
    /// there. Out of a slot it goes straight first.
    Goes {
        prop: String,
        /// The anchor of it that has to be there.
        anchor: String,
        to: Goal,
        from: f32,
        until: f32,
        /// Which way the anchor looks when it is there, on the axes of the goal: along and out. Without them it turns as the hand likes.
        #[serde(default)]
        along: Option<Vec3>,
        #[serde(default)]
        out: Option<Vec3>,
        /// How far it goes round in the middle of its way, in metres on the axes of the world.
        #[serde(default)]
        over: Vec3,
    },
    /// Lips have it, so a hand can let go. A hand brings it there, unless they have it from second 0.
    Lips { who: String, prop: String, anchor: String, from: f32, until: Option<f32> },
    /// A finger or a hand that is on a moving part brings that to an angle, or to metres for one that slides. It may let go
    /// before that when a snap or its own speed takes the part on.
    Works { prop: String, joint: String, to: f32, from: f32, until: f32 },
    /// Whoever has it lets it fall at this second, with the speed that it has then. After that nobody does anything with it, but a foot may
    /// step on it when the scene says where it lands.
    Falls {
        prop: String,
        from: f32,
        #[serde(default)]
        lands: Lands,
    },
    /// A foot goes into or onto a part of a thing: first the pivot, and then the rest of the sole comes down.
    Steps { who: String, foot: Side, prop: String, anchor: String, pivot: Pivot, from: f32, until: f32, lifts: f32 },
    /// A hand takes hold of somebody, and goes along with her until it lets go. A palm with a thumb and fingers goes around her. One without a
    /// thumb lies on her.
    Holds {
        who: String,
        hand: Side,
        whose: String,
        part: Part,
        grip: Grip,
        /// Seconds at which the hand is closed, and at which it opens. Without the second one it keeps her.
        from: f32,
        #[serde(default)]
        until: Option<f32>,
        /// Seconds that the hand is on its way there, and back.
        #[serde(default = "gently")]
        comes: f32,
        #[serde(default = "gently")]
        goes: f32,
        /// How far whoever is held lets herself be drawn to the one who holds her, in metres. Without it she stays as her score says.
        #[serde(default)]
        gives: f32,
        /// Degrees that the fingers of the hand are turned from hers, around the way out of her skin and towards her thumb. Without it the hand
        /// goes as its wrist likes best.
        #[serde(default)]
        across: Option<f32>,
        /// Which way the elbow goes, on the axes of the body of whoever holds.
        #[serde(default)]
        elbow: Option<Vec3>,
    },
}

const fn comes() -> f32 {
    0.6
}

/// A hand goes to somebody slower than to a thing.
const fn gently() -> f32 {
    1.0
}

impl Act {
    /// From when until when it matters.
    pub fn seconds(&self) -> (f32, Option<f32>) {
        match self {
            Self::Takes { from, until, .. } | Self::Lips { from, until, .. } | Self::Holds { from, until, .. } => (*from, *until),
            Self::Goes { from, until, .. } | Self::Works { from, until, .. } | Self::Steps { from, until, .. } => (*from, Some(*until)),
            Self::Falls { from, .. } => (*from, None),
        }
    }

    /// Whom or what it is about, for a sentence.
    fn about(&self) -> &str {
        if let Self::Holds { whose, .. } = self { whose } else { self.prop().unwrap_or_default() }
    }

    /// The thing that it is about. Whoever takes hold of somebody needs none.
    pub fn prop(&self) -> Option<&str> {
        Some(match self {
            Self::Holds { .. } => return None,
            Self::Takes { prop, .. }
            | Self::Goes { prop, .. }
            | Self::Lips { prop, .. }
            | Self::Works { prop, .. }
            | Self::Falls { prop, .. }
            | Self::Steps { prop, .. } => prop,
        })
    }
}

impl Scene {
    pub fn open(path: &Path) -> Result<Self> {
        let read = || -> Result<Self> {
            let scene: Self = serde_json::from_str(&heaven_asset::trail::text(path)?)?;
            scene.check()?;
            Ok(scene)
        };
        read().with_context(|| format!("reading {}", path.display()))
    }

    /// Seconds and pictures a second, which are the same for everybody.
    pub fn clock(&self) -> Result<(f32, f32)> {
        let first = self.people.values().next().context("a scene needs somebody")?;
        let clock = (first.score.duration, first.score.fps);
        ensure!(clock.0.is_finite() && clock.0 > 0.0 && clock.1.is_finite() && clock.1 > 0.0, "a scene needs a finite, positive duration and fps");
        ensure!(
            (f32::MIN_POSITIVE..=crate::score::MAX_INTERVALS).contains(&(clock.0 * clock.1))
                && clock.1.recip().is_finite()
                && clock.0 * 60.0 <= crate::score::MAX_INTERVALS
                && clock.1 <= QUICK,
            "invalid scene clock or too many frames"
        );
        ensure!(self.people.values().all(|it| (it.score.duration, it.score.fps) == clock), "all scores of a scene need the same duration and fps");
        Ok(clock)
    }

    /// Every name is there, every second lies in the scene, and nobody asks a thing to be in two places.
    pub fn check(&self) -> Result<()> {
        let (duration, _) = self.clock()?;
        for (name, it) in &self.people {
            ensure!(it.at.is_finite() && it.at.abs().max_element() < FAR && it.faces.is_finite(), "where {name} stands");
            ensure!(it.boots.is_none_or(|it| it.iter().all(|it| (0.0..90.0).contains(it))), "the boots of {name}");
            ensure!(it.worn.is_sane(), "how thick what {name} wears is");
        }
        let thing = |name: &str| self.props.get(name).with_context(|| format!("there is no prop {name}"));
        let person = |name: &str| self.people.get(name).with_context(|| format!("there is nobody called {name}"));
        for (name, it) in &self.props {
            match &it.starts {
                Start::Lies { at, turn } => ensure!(at.is_finite() && at.abs().max_element() < FAR && turn.is_normalized(), "where {name} lies"),
                Start::In { prop, slot, tail, deep } => {
                    let mut carrier = prop;
                    let mut seen = std::collections::BTreeSet::from([name]);
                    loop {
                        ensure!(seen.insert(carrier), "{carrier} is in itself through the slots of {name}");
                        let Start::In { prop, .. } = &thing(carrier)?.starts else { break };
                        carrier = prop;
                    }
                    let carrier = &thing(prop)?.is;
                    let slot = carrier.at_slot(carrier.slot(slot).with_context(|| format!("where {name} is"))?);
                    it.is.anchor(tail).with_context(|| format!("the tail of {name}"))?;
                    ensure!((0.0..=slot.deep).contains(deep), "{name} is deeper in {prop} than that goes");
                }
                Start::Held => {
                    let lips = |act: &Act| matches!(act, Act::Lips { prop, from, .. } if prop == name && *from == 0.0);
                    ensure!(self.acts.iter().any(lips) || self.is_carried(name, 0.0, 0.0, duration), "nobody has {name} from second 0");
                }
            }
        }
        for (index, act) in self.acts.iter().enumerate() {
            let check = || -> Result<()> {
                let (from, until) = act.seconds();
                ensure!((0.0..duration).contains(&from) && until.is_none_or(|it| from < it && it <= duration), "its seconds");
                if let Act::Holds { .. } = act {
                    return self.check_hold(act);
                }
                let own = act.prop().unwrap_or_default();
                let sheet = &thing(own)?.is;
                if let Some(falls) = self.falls(own) {
                    let after = match act {
                        Act::Goes { until, .. } | Act::Works { until, .. } => *until > falls.0 + SAME,
                        Act::Takes { .. } | Act::Lips { .. } => from >= falls.0 - SAME,
                        Act::Steps { .. } => {
                            ensure!(from < falls.0 || matches!(falls.1, Lands::At { .. }), "nobody knows where {} lies when a foot steps on it", own);
                            false
                        }
                        Act::Falls { .. } | Act::Holds { .. } => false,
                    };
                    ensure!(!after, "{} fell at {} s, and nothing is done with it after that", own, falls.0);
                }
                match act {
                    Act::Holds { .. } => {}
                    Act::Takes { who, anchor, comes, goes, elbow, free, grip, palm, .. } => {
                        for [a, b] in [free.turns, free.slides] {
                            ensure!(a.is_finite() && b.is_finite() && a <= b, "the freedom of the hand");
                        }
                        ensure!(!matches!(grip,Grip::Pinch(a,b) if a == b), "a pinch takes two fingers");
                        if let Some(Palm { at, turn }) = palm {
                            ensure!(matches!(grip, Grip::Palm(_)), "a grip without a palm has nothing that lies in one");
                            ensure!(at.is_finite() && at.length() < 0.5 && turn.is_finite() && turn.abs().max_element() <= 180.0, "how it lies in the palm");
                        }
                        person(who)?;
                        sheet.anchor(anchor)?;
                        ensure!(
                            [comes, goes].into_iter().all(|it| it.is_finite() && *it > 0.0) && elbow.is_none_or(Vec3::is_finite),
                            "how the hand comes and goes"
                        );
                    }
                    Act::Goes { anchor, to, along, out, over, from, until, prop } => {
                        for other in &self.acts[..index] {
                            if let Act::Goes { prop: it, from: a, until: b, .. } = other
                                && it == prop
                            {
                                ensure!(until <= a || from >= b, "{prop} goes two ways at {} seconds", from.max(*a));
                            }
                        }
                        ensure!(self.is_carried(prop, *from, *until, duration), "nobody has {prop} all the way from {from} to {until} seconds");
                        for other in &self.acts {
                            if let Act::Lips { prop: it, from: a, until: b, .. } = other
                                && it == prop
                            {
                                let b = b.unwrap_or(duration);
                                ensure!(*until <= a + SAME || *from >= b - SAME, "lips have {prop} at {} seconds, so it goes nowhere", from.max(*a));
                            }
                        }
                        sheet.anchor(anchor)?;
                        match to {
                            Goal::Mouth { who, off } | Goal::Chest { who, off } => {
                                person(who)?;
                                ensure!(off.is_finite() && off.length() < 2.0, "it goes too far from {who}");
                            }
                            Goal::Anchor { prop, anchor, off } => {
                                thing(prop)?.is.anchor(anchor)?;
                                ensure!(prop != own && off.is_finite(), "it goes to itself");
                            }
                            Goal::World { at } => ensure!(at.is_finite() && at.abs().max_element() < FAR, "where it goes"),
                        }
                        ensure!([along, out].into_iter().flatten().all(|it| it.is_normalized()) && over.is_finite(), "which way it looks");
                        ensure!(!matches!((along,out), (Some(a),Some(b)) if a.dot(*b).abs() > 0.001), "along and out must be perpendicular");
                    }
                    Act::Lips { who, anchor, prop, .. } => {
                        person(who)?;
                        sheet.anchor(anchor)?;
                        let first = from == 0.0 && thing(prop)?.starts == Start::Held;
                        ensure!(first || self.is_carried(prop, from, from, duration), "nobody brings {prop} to the lips of {who}");
                    }
                    Act::Works { joint, to, .. } => {
                        let id = sheet.joint(joint)?;
                        ensure!(sheet.at_joint(id).range.is_none_or(|[a, b]| (a..=b).contains(to)) && to.is_finite(), "{joint} does not go there");
                    }
                    Act::Falls { lands, .. } => {
                        if let Lands::At { at, turn, metres, degrees } = lands {
                            ensure!(
                                at.is_finite()
                                    && at.abs().max_element() < FAR
                                    && turn.is_normalized()
                                    && metres.is_finite()
                                    && degrees.is_finite()
                                    && *metres >= 0.0
                                    && *degrees >= 0.0,
                                "how it lands"
                            );
                        }
                    }
                    Act::Steps { who, anchor, lifts, foot, from, until, .. } => {
                        for other in &self.acts[..index] {
                            if let Act::Steps { who: it, foot: side, from: a, until: b, .. } = other
                                && (it, side) == (who, foot)
                            {
                                ensure!(until <= a || from >= b, "a foot of {who} steps in two places at {} seconds", from.max(*a));
                            }
                        }
                        person(who)?;
                        sheet.anchor(anchor)?;
                        ensure!((0.0..1.5).contains(lifts), "how far the heel is up");
                    }
                }
                Ok(())
            };
            check().with_context(|| format!("act {index}, {}", act.about()))?;
        }
        Ok(())
    }

    fn check_hold(&self, act: &Act) -> Result<()> {
        let Act::Holds { who, hand, whose, part, grip, comes, goes, gives, across, elbow, .. } = act else { return Ok(()) };
        for name in [who, whose] {
            ensure!(self.people.contains_key(name), "there is nobody called {name}");
        }
        ensure!(who != whose || part.spot().arm() != Some(hand.index()), "a hand of {who} cannot hold its own arm");
        ensure!(matches!(grip, Grip::Palm(_)), "a hand has somebody with its palm and maybe some fingers");
        ensure!([comes, goes].into_iter().all(|it| it.is_finite() && *it > 0.0) && elbow.is_none_or(Vec3::is_finite), "how the hand comes and goes");
        ensure!((0.0..=0.5).contains(gives), "how far {whose} gives way");
        ensure!(across.is_none_or(|it| (-180.0..=180.0).contains(&it)), "how the hand lies across her");
        Ok(())
    }

    /// When a thing falls, and how.
    fn falls(&self, prop: &str) -> Option<(f32, Lands)> {
        self.acts.iter().find_map(|it| match it {
            Act::Falls { prop: name, from, lands } if name == prop => Some((*from, *lands)),
            _ => None,
        })
    }

    /// Whether one hand or another has the body of a thing at every moment of a stretch, and not only a lid or a handle of it.
    fn is_carried(&self, prop: &str, from: f32, until: f32, duration: f32) -> bool {
        let Some(sheet) = self.props.get(prop).map(|it| &it.is) else { return false };
        // Seconds of those who have it, and of those who only push against it. Two that push from both sides have it together.
        let (mut holds, mut pushes): (Vec<(f32, f32)>, Vec<(f32, f32)>) = Default::default();
        for act in &self.acts {
            if let Act::Takes { prop: name, anchor, grip, from, until, .. } = act
                && name == prop
                && sheet.anchor(anchor).is_ok_and(|it| sheet.part_of(it).is_none())
            {
                if grip.holds() { &mut holds } else { &mut pushes }.push((*from, until.unwrap_or(duration)));
            }
        }
        for (index, one) in pushes.iter().enumerate() {
            holds.extend(pushes[index + 1..].iter().map(|other| (one.0.max(other.0), one.1.min(other.1))).filter(|it| it.0 < it.1));
        }
        holds.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut known = from;
        for &(a, b) in &holds {
            if a > known + SAME {
                break;
            }
            known = known.max(if b >= from - SAME { b } else { known });
        }
        let first = holds.iter().any(|(a, b)| *a <= from + SAME && *b >= from - SAME);
        first && known >= until - SAME
    }
}
