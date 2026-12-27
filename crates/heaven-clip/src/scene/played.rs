//! What comes out of a scene: everybody's motion, where every thing is, and what touched what. Whoever draws it, plays it or measures it
//! needs nothing else.

use anyhow::{Result, ensure};
use heaven_anim::{
    Human, Posed, Report, Take,
    anatomy::Limits,
    clasp::{Between, Clasped, Worn},
    handling::{Grasped, HandlingReport, Sheathed, World, measure_between},
    hinge::Click,
    prop::{Marks, PropPose, Props, Somebody},
};
use heaven_asset::Contact;

/// Somebody with everything she does, in the world.
#[derive(Clone, Debug)]
pub struct Acted {
    pub name: String,
    pub human: Human,
    pub take: Take,
    pub marks: Marks,
    pub limits: Limits,
    /// Her whole body: balance, feet and joints.
    pub report: Report,
}

/// A part of a thing that snapped, or met its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    pub prop: usize,
    /// By [`heaven_asset::JointId::index`].
    pub joint: usize,
    /// Its `second` is one of the scene.
    pub click: Click,
}

/// A scene that was worked out. People and things have the same numbers everywhere: those of their names in order.
#[derive(Clone, Debug)]
pub struct Played {
    pub about: String,
    /// Misses and measured faults kept when playing a draft.
    pub faults: Vec<String>,
    pub fps: f32,
    pub seconds: f32,
    pub people: Vec<Acted>,
    pub names: Vec<String>,
    pub props: Props,
    pub grasps: Vec<Grasped>,
    /// What people have of each other.
    pub clasps: Vec<Clasped>,
    /// What each of them wears.
    pub worn: Vec<Worn>,
    pub sheathed: Vec<Sheathed>,
    /// Of feet and of things that fell, by their second. `source` is the number of a prop, or that of somebody after all props.
    pub contacts: Vec<Contact>,
    pub snaps: Vec<Snapped>,
    /// What the ground is made of, by its name.
    pub ground: Option<String>,
    /// Height in metres of the ground plane for contact measurements.
    pub height: f32,
}

/// Everything at one moment.
#[derive(Clone, Debug)]
pub struct Moment {
    pub second: f32,
    pub people: Vec<Posed>,
    pub props: Vec<PropPose>,
}

impl Played {
    pub fn check(&self) -> Result<()> {
        ensure!(self.fps > 0.0 && self.seconds > 0.0 && !self.people.is_empty(), "nothing was played");
        ensure!(self.names.len() == self.props.len(), "every thing has a name");
        ensure!(self.people.iter().all(|it| it.take.fps == self.fps), "all takes go at the same rate");
        ensure!(self.contacts.iter().all(Contact::is_sane) && self.contacts.is_sorted_by(|a, b| a.from <= b.from), "contacts come in order");
        Ok(())
    }

    /// How it is at a second, also between two frames. Things follow the hands that have them.
    pub fn at(&self, second: f32) -> Moment {
        let pose = |it: &Acted| {
            let mut pose = it.human.skeleton.rest();
            it.take.fill(second, &mut pose);
            it.human.place(&pose)
        };
        let people: Vec<Posed> = self.people.iter().map(pose).collect();
        let stage: Vec<Somebody> = self.people.iter().zip(&people).map(|(it, posed)| Somebody { human: &it.human, posed, marks: it.marks }).collect();
        let props = (0..self.props.len()).map(|prop| self.props.pose(prop, second, &stage[..])).collect();
        Moment { second, people, props }
    }

    /// Measured on the bones and things themselves.
    pub fn measure(&self) -> HandlingReport {
        let gives = self.ground.as_deref().and_then(|name| heaven_asset::Grounds::read(include_str!("../../../../assets/grounds.json")).ok()?.find(name).ok());
        self.measure_on(gives, None)
    }

    /// The same with the material and the height of the ground that a game gave to [`super::play`]. Nobody keeps those here, so ground that is not
    /// flat has to be given again.
    pub fn measure_on(&self, gives: Option<heaven_asset::Ground>, under: Option<&dyn Fn(glam::Vec2) -> f32>) -> HandlingReport {
        let people: Vec<_> = self.people.iter().map(|it| (&it.human, &it.take, it.marks)).collect();
        let limits: Vec<_> = self.people.iter().map(|it| it.limits).collect();
        let world = World { ground: self.height, under, gives, contacts: &self.contacts };
        measure_between(
            &heaven_anim::handling::Scene { people: &people, props: &self.props, grasps: &self.grasps, sheathed: &self.sheathed, limits: &limits },
            Some(&world),
            &Between { clasps: &self.clasps, worn: &self.worn },
        )
        .0
    }
}
