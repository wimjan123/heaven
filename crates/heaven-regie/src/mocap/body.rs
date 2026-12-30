//! A body as a camera finds it: made calm while it comes in, and read back out of a recording.

use std::{fs, path::Path};

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_scene::Watched;
use serde::Deserialize;

use super::web::Seen;

/// Points tremble, most of all in depth. Whoever stands still is held this calm, in Hz, and whoever moves faster less so, in Hz for each metre a
/// second, because a hand that comes late is worse than one that trembles.
const CALM: f32 = 1.2;
const FREE: f32 = 6.0;
/// The same for how fast a point is.
const SPEED: f32 = 1.5;
/// After so many seconds without a body it begins anew.
const NEW: f64 = 0.4;

impl Seen {
    pub fn watched(&self) -> Option<Watched> {
        Watched::seen(&self.world, |it| self.image.get(it).map_or(0.0, |it| it[2]))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Steady {
    last: Option<(f64, Watched, Vec<Vec3>)>,
}

impl Steady {
    pub fn step(&mut self, at: f64, new: Watched) -> Watched {
        let share = |hertz: f32, seconds: f32| 1.0 - (-std::f32::consts::TAU * hertz * seconds).exp();
        let (out, speeds) = match self.last.take().filter(|it| (1e-4..NEW).contains(&(at - it.0))) {
            None => (new, vec![Vec3::ZERO; new.points.len()]),
            Some((before, was, mut speeds)) => {
                let seconds = (at - before) as f32;
                let mut out = new;
                for ((point, was), speed) in out.points.iter_mut().zip(was.points).zip(&mut speeds) {
                    *speed = speed.lerp((*point - was) / seconds, share(SPEED, seconds));
                    *point = was.lerp(*point, share(CALM + FREE * speed.length(), seconds));
                }
                // One look that misses a leg does not make her sit down.
                out.sure = std::array::from_fn(|it| was.sure[it] + (new.sure[it] - was.sure[it]) * share(CALM * 2.0, seconds));
                (out, speeds)
            }
        };
        self.last = Some((at, out, speeds));
        out
    }
}

/// The body of a recording.
#[derive(Clone, Debug, Default)]
pub struct Moves(Vec<(f64, Watched)>);

impl Moves {
    pub fn read(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            frames: Vec<Seen>,
        }
        let file: File = serde_json::from_slice(&fs::read(path).with_context(|| path.display().to_string())?)?;
        let mut steady = Steady::default();
        Ok(Self(file.frames.iter().filter_map(|it| Some((it.at, steady.step(it.at, it.watched()?)))).collect()))
    }

    /// At a second of the recording. None where the camera saw nobody for a while.
    pub fn at(&self, second: f64) -> Option<Watched> {
        let next = self.0.partition_point(|it| it.0 <= second);
        let (from, to) = (next.checked_sub(1).and_then(|it| self.0.get(it)), self.0.get(next));
        match (from, to) {
            (Some(from), Some(to)) if to.0 - from.0 < NEW => Some(from.1.blend(&to.1, ((second - from.0) / (to.0 - from.0)) as f32)),
            _ => from.filter(|it| second - it.0 < NEW).or(to.filter(|it| it.0 - second < NEW)).map(|it| it.1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(x: f32) -> Watched {
        Watched { points: [Vec3::X * x; 33], sure: [1.0; 33] }
    }

    #[test]
    fn who_stands_still_is_calm_and_who_moves_is_in_time() {
        let mut steady = Steady::default();
        let still: Vec<f32> = (0..90).map(|it| steady.step(f64::from(it) / 30.0, body(if it % 2 == 0 { 0.01 } else { -0.01 })).points[0].x).collect();
        assert!(still[60..].iter().all(|it| it.abs() < 0.006), "{:?}", &still[60..70]);
        // A hand at 2 m/s is behind by less than 5 cm.
        let mut steady = Steady::default();
        let last = (0..60).map(|it| steady.step(f64::from(it) / 30.0, body(2.0 * it as f32 / 30.0)).points[0].x).last().unwrap();
        assert!((2.0 * 59.0 / 30.0 - last).abs() < 0.05, "{last}");
        // Somebody who comes back is there at once.
        assert_eq!(steady.step(9.0, body(-1.0)), body(-1.0));
    }

    #[test]
    fn a_recorded_body_lies_between_its_pictures() {
        let moves = Moves(vec![(0.0, body(0.0)), (0.1, body(1.0)), (2.0, body(5.0))]);
        assert!((moves.at(0.05).unwrap().points[0].x - 0.5).abs() < 1e-5);
        assert_eq!((moves.at(0.3), moves.at(1.0), moves.at(1.9)), (Some(body(1.0)), None, Some(body(5.0))));
        assert_eq!(Moves::default().at(0.0), None);
    }
}
