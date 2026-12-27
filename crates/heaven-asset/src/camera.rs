//! Camera, lamp, and ripple data shared across scene, gameplay, and rendering without pulling in the GPU crate.

use glam::{Quat, Vec2, Vec3};

/// X right, Y ahead and Z up when `turn` does nothing.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: Vec3,
    pub turn: Quat,
    /// Radians from the left to the right edge.
    pub width: f32,
    /// None keeps everything sharp.
    pub lens: Option<Lens>,
}

/// A lens in front of a sensor 36 mm wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub fstop: f32,
    /// Metres to what is sharp.
    pub focus: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { eye: Vec3::ZERO, turn: Quat::IDENTITY, width: 1.2, lens: None }
    }
}

impl Camera {
    pub fn looking(eye: Vec3, at: Vec3, width: f32) -> Self {
        let ahead = (at - eye).normalize_or(Vec3::Y);
        let right = ahead.cross(Vec3::Z).normalize_or(Vec3::X);
        Self { eye, turn: Quat::from_mat3(&glam::Mat3::from_cols(right, ahead, right.cross(ahead))).normalize(), width, lens: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LampKind {
    /// Shines all around.
    Sphere,
    /// Half of its opening in radians, where it begins to fade and where it is dark.
    Spot { inner: f32, outer: f32 },
    /// A lit rectangle that shines to one side. `across` runs from its middle to its right edge and `up` to its top.
    Panel { across: Vec3, up: Vec3 },
    /// So far away that every ray runs the same way. `radius` is half of its size in the sky, in radians.
    Sun,
}

#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub kind: LampKind,
    pub at: Vec3,
    /// Which way a spot or a sun shines.
    pub ahead: Vec3,
    /// Candela for each colour, or lux for a sun.
    pub power: Vec3,
    /// How large the bulb is. Larger gives softer shadows.
    pub radius: f32,
    /// Beyond this it gives nothing.
    pub reach: f32,
    pub shadow: bool,
    /// It leaves the place alone and only shines on things that are `person`.
    pub people_only: bool,
    /// How much of it shows in shiny things. 1 for a real lamp, and 0 for one that only stands in for other light.
    pub mirrored: f32,
    /// What stands closer to it than this many metres throws no shadow of it: the lampshade or the screen that it sits in.
    pub housing: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ripples {
    /// The first square in metres of the world, how large each is and how many there are along a side.
    pub first: Vec2,
    pub cell: f32,
    pub many: u32,
    /// The height of still water.
    pub water: f32,
    /// Metres over that, and how much foam there is, from 0 to 1. Row by row along Y.
    pub cells: Vec<[f32; 2]>,
}
