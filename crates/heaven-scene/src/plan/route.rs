//! The way through a strip with branches, and what people wear on it.

use std::ops::Range;

use super::{
    OUTFIT, Plan, Worn,
    file::{Beat, Bridge, Cue, Kind, smooth},
};

/// A part of the strip that plays on the way to a line or a choice.
#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    pub frames: Range<u32>,
    /// Where it starts again while the story waits at it.
    pub again: Option<u32>,
    pub runs_on: bool,
    /// None on a bridge.
    pub beat: Option<usize>,
}

impl Plan {
    pub fn beats(&self) -> &[Beat] {
        &self.file.beats
    }

    pub fn bridges(&self) -> &[Bridge] {
        &self.file.bridges
    }

    pub fn cues(&self) -> &[Cue] {
        &self.file.cues
    }

    pub fn beat_at(&self, second: f64) -> Option<usize> {
        let frame = second * self.fps();
        self.file.beats.iter().position(|beat| (f64::from(beat.from)..f64::from(beat.until)).contains(&frame))
    }

    /// The second that nobody comes back to before, for whoever keeps what went before. A bridge says none: it lies behind all beats, and the
    /// story goes on from it in front of that. Without any beats time only goes on.
    pub fn behind(&self, second: f64) -> Option<f64> {
        let beat = self.beat_at(second).map(|it| f64::from(self.file.beats[it].from) / self.fps());
        beat.or_else(|| self.file.beats.is_empty().then_some(second))
    }

    /// The beat at which the story can stand still: a line or a choice, or else a cue that waits.
    pub fn beat(&self, id: &str) -> Option<usize> {
        let find = |cue: bool| self.file.beats.iter().position(|beat| beat.id == id && (beat.kind == Kind::Cue) == cue);
        find(false).or_else(|| find(true))
    }

    /// Everything before this beat, along the way it was staged.
    pub fn way(&self, beat: usize) -> Vec<usize> {
        let beats = &self.file.beats;
        let before = |beat: &usize| beats.get(*beat)?.before.map(|before| before as usize).filter(|before| *before < beats.len());
        let mut out: Vec<_> = std::iter::successors(before(&beat), before).take(beats.len()).collect();
        out.reverse();
        out
    }

    /// Whether the camera shows another shot when it goes from the end of one beat to the beginning of another.
    fn cuts(&self, from: usize, to: usize) -> bool {
        let sides = [f64::from(self.file.beats[from].until) - 1.0, f64::from(self.file.beats[to].from)];
        // A hair later, for the same reason as everywhere.
        let [before, after] = sides.map(|it| (it + 1e-6) / self.fps());
        let Some(view) = self.view.as_ref().filter(|_| self.directs(before) && self.directs(after)) else { return false };
        self.look(view, sides[1]).cuts(&self.look(view, sides[0]))
    }

    /// What plays after `from` to come through these beats, with a bridge wherever two of them do not end and begin alike. A cut needs
    /// none: nobody sees that somebody sits otherwise in another shot.
    pub fn legs(&self, from: Option<usize>, through: &[usize]) -> Vec<Leg> {
        let (mut out, mut from) = (Vec::new(), from);
        for (index, &beat) in through.iter().enumerate() {
            let bridge = self.file.bridges.iter().find(|bridge| Some(bridge.from) == from && bridge.to == beat);
            if let Some(bridge) = bridge.filter(|it| !self.cuts(it.from, it.to)) {
                out.push(Leg { frames: bridge.start..bridge.end, again: None, runs_on: false, beat: None });
            }
            let row = &self.file.beats[beat];
            // A cue only repeats while the story stands still at it, and that is always the last one.
            let waits = row.kind == Kind::Choice || index + 1 == through.len();
            out.push(Leg { frames: row.from..row.until, again: row.again.filter(|_| waits), runs_on: row.runs_on, beat: Some(beat) });
            from = Some(beat);
        }
        out
    }

    /// What everybody wears at a second, for whoever came through the beats of `played` to the one that plays now. A change
    /// belongs to its beat, so somebody who came another way still wears it. Without a story to ask, `played` is [`Plan::way`].
    pub fn worn(&self, played: &[usize], second: f64) -> Vec<Worn<'_>> {
        let (here, frame) = (self.beat_at(second), second * self.fps());
        let mut out: Vec<Worn> = Vec::new();
        for row in &self.file.wears {
            if !out.iter().any(|worn| worn.who == row.who && worn.switch == row.switch) {
                out.push(Worn { who: &row.who, switch: &row.switch, state: None });
            }
        }
        for beat in played.iter().copied().filter(|beat| Some(*beat) != here).chain(here) {
            for row in self.file.wears.iter().filter(|row| row.beat == self.file.beats[beat].id && (Some(beat) != here || frame >= row.at)) {
                if let Some(worn) = out.iter_mut().find(|worn| worn.who == row.who && worn.switch == row.switch) {
                    worn.state = Some(&row.state);
                }
            }
        }
        out
    }

    /// When each word of a line begins, for subtitles that come in pieces. None for a line that nobody listened to.
    pub fn words(&self, line: &str) -> Option<&[f32]> {
        self.file.words.get(line).map(Vec::as_slice)
    }

    /// A second inside each line, choice and cue.
    pub fn moments(&self) -> Vec<f64> {
        self.file.beats.iter().map(|it| f64::from(it.from + (it.until - it.from) / 2) / self.fps()).collect()
    }

    /// The outfits that somebody changes into on any way through the scene, as they are named in the rows of `outfit`.
    pub fn outfits(&self, who: &str) -> Vec<&str> {
        let mut out: Vec<&str> = self.file.wears.iter().filter(|row| row.who == who && row.switch == OUTFIT).map(|row| row.state.as_str()).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether a thing is only there for somebody who came by where it was put down. Then `worn` says so, and it lies in its
    /// place all the time.
    pub fn waits(&self, thing: usize) -> bool {
        self.props[thing].row.waits
    }

    /// The place the scene is in, as in `BuildData/Places`. A bridge is where it leads to, because it only lies behind everything in the strip.
    pub fn place_at(&self, second: f64) -> &str {
        let frame = second * self.fps();
        let bridge = self.file.bridges.iter().find(|it| (f64::from(it.start)..f64::from(it.end)).contains(&frame));
        let frame = bridge.map_or(frame, |it| f64::from(self.file.beats[it.to].from));
        self.file.goes.iter().filter(|row| row.at <= frame).max_by(|a, b| a.at.total_cmp(&b.at)).map_or(&self.file.place, |row| &row.to)
    }

    /// Every place it goes through, the one where it begins first.
    pub fn places(&self) -> Vec<String> {
        let mut out = vec![self.file.place.clone()];
        for row in &self.file.goes {
            if !out.contains(&row.to) {
                out.push(row.to.clone());
            }
        }
        out
    }

    /// How far a directed view has gone to black at the end of the story, from 0 to 1.
    pub fn dark(&self, second: f64) -> f32 {
        let (frame, black) = (second * self.fps(), self.file.ends_black);
        let last = self.file.beats.iter().find(|beat| beat.ends && (f64::from(beat.from)..=f64::from(beat.until)).contains(&frame));
        last.filter(|_| black > 0.0).map_or(0.0, |beat| smooth(1.0 - (f64::from(beat.until) - frame - 2.0) / self.fps() / black) as f32)
    }
}
