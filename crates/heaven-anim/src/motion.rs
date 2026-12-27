use crate::Place;
use glam::{Quat, Vec3};

/// Recorded motion as it lies in memory: all frames of bone 0 first.
#[derive(Clone, Copy, Debug)]
pub struct Motion<'a> {
    pub fps: f32,
    pub frames: usize,
    pub places: &'a [[f32; 3]],
    pub turns: &'a [[f32; 4]],
    pub scales: &'a [[f32; 3]],
}

impl Motion<'_> {
    pub fn seconds(&self) -> f32 {
        self.frames.saturating_sub(1) as f32 / self.fps
    }

    /// One bone at a second. Before the beginning and behind the end the motion stands still.
    pub fn at(&self, bone: usize, second: f32) -> Place {
        let (first, next, share) = between(f64::from(second * self.fps), self.frames);
        let row = |frame: usize| {
            let row = bone * self.frames + frame;
            Place { at: Vec3::from(self.places[row]), turn: Quat::from_array(self.turns[row]), scale: Vec3::from(self.scales[row]) }
        };
        row(first).blend(&row(next), share)
    }
}

/// The two rows a moment lies between, and how far it is on the way to the second.
pub fn between(frame: f64, rows: usize) -> (usize, usize, f32) {
    let last = rows.saturating_sub(1);
    let frame = frame.clamp(0.0, last as f64);
    let first = frame as usize;
    (first, (first + 1).min(last), (frame - first as f64) as f32)
}
