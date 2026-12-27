//! What somebody can take, open, fill or drop, as plain data on its own axes in metres: where hands go, what fits into it, which parts of
//! it move and what it weighs. It says nothing about how it looks or who has it.
//!
//! An [`Anchor`], a [`Slot`] and a [`Joint`] are found by name once, and from then on by a number that only the prop itself hands out. So
//! nobody can reach for a place that is not on it.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use glam::{Mat3, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// A simple shape around a prop or one of its parts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Hull {
    /// Half of its size.
    Box(Vec3),
    /// Round around Z: its radius and half of its height.
    Round(f32, f32),
    /// Round around Z with half a ball at each end: its radius, and half of the length between the middles of both.
    Pill(f32, f32),
    Ball(f32),
    /// Tight around these points.
    Tight(Vec<Vec3>),
}

/// Something this many times thinner than it is long has no room in it.
const FLAT: f32 = 1e-4;

impl Hull {
    /// Half of the size of the box around it, for a shape whose middle is its own zero.
    pub fn half(&self) -> Vec3 {
        match self {
            Self::Box(half) => *half,
            Self::Round(radius, half) => Vec3::new(*radius, *radius, *half),
            Self::Pill(radius, half) => Vec3::new(*radius, *radius, half + radius),
            Self::Ball(radius) => Vec3::splat(*radius),
            Self::Tight(points) => points.iter().fold(Vec3::ZERO, |most, it| most.max(it.abs())),
        }
    }

    /// Four of these points that lie far apart in every way, so whatever is tight around them has room in it. None when all of them lie in
    /// one point, one line or one plane, but for a ten thousandth of how long it is.
    pub fn corners(points: &[Vec3]) -> Option<[Vec3; 4]> {
        let furthest = |far: &dyn Fn(Vec3) -> f32| points.iter().copied().max_by(|a, b| far(*a).total_cmp(&far(*b)));
        let some = *points.first()?;
        let a = furthest(&|it| it.distance_squared(some))?;
        let b = furthest(&|it| it.distance_squared(a))?;
        let long = a.distance(b);
        let along = (b - a).try_normalize()?;
        let aside = |it: Vec3| (it - a).reject_from_normalized(along);
        let c = furthest(&|it| aside(it).length_squared())?;
        let out = along.cross(aside(c).try_normalize()?);
        let d = furthest(&|it| (it - a).dot(out).abs())?;
        (aside(c).length().min((d - a).dot(out).abs()) > long * FLAT).then_some([a, b, c, d])
    }

    fn is_sane(&self) -> bool {
        match self {
            Self::Tight(points) => points.iter().all(|it| it.is_finite()) && Self::corners(points).is_some(),
            Self::Pill(radius, half) => *radius > 0.0 && radius.is_finite() && *half >= 0.0 && half.is_finite(),
            _ => self.half().is_finite() && self.half().min_element() > 0.0,
        }
    }
}

/// A hull where it sits on a prop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Solid {
    pub hull: Hull,
    #[serde(default)]
    pub at: Vec3,
    #[serde(default)]
    pub turn: Quat,
    /// The joint that moves it. Without one it is part of the prop itself.
    #[serde(default)]
    pub part: Option<String>,
}

/// A place where fingers or a palm go.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    /// The middle of what is held: of a rod its own middle line, and of a flat side the surface.
    pub at: Vec3,
    /// The way that what is held is long. A fist has its thumb on this side. For the end of a thing that goes into a slot this is the way from
    /// there into the thing, so it looks out of the slot.
    pub along: Vec3,
    /// Away from what is held, against the way a palm or a fingertip presses. Two fingers that pinch come from `out` and from behind it.
    pub out: Vec3,
    /// Metres between two fingers that hold it. 0 for something that is only touched, such as a button.
    #[serde(default)]
    pub wide: f32,
    /// Metres along `along` that a hand can use, with `at` in the middle.
    #[serde(default)]
    pub long: f32,
    /// A hand may go around `along` as it likes, as with a rod.
    #[serde(default)]
    pub round: bool,
    /// The joint that carries it, such as the lid that a thumb pushes.
    #[serde(default)]
    pub part: Option<String>,
}

/// An opening that holds other things, such as a box, a sheath or a drawer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    /// The middle of the mouth.
    pub at: Vec3,
    /// The way something comes out.
    pub out: Vec3,
    /// Metres from the mouth to the bottom.
    pub deep: f32,
    /// How wide its mouth is, for one thing: along [`Slot::along`], and square to that.
    pub size: Vec2,
    /// The way along which `size.x` is measured, square to `out`. Without it that is X, or Y for a slot that looks along X.
    #[serde(default)]
    pub along: Option<Vec3>,
    /// The joint that carries it, such as a drawer.
    #[serde(default)]
    pub part: Option<String>,
}

impl Slot {
    /// A frame in its mouth: X and Y along both sides of it, and Z out.
    pub fn turn(&self) -> Quat {
        let along = self.along.unwrap_or(if self.out.x.abs() < 0.9 { Vec3::X } else { Vec3::Y });
        facing((along - self.out * along.dot(self.out)).normalize_or(Vec3::X), self.out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// Around its axis, in radians.
    Turns,
    /// Along its axis, in metres.
    Slides,
}

/// Something that wants to be at one end or the other, such as the spring of a lid or the latch of a door.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snap {
    /// Below this it goes back to the beginning of its range, and beyond it on to the end.
    pub over: f32,
    /// Newton metres, or newtons, with which it is drawn to the beginning and to the end.
    pub pulls: [f32; 2],
}

/// A part that turns or slides against the rest. Radians, or metres for one that slides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub way: Way,
    /// A point on its axis, and the axis itself.
    pub at: Vec3,
    pub axis: Vec3,
    /// From where to where it goes. Without a range it goes round and round.
    #[serde(default)]
    pub range: Option<[f32; 2]>,
    /// Where it is when nobody touched it.
    #[serde(default)]
    pub rest: f32,
    /// Kilogram square metres about its axis, or kilograms for one that slides.
    pub heavy: f32,
    /// What it loses to rubbing: newton metres that never change, and for each radian a second. Or newtons, and for each metre a second.
    #[serde(default)]
    pub rubs: [f32; 2],
    #[serde(default)]
    pub snap: Option<Snap>,
    /// Which share of its speed it keeps when it meets an end, from 0 to 1.
    #[serde(default)]
    pub bounces: f32,
    /// The joint that carries this one, such as the leaf of a door for its handle.
    #[serde(default)]
    pub on: Option<String>,
}

/// One stiff piece of something limp.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    /// The piece that it hangs on, which comes before it. Only the first has none.
    #[serde(default)]
    pub on: Option<String>,
    /// Where it hangs, when nothing bends.
    pub at: Vec3,
    /// Its shape on the axes of the whole prop, with `middle` as its zero. When nothing bends every piece is where the prop is.
    pub hull: Hull,
    pub middle: Vec3,
    /// Its share of the weight of the prop.
    pub share: f32,
    /// Newton metres for each radian that it bends, for each radian a second, and the most that it bends, in radians.
    pub stiff: f32,
    pub damp: f32,
    pub bends: f32,
}

macro_rules! ids {
    ($($(#[$about:meta])* $name:ident),*) => {$(
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u16);

        impl $name {
            pub fn index(self) -> usize {
                usize::from(self.0)
            }
        }
    )*};
}

ids! {
    /// An [`Anchor`] of one prop. Only [`Prop::anchor`] gives one.
    AnchorId,
    /// A [`Slot`] of one prop. Only [`Prop::slot`] gives one.
    SlotId,
    /// A [`Joint`] of one prop. Only [`Prop::joint`] gives one.
    JointId
}

/// What a file says about a prop, before anybody checked it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    #[serde(default)]
    pub about: String,
    /// Kilograms.
    pub weight: f32,
    /// How well it grips, how much it bounces, from 0 to 1, and how soon it stops rolling, a second.
    #[serde(default = "feel")]
    pub feel: [f32; 3],
    /// Where its weight is.
    #[serde(default)]
    pub middle: Vec3,
    pub solids: Vec<Solid>,
    #[serde(default)]
    pub anchors: BTreeMap<String, Anchor>,
    #[serde(default)]
    pub slots: BTreeMap<String, Slot>,
    #[serde(default)]
    pub joints: BTreeMap<String, Joint>,
    /// What it falls apart into when it is limp, such as a rope or an empty sleeve. Nothing for something stiff.
    #[serde(default)]
    pub pieces: Vec<Piece>,
}

const fn feel() -> [f32; 3] {
    [0.5, 0.2, 1.0]
}

/// A prop that was checked. There is no other way to get one, so whoever has one never looks for a joint that is not there.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "Sheet")]
pub struct Prop {
    sheet: Sheet,
    anchors: Vec<(String, Anchor, Option<JointId>)>,
    slots: Vec<(String, Slot, Option<JointId>)>,
    /// The ones that carry others come first in `order`.
    joints: Vec<(String, Joint, Option<JointId>)>,
    order: Vec<JointId>,
    solids: Vec<(Solid, Option<JointId>)>,
}

fn unit(it: Vec3) -> bool {
    it.is_normalized()
}

impl TryFrom<Sheet> for Prop {
    type Error = anyhow::Error;

    fn try_from(sheet: Sheet) -> Result<Self> {
        ensure!(sheet.weight.is_finite() && sheet.weight > 0.0, "it weighs something");
        ensure!(sheet.middle.is_finite() && sheet.feel.iter().all(|it| it.is_finite() && *it >= 0.0) && sheet.feel[1] <= 1.0, "its feel or its middle");
        ensure!(!sheet.solids.is_empty(), "it needs a shape");
        let names: Vec<&String> = sheet.joints.keys().collect();
        let joint = |name: &Option<String>| -> Result<Option<JointId>> {
            let find = |name: &String| names.iter().position(|it| *it == name).map(|it| JointId(it as u16)).with_context(|| format!("it has no joint {name}"));
            name.as_ref().map(find).transpose()
        };
        let mut joints = Vec::new();
        for (name, it) in &sheet.joints {
            ensure!(it.at.is_finite() && unit(it.axis) && it.rest.is_finite(), "the axis of {name}");
            ensure!(it.heavy.is_finite() && it.heavy > 0.0 && it.rubs.iter().all(|it| it.is_finite() && *it >= 0.0), "how heavy {name} is, or how it rubs");
            ensure!((0.0..=1.0).contains(&it.bounces), "{name} bounces from 0 to 1");
            if let Some([from, to]) = it.range {
                ensure!(from.is_finite() && to.is_finite() && from < to && (from..=to).contains(&it.rest), "the range of {name}, or its rest");
            }
            if let Some(snap) = it.snap {
                let [from, to] = it.range.with_context(|| format!("{name} snaps without a range"))?;
                ensure!(from < snap.over && snap.over < to && snap.pulls.iter().all(|it| it.is_finite() && *it >= 0.0), "the snap of {name}");
            }
            joints.push((name.clone(), it.clone(), joint(&it.on).with_context(|| format!("the joint {name}"))?));
        }
        let mut order: Vec<JointId> = Vec::new();
        while order.len() < joints.len() {
            let next =
                (0..joints.len()).map(|it| JointId(it as u16)).find(|it| !order.contains(it) && joints[it.index()].2.is_none_or(|on| order.contains(&on)));
            order.push(next.context("two joints carry each other")?);
        }
        let mut anchors = Vec::new();
        for (name, it) in &sheet.anchors {
            ensure!(it.at.is_finite() && unit(it.along) && unit(it.out) && it.along.dot(it.out).abs() < 1e-3, "{name} needs two ways square to each other");
            ensure!([it.wide, it.long].iter().all(|it| it.is_finite() && *it >= 0.0), "how wide or long {name} is");
            anchors.push((name.clone(), it.clone(), joint(&it.part).with_context(|| format!("the anchor {name}"))?));
        }
        let mut slots = Vec::new();
        for (name, it) in &sheet.slots {
            ensure!(it.at.is_finite() && unit(it.out) && it.deep.is_finite() && it.deep > 0.0, "the slot {name}");
            ensure!(it.size.is_finite() && it.size.min_element() > 0.0, "how wide the slot {name} is");
            ensure!(it.along.is_none_or(|along| unit(along) && along.dot(it.out).abs() < 1e-3), "the sides of the slot {name}");
            slots.push((name.clone(), it.clone(), joint(&it.part).with_context(|| format!("the slot {name}"))?));
        }
        let mut solids = Vec::new();
        for it in &sheet.solids {
            ensure!(it.hull.is_sane() && it.at.is_finite() && it.turn.is_normalized(), "one of its shapes");
            solids.push((it.clone(), joint(&it.part)?));
        }
        for (index, it) in sheet.pieces.iter().enumerate() {
            let before = &sheet.pieces[..index];
            ensure!(before.iter().all(|other| other.name != it.name), "two pieces are called {}", it.name);
            ensure!(it.on.is_some() == (index > 0), "only the first piece hangs on nothing, not {}", it.name);
            ensure!(it.on.as_ref().is_none_or(|on| before.iter().any(|other| other.name == *on)), "{} comes before the piece it hangs on", it.name);
            ensure!(it.hull.is_sane() && it.at.is_finite() && it.middle.is_finite(), "the shape of {}", it.name);
            ensure!(
                [it.share, it.bends].iter().all(|it| it.is_finite() && *it > 0.0) && [it.stiff, it.damp].iter().all(|it| it.is_finite() && *it >= 0.0),
                "the weight or bend of {}",
                it.name
            );
        }
        ensure!(sheet.pieces.is_empty() || (sheet.pieces.iter().map(|it| it.share).sum::<f32>() - 1.0).abs() < 1e-3, "the shares of its pieces make 1");
        ensure!(sheet.pieces.is_empty() || sheet.joints.is_empty(), "something limp has no joints");
        Ok(Self { sheet, anchors, slots, joints, order, solids })
    }
}

/// A frame whose X goes along, and whose Z goes out.
pub fn facing(along: Vec3, out: Vec3) -> Quat {
    Quat::from_mat3(&Mat3::from_cols(along, out.cross(along), out)).normalize()
}

impl Joint {
    /// Where a part is on the axes of what carries it, when its joint is at `much`: how its zero moves, and how it turns. At 0 it is where
    /// the prop says.
    pub fn moved(&self, much: f32) -> (Vec3, Quat) {
        match self.way {
            Way::Turns => {
                let turn = Quat::from_axis_angle(self.axis, much);
                (self.at - turn * self.at, turn)
            }
            Way::Slides => (self.axis * much, Quat::IDENTITY),
        }
    }
}

impl Prop {
    pub fn read(text: &str) -> Result<Self> {
        serde_json::from_str::<Sheet>(text)?.try_into()
    }

    /// What the file said, with the names of everything on it.
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// What a place on it is called.
    pub fn name_of_anchor(&self, id: AnchorId) -> &str {
        &self.anchors[id.index()].0
    }

    pub fn name_of_slot(&self, id: SlotId) -> &str {
        &self.slots[id.index()].0
    }

    pub fn weight(&self) -> f32 {
        self.sheet.weight
    }

    /// Grip, bounce, and how soon it stops rolling.
    pub fn feel(&self) -> [f32; 3] {
        self.sheet.feel
    }

    pub fn middle(&self) -> Vec3 {
        self.sheet.middle
    }

    /// Every shape of it with the joint that moves it.
    pub fn solids(&self) -> &[(Solid, Option<JointId>)] {
        &self.solids
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.sheet.pieces
    }

    pub fn is_limp(&self) -> bool {
        !self.sheet.pieces.is_empty()
    }

    pub fn anchor(&self, name: &str) -> Result<AnchorId> {
        find(self.anchors.iter().map(|it| it.0.as_str()), name, "anchor").map(AnchorId)
    }

    pub fn slot(&self, name: &str) -> Result<SlotId> {
        find(self.slots.iter().map(|it| it.0.as_str()), name, "slot").map(SlotId)
    }

    pub fn joint(&self, name: &str) -> Result<JointId> {
        find(self.joints.iter().map(|it| it.0.as_str()), name, "joint").map(JointId)
    }

    pub fn at_anchor(&self, id: AnchorId) -> &Anchor {
        &self.anchors[id.index()].1
    }

    /// The joint that carries an anchor.
    pub fn part_of(&self, id: AnchorId) -> Option<JointId> {
        self.anchors[id.index()].2
    }

    pub fn at_slot(&self, id: SlotId) -> &Slot {
        &self.slots[id.index()].1
    }

    /// The joint that carries a slot.
    pub fn part_of_slot(&self, id: SlotId) -> Option<JointId> {
        self.slots[id.index()].2
    }

    pub fn at_joint(&self, id: JointId) -> &Joint {
        &self.joints[id.index()].1
    }

    /// The joint that carries another one.
    pub fn carrier(&self, id: JointId) -> Option<JointId> {
        self.joints[id.index()].2
    }

    /// Every joint, with the ones that carry others first.
    pub fn joints(&self) -> &[JointId] {
        &self.order
    }

    /// Where a part is on the axes of the prop, through every joint that carries it: how its zero moves, and how it turns. Without a part that
    /// is the prop itself. `joints` go by [`JointId::index`], and one that is not in there is at its rest.
    pub fn part(&self, joints: &[f32], part: Option<JointId>) -> (Vec3, Quat) {
        let (mut at, mut turn, mut next) = (Vec3::ZERO, Quat::IDENTITY, part);
        while let Some(id) = next {
            let joint = self.at_joint(id);
            let (by, round) = joint.moved(joints.get(id.index()).copied().unwrap_or(joint.rest));
            (at, turn, next) = (by + round * at, round * turn, self.carrier(id));
        }
        (at, turn)
    }

    pub fn name_of(&self, id: JointId) -> &str {
        &self.joints[id.index()].0
    }

    /// Where every joint is when nobody touched it, by [`JointId::index`].
    pub fn rests(&self) -> Vec<f32> {
        self.joints.iter().map(|it| it.1.rest).collect()
    }
}

fn find<'a>(names: impl Iterator<Item = &'a str> + Clone, name: &str, what: &str) -> Result<u16> {
    let known = || names.clone().collect::<Vec<_>>().join(", ");
    names.clone().position(|it| it == name).map(|it| it as u16).with_context(|| format!("there is no {what} {name}, but {}", known()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEST: &str = r#"{
        "weight": 2.0,
        "solids": [{"hull": {"box": [0.2, 0.1, 0.1]}}, {"hull": {"box": [0.2, 0.1, 0.01]}, "at": [0, 0, 0.11], "part": "lid"}],
        "anchors": {"knob": {"at": [0, -0.1, 0.11], "along": [1, 0, 0], "out": [0, -1, 0], "part": "latch"}},
        "slots": {"inside": {"at": [0, 0, 0.1], "out": [0, 0, 1], "deep": 0.18, "size": [0.38, 0.18]}},
        "joints": {
            "latch": {"way": "turns", "at": [0, -0.1, 0.11], "axis": [0, 1, 0], "heavy": 0.0001, "on": "lid"},
            "lid": {"way": "turns", "at": [0, 0.1, 0.1], "axis": [1, 0, 0], "range": [0, 1.9], "heavy": 0.01, "snap": {"over": 0.8, "pulls": [0.1, 0.1]}}
        }
    }"#;

    #[test]
    fn a_part_that_carries_another_one_comes_first() {
        let chest = Prop::read(CHEST).unwrap();
        let [lid, latch] = ["lid", "latch"].map(|it| chest.joint(it).unwrap());
        assert_eq!(chest.joints(), [lid, latch]);
        assert_eq!(chest.part_of(chest.anchor("knob").unwrap()), Some(latch));
        assert_eq!(chest.carrier(latch), Some(lid));
        assert!(chest.anchor("nob").unwrap_err().to_string().contains("knob"));
    }

    #[test]
    fn what_cannot_be_is_refused() {
        for (from, to) in [
            (r#""on": "lid""#, r#""on": "hinge""#),
            (r#""range": [0, 1.9]"#, r#""range": [1.9, 0]"#),
            (r#""over": 0.8"#, r#""over": 2.8"#),
            (r#""out": [0, -1, 0]"#, r#""out": [1, 0, 0]"#),
            (r#""weight": 2.0"#, r#""weight": 0"#),
            (r#""heavy": 0.01"#, r#""heavy": 0.01, "on": "latch""#),
        ] {
            assert!(CHEST.contains(from));
            assert!(Prop::read(&CHEST.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn a_slot_in_a_drawer_says_which_part_it_is_in() {
        let chest = Prop::read(&CHEST.replace(r#""size": [0.38, 0.18]"#, r#""size": [0.38, 0.18], "part": "lid""#)).unwrap();
        assert_eq!(chest.part_of_slot(chest.slot("inside").unwrap()), Some(chest.joint("lid").unwrap()));
        assert!(Prop::read(&CHEST.replace(r#""size": [0.38, 0.18]"#, r#""size": [0.38, 0.18], "part": "drawer""#)).is_err());
    }

    #[test]
    fn a_prop_knows_its_sheet_and_the_names_on_it() {
        let chest = Prop::read(CHEST).unwrap();
        assert_eq!(Prop::try_from(chest.sheet().clone()).unwrap(), chest);
        assert_eq!(chest.name_of_anchor(chest.anchor("knob").unwrap()), "knob");
        assert_eq!(chest.name_of_slot(chest.slot("inside").unwrap()), "inside");
    }

    #[test]
    fn a_frame_looks_along_and_out() {
        let turn = facing(Vec3::NEG_Y, Vec3::Z);
        assert!((turn * Vec3::X).distance(Vec3::NEG_Y) < 1e-6 && (turn * Vec3::Z).distance(Vec3::Z) < 1e-6);
    }

    #[test]
    fn what_never_ends_is_refused() {
        const LIMP: &str = r#"{
            "weight": 1.0, "solids": [{"hull": {"box": [0.1, 0.1, 0.1]}}],
            "slots": {"s": {"at": [0, 0, 0], "out": [0, 0, 1], "deep": 0.1, "size": [0.1, 0.1]}},
            "pieces": [{"name": "a", "at": [0, 0, 0], "hull": {"box": [0.1, 0.1, 0.1]}, "middle": [0, 0, 0], "share": 1.0, "stiff": 1.0, "damp": 1.0, "bends": 1.0}]
        }"#;
        let sheet: Sheet = serde_json::from_str(LIMP).unwrap();
        assert!(Prop::try_from(sheet.clone()).is_ok());
        let odd: [(&str, fn(&mut Sheet, f32)); 4] = [
            ("wide", |it, much| it.slots.get_mut("s").unwrap().size.x = much),
            ("long", |it, much| it.slots.get_mut("s").unwrap().size.y = much),
            ("stiff", |it, much| it.pieces[0].stiff = much),
            ("damp", |it, much| it.pieces[0].damp = much),
        ];
        for (name, change) in odd {
            for much in [f32::INFINITY, f32::NAN, -1.0] {
                let mut other = sheet.clone();
                change(&mut other, much);
                assert!(Prop::try_from(other).is_err(), "{name} is {much}");
            }
        }
    }

    #[test]
    fn points_around_nothing_are_refused_wherever_they_are_and_small_ones_are_not() {
        let turn = Quat::from_scaled_axis(Vec3::new(0.7, -1.1, 0.4));
        let is_shape = |points: &[[f32; 3]], size: f32| {
            let points: Vec<String> = points.iter().map(|it| (turn * Vec3::from(*it) * size + size * 3.0).to_array()).map(|it| format!("{it:?}")).collect();
            Prop::read(&format!(r#"{{"weight": 0.1, "solids": [{{"hull": {{"tight": [{}]}}}}]}}"#, points.join(","))).is_ok()
        };
        for size in [0.0012, 0.1, 10.0] {
            assert!(!is_shape(&[[1.0, 1.0, 1.0]; 4], size), "a point of {size}");
            assert!(!is_shape(&[[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0], [0.5, 0.5, 0.5]], size), "a line of {size}");
            assert!(!is_shape(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [0.3, 0.6, 0.0]], size), "a plane of {size}");
            assert!(is_shape(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], size), "a corner of {size}");
            assert!(is_shape(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, 0.3, 0.002]], size), "a flat top of {size}");
        }
    }
}
