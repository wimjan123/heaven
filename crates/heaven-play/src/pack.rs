//! What a packed game takes along: opens every scene the way somebody who plays does, while [`trail`] writes down which files that asks for.

use std::path::Path;

use anyhow::{Context, Result};
use heaven_asset::trail::{self, Trail};
use heaven_game::{StandIn, Story};
use heaven_gpu::Gpu;
use heaven_render::{Quality, Settle};

use crate::{Host, Shot, table::Table};

/// The files behind the scenes of a game.
pub struct Packed {
    pub trail: Trail,
    /// Whether this card has the network, so that its library goes along.
    pub network: bool,
}

/// Opens these scenes one after the other and draws every moment that has a name, and writes the compiled shaders into `shaders`.
/// `meshes` are things that only come when a player does something, such as what they take in their hands.
/// Nothing may have opened a file of the game before this.
pub fn pack(host: &Host, scenes: &[String], meshes: &[String], shaders: &Path) -> Result<Packed> {
    trail::listen();
    let first = scenes.first().context("a game without scenes")?;
    let shot = Shot { size: [640, 360], settle: Settle::Network(Quality::Quality), asked: false, sized: true, times: false, out: None };
    let mut table = Table::new(host, Gpu::new(None)?, shot, first, StandIn::default())?;
    for scene in scenes {
        if table.scene() != scene {
            table.enter(scene, Story::default(), 0.0).with_context(|| format!("opening {scene}"))?;
        }
        // The menu, the captions and what hangs before his eyes.
        table.draw(1.0 / 60.0, 1.0 / 60.0, None)?;
        let moments = table.moments()?;
        println!("{scene}, {moments} moments");
    }
    table.brings(meshes)?;
    let (gpu, renderer) = table.session.renderer()?;
    gpu.idle();
    renderer.pack(gpu, shaders)?;
    let network = renderer.has_network();
    Ok(Packed { trail: trail::heard(), network })
}
