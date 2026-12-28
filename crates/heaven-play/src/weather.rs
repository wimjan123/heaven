//! What a game itself lets fall from the sky, hang in the air and stick to the glass before somebody's eyes. The play layer knows which
//! weather a scene asks for, and draws none of it.

use anyhow::Result;
use heaven_gpu::Gpu;
use heaven_render::{Frame, Renderer};
use heaven_scene::{Climate, tracks::Settles};

/// The picture that is about to be drawn.
pub struct Now<'a> {
    /// The hour and the weather, or nothing for a scene that asks for none.
    pub climate: Option<&'a Climate>,
    /// The place has a sky of its own already, with its haze.
    pub has_sky: bool,
    /// How much open sky there is over the eyes, from 0 in a room to 1.
    pub open: f32,
    /// How much of the wind gets there past the walls before it, from 0.2 to 1.
    pub lee: f32,
    /// What the one whose eyes these are wears, such as `down` for `visor`.
    pub wears: &'a dyn Fn(&str) -> Option<String>,
    pub seconds: f64,
    /// Seconds since the last picture.
    pub passed: f32,
    pub cut: bool,
}

pub trait Weathers: Send {
    /// What this weather does to soft ground from now on, in metres an hour: whether marks in it fill, or melt. It holds for all places at once, and a
    /// roof keeps out what falls. It is asked for every picture. None leaves it to `game.traces.weather`, which is dry until somebody says
    /// otherwise, so ground stays as it is for a game that knows nothing of this.
    fn settles(&self, _climate: Option<&Climate>) -> Option<Settles> {
        None
    }

    /// Adds to a picture. Its camera, its lamps and its light are there already, and its words are empty.
    fn fill(&mut self, now: &Now, gpu: &mut Gpu, renderer: &mut Renderer, frame: &mut Frame) -> Result<()>;
}
