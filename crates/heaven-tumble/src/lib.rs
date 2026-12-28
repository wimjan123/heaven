//! A loose thing that falls, tips over, slides and comes to rest, on top of [Rapier](https://rapier.rs). Plain numbers in and out: it knows
//! what a thing weighs and how large it is, and neither its name nor who minds it.
//!
//! [`fall`] works out one fall on its own, stiff or limp, that can end exactly where a scene needs it. The ground is solid because its
//! triangles are, and only the ones around something that moves are looked at ([`cells`]).

#![forbid(unsafe_code)]

mod cells;
mod fall;
mod hull;
mod material;
mod press;
mod run;
mod soft;
mod solid;
mod world;

use glam::{Quat, Vec3};

pub use fall::{Assist, Drop, Fall, Rest, TooFar, fall};
pub use hull::About;
pub use material::Material;
pub use soft::{Penetrator, PlantFault, PlantVerdict, SoftGround, allowed_soft_depth, check_plant};
pub use solid::{Solids, Triangle};
pub use world::{
    BodyHit, BodySpec, Capsule, StabilityVerdict, Support, SurfaceMeasure, WorldResult, check_capsules, check_stability, measure_decor, simulate, solve_toss,
};

/// Where something is and how it is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lay {
    pub at: Vec3,
    pub turn: Quat,
}

impl Lay {
    pub fn new(at: Vec3, turn: Quat) -> Self {
        Self { at, turn }
    }

    pub fn point(&self, at: Vec3) -> Vec3 {
        self.at + self.turn * at
    }

    /// Where it is when it was against `other`.
    pub fn within(&self, other: &Self) -> Self {
        Self { at: other.point(self.at), turn: (other.turn * self.turn).normalize() }
    }

    /// The same way back.
    pub fn inverse(&self) -> Self {
        let turn = self.turn.inverse();
        Self { at: turn * -self.at, turn }
    }

    /// The turn from here to another one on its own axes, as an axis times an angle. Also exact when that is nearly nothing.
    pub(crate) fn turned(&self, other: &Self) -> Vec3 {
        let between = self.turn.inverse() * other.turn;
        let long = between.xyz().length();
        if long < 1e-12 { Vec3::ZERO } else { between.xyz() * (2.0 * long.atan2(between.w.abs()) * between.w.signum() / long) }
    }

    pub(crate) fn mix(&self, other: &Self, share: f32) -> Self {
        Self { at: self.at.lerp(other.at, share), turn: self.turn.slerp(other.turn, share) }
    }
}
