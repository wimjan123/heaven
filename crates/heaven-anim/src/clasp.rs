//! A hand on somebody: which part of her it has, and what skin and cloth is there. That part goes along with one bone of her, so a hold stays
//! where it is on her while she breathes, walks or turns.
//!
//! Skin is the same as everywhere: [`HandShape`] and [`BodyShape`]. What people wear lies around that, as thick as somebody says.

use glam::Vec3;
use heaven_asset::prop::Hull;
use serde::{Deserialize, Serialize};

use crate::{
    Human, Place, Posed,
    clear::{BodyPart, BodyShape, HandShape, Pill},
    grasp,
    hold::Grip,
    prop::Marks,
};

/// How thick what somebody wears is, in metres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Worn {
    /// The left one and the right one.
    pub hands: [f32; 2],
    /// Around forearms and upper arms.
    pub sleeves: f32,
}

impl Worn {
    /// How thick it is around a part of her body.
    #[must_use]
    pub fn on(&self, part: BodyPart) -> f32 {
        if matches!(part, BodyPart::Forearm(_) | BodyPart::UpperArm(_)) { self.sleeves } else { 0.0 }
    }

    #[must_use]
    pub fn is_sane(&self) -> bool {
        self.hands.iter().chain([&self.sleeves]).all(|it| (0.0..0.05).contains(it))
    }
}

/// The part of somebody that a hand has. Sides are [`crate::LEFT`] and [`crate::RIGHT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spot {
    /// Palm to palm.
    Palm(usize),
    /// The back of a hand.
    Back(usize),
}

impl Spot {
    #[must_use]
    pub fn name(self) -> &'static str {
        let sided = |side: usize, names: [&'static str; 2]| names[side.min(1)];
        match self {
            Self::Palm(side) => sided(side, ["left palm", "right palm"]),
            Self::Back(side) => sided(side, ["back of the left hand", "back of the right hand"]),
        }
    }

    /// Whose arm that is, when it is a part of one.
    #[must_use]
    pub fn arm(self) -> Option<usize> {
        match self {
            Self::Palm(side) | Self::Back(side) => Some(side),
        }
    }

    /// The hand, when it is one.
    #[must_use]
    pub fn hand(self) -> Option<usize> {
        match self {
            Self::Palm(side) | Self::Back(side) => Some(side),
        }
    }

    /// Whether fingers and a thumb go around it. They have to press against each other then.
    #[must_use]
    pub fn goes_round(self) -> bool {
        true
    }

    /// The bone that carries it.
    #[must_use]
    pub fn bone(self, human: &Human) -> u16 {
        match self {
            Self::Palm(side) | Self::Back(side) => human.arm[side].end,
        }
    }

    /// Where that bone is, turned as far as it is from rest. What a hand has of somebody stays where it is on this.
    #[must_use]
    pub fn carrier(self, human: &Human, posed: &Posed) -> Place {
        let bone = self.bone(human);
        Place::new(posed.bone(bone).at, human.turned(posed, bone))
    }

    /// The place on the skin that a palm goes to: X along it and Z out.
    #[must_use]
    pub fn site(self, human: &Human, posed: &Posed) -> Place {
        let carrier = self.carrier(human, posed);
        match self {
            Self::Palm(side) | Self::Back(side) => {
                let [along, _, palm] = grasp::ways(human, side);
                let middle = grasp::middle(human, side);
                let wrist = human.still.bone(human.arm[side].end).at;
                // The back of a hand is flat: as high as the highest of its long bones.
                let back = HandShape::of(human, &human.still, side).palm().iter().take(4).map(|it| it.radius - (it.to - wrist).dot(palm)).fold(0.0, f32::max);
                let at = if matches!(self, Self::Palm(_)) { middle } else { middle - palm * (middle.dot(palm) + back) };
                let out = if matches!(self, Self::Palm(_)) { palm } else { -palm };
                Place::new(at, heaven_asset::prop::facing(along, out)).within(&carrier)
            }
        }
    }

    /// All skin that a hand may lie on there, with what she wears around it.
    #[must_use]
    pub fn skin(self, human: &Human, posed: &Posed, marks: Marks, worn: &Worn) -> Vec<Pill> {
        match self {
            Self::Palm(side) | Self::Back(side) => {
                let body = BodyShape::of(human, posed, marks);
                let wrist = body.pills().iter().filter(|it| it.0 == BodyPart::Forearm(side)).map(|(part, pill)| pill.thicker(worn.on(*part)));
                HandShape::of(human, posed, side).all_pills().map(|it| it.thicker(worn.hands[side])).chain(wrist).collect()
            }
        }
    }

    /// Whether a part of her body is what the hand has, so that it may touch that.
    #[must_use]
    pub fn is(self, part: BodyPart) -> bool {
        match self {
            Self::Palm(side) | Self::Back(side) => part == BodyPart::Forearm(side),
        }
    }
}

/// One stretch in which a hand of somebody has a part of somebody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clasped {
    pub who: usize,
    pub side: usize,
    pub whose: usize,
    pub spot: Spot,
    pub grip: Grip,
    /// Seconds during which it is closed.
    pub from: f32,
    pub until: f32,
}

impl Clasped {
    /// How somebody says it, with numbers for both people.
    #[must_use]
    pub fn says(&self, what: &str) -> String {
        let side = ["left", "right"][self.side.min(1)];
        format!("person {} {side} {what} on person {} {}", self.who, self.whose, self.spot.name())
    }
}

/// What people have of each other, and what they wear.
#[derive(Clone, Copy, Debug, Default)]
pub struct Between<'a> {
    pub clasps: &'a [Clasped],
    /// One for each person. Whoever is missing wears nothing that counts.
    pub worn: &'a [Worn],
}

impl Between<'_> {
    #[must_use]
    pub fn worn(&self, who: usize) -> Worn {
        self.worn.get(who).copied().unwrap_or_default()
    }
}

/// The skin of a part as hulls, so that pads are measured on it as on anything else.
#[must_use]
pub(crate) fn hulls(skin: &[Pill]) -> Vec<(Hull, Place)> {
    skin.iter().map(Pill::hull).collect()
}

/// Where the wrist and the ends of the fingers of a hand are on the part that it has. A hand that comes and goes without a snap moves
/// smoothly there.
pub(crate) fn traced(it: &Clasped, holder: (&Human, &Posed), held: (&Human, &Posed)) -> [Vec3; 6] {
    let carrier = it.spot.carrier(held.0, held.1);
    let back = |at: Vec3| carrier.turn.conjugate() * (at - carrier.at);
    let tips = grasp::tips(holder.0, holder.1, it.side);
    std::array::from_fn(|at| back(if at < 5 { tips[at] } else { holder.1.bone(holder.0.arm[it.side].end).at }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LEFT, RIGHT, mannequin};

    #[test]
    fn the_place_on_a_hand_lies_on_its_skin_and_looks_out_of_it() {
        let human = mannequin::human();
        for side in [LEFT, RIGHT] {
            for spot in [Spot::Palm(side), Spot::Back(side)] {
                let site = spot.site(&human, &human.still);
                let skin = spot.skin(&human, &human.still, Marks::default(), &Worn::default());
                let gap = |at: Vec3| skin.iter().map(|it| crate::clear::pills(&Pill::new(at, at, 0.0), it)).fold(f32::INFINITY, f32::min);
                let out = site.turn * Vec3::Z;
                assert!(gap(site.at).abs() < 0.012, "{spot:?} is {} off", gap(site.at));
                assert!(gap(site.at + out * 0.05) > 0.035, "{spot:?}");
                let thick = spot.skin(&human, &human.still, Marks::default(), &Worn { hands: [0.004; 2], sleeves: 0.0 });
                assert!((thick[0].radius - skin[0].radius - 0.004).abs() < 1e-6);
            }
        }
    }
}
