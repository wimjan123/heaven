//! How a hand has hold of something, or a foot stands in it: which fingers touch where, and what stays put while everything else turns.
//!
//! The place that is held never moves. A wrist, an elbow and a shoulder turn around it, so a fingertip stays on a small thing however far
//! a hand has to come round. Whoever asks for a hold gets one that is as good as it says, or a [`Missed`] that says what went wrong.

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};
use heaven_asset::prop::{Anchor, facing};
use serde::{Deserialize, Serialize};

use crate::{Human, Place, Pose, Posed, anatomy::Limits};

mod arm;
mod fingers;
mod foot;
mod search;

pub use foot::stand_on;
pub use search::{choose, hold, wrist_cost, wrist_to};

/// What somebody may do for a hold.
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    pub limits: Limits,
    /// The side for the elbow, on the axes of the world. Without it the arm chooses.
    pub elbow: Option<Vec3>,
    /// Where the hand came from.
    pub before: Option<&'a Held>,
    /// Seconds since the previous hold, or between frames of a track. Nonpositive or nonfinite values use the default of 1/60 s.
    /// A closed pinch normally rolls at most 1.08 rad/s, turns at most 1.2 rad/s and slides at most 0.03 m/s.
    /// When the wrist cannot follow, roll may reach 4.32 rad/s and turn 2.4 rad/s. Elbow speeds above 0.72 m/s cost extra.
    pub seconds: f32,
    /// Metres of room for the fingers. Less than zero where they go into something.
    pub room: Option<&'a dyn Fn(&Posed) -> f32>,
}

/// Metres that count as held.
const CLOSE: f32 = 0.002;

impl Ask<'_> {
    fn elapsed(&self) -> f32 {
        if self.seconds.is_finite() && self.seconds > 0.0 { self.seconds } else { 1.0 / 60.0 }
    }
}

impl Default for Ask<'_> {
    fn default() -> Self {
        Self { limits: Limits::default(), elbow: None, before: None, seconds: 1.0 / 60.0, room: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finger {
    Thumb,
    Index,
    Middle,
    Ring,
    Little,
}

impl Finger {
    /// In the order of [`crate::FINGERS`].
    pub const ALL: [Self; 5] = [Self::Thumb, Self::Index, Self::Middle, Self::Ring, Self::Little];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        ["thumb", "index", "middle", "ring", "little"][self.index()]
    }
}

/// Some of the fingers of a hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<Finger>", into = "Vec<Finger>")]
pub struct Fingers(u8);

impl Fingers {
    pub const ALL: Self = Self(0b11111);

    pub fn has(self, finger: Finger) -> bool {
        self.0 & 1 << finger.index() != 0
    }

    pub fn with(self, finger: Finger) -> Self {
        Self(self.0 | 1 << finger.index())
    }

    pub fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Finger> {
        Finger::ALL.into_iter().filter(move |it| self.has(*it))
    }
}

impl From<Vec<Finger>> for Fingers {
    fn from(all: Vec<Finger>) -> Self {
        all.into_iter().fold(Self::default(), Self::with)
    }
}

impl From<Fingers> for Vec<Finger> {
    fn from(all: Fingers) -> Self {
        all.iter().collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grip {
    /// The palm lies on it and these fingers close around it.
    Palm(Fingers),
    /// The end of one finger presses on it.
    Tip(Finger),
    /// The pads of two fingers have it between them.
    Pinch(Finger, Finger),
}

impl Grip {
    /// Whether it can have a thing by itself. A fingertip and a flat hand only push, so it takes two of those.
    pub fn holds(self) -> bool {
        match self {
            Self::Pinch(..) => true,
            Self::Palm(fingers) => fingers.iter().next().is_some(),
            Self::Tip(_) => false,
        }
    }

    pub fn fingers(self) -> Fingers {
        match self {
            Self::Palm(all) => all,
            Self::Tip(one) => Fingers::default().with(one),
            Self::Pinch(one, other) => Fingers::default().with(one).with(other),
        }
    }
}

/// An [`Anchor`] where it is now, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// Its X goes along what is held, and its Z away from it.
    pub place: Place,
    pub wide: f32,
    pub long: f32,
    pub round: bool,
}

impl Site {
    /// `carrier` is the prop, or the part of it that has the anchor.
    pub fn of(anchor: &Anchor, carrier: &Place) -> Self {
        let place = Place::new(anchor.at, facing(anchor.along, anchor.out)).within(carrier);
        Self { place, wide: anchor.wide, long: anchor.long, round: anchor.round }
    }

    pub fn along(&self) -> Vec3 {
        self.place.turn * Vec3::X
    }

    pub fn out(&self) -> Vec3 {
        self.place.turn * Vec3::Z
    }
}

/// How a hand may choose for itself where it takes hold. Nothing is free by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Freedom {
    /// Radians that it may come round what is held, from and to. A round site may always be taken from any side.
    pub turns: [f32; 2],
    /// Metres that it may go along what is held, from and to.
    pub slides: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub grip: Grip,
    pub site: Site,
    pub free: Freedom,
    /// The thumb of a fist is on the other side of the site.
    pub flips: bool,
    /// From open, 0, to closed, 1.
    pub much: f32,
    /// Metres of room on each side while the fingers are open.
    pub opens: f32,
}

impl Hold {
    /// Closed, and with no freedom.
    pub fn new(grip: Grip, site: Site) -> Self {
        Self { grip, site, free: Freedom::default(), flips: false, much: 1.0, opens: 0.012 }
    }
}

/// Everything one hand does at one moment. The first hold says where the hand is, and the others only have fingers. No finger does two
/// things, and there is no way to make a plan in which one does.
#[derive(Clone, Debug, PartialEq)]
pub struct HandPlan {
    leads: Hold,
    also: Vec<Hold>,
}

impl HandPlan {
    pub fn new(leads: Hold, also: Vec<Hold>) -> Result<Self> {
        let mut taken = Fingers::default();
        for hold in std::iter::once(&leads).chain(&also) {
            for (name, [low, high]) in [("turn", hold.free.turns), ("slide", hold.free.slides)] {
                ensure!(low.is_finite() && high.is_finite() && low <= high, "the {name} range must be finite and in order");
            }
            let own = hold.grip.fingers();
            ensure!(!matches!(hold.grip, Grip::Pinch(one, other) if one == other), "a pinch takes two fingers");
            ensure!(!taken.meets(own), "a finger cannot hold two things");
            ensure!(!own.is_empty() || matches!(hold.grip, Grip::Palm(_)), "it holds with nothing");
            taken = own.iter().fold(taken, Fingers::with);
        }
        ensure!(also.iter().all(|it| !matches!(it.grip, Grip::Palm(_))), "a hand has one palm, and that leads");
        Ok(Self { leads, also })
    }

    pub fn leads(&self) -> &Hold {
        &self.leads
    }

    pub fn also(&self) -> &[Hold] {
        &self.also
    }

    pub fn holds(&self) -> impl Iterator<Item = &Hold> {
        std::iter::once(&self.leads).chain(&self.also)
    }
}

/// What a hold turned out to be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    /// How far this hand was closed. A closed hand keeps its turn and slide.
    pub much: f32,
    /// Last anchor in the world, to trace the motion between two samples.
    pub anchor: Option<Place>,
    /// Hand rotation in the frame of the contact. Set while a pinch is closed.
    pub hand: Option<Quat>,
    /// Elbow in the world, even if the next frame begins from a fresh pose.
    pub elbow: Option<Vec3>,
    /// How far the hand came round what it leads with, in radians, and along it, in metres. The next moment begins here.
    pub turn: f32,
    pub slide: f32,
    /// The furthest that a pad is from where it should be, in metres.
    pub gap: f32,
}

/// Why a hand has no hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The arm is too short.
    Far,
    /// The leg is too short.
    Leg,
    /// A wrist would have to go further than it does.
    Wrist,
    /// The fingers do not come around it, or not close enough together.
    Fingers,
    /// The thing is too large for this hand. Then [`Missed::by`] is the most that it can hold there, in metres.
    Wide,
    /// There is no room for the fingers.
    Room,
    /// An ankle would have to go further than it does.
    Ankle,
}

/// A hold that did not work. The pose is as near as it came.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct Missed {
    pub side: usize,
    pub why: Why,
    /// By how much, in metres, or in degrees for a joint.
    pub by: f32,
}

impl std::fmt::Display for Missed {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let side = ["left", "right"][self.side.min(1)];
        match self.why {
            Why::Far => write!(out, "the {side} hand is {:.1} mm short", 1000.0 * self.by),
            Why::Leg => write!(out, "the {side} leg is {:.1} mm short", 1000.0 * self.by),
            Why::Wrist => write!(out, "the {side} wrist would have to go {:.0} degrees too far", self.by),
            Why::Wide => write!(out, "the {side} hand can hold at most {:.0} mm there", 1000.0 * self.by),
            Why::Fingers => write!(out, "the {side} fingers are {:.1} mm off what they hold", 1000.0 * self.by),
            Why::Room => write!(out, "the {side} fingers go {:.1} mm into something", 1000.0 * self.by),
            Why::Ankle => write!(out, "the {side} ankle would have to go {:.0} degrees too far", self.by),
        }
    }
}

impl std::error::Error for Missed {}

/// The point of a foot that stays while the rest of it turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pivot {
    Toe,
    Ball,
    Heel,
}

/// A foot that stands on or in something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    /// In the air the boot follows the shin. The pivot, flat and lift apply only when planted.
    pub planted: bool,
    pub pivot: Pivot,
    /// Where that point of the sole is, and how the sole would lie when it is flat: its X to her left and its Z up.
    pub at: Vec3,
    pub flat: Quat,
    /// Radians that the heel is up around the pivot, or the toes for a foot that stands on its heel.
    pub lifts: f32,
}

impl Default for Stand {
    fn default() -> Self {
        Self { planted: true, pivot: Pivot::Ball, at: Vec3::ZERO, flat: Quat::IDENTITY, lifts: 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hold(grip: Grip) -> Hold {
        Hold::new(grip, Site { place: Place::HERE, wide: 0.008, long: 0.02, round: true })
    }

    #[test]
    fn no_finger_does_two_things() {
        use Finger::*;
        let lower: Fingers = vec![Ring, Little].into();
        assert!(HandPlan::new(hold(Grip::Palm(lower)), vec![hold(Grip::Pinch(Index, Middle))]).is_ok());
        assert!(HandPlan::new(hold(Grip::Palm(lower)), vec![hold(Grip::Pinch(Middle, Ring))]).is_err());
        assert!(HandPlan::new(hold(Grip::Pinch(Index, Index)), vec![]).is_err());
        assert!(HandPlan::new(hold(Grip::Tip(Index)), vec![hold(Grip::Palm(lower))]).is_err());
    }

    #[test]
    fn a_grip_reads_as_one_writes_it() {
        let read = |text: &str| serde_json::from_str::<Grip>(text).unwrap();
        assert_eq!(read(r#"{"pinch": ["index", "middle"]}"#), Grip::Pinch(Finger::Index, Finger::Middle));
        assert_eq!(read(r#"{"tip": "thumb"}"#), Grip::Tip(Finger::Thumb));
        assert_eq!(read(r#"{"palm": ["ring", "little"]}"#).fingers().iter().count(), 2);
    }
}
