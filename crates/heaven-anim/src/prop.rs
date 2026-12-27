//! Where things are while people have them. A [`PropTrack`] says of every moment what a thing hangs on, and where it is against that. So a
//! thing in a hand stays in that hand at any number of pictures a second, and also when a game still breathes or turns a head afterwards.

use std::sync::Arc;

use anyhow::{Result, ensure};
use glam::Vec3;
use heaven_asset::prop::{AnchorId, JointId, Prop};

use crate::{Human, Place, Posed, between, hold::Site};

mod slide;
mod tracker;

pub use slide::Slide;
pub use tracker::{Tracker, thrown};

/// A place on a body that is no bone of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// Between the lips. Its X goes to her left, its Z up and minus Y out of her mouth.
    Mouth,
    Head,
    Chest,
    Hips,
    Foot(usize),
}

/// What a thing hangs on. People and props go by their number in the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Parent {
    /// It lies, flies or falls by itself.
    World,
    /// It is in or on another thing, or on a part of that.
    Prop(usize, Option<JointId>),
    /// The bone of the hand on this side.
    Hand(usize, usize),
    Mark(usize, Mark),
}

/// Where everybody is at one moment.
pub trait Stage {
    fn hand(&self, who: usize, side: usize) -> Place;
    fn mark(&self, who: usize, mark: Mark) -> Place;
}

/// Where the marks of somebody are against her head. A game that has her face knows it better.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marks {
    /// Against the bone of the head at rest, on the axes of the body.
    pub mouth: Vec3,
}

impl Default for Marks {
    /// As in the mean of twenty scanned faces, whose lips meet within 1 cm of this.
    fn default() -> Self {
        Self { mouth: Vec3::new(0.0, -0.105, -0.012) }
    }
}

/// Somebody at one moment.
#[derive(Clone, Copy)]
pub struct Somebody<'a> {
    pub human: &'a Human,
    pub posed: &'a Posed,
    pub marks: Marks,
}

/// Where the hand of nobody is. Whoever measures a thing in it sees that it is lost.
const NOWHERE: Place = Place { at: Vec3::NAN, turn: glam::Quat::IDENTITY, scale: Vec3::ONE };

impl Stage for [Somebody<'_>] {
    fn hand(&self, who: usize, side: usize) -> Place {
        if who >= self.len() {
            return NOWHERE;
        }
        *self[who].posed.bone(self[who].human.arm[side].end)
    }

    fn mark(&self, who: usize, mark: Mark) -> Place {
        let Some(Somebody { human, posed, marks }) = self.get(who) else { return NOWHERE };
        let on = |bone: u16, off: Vec3| {
            let turn = human.turned(posed, bone);
            Place::new(posed.bone(bone).at + turn * off, turn)
        };
        match mark {
            Mark::Mouth => on(human.head(), marks.mouth),
            Mark::Head => on(human.head(), Vec3::ZERO),
            Mark::Chest => on(human.chest(), Vec3::ZERO),
            Mark::Hips => on(human.pelvis, Vec3::ZERO),
            Mark::Foot(side) => on(human.leg[side].end, Vec3::ZERO),
        }
    }
}

/// A stretch of time in which a thing hangs on one parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub parent: Parent,
    /// Its first frame, and where it is against its parent in each frame. The last one is the first of the next span as well, so there is
    /// never a moment without a parent.
    pub first: usize,
    pub places: Vec<Place>,
}

impl Span {
    pub fn last(&self) -> usize {
        self.first + self.places.len() - 1
    }
}

/// How a thing is at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropPose {
    pub place: Place,
    /// By [`JointId::index`].
    pub joints: Vec<f32>,
    /// Where each piece of something limp is in the world, in the order of [`Prop::pieces`].
    pub pieces: Vec<Place>,
}

impl PropPose {
    /// Where a part is in the world, or the prop itself.
    pub fn part(&self, prop: &Prop, part: Option<JointId>) -> Place {
        part_place(prop, &self.joints, part).within(&self.place)
    }

    pub fn site(&self, prop: &Prop, anchor: AnchorId) -> Site {
        Site::of(prop.at_anchor(anchor), &self.part(prop, prop.part_of(anchor)))
    }
}

/// Where a part is on the axes of its prop, when its joints are there.
pub fn part_place(prop: &Prop, joints: &[f32], part: Option<JointId>) -> Place {
    let (at, turn) = prop.part(joints, part);
    Place::new(at, turn)
}

/// Everything that happens to one thing in a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct PropTrack {
    fps: f32,
    spans: Vec<Span>,
    joints: Vec<Vec<f32>>,
    pieces: Vec<Vec<Place>>,
}

impl PropTrack {
    /// `joints` has one row for each frame, or none at all. So has `pieces`, whose places are against the prop.
    pub fn new(fps: f32, spans: Vec<Span>, joints: Vec<Vec<f32>>, pieces: Vec<Vec<Place>>) -> Result<Self> {
        ensure!(fps.is_finite() && fps > 0.0 && !spans.is_empty(), "a track needs frames");
        ensure!(spans[0].first == 0 && spans.iter().all(|it| !it.places.is_empty()), "a track begins at its first frame");
        for pair in spans.windows(2) {
            ensure!(pair[0].last() == pair[1].first, "between frames {} and {} nothing has it", pair[0].last(), pair[1].first);
        }
        let frames = spans[spans.len() - 1].last() + 1;
        ensure!(joints.is_empty() || joints.len() == frames, "{} rows of joints for {frames} frames", joints.len());
        ensure!(pieces.is_empty() || pieces.len() == frames, "{} rows of pieces for {frames} frames", pieces.len());
        ensure!(spans.iter().flat_map(|it| &it.places).all(|it| it.at.is_finite() && it.turn.is_finite()), "it is nowhere");
        Ok(Self { fps, spans, joints, pieces })
    }

    pub fn fps(&self) -> f32 {
        self.fps
    }

    pub fn frames(&self) -> usize {
        self.spans[self.spans.len() - 1].last() + 1
    }

    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    fn span(&self, second: f32) -> &Span {
        let frame = (second * self.fps).max(0.0);
        let next = self.spans.partition_point(|it| it.first as f32 <= frame);
        &self.spans[next.saturating_sub(1)]
    }

    /// What it hangs on at a second.
    pub fn parent(&self, second: f32) -> Parent {
        self.span(second).parent
    }

    /// Where it is against that.
    pub fn local(&self, second: f32) -> Place {
        let span = self.span(second);
        let (first, next, share) = between(f64::from(second * self.fps) - span.first as f64, span.places.len());
        let (from, to) = (span.places[first], span.places[next]);
        Place { at: from.at.lerp(to.at, share), turn: from.turn.slerp(to.turn, share), scale: from.scale }
    }

    fn fill(&self, second: f32, out: &mut PropPose) {
        out.joints.clear();
        if !self.joints.is_empty() {
            let (first, next, share) = between(f64::from(second * self.fps), self.joints.len());
            out.joints.extend(self.joints[first].iter().zip(&self.joints[next]).map(|(a, b)| a + (b - a) * share));
        }
        out.pieces.clear();
        if !self.pieces.is_empty() {
            let (first, next, share) = between(f64::from(second * self.fps), self.pieces.len());
            let mix = |(a, b): (&Place, &Place)| Place { at: a.at.lerp(b.at, share), turn: a.turn.slerp(b.turn, share), scale: a.scale }.within(&out.place);
            out.pieces.extend(self.pieces[first].iter().zip(&self.pieces[next]).map(mix));
        }
    }
}

/// All things of a scene with what happens to them.
#[derive(Clone, Debug, Default)]
pub struct Props {
    sheets: Vec<Arc<Prop>>,
    tracks: Vec<PropTrack>,
}

impl Props {
    /// Fails when two things hang on each other at the same moment, or when one hangs on a part that the other does not have.
    pub fn new(all: Vec<(Arc<Prop>, PropTrack)>) -> Result<Self> {
        let (sheets, tracks): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let made = Self { sheets, tracks };
        for (index, (sheet, track)) in made.sheets.iter().zip(&made.tracks).enumerate() {
            ensure!(track.joints.iter().all(|row| row.len() == sheet.joints().len()), "prop {index} has other joints than its track");
            ensure!(track.pieces.iter().all(|row| row.len() == sheet.pieces().len()), "prop {index} has other pieces than its track");
            for span in &track.spans {
                if let Parent::Prop(other, Some(part)) = span.parent {
                    let parts = made.sheets.get(other).map_or(0, |it| it.joints().len());
                    ensure!(part.index() < parts, "prop {index} hangs on part {} of prop {other}, which has {parts}", part.index());
                }
                let mut on = span.parent;
                for _ in 0..=made.tracks.len() {
                    let Parent::Prop(other, _) = on else { break };
                    ensure!(other < made.tracks.len(), "prop {index} hangs on prop {other}, which is not there");
                    ensure!(other != index, "prop {index} hangs on itself at {:.2} s", span.first as f32 / track.fps);
                    on = made.tracks[other].parent(span.first as f32 / track.fps);
                }
            }
        }
        Ok(made)
    }

    pub fn len(&self) -> usize {
        self.sheets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }

    pub fn sheet(&self, prop: usize) -> &Arc<Prop> {
        &self.sheets[prop]
    }

    pub fn track(&self, prop: usize) -> &PropTrack {
        &self.tracks[prop]
    }

    /// How a thing is at a second, for people who stand as `stage` says.
    pub fn pose(&self, prop: usize, second: f32, stage: &(impl Stage + ?Sized)) -> PropPose {
        self.follow(prop, second, stage, self.tracks.len())
    }

    fn follow(&self, prop: usize, second: f32, stage: &(impl Stage + ?Sized), deep: usize) -> PropPose {
        let track = &self.tracks[prop];
        let on = match track.parent(second) {
            Parent::Prop(other, part) if deep > 0 => self.follow(other, second, stage, deep - 1).part(&self.sheets[other], part),
            Parent::World | Parent::Prop(..) => Place::HERE,
            Parent::Hand(who, side) => stage.hand(who, side),
            Parent::Mark(who, mark) => stage.mark(who, mark),
        };
        let mut out = PropPose { place: track.local(second).within(&on), ..PropPose::default() };
        track.fill(second, &mut out);
        if out.joints.is_empty() {
            out.joints = self.sheets[prop].rests();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    const BOX: &str = r#"{"weight": 0.1, "solids": [{"hull": {"box": [0.03, 0.01, 0.04]}}],
        "anchors": {"rim": {"at": [0, 0, 0.05], "along": [1, 0, 0], "out": [0, 0, 1], "part": "lid"}},
        "joints": {"lid": {"way": "turns", "at": [0, 0.01, 0.04], "axis": [1, 0, 0], "range": [0, 2], "heavy": 0.00001}}}"#;
    const ROD: &str = r#"{"weight": 0.001, "solids": [{"hull": {"round": [0.004, 0.04]}}]}"#;

    fn still(parent: Parent, first: usize, count: usize, at: Vec3) -> Span {
        Span { parent, first, places: vec![Place::new(at, Quat::IDENTITY); count] }
    }

    #[test]
    fn a_lid_carries_its_rim_round_its_hinge() {
        let case = Prop::read(BOX).unwrap();
        let mut pose = PropPose { joints: vec![0.0], ..PropPose::default() };
        let rim = case.anchor("rim").unwrap();
        let hinge = Vec3::new(0.0, 0.01, 0.04);
        let far = pose.site(&case, rim).place.at.distance(hinge);
        pose.joints[0] = 1.2;
        let open = pose.site(&case, rim);
        assert!((open.place.at.distance(hinge) - far).abs() < 1e-6 && open.out().angle_between(Vec3::Z) > 1.19);
    }

    #[test]
    fn a_track_with_a_hole_and_two_things_in_each_other_are_refused() {
        let gap = vec![still(Parent::World, 0, 5, Vec3::ZERO), still(Parent::Hand(0, 0), 5, 5, Vec3::ZERO)];
        assert!(PropTrack::new(30.0, gap, vec![], vec![]).is_err());
        let rod = || Arc::new(Prop::read(ROD).unwrap());
        let on = |other| PropTrack::new(30.0, vec![still(Parent::Prop(other, None), 0, 5, Vec3::ZERO)], vec![], vec![]).unwrap();
        assert!(Props::new(vec![(rod(), on(1)), (rod(), on(0))]).is_err());
    }
}
