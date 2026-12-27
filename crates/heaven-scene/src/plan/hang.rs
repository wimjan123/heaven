//! Things that hang on somebody, such as a pen in a hand, and hands that are at something. The planner already puts all of that where it
//! has to be, and this is for whoever moves that body afterwards.

use std::ops::Range;

use heaven_anim::{FINGERS, LEFT, RIGHT};

/// Seconds in which an arm comes to where its hand has something, and leaves that again.
const TAKE: f64 = 0.35;

/// A thing that goes where a bone of somebody goes.
pub(super) struct Hang {
    /// In the order of [`super::Plan::things`].
    pub thing: usize,
    /// In the order of the cast.
    pub who: usize,
    pub bone: String,
}

/// When a hand has something or touches something.
pub(super) struct Taken {
    pub who: usize,
    pub side: usize,
    /// In frames.
    when: Vec<Range<f64>>,
}

/// The arm that a hand or a finger belongs to.
fn side(bone: &str) -> Option<usize> {
    let (stem, side) = bone.rsplit_once('_')?;
    let own = stem == "hand" || FINGERS.iter().any(|finger| stem.starts_with(finger));
    let side = match side {
        "l" => LEFT,
        "r" => RIGHT,
        _ => return None,
    };
    own.then_some(side)
}

impl Taken {
    /// None for a bone that is no part of a hand.
    pub fn new(who: usize, bone: &str, when: Vec<Range<f64>>) -> Option<Self> {
        Some(Self { who, side: side(bone)?, when })
    }

    /// How far the hand is there, from 0 to 1. All the way as long as it has it.
    pub fn much(&self, frame: f64, fps: f64) -> f32 {
        let far = self.when.iter().map(|it| (it.start - frame).max(frame - it.end).max(0.0)).fold(f64::INFINITY, f64::min);
        let much = (1.0 - far / (TAKE * fps)).clamp(0.0, 1.0) as f32;
        much * much * (3.0 - 2.0 * much)
    }
}

/// The stretches of frames in which something is so, out of what each frame says.
pub(super) fn stretches(frames: impl Iterator<Item = bool>) -> Vec<Range<f64>> {
    let mut out: Vec<Range<f64>> = Vec::new();
    for (frame, _) in frames.enumerate().filter(|it| it.1) {
        let frame = frame as f64;
        match out.last_mut() {
            Some(last) if last.end == frame => last.end = frame + 1.0,
            _ => out.push(frame..frame + 1.0),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_is_there_before_it_has_something() {
        let pen = Taken::new(0, "hand_r", stretches((0..90).map(|it| (30..60).contains(&it)))).unwrap();
        assert_eq!(pen.side, RIGHT);
        assert!([30.0, 45.0, 59.9].iter().all(|it| pen.much(*it, 30.0) == 1.0), "it has it");
        assert!([10.0, 75.0].iter().all(|it| pen.much(*it, 30.0) == 0.0), "long before and after");
        let steps: Vec<f32> = (0..90).map(|it| pen.much(f64::from(it), 30.0)).collect();
        assert!(steps.windows(2).all(|it| (it[1] - it[0]).abs() < 0.2), "and nothing jumps: {steps:?}");
        assert_eq!(["index_02_l", "foot_r", "head", "thigh_l"].map(side), [Some(LEFT), None, None, None]);
    }
}
