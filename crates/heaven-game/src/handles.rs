//! Things that the player looks at and works with his own hands, such as a letter or a radio. The game knows what they are and what is on
//! them. The play layer tells which cue is on, lets that cue last until he is done, and draws what is before his eyes.

use anyhow::Result;
use glam::{Affine3A, Vec2, Vec3};
use heaven_asset::Camera;
pub use heaven_scene::Holds;
use serde_json::Value;

use crate::ride::{Part, Spots};

/// The buttons in one picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressed {
    /// The button of the prompt is down.
    pub uses: bool,
    /// How far he turns what is before his eyes, in radians to the right and up.
    pub turn: Vec2,
}

/// Something that came of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Tells {
    /// A sound of BuildData/Sounds.json, at a point or in his own hands.
    Sounds { name: String, at: Option<Vec3> },
    /// Something that he knows from now on, for the choices of the text.
    Learns(String),
    /// He put a thing of the place somewhere else, by the name of its actor. It stays there when he goes away and comes back, and in a kept game.
    Moves { name: String, to: Affine3A },
}

pub trait Handles: Send {
    /// Another scene begins. What he had in his pockets stays there.
    fn enters(&mut self, scene: &str) -> Result<()>;

    /// A cue begins. True when it is about something that he does, and then it lasts until [`Handles::is_done`].
    fn begins(&mut self, cue: &str) -> bool;
    fn is_done(&self, cue: &str) -> bool;
    /// Whether a cue begins with a button, so that the scene waits for it.
    fn asks(&self, _cue: &str) -> bool {
        false
    }
    /// Whether he pressed it since the cue began.
    fn began(&self, _cue: &str) -> bool {
        true
    }
    /// The moment is over without it.
    fn ends(&mut self, cue: &str);

    /// He looks at something, so he does not walk, and the mouse turns that instead of his head.
    fn holds_him(&self) -> bool;
    /// What the button does here, in words, and how full it is when it has to be held.
    fn prompt(&self, eye: &Camera, spots: Spots) -> Option<(String, f32)>;
    /// Where he has to stand and what he has to look at for the next thing that he can do, for somebody who stands in for a player.
    fn wants(&self, spots: Spots) -> Option<(Vec3, Vec3)>;

    fn tick(&mut self, pressed: Pressed, eye: &Camera, seconds: f32, spots: Spots) -> Vec<Tells>;

    /// His view, which bends to what he looks at.
    fn view(&self, camera: Camera) -> Camera;
    /// What is before his eyes.
    fn drawn(&self, camera: &Camera) -> Vec<Part>;
    /// How his hands are round it, the left one first. `wears` says whether he has something on that goes with a state of a switch.
    fn hands(&self, _camera: &Camera, _wears: &dyn Fn(&str, &str) -> bool) -> [Option<Holds>; 2] {
        [None; 2]
    }

    fn save(&self) -> Value;
    fn load(&mut self, from: &Value) -> Result<()>;
}
