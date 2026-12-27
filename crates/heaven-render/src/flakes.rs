//! Snow in the air. shaders/flakes.slang draws it over the settled picture and under the lens.

use glam::{Vec3, Vec4};

use crate::frame::Camera;

/// As many as the wind goes around, in shaders/flakes.slang as well.
pub const PEOPLE: usize = 6;

/// A field of flakes that whirl past, wherever the sky is open. A storm has several: far ones, near ones and what streams over the ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Flakes {
    /// Metres a second, the wind of this moment included.
    pub fall: Vec3,
    /// The middle and the size of the box that they repeat in, in metres. It moves along with the eye.
    pub middle: Vec3,
    pub size: Vec3,
    /// How far all of them went through that box so far, without whole rounds of a hundred boxes.
    pub went: Vec3,
    /// Metres a second of the eye itself.
    pub eye: Vec3,
    /// Flakes in a cubic metre.
    pub many: f32,
    /// Metres across, the smallest and the largest.
    pub wide: [f32; 2],
    /// How far the wind throws one about, in metres, and how much they come in clouds, from 0 to 1.
    pub swirl: f32,
    pub gusts: f32,
    /// How thick those clouds are at this moment, from 0 in a lull to 1 in the hardest gust.
    pub thick: f32,
    /// Seconds in which a flake draws its smear, and how many metres that is at most.
    pub shutter: f32,
    pub longest: f32,
    pub color: Vec3,
    /// Whom the wind goes around: the middle, the height of the feet, and how wide. No more than [`PEOPLE`].
    pub people: Vec<Vec4>,
}

impl Flakes {
    pub(crate) fn count(&self) -> u32 {
        (self.many * self.size.element_product()).clamp(0.0, 600_000.0) as u32
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Row {
    fall: [f32; 3],
    shutter: f32,
    eye: [f32; 3],
    swirl: f32,
    went: [f32; 3],
    gusts: f32,
    wide: [f32; 2],
    focus: f32,
    blur: f32,
    color: [f32; 3],
    longest: f32,
    middle: [f32; 3],
    thick: f32,
    size: [f32; 3],
    salt: u32,
    people: [[f32; 4]; PEOPLE],
}

impl Row {
    pub(crate) fn of(it: &Flakes, camera: &Camera, index: usize) -> Self {
        // Eyes keep no flake sharp that passes right before them either.
        let (fstop, focus) = camera.lens.map_or((3.5, 4.0), |it| (it.fstop.max(0.7), it.focus.max(0.1)));
        // In millimetres, on a sensor that is 36 wide.
        let long = 18.0 / (camera.width * 0.5).tan();
        let mut people = [[0.0; 4]; PEOPLE];
        for (slot, one) in people.iter_mut().zip(&it.people) {
            *slot = one.to_array();
        }
        Self {
            fall: it.fall.to_array(),
            shutter: it.shutter,
            eye: it.eye.to_array(),
            swirl: it.swirl,
            went: it.went.to_array(),
            gusts: it.gusts,
            wide: it.wide,
            focus,
            blur: long * long / (fstop * (focus * 1000.0 - long).max(1.0) * 36.0),
            color: it.color.to_array(),
            longest: it.longest,
            middle: it.middle.to_array(),
            thick: it.thick,
            size: it.size.to_array(),
            salt: index as u32 * 8,
            people,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_lens_blurs_less() {
        let it = Flakes {
            fall: Vec3::NEG_Z,
            middle: Vec3::ZERO,
            size: Vec3::new(18.0, 18.0, 9.0),
            went: Vec3::ZERO,
            eye: Vec3::ZERO,
            many: 10.0,
            wide: [0.002, 0.005],
            swirl: 0.1,
            gusts: 0.5,
            thick: 0.5,
            shutter: 0.002,
            longest: 0.04,
            color: Vec3::ONE,
            people: vec![Vec4::ONE; PEOPLE + 3],
        };
        let camera = |width: f32| Camera { width, ..Default::default() };
        assert!(Row::of(&it, &camera(1.4), 0).blur < Row::of(&it, &camera(0.7), 0).blur);
        assert_eq!(it.count(), 29160);
        assert_eq!(std::mem::size_of::<Row>(), 112 + PEOPLE * 16);
    }
}
