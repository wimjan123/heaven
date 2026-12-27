//! From Unreal's axes to ours, in one place.
//!
//! Unreal has centimetres, X forward, Y to the right and Z up, so it is left-handed. We have metres with X forward, Y to the
//! left and Z up, right-handed like Blender. Only Y turns around, which makes the change a mirror. Mirroring
//! twice gives back what went in, so the same functions go both ways except for the unit.

use glam::{Affine3A, Quat, Vec3};
use heaven_asset::raw;

/// Metres in one of Unreal's units.
pub const UNIT: f32 = 0.01;

/// The axes that a raw mesh is in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum From {
    Unreal,
    /// Ours already, out of Blender.
    Engine,
}

impl From {
    pub fn read(name: &str) -> Self {
        if name == "engine" { Self::Engine } else { Self::Unreal }
    }

    pub fn point(self, at: [f32; 3]) -> Vec3 {
        if self == Self::Engine { at.into() } else { point(at) }
    }

    pub fn way(self, along: [f32; 3]) -> Vec3 {
        if self == Self::Engine { along.into() } else { way(along) }
    }

    pub fn tangent(self, along: [f32; 4]) -> [f32; 4] {
        if self == Self::Engine { along } else { tangent(along) }
    }
}

/// A place in centimetres.
pub fn point(at: [f32; 3]) -> Vec3 {
    way(at) * UNIT
}

/// A direction, a normal, or anything else without a unit.
pub fn way([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, -y, z)
}

/// A mirror keeps the axis that lies in it and turns the other two around, with the sense of the turn.
pub fn turn([x, y, z, w]: [f32; 4]) -> Quat {
    Quat::from_xyzw(-x, y, -z, w)
}

/// A tangent carries the sign of its bitangent, and a mirror flips that.
pub fn tangent([x, y, z, sign]: [f32; 4]) -> [f32; 4] {
    [x, -y, z, -sign]
}

/// Position, rotation and scale of a bone, a socket or a component.
pub fn place(place: &raw::Place) -> (Vec3, Quat, Vec3) {
    (point(place.at), turn(place.turn).normalize(), Vec3::from(place.scale))
}

/// The same as one matrix.
pub fn whole(from: &raw::Place) -> Affine3A {
    let (at, turn, scale) = place(from);
    Affine3A::from_scale_rotation_translation(scale, turn, at)
}

/// The front of a triangle is where its corners run the other way around after a mirror.
pub fn triangle([a, b, c]: [u32; 3]) -> [u32; 3] {
    [a, c, b]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_and_mirroring_go_in_any_order() {
        let q = Quat::from_xyzw(0.1, -0.4, 0.3, 0.86).normalize();
        let at = [12.0, -30.0, 170.0];
        let first = point((q * Vec3::from(at)).to_array());
        assert!(first.distance(turn(q.to_array()) * point(at)) < 1e-6);
    }

    #[test]
    fn right_becomes_left_and_centimetres_become_metres() {
        assert_eq!(point([100.0, 50.0, 200.0]), Vec3::new(1.0, -0.5, 2.0));
    }
}
