//! What touches what and how hard, as plain data. Whoever works out a fall or a step makes these, and ground that gives way, a sound
//! and a check on the physics all read the same list.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// The outline of what presses, on the ground seen from above.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Print {
    /// Half of how wide and how long it is, in metres.
    pub half: Vec2,
    /// Radians that its length is turned around the normal, from +Y towards -X.
    #[serde(default)]
    pub yaw: f32,
    /// Round at its ends like a heel, or with corners like a crate.
    #[serde(default)]
    pub oval: bool,
}

impl Print {
    /// Square metres.
    pub fn area(&self) -> f32 {
        let around = 4.0 * self.half.x * self.half.y;
        if self.oval { around * std::f32::consts::FRAC_PI_4 } else { around }
    }
}

/// One thing that presses on another for a moment.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    /// Seconds on the clock of the scene at which it begins, and how long it presses.
    pub from: f32,
    pub seconds: f32,
    /// The middle of the print where it begins, in the world. It ends at `at + slip`.
    pub at: Vec3,
    /// Out of what it presses on.
    pub normal: Vec3,
    /// What the thing gives to the ground in that time, in newton seconds. What presses goes against [`Contact::normal`].
    pub impulse: Vec3,
    pub print: Print,
    /// How far the print goes over the ground while it presses, in metres.
    #[serde(default)]
    pub slip: Vec3,
    /// Metres a second at which it came straight in, for a blow, and 0 for what already lay or stood there. Without it nobody knows, and
    /// ground has to guess how heavy the blow was.
    #[serde(default)]
    pub comes: Option<f32>,
    /// Who or what it was. The same for every contact of one thing.
    #[serde(default)]
    pub source: u32,
}

impl Contact {
    /// Newton seconds straight into the ground. Never less than nothing, because no ground pulls.
    pub fn presses(&self) -> f32 {
        (-self.impulse.dot(self.normal)).max(0.0)
    }

    pub fn until(&self) -> f32 {
        self.from + self.seconds
    }

    pub fn is_sane(&self) -> bool {
        self.from.is_finite()
            && self.seconds.is_finite()
            && self.seconds >= 0.0
            && self.at.is_finite()
            && self.normal.is_normalized()
            && self.impulse.is_finite()
            && self.slip.is_finite()
            && self.comes.is_none_or(|it| it.is_finite() && it >= 0.0)
            && self.print.half.is_finite()
            && self.print.half.min_element() > 0.0
            && self.print.yaw.is_finite()
    }
}
