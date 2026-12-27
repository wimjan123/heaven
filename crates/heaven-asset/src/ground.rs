//! Ground that gives way: what it is made of, and how it lies now. Snow, sand and mud are the same thing with other numbers, and a
//! cushion is one that comes back.
//!
//! `heaven_anim::bed` works out how it lies, and `heaven_render` draws it. Neither knows the other.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{IVec2, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// What some ground is made of. `assets/grounds.json` has the ones everybody shares.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ground {
    /// Metres of it that give way, over what is firm.
    pub loose: f32,
    /// What it bears before it gives way, in pascals, and how much more it bears for each metre deeper.
    pub bears: f32,
    pub stiffens: f32,
    /// Kilograms in a cubic metre.
    pub density: f32,
    /// Which share of what goes down is pressed together, from 0 to 1. The rest comes up around it.
    pub packs: f32,
    /// The steepest that it lies by itself, in degrees.
    pub slope: f32,
    /// How well an edge stands that is steeper, from 0 for dry sand to 1 for clay.
    pub sticks: f32,
    /// The steepest edge that does not crumble, however well it sticks, in degrees. Without it an edge can stand nearly upright.
    #[serde(default)]
    pub crumbles: Option<f32>,
    /// Seconds in which half of a dent comes back. Without it a dent stays.
    #[serde(default)]
    pub returns: Option<f32>,
    /// Metres across one grain or clod that flies up.
    pub grain: f32,
    /// Which share of what comes up flies away, and which share of that hangs in the air as dust. From 0 to 1.
    pub throws: f32,
    pub dust: f32,
}

impl Ground {
    pub fn check(&self) -> Result<()> {
        let share = |it: f32| (0.0..=1.0).contains(&it);
        let more = |it: f32| it.is_finite() && it > 0.0;
        ensure!(more(self.loose) && more(self.bears) && self.stiffens.is_finite() && self.stiffens >= 0.0, "it has to give way, and to bear something");
        ensure!(more(self.density) && more(self.grain), "its density and its grain are more than nothing");
        ensure!([self.packs, self.sticks, self.throws, self.dust].into_iter().all(share), "packs, sticks, throws and dust go from 0 to 1");
        ensure!((1.0..89.0).contains(&self.slope), "its slope goes from 1 to 89 degrees");
        ensure!(self.crumbles.is_none_or(|it| (self.slope..89.0).contains(&it)), "its edges crumble at no less than its slope, and under 89 degrees");
        ensure!(self.returns.is_none_or(more), "it comes back in more than no time");
        Ok(())
    }
}

/// All of them by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grounds(BTreeMap<String, Ground>);

impl Grounds {
    pub fn open(path: &Path) -> Result<Self> {
        Self::read(&crate::trail::text(path)?).with_context(|| format!("reading {}", path.display()))
    }

    pub fn read(text: &str) -> Result<Self> {
        let mut all: BTreeMap<String, serde_json::Value> = serde_json::from_str(text)?;
        all.remove("about");
        let read = |(name, it): (String, serde_json::Value)| -> Result<(String, Ground)> {
            let ground: Ground = serde_json::from_value(it).with_context(|| format!("the ground {name}"))?;
            ground.check().with_context(|| format!("the ground {name}"))?;
            Ok((name, ground))
        };
        Ok(Self(all.into_iter().map(read).collect::<Result<_>>()?))
    }

    pub fn find(&self, name: &str) -> Result<Ground> {
        self.0.get(name).copied().with_context(|| format!("there is no ground {name}, but {}", self.names().collect::<Vec<_>>().join(", ")))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

/// Squares along a side of a [`Tile`]. shaders/bed.slang has the same.
pub const TILE: usize = 64;

/// One square of ground. Zero is untouched, so a place where nothing happened needs no tile and has no edge.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Dent {
    /// Metres over how it lay before. Less than nothing in a print, and more in the rim around it.
    pub high: f32,
    /// How firmly it is pressed together, from 0 to 1.
    pub packed: f32,
}

/// [`TILE`] times [`TILE`] squares that something touched, row by row along Y.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// Its first square, counted from the middle of the world.
    pub first: IVec2,
    pub dents: Arc<[Dent]>,
    /// Another number whenever anything in it changed, so nobody sends the same one twice.
    pub version: u32,
}

/// How ground lies now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dents {
    /// Metres of one square. The middle of square 0 lies at 0.
    pub cell: f32,
    /// By [`Tile::first`], along Y and then along X.
    pub tiles: Vec<Tile>,
}

/// A grain or a clod, in the air or where it came to lie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grain {
    /// The same number for the same grain at any moment.
    pub id: u64,
    pub at: Vec3,
    pub turn: Quat,
    /// Metres across.
    pub size: f32,
}

/// A breath of dust that comes off the ground and thins out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Puff {
    pub id: u64,
    pub at: Vec3,
    pub radius: f32,
    /// How much light it takes away in a metre.
    pub thick: f32,
    /// Seconds since it came up, and which share of its life is over.
    pub gone: f32,
    pub age: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_grounds_can_be_read_and_a_wrong_name_says_what_there_is() {
        let grounds = Grounds::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/grounds.json")).unwrap();
        assert!(grounds.names().count() >= 8);
        assert!(grounds.find("dry_sand").unwrap().returns.is_none() && grounds.find("cushion").unwrap().returns.is_some());
        assert!(grounds.find("snou").unwrap_err().to_string().contains("powder_snow"));
    }

    #[test]
    fn a_ground_that_cannot_be_is_refused() {
        let text = r#"{"odd": {"loose": 0.1, "bears": 1000, "stiffens": 0, "density": 1000, "packs": 1.4, "slope": 30, "sticks": 0, "grain": 0.001, "throws": 0, "dust": 0}}"#;
        assert!(format!("{:#}", Grounds::read(text).unwrap_err()).contains("odd"));
    }
}
