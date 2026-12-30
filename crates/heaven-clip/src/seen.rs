//! A body out of the films of a recording, as `tools/mocap/solve.py` writes it: where its points are in each picture, and which foot stands.
//! It has no skeleton of its own. [`Watched`] lets the bones of somebody go the way that those points go.

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use heaven_anim::{Fingers, Human, LEFT, RIGHT, Take, Touch, Watched};
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    fps: f32,
    frames: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    at: f64,
    world: Vec<[f32; 3]>,
    #[serde(default)]
    hands: Vec<Vec<[f32; 3]>>,
    /// The middle of the hips in metres, with Z up from the ground.
    hips: Vec3,
    /// How sure it is that the heel and the ball of each foot stand.
    #[serde(default)]
    stands: [[f32; 2]; 2],
}

/// A body at every picture, evenly.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub fps: f32,
    /// The second of the recording at which each was.
    pub rows: Vec<(f64, Watched, Touch)>,
}

/// Whether this is such a file.
pub(crate) fn is(about: &serde_json::Value) -> bool {
    about["frames"][0]["world"].is_array()
}

/// How much lower the tip of a nose is for a live camera, for each metre that it is ahead of the ears.
const NOSE: f32 = 0.25;
/// The heels and toes, whose lowest is where a body begins.
const SOLES: std::ops::Range<usize> = 29..33;

impl Seen {
    pub fn read(text: &[u8]) -> Result<Self> {
        Self::of(serde_json::from_slice(text)?)
    }

    pub(crate) fn of(about: serde_json::Value) -> Result<Self> {
        let file: File = serde_json::from_value(about)?;
        ensure!(file.fps.is_finite() && file.fps > 0.0 && !file.frames.is_empty(), "no body in it");
        let first = file.frames[0].hips.truncate();
        let mut rows =
            file.frames.iter().enumerate().map(|(index, row)| row.watched(first).with_context(|| format!("picture {index}"))).collect::<Result<Vec<_>>>()?;
        // Nobody's legs grow while he walks.
        let mut legs: Vec<f32> = rows.iter().map(|it| it.1.leg()).collect();
        let half = legs.len() / 2;
        let leg = *legs.select_nth_unstable_by(half, f32::total_cmp).1;
        ensure!(leg.is_finite() && leg > 0.1, "no legs");
        for (_, body, _) in &mut rows {
            (body.at, body.off) = (body.at.map(|it| it / leg), body.off.map(|it| it / leg));
        }
        Ok(Self { fps: file.fps, rows })
    }

    /// The same on somebody, who begins where the axes do and looks where the first camera is.
    pub fn take(&self, human: &Human) -> Take {
        let poses = self.rows.iter().map(|(_, body, _)| {
            let mut pose = human.skeleton.rest();
            body.lay(human, &mut pose, None);
            pose
        });
        let mut out = Take::new(Arc::clone(&human.skeleton), self.fps, poses.collect());
        out.touches = self.rows.iter().map(|it| it.2).collect();
        out
    }
}

impl Row {
    /// Still in metres.
    fn watched(&self, first: Vec2) -> Result<(f64, Watched, Touch)> {
        let mut out = Watched::seen(&self.world, |_| 1.0).context("not the 33 points of a body")?;
        // This finder has the tip of a nose as high as the ears, and the one for a live camera has it lower.
        out.points[0].z -= NOSE * (out.points[0] - (out.points[7] + out.points[8]) / 2.0).truncate().length();
        ensure!(self.hips.is_finite() && self.at.is_finite(), "a place that is no number");
        out.hands = std::array::from_fn(|side| Fingers::seen(self.hands.get(side)?));
        out.at = Some((self.hips.truncate() - first).extend(0.0));
        // The points count from the hips and have Y down.
        let low = self.world[SOLES].iter().map(|it| self.hips.z - it[1]).fold(f32::INFINITY, f32::min);
        out.off = Some(low.max(0.0));
        // Flat is a foot of which both ends stand.
        out.stands = self.stands.map(|it| it[0].min(it[1]));
        let mut touch = Touch::NONE;
        for side in [LEFT, RIGHT] {
            for (sure, what) in self.stands[side].into_iter().zip([Touch::HEEL[side], Touch::BALL[side]]) {
                if sure >= 0.5 {
                    touch = touch.with(what);
                }
            }
        }
        // Somebody of whom a foot stands is on the ground, however little is missing.
        if touch != Touch::NONE {
            out.off = Some(0.0);
        }
        Ok((self.at, out, touch))
    }
}

#[cfg(test)]
mod tests {
    use heaven_anim::mannequin;
    use serde_json::json;

    use super::*;

    /// Somebody upright who looks into the camera, with the hips here and one foot up so much.
    fn row(at: f64, hips: Vec3, up: f32) -> serde_json::Value {
        let mut world = vec![[0.0_f32; 3]; 33];
        let mut put = |point: usize, x: f32, y: f32, z: f32| {
            world[point] = [x, y, z];
            world[point + 1] = [-x, y, z];
        };
        put(7, 0.07, -0.65, 0.0);
        put(11, 0.18, -0.5, 0.0);
        put(13, 0.2, -0.22, 0.0);
        put(15, 0.2, 0.03, 0.0);
        put(17, 0.2, 0.12, 0.03);
        put(19, 0.2, 0.12, -0.03);
        put(23, 0.1, 0.0, 0.0);
        put(25, 0.1, 0.42, 0.0);
        put(27, 0.1, 0.84, 0.0);
        put(29, 0.1, 0.9, 0.04);
        put(31, 0.1, 0.9, -0.12);
        world[0] = [0.0, -0.63, -0.1];
        for point in [27, 29, 31] {
            world[point][1] -= up;
        }
        let stands = [up == 0.0, hips.z < 0.95].map(|it| [if it { 1.0_f32 } else { 0.0 }; 2]);
        json!({ "at": at, "world": world, "hands": [], "hips": hips.to_array(), "stands": stands })
    }

    #[test]
    fn a_solved_body_is_a_clip_with_its_steps_and_its_jumps() {
        // In two of the three the left foot is pulled up, which these points show as a shorter shin.
        const LEG: f32 = 0.79;
        let human = mannequin::human();
        let frames = [row(0.0, Vec3::new(1.0, 3.0, 0.9), 0.0), row(0.1, Vec3::new(1.0, 2.6, 0.9), 0.1), row(0.2, Vec3::new(1.0, 2.6, 1.1), 0.1)];
        let about = json!({ "about": "", "fps": 10.0, "cameras": [], "frames": frames });
        assert!(is(&about) && !is(&json!({ "bones": [] })) && !is(&json!({ "frames": 3 })));
        let seen = Seen::of(about).unwrap();
        let take = seen.take(&human);
        let hips: Vec<Vec3> = take.poses.iter().map(|it| human.hips(&human.place(it))).collect();
        // To the camera is where she looks.
        let went = hips[1] - hips[0];
        assert!((went.y + 0.4 / LEG * human.leg_length()).abs() < 0.01 && went.x.abs() < 1e-3, "{went}");
        assert!((hips[2].z - hips[1].z - 0.2 / LEG * human.leg_length()).abs() < 0.02, "{hips:?}");
        let both = Touch::HEEL[RIGHT].with(Touch::BALL[RIGHT]);
        assert_eq!(take.touches, [both.with(Touch::HEEL[LEFT]).with(Touch::BALL[LEFT]), both, Touch::NONE]);
        assert!(Seen::of(json!({ "fps": 10.0, "frames": [{ "at": 0.0, "world": [[0.0, 0.0, 0.0]], "hips": [0.0, 0.0, 0.0] }] })).is_err());
    }
}
