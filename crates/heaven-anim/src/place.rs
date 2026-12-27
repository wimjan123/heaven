use glam::{Affine3A, Quat, Vec3};

/// Where something is against its parent: scaled first, then turned, then moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: Vec3,
    pub turn: Quat,
    pub scale: Vec3,
}

impl Place {
    pub const HERE: Self = Self { at: Vec3::ZERO, turn: Quat::IDENTITY, scale: Vec3::ONE };

    pub const fn new(at: Vec3, turn: Quat) -> Self {
        Self { at, turn, scale: Vec3::ONE }
    }

    /// This place inside another one. Scales multiply along their own axes and never shear, which is how Unreal stacks bones.
    pub fn within(self, parent: &Self) -> Self {
        Self { at: parent.point(self.at), turn: parent.turn * self.turn, scale: parent.scale * self.scale }
    }

    /// A point that hangs on this place.
    pub fn point(&self, at: Vec3) -> Vec3 {
        self.at + self.turn * (self.scale * at)
    }

    /// The other way around: `a.within(b).against(b)` is `a`.
    pub fn against(self, parent: &Self) -> Self {
        let back = parent.turn.conjugate();
        Self { at: back * (self.at - parent.at) / parent.scale, turn: back * self.turn, scale: self.scale / parent.scale }
    }

    /// From here to `to`, along the short way around. Between two frames of motion this is as good as a slerp.
    pub fn blend(self, to: &Self, share: f32) -> Self {
        Self { at: self.at.lerp(to.at, share), turn: self.turn.lerp(to.turn, share), scale: self.scale.lerp(to.scale, share) }
    }

    pub fn matrix(&self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(self.scale, self.turn, self.at)
    }
}

impl Default for Place {
    fn default() -> Self {
        Self::HERE
    }
}
