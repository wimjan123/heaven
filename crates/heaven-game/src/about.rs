//! What a game says about itself, in BuildData/Game.json: who plays, with which scene it begins, and how the player walks and talks.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use heaven_asset::trail;
use serde::Deserialize;

use crate::play::Rules;

/// How the player moves. Metres and metres a second.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Walk {
    pub speed: f32,
    pub run: f32,
    /// Nearer than this nobody can stand to somebody else.
    pub room: f32,
    /// He has a body below his own eyes, that walks with him.
    pub body: bool,
    /// Fit recordings to him when he walks. False for a game that supplies no locomotion clips.
    pub recordings: bool,
}

impl Default for Walk {
    fn default() -> Self {
        Self { speed: 1.4, run: 3.2, room: 0.48, body: false, recordings: true }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct About {
    #[serde(default)]
    pub about: String,
    /// The name of the player in every text and staging.
    pub player: String,
    /// The scene with which a new game begins.
    pub first: String,
    /// How somebody is called in captions, when that is not the name in the text.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Whose body plays somebody whose own is not there yet.
    #[serde(default)]
    pub standins: BTreeMap<String, String>,
    #[serde(default)]
    pub walk: Walk,
    #[serde(default)]
    pub talk: Rules,
}

impl About {
    /// `root` is the checkout of the game.
    pub fn open(root: &Path) -> Result<Self> {
        let path = root.join("BuildData/Game.json");
        let made: Self =
            serde_json::from_slice(&trail::read(&path).with_context(|| path.display().to_string())?).with_context(|| path.display().to_string())?;
        ensure!(!made.player.is_empty() && !made.first.is_empty(), "{} needs a `player` and a `first` scene", path.display());
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_with_a_body_can_use_recordings_or_generate_the_steps() {
        let walk = |text| serde_json::from_str::<Walk>(text).unwrap();
        assert!(!walk("{}").body);
        assert!(walk(r#"{"body":true}"#).recordings);
        let plain = walk(r#"{"body":true,"recordings":false}"#);
        assert!(plain.body && !plain.recordings);
    }
}
