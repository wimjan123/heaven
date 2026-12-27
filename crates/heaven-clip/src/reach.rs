//! Reach targets combine a body part, a position and an optional grip from `Motion/grips.json`.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, bail};
use glam::Vec3;
use heaven_anim::{
    LEFT, RIGHT,
    grasp::Shape,
    whole::{Goal, Part},
};
use serde::Deserialize;

/// How a hand takes hold of something.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Grip {
    closed: f32,
    curl: [f32; 5],
    points: bool,
    /// How much of the body goes along, from 0 to 1.
    pub gives: f32,
    pub lifts: f32,
    pub carries: bool,
    /// How far the fingers are shut once the hand is there.
    takes: Option<f32>,
    /// The way there, a moment, and the way back.
    pub seconds: [f64; 3],
}

impl Default for Grip {
    fn default() -> Self {
        Self { closed: 0.3, curl: [0.0; 5], points: false, gives: 1.0, lifts: 0.07, carries: false, takes: None, seconds: [0.4, 0.12, 0.5] }
    }
}

impl Grip {
    /// How the fingers are, on their way or once they have hold.
    pub fn shape(&self, has: bool) -> Shape {
        Shape { grip: self.takes.filter(|_| has).unwrap_or(self.closed), curl: self.curl, points: self.points }
    }
}

/// All of them by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grips(BTreeMap<String, Grip>);

impl Grips {
    /// `data` is the directory containing `Motion/`.
    pub fn open(data: &Path) -> Result<Self> {
        let path = data.join("Motion/grips.json");
        let read = || -> Result<BTreeMap<String, Grip>> {
            let mut all: BTreeMap<String, serde_json::Value> = serde_json::from_str(&heaven_asset::trail::text(&path)?)?;
            all.remove("about");
            all.into_iter().map(|(name, it)| Ok((name.clone(), serde_json::from_value(it).with_context(|| format!("the grip {name}"))?))).collect()
        };
        Ok(Self(read().with_context(|| format!("reading {}", path.display()))?))
    }

    pub fn find(&self, name: &str) -> Result<Grip> {
        self.0.get(name).copied().with_context(|| format!("there is no grip {name}, but {}", self.0.keys().cloned().collect::<Vec<_>>().join(", ")))
    }
}

/// `hand_r`, `hips` and so on.
pub fn part(name: &str) -> Result<Part> {
    let side = |at: usize| match name.rsplit('_').next() {
        Some("l") => Ok(LEFT),
        Some("r") => Ok(RIGHT),
        _ => bail!("{name} is left or right: {}_l or {}_r", &name[..at], &name[..at]),
    };
    Ok(match name.split('_').next().unwrap_or_default() {
        "hand" => Part::Hand(side(4)?),
        "elbow" => Part::Elbow(side(5)?),
        "shoulder" => Part::Shoulder(side(8)?),
        "chest" => Part::Chest,
        "hips" => Part::Hips,
        "head" => Part::Head,
        _ => bail!("{name} reaches for nothing. There is hand, elbow and shoulder with _l or _r, chest, hips and head"),
    })
}

/// One thing that a part of a body does, on whichever axes it is written.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
    pub part: String,
    pub at: Vec3,
    #[serde(default)]
    pub grip: Option<String>,
    /// Which way the fingers point and the palm looks. Both, or the hand stays as it is.
    #[serde(default)]
    pub fingers: Option<Vec3>,
    #[serde(default)]
    pub palm: Option<Vec3>,
    /// Only how far it is along this way counts.
    #[serde(default)]
    pub against: Option<Vec3>,
    /// Instead of what the grip says.
    #[serde(default)]
    pub gives: Option<f32>,
}

impl Reach {
    pub fn goal(&self, grips: &Grips) -> Result<Goal> {
        let part = part(&self.part)?;
        let grip = self.grip.as_deref().map(|name| grips.find(name)).transpose()?.unwrap_or_default();
        let hand = match (self.fingers, self.palm) {
            (Some(fingers), Some(palm)) => Some([fingers, palm]),
            (None, None) => None,
            _ => bail!("{} needs both fingers and palm, or neither", self.part),
        };
        Ok(Goal {
            hand,
            against: self.against,
            shape: grip.shape(true),
            gives: self.gives.unwrap_or(grip.gives),
            lifts: if matches!(part, Part::Hand(_)) { grip.lifts } else { 0.0 },
            carries: grip.carries && self.grip.is_some(),
            ..Goal::new(part, self.at)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    #[test]
    fn every_grip_can_be_read_and_a_wrong_name_says_what_there_is() {
        let grips = Grips::open(&data()).unwrap();
        assert!(
            grips.find("knob").unwrap().shape(true).grip > 0.5
                && grips.find("Takes").unwrap().shape(true).grip > grips.find("Takes").unwrap().shape(false).grip
        );
        assert!(grips.find("nob").unwrap_err().to_string().contains("knob"));
    }

    #[test]
    fn a_reach_says_what_is_wrong_with_it() {
        let grips = Grips::open(&data()).unwrap();
        let read = |text: &str| serde_json::from_str::<Reach>(text).unwrap().goal(&grips);
        assert_eq!(read(r#"{"part": "hand_l", "at": [0, 0, 1], "grip": "flat"}"#).unwrap().part, Part::Hand(LEFT));
        assert!(read(r#"{"part": "hand", "at": [0, 0, 1]}"#).unwrap_err().to_string().contains("hand_l"));
        assert!(read(r#"{"part": "foot_l", "at": [0, 0, 1]}"#).is_err());
        assert!(read(r#"{"part": "hand_l", "at": [0, 0, 1], "palm": [0, 0, -1]}"#).is_err());
    }
}
