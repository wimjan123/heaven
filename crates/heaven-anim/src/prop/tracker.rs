use anyhow::{Result, ensure};
use glam::{Quat, Vec3};

use super::{Parent, PropTrack, Span};
use crate::Place;

/// Writes down what happens to one thing, frame by frame. Every call goes on where the last one ended.
///
/// The thing always has one parent, and it never jumps when it gets another one: its new place comes out of the old one.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracker {
    fps: f32,
    spans: Vec<Span>,
    /// Only the frames that got a row, in order.
    joints: Vec<(usize, Vec<f32>)>,
    pieces: Vec<(usize, Vec<Place>)>,
    /// Where it was in the world in a few frames before its last parent got it, and in the frame in which that did. In order.
    past: Vec<(usize, Place)>,
}

/// Puts a row at the last frame, instead of one that is already there.
fn put<T>(rows: &mut Vec<(usize, T)>, frame: usize, row: T) {
    rows.pop_if(|it| it.0 == frame);
    rows.push((frame, row));
}

/// One row for each frame: the last one that was given, or the first one for the frames before it.
fn fill<T: Clone>(rows: &[(usize, T)], frames: usize) -> Vec<T> {
    let mut all = Vec::with_capacity(frames);
    for (index, (_, row)) in rows.iter().enumerate() {
        all.resize(rows.get(index + 1).map_or(frames, |it| it.0), row.clone());
    }
    all
}

impl Tracker {
    /// The first frame.
    pub fn new(fps: f32, parent: Parent, local: Place) -> Self {
        Self { fps, spans: vec![Span { parent, first: 0, places: vec![local] }], joints: Vec::new(), pieces: Vec::new(), past: Vec::new() }
    }

    fn span(&self) -> &Span {
        &self.spans[self.spans.len() - 1]
    }

    /// The number of the frame that was written last.
    pub fn frame(&self) -> usize {
        self.span().last()
    }

    /// What it hangs on now.
    pub fn parent(&self) -> Parent {
        self.span().parent
    }

    /// Where it is against that now.
    pub fn local(&self) -> Place {
        self.at(self.frame())
    }

    fn at(&self, frame: usize) -> Place {
        let span = &self.spans[self.spans.partition_point(|it| it.first <= frame) - 1];
        span.places[frame - span.first]
    }

    /// One more frame on the same parent, at this place against it.
    pub fn stay(&mut self, local: Place) -> &mut Self {
        let last = self.spans.len() - 1;
        self.spans[last].places.push(local);
        self
    }

    /// From this frame on it hangs on something else. `was` and `is` are where both parents are now, so it keeps its place in the world.
    /// A parent that had it for no time at all leaves nothing behind.
    ///
    /// It keeps in mind where it is now. When it may be let go within a few frames, call [`Self::saw`] before this, so that its speed also
    /// comes out of the frames before this one.
    pub fn pass(&mut self, to: Parent, was: &Place, is: &Place) -> &mut Self {
        let world = self.local().within(was);
        let mut local = world.against(is);
        local.turn = local.turn.normalize();
        let first = self.frame();
        put(&mut self.past, first, world);
        if self.span().places.len() == 1 {
            self.spans.pop();
        }
        self.spans.push(Span { parent: to, first, places: vec![local] });
        self
    }

    /// Keeps in mind where it was in the world in the last few frames. `before` is where the parent that has it now was in the frames before
    /// this one, with the last one at the end. Four of them are enough. What is in there for frames in which something else had it does not
    /// count, because that one had it somewhere else.
    pub fn saw(&mut self, before: &[Place]) -> &mut Self {
        let (now, first) = (self.frame(), self.span().first);
        let ago = before.len().min(now - first).min(BACK.len());
        for (index, on) in before[before.len() - ago..].iter().enumerate() {
            let frame = now - ago + index;
            if self.past.last().is_none_or(|it| it.0 < frame) {
                self.past.push((frame, self.at(frame).within(on)));
            }
        }
        self.past.drain(..self.past.len().saturating_sub(BACK.len() + 1));
        self
    }

    /// Lets go: from here on its place is one in the world. Gives its speed and spin at that moment, as [`thrown`] does.
    ///
    /// `was` is where its parent is now, and `before` where that was in the frames before this one, as for [`Self::saw`]. When it only just
    /// got that parent, the frames before that count as well, as far as the tracker saw them. Something that changes hands and is let go in
    /// the same frame has no speed without [`Self::saw`], and neither has something without any `before`.
    pub fn let_go(&mut self, was: &Place, before: &[Place]) -> (Vec3, Vec3) {
        self.saw(before).pass(Parent::World, was, &Place::HERE);
        // Back from now, for as long as no frame is missing.
        let now = self.frame();
        let known = self.past.iter().rev().zip(0..).take_while(|(it, ago)| it.0 + ago == now).count();
        let places: Vec<Place> = self.past[self.past.len() - known..].iter().map(|it| it.1).collect();
        thrown(&places, self.fps)
    }

    /// Where its joints are in this frame. Frames after it keep that until the next row, and frames before the first row get that one.
    pub fn joints(&mut self, row: Vec<f32>) -> &mut Self {
        let frame = self.frame();
        put(&mut self.joints, frame, row);
        self
    }

    /// Where the pieces of something limp are against it in this frame. For other frames it goes as with [`Self::joints`].
    pub fn pieces(&mut self, row: Vec<Place>) -> &mut Self {
        let frame = self.frame();
        put(&mut self.pieces, frame, row);
        self
    }

    pub fn done(self) -> Result<PropTrack> {
        let frames = self.frame() + 1;
        let (joints, pieces) = (fill(&self.joints, frames), fill(&self.pieces, frames));
        ensure!(joints.iter().all(|it| it.len() == joints[0].len()), "not every frame has as many joints");
        ensure!(pieces.iter().all(|it| it.len() == pieces[0].len()), "not every frame has as many pieces");
        PropTrack::new(self.fps, self.spans, joints, pieces)
    }
}

/// How much the places before the last one count for the speed at the last one, with the nearest first: the slope at the end of the
/// smoothest curve that goes through all of them.
const BACK: [&[f32]; 4] = [&[-1.0], &[-2.0, 0.5], &[-3.0, 1.5, -1.0 / 3.0], &[-4.0, 3.0, -4.0 / 3.0, 0.25]];

/// More radians than this in a few frames, and it is no longer clear which way it went around.
const FARTHEST: f32 = 2.5;

/// The way from one turn to another along the short way around, as an axis times radians.
fn round(from: Quat, to: Quat) -> Vec3 {
    let way = to * from.conjugate();
    let way = if way.w < 0.0 { -way } else { way };
    let half = way.xyz().length();
    if half < 1e-9 { Vec3::ZERO } else { way.xyz() * (2.0 * half.atan2(way.w) / half) }
}

/// Speed in metres and spin in radians a second at the last of a few places in the world, for something that is let go. The speed is that
/// of its own zero. It looks at five places at most. In one frame it has to turn less than half a round.
pub fn thrown(places: &[Place], fps: f32) -> (Vec3, Vec3) {
    let Some((last, older)) = places.split_last() else { return (Vec3::ZERO, Vec3::ZERO) };
    let mut ways = Vec::with_capacity(BACK.len());
    let (mut after, mut turned) = (last, 0.0);
    for place in older.iter().rev().take(BACK.len()) {
        turned += round(after.turn, place.turn).length();
        if !ways.is_empty() && turned > FARTHEST {
            break;
        }
        ways.push((place.at - last.at, round(last.turn, place.turn)));
        after = place;
    }
    let Some(counts) = ways.len().checked_sub(1).map(|it| BACK[it]) else { return (Vec3::ZERO, Vec3::ZERO) };
    let sum = counts.iter().zip(&ways).fold((Vec3::ZERO, Vec3::ZERO), |sum, (much, way)| (sum.0 + way.0 * *much, sum.1 + way.1 * *much));
    (sum.0 * fps, sum.1 * fps)
}
