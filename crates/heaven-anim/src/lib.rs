//! Bones, faces, cloth and hair in motion. Plain numbers in and out: no files and no card.

#![forbid(unsafe_code)]

pub mod anatomy;
pub mod bed;
pub mod clasp;
pub mod clear;
pub mod cloth;
pub mod contact;
pub mod grasp;
pub mod hair;
pub mod handling;
pub mod hinge;
pub mod hold;
mod human;
pub mod keep;
pub mod life;
mod limb;
pub mod lips;
pub mod mannequin;
pub mod mass;
mod measure;
mod motion;
pub mod mount;
pub mod muscle;
pub mod own;
mod place;
pub mod prop;
pub mod repair;
pub mod retarget;
mod rig;
mod roles;
pub mod seat;
pub mod shell;
pub mod sink;
mod skeleton;
pub mod spacetime;
mod stroll;
pub mod swing;
mod take;
pub mod walk;
pub mod watched;
pub mod whole;

pub use human::{AHEAD, FINGERS, Human, LEFT, RIGHT, heading};
pub use limb::Limb;
pub use mass::{BodyMass, Segment};
pub use measure::{Report, measure, measure_with_mass};
pub use motion::{Motion, between};
pub use muscle::{MuscleLayer, MuscleProfile, physicalize};
pub use place::Place;
pub use rig::{Controls, Rig, Work};
pub use roles::{Part, Roles};
pub use shell::Shell;
pub use skeleton::{Binding, Follow, Pose, Posed, Skeleton, Socket};
pub use stroll::Stroll;
pub use take::{Take, Touch};
pub use watched::{Fingers, Watched};
