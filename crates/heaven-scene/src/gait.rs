//! How somebody stands, turns and walks when no scene moves her: one take cut in pieces, as tools/scene/gait.py makes it.

use anyhow::{Context, Result};
use glam::{Quat, Vec3};
use heaven_anim::AHEAD;
use heaven_bake::Store;
use serde_json::Value;

use crate::atlas::Lies;

/// A stretch of the take in frames, from one up to another.
pub type Span = [u32; 2];

/// A turn on the spot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// Radians to the left.
    pub yaw: f32,
    pub span: Span,
}

#[derive(Clone, Debug, Default)]
pub struct Gait {
    pub who: String,
    pub fps: f64,
    /// She stands, and that repeats.
    pub stand: Span,
    /// She sets off.
    pub set: Span,
    /// Where each round of steps begins. The last one ends where the stop begins.
    pub rounds: Vec<u32>,
    pub stop: Span,
    pub turns: Vec<Turn>,
    /// The frames in which each foot stands, the left one first.
    pub down: [Vec<Span>; 2],
    /// What her shoes sound like, by the floor they land on.
    pub shoes: Vec<(String, Vec<String>)>,
    /// Where she is in every frame. She walks along +Y.
    pub way: Vec<Lies>,
}

fn whole(from: &Value) -> u32 {
    from.as_f64().unwrap_or(0.0) as u32
}

fn number(from: &Value, otherwise: f32) -> f32 {
    from.as_f64().map_or(otherwise, |it| it as f32)
}

fn span(from: &Value) -> Span {
    [whole(&from["X"]), whole(&from["Y"])]
}

fn spans(from: &Value) -> Vec<Span> {
    from.as_array().into_iter().flatten().map(span).collect()
}

/// Which way somebody faces whose root is turned like this.
pub fn faces(root: Quat) -> f32 {
    let ahead = root * AHEAD;
    (-ahead.x).atan2(ahead.y)
}

impl Gait {
    pub fn open(store: &Store, who: &str) -> Result<Self> {
        let file: Value = store.raw(&format!("/Game/Scenes/Gait/{who}")).with_context(|| format!("{who} has no walk of her own"))?.header()?;
        // Unreal writes the properties of such an object as text.
        let about: Value = match &file["properties"] {
            Value::String(text) => serde_json::from_str(text)?,
            other => other.clone(),
        };
        let clip = about["Body"].as_str().unwrap_or_default();
        let take = store.clip(clip)?;
        let frames = take.track.frames as usize;
        let row = take.track.bones.iter().position(|it| it == "root").with_context(|| format!("{clip} does not move a root"))? * frames;
        let way = (row..row + frames).map(|at| Lies::new(Vec3::from(take.places()[at]), faces(Quat::from_array(take.turns()[at])))).collect();
        let turns = about["Turns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|it| Turn { yaw: -number(&it["Degrees"], 0.0).to_radians(), span: [whole(&it["In"]), whole(&it["Out"])] })
            .collect();
        let texts = |from: &Value| from.as_array().into_iter().flatten().filter_map(|it| it.as_str().map(str::to_owned)).collect::<Vec<_>>();
        let shoes =
            about["Shoes"].as_array().into_iter().flatten().map(|it| (it["Floor"].as_str().unwrap_or_default().to_owned(), texts(&it["Steps"]))).collect();
        Ok(Self {
            shoes,
            who: who.into(),
            fps: f64::from(number(&about["FrameRate"], 30.0)),
            stand: span(&about["Stand"]),
            set: span(&about["Set"]),
            rounds: about["Rounds"].as_array().into_iter().flatten().map(whole).collect(),
            stop: span(&about["Stop"]),
            turns,
            down: [spans(&about["Left"]), spans(&about["Right"])],
            way,
        })
    }

    pub fn seconds(&self, frame: u32) -> f64 {
        f64::from(frame) / self.fps
    }

    /// Where she is at a second of the take.
    pub fn root(&self, second: f64) -> Lies {
        let (first, next, share) = heaven_anim::between(second * self.fps, self.way.len());
        let (a, b) = (self.way[first], self.way[next]);
        let whole = std::f32::consts::TAU;
        let turn = (b.yaw - a.yaw + whole / 2.0).rem_euclid(whole) - whole / 2.0;
        Lies::new(a.at.lerp(b.at, share), a.yaw + turn * share)
    }

    /// How far a stretch of the take brings her.
    pub fn covers(&self, span: Span) -> f32 {
        self.root(self.seconds(span[1])).at.y - self.root(self.seconds(span[0])).at.y
    }

    /// Whether a foot stands at a second.
    pub fn stands(&self, side: usize, second: f64) -> bool {
        let frame = second * self.fps;
        self.down[side].iter().any(|[from, until]| frame >= f64::from(*from) && frame <= f64::from(*until))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_walks_ahead_and_turns_the_way_it_says() {
        let store = Store::new(&heaven_asset::home());
        for who in ["Cashier", "Walker", "Runner"] {
            let Ok(gait) = Gait::open(&store, who) else { continue };
            assert!(gait.covers([gait.rounds[0], gait.rounds[1]]) > 0.8, "{who}");
            assert!(gait.root(gait.seconds(gait.rounds[1])).yaw.abs() < 0.2, "{who} looks where she goes");
            for turn in &gait.turns {
                let took = gait.root(gait.seconds(turn.span[1])).yaw - gait.root(gait.seconds(turn.span[0])).yaw;
                let off = (took - turn.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                assert!(off.abs() < 0.1, "{who} turns {took} and not {}", turn.yaw);
            }
        }
    }
}
