//! A clip as it plays in a scene: from the second it begins, as long as it lasts, on the way and the footprints of the staging.
//! The input uses Unreal coordinates in centimetres.

use anyhow::{Result, ensure};
use glam::Vec3;
use heaven_anim::{Human, LEFT, Place, RIGHT, Take, repair};
use heaven_bake::axes;
use serde::Deserialize;

/// Pictures a second of a plan, and of the faces in it.
const BODY: f32 = 30.0;
const FACE: f32 = 60.0;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Laid {
    /// Second of the clip.
    from: f32,
    seconds: f32,
    #[serde(rename = "loop")]
    again: bool,
    /// Where the root is in every frame: a place and a turn. Without it only the turns of the bones count.
    #[serde(default)]
    way: Vec<[f32; 7]>,
    /// How the staging has the left and the right foot where this begins and where it ends.
    #[serde(default)]
    feet: Option<[[[f32; 7]; 2]; 2]>,
    /// Centimetres that her shoes lift her.
    #[serde(default)]
    lift: f32,
}

fn place([x, y, z, a, b, c, d]: [f32; 7]) -> Place {
    Place::new(axes::point([x, y, z]), axes::turn([a, b, c, d]).normalize())
}

impl Laid {
    pub fn lay(&self, take: &Take, human: &Human) -> Result<Take> {
        let body = take.moved[usize::from(human.pelvis)];
        let fps = if body { BODY } else { FACE };
        let count = (self.seconds * fps).round() as usize + 1;
        let long = take.seconds();
        let second = |frame: usize| {
            let at = self.from + frame as f32 / fps;
            if self.again && long > 0.0 { at.rem_euclid(long) } else { at.min(long) }
        };
        let mut out = take.at_times(&(0..count).map(second).collect::<Vec<_>>(), fps);
        if self.way.is_empty() || !body {
            return Ok(out);
        }
        ensure!(self.way.len() == count, "the way has {} frames, and the take {count}", self.way.len());
        let floor = place(self.way[0]).at.z;
        let lift = self.lift * axes::UNIT;
        for (pose, row) in out.poses.iter_mut().zip(&self.way) {
            let root = place(*row);
            *pose.bone(human.root) = Place::new(root.at.with_z(0.0), root.turn);
        }
        // The soles of the staging, without the heels and the height of her floor.
        let soles = |foot: [f32; 7], side: usize| {
            let (foot, still) = (place(foot), human.still.bone(human.leg[side].end));
            let own = foot.turn * still.turn.conjugate();
            [Vec3::new(still.at.x, still.at.y, 0.0), human.still.bone(human.ball[side]).at]
                .map(|point| foot.at - Vec3::Z * (floor + lift) + own * (point - still.at))
        };
        let prints = self.feet.map(|ends| ends.map(|feet| [soles(feet[LEFT], LEFT), soles(feet[RIGHT], RIGHT)]));
        repair::plant_on(&mut out, human, prints);
        repair::in_shoes(&mut out, human, lift, |_| 0.0);
        for (pose, row) in out.poses.iter_mut().zip(&self.way) {
            pose.bone(human.root).at.z += place(*row).at.z;
        }
        Ok(out)
    }
}
