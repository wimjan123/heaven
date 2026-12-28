//! A second camera that nobody looks through yet. It builds up a history behind the picture, so that a cut to it begins with one that has
//! stood for a while.
//!
//! The room is the same for both cameras: shapes, what rays meet, lamps, and the light that bounces in it. Only what belongs to one view
//! is there twice, which is what the network reads and what it remembers. One picture draws the view and the next one hands it to the
//! network, so no picture pays for both.

use std::collections::HashMap;

use anyhow::{Context, Result};
use ash::vk;
use glam::Vec2;
use heaven_asset::pack::Material;
use heaven_gpu::{Cmd, Image, ImageKind};

use crate::{Camera, MaterialId, Pictures, far_from, shared};

/// After so many pictures without a new one, a history says too little about how things stand now.
const OLD: u64 = 8;

/// The last picture that the network took in, and how the camera stood in it.
#[derive(Clone, Copy)]
pub(crate) struct Past {
    pub view: shared::View,
    pub number: u64,
}

/// A view that is drawn and that the network did not see yet.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    pub camera: Camera,
    pub view: shared::View,
    pub jitter: Vec2,
    pub number: u64,
    /// Pictures since the one that it builds on, or nothing when it is the first.
    pub since: Option<u64>,
}

/// What this picture does for the other camera.
pub(crate) enum Step {
    Draw,
    Settle(Drawn),
}

#[derive(Default)]
pub(crate) struct Aside {
    /// What the network reads: colour, normal, both albedos, distance, motion and depth. The rest is only needed while a view is drawn,
    /// and for that the pictures of the frame will do.
    pictures: Option<[Image; 7]>,
    past: Option<Past>,
    drawn: Option<Drawn>,
    /// What was repainted since `past`, the oldest first: the picture that showed it, and the paint until then.
    repaints: Vec<(u64, MaterialId, Material)>,
    /// Every camera needs a row of its own of places in a pixel, or it would skip half of them.
    pub samples: u32,
    /// Pictures since the last step in which things that leave needed the room.
    waits: u64,
}

impl Aside {
    pub fn forget(&mut self) {
        (self.past, self.drawn) = (None, None);
        self.repaints.clear();
    }

    fn is_old(&self, past: &Past, number: u64) -> bool {
        past.number + OLD + self.waits < number
    }

    /// The picture with this number was the first to show new paint, and `old` is what was there before.
    pub fn note(&mut self, number: u64, old: &HashMap<MaterialId, Material>) {
        if self.past.as_ref().is_none_or(|it| self.is_old(it, number)) {
            // Nothing goes on from there any more.
            self.repaints.clear();
        } else {
            self.repaints.extend(old.iter().map(|(id, paint)| (number, *id, paint.clone())));
        }
    }

    /// The paint that its last picture saw, of everything that was repainted since and of `now`, which this picture shows first. Of one
    /// material the first counts.
    pub fn paints<'a>(&'a self, now: &'a HashMap<MaterialId, Material>) -> Vec<(MaterialId, &'a Material)> {
        self.repaints.iter().map(|(_, id, paint)| (*id, paint)).chain(now.iter().map(|(id, paint)| (*id, paint))).collect()
    }

    /// Give the memory back as well.
    pub fn rest(&mut self) {
        *self = Self { samples: self.samples, ..Self::default() };
    }

    /// Makes room for pictures of this size, and waits for nothing.
    pub fn fit(&mut self, cmd: &mut Cmd, [w, h]: [u32; 2]) -> Result<()> {
        use vk::Format as F;
        if self.pictures.as_ref().is_some_and(|it| [it[0].width(), it[0].height()] == [w, h]) {
            return Ok(());
        }
        self.pictures = None;
        let mut work = |name, format| cmd.image(name, ImageKind::work(format, w, h));
        self.pictures = Some([
            work("next light", F::R16G16B16A16_SFLOAT)?,
            work("next normal", F::R16G16B16A16_SFLOAT)?,
            work("next diffuse", F::R16G16B16A16_SFLOAT)?,
            work("next specular", F::R16G16B16A16_SFLOAT)?,
            work("next distance", F::R16_SFLOAT)?,
            work("next motion", F::R16G16_SFLOAT)?,
            work("next far", F::R32G32_SFLOAT)?,
        ]);
        Ok(())
    }

    /// Put its pictures in the place of those of the frame, and the other way round when asked again.
    pub fn trade(&mut self, p: &mut Pictures) -> Result<()> {
        let mine = self.pictures.as_mut().context("no room for the next shot")?;
        for (mine, its) in mine.iter_mut().zip([&mut p.color, &mut p.normal, &mut p.diffuse, &mut p.specular, &mut p.distance, &mut p.motion, &mut p.far]) {
            std::mem::swap(mine, its);
        }
        Ok(())
    }

    /// What there is to do in the picture with this number.
    pub fn step(&mut self, camera: &Camera, number: u64) -> Step {
        if self.past.is_some_and(|it| self.is_old(&it, number) || far_from(&it.view, camera)) {
            self.forget();
        }
        self.waits = 0;
        match self.drawn.take().filter(|it| it.number + OLD >= number && !far_from(&it.view, camera)) {
            Some(drawn) => {
                self.past = Some(Past { view: drawn.view, number: drawn.number });
                self.repaints.retain(|it| it.0 > drawn.number);
                Step::Settle(drawn)
            }
            None => Step::Draw,
        }
    }

    /// Things that leave need its pictures now. What the network remembers stays.
    pub fn lend(&mut self) {
        self.drawn = None;
        self.waits += 1;
    }

    pub fn past(&self) -> Option<Past> {
        self.past
    }

    pub fn drew(&mut self, drawn: Drawn) {
        self.drawn = Some(drawn);
    }

    /// The history of this camera, when there is one, with the paint that it knew of what was repainted since. The one of the camera that was
    /// shown until now takes its place, and that saw everything.
    pub fn turn_to(&mut self, camera: &Camera, number: u64, shown: Option<Past>) -> Option<(Past, HashMap<MaterialId, Material>)> {
        let past = self.past.filter(|it| !self.is_old(it, number) && !far_from(&it.view, camera))?;
        let mut missed = HashMap::new();
        for (_, id, paint) in self.repaints.drain(..) {
            missed.entry(id).or_insert(paint);
        }
        (self.past, self.drawn, self.waits) = (shown, None, 0);
        Some((past, missed))
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::view_of;

    fn paint(kind: &str) -> Material {
        Material { kind: kind.into(), ..Default::default() }
    }

    fn old(kind: &str) -> HashMap<MaterialId, Material> {
        HashMap::from([(MaterialId(3), paint(kind))])
    }

    fn drawn(camera: Camera, number: u64, since: Option<u64>) -> Drawn {
        Drawn { camera, view: view_of(&camera, [64, 64], [64, 64], Vec2::ZERO), jitter: Vec2::ZERO, number, since }
    }

    /// Draws in picture 1 and hands it to the network in picture 2.
    fn prepared(camera: Camera) -> Aside {
        let mut aside = Aside::default();
        assert!(matches!(aside.step(&camera, 1), Step::Draw));
        aside.drew(drawn(camera, 1, None));
        aside.note(1, &old("before it was there"));
        assert!(matches!(aside.step(&camera, 2), Step::Settle(it) if it.number == 1));
        aside
    }

    fn kinds(aside: &Aside, now: &HashMap<MaterialId, Material>) -> Vec<String> {
        aside.paints(now).into_iter().map(|it| it.1.kind.clone()).collect()
    }

    #[test]
    fn a_camera_that_nobody_looks_through_hears_of_paint_that_changed_while_it_did_not_draw() {
        let there = Camera::looking(Vec3::ZERO, Vec3::Y, 1.0);
        let mut aside = prepared(there);
        assert!(kinds(&aside, &HashMap::new()).is_empty(), "its first picture saw that already");
        aside.note(2, &old("red"));
        assert!(matches!(aside.step(&there, 3), Step::Draw));
        assert_eq!(kinds(&aside, &old("green")), ["red", "green"], "what it saw last comes first");
        aside.drew(drawn(there, 3, Some(2)));
        aside.note(3, &old("green"));
        assert!(matches!(aside.step(&there, 4), Step::Settle(_)));
        aside.note(4, &old("blue"));
        assert_eq!(kinds(&aside, &HashMap::new()), ["blue"], "picture 3 is in its history now");
    }

    #[test]
    fn a_cut_takes_along_what_the_other_history_missed() {
        let (here, there) = (Camera::looking(Vec3::ZERO, Vec3::Y, 1.0), Camera::looking(Vec3::X * 9.0, Vec3::Y, 1.0));
        let mut aside = prepared(there);
        aside.note(2, &old("red"));
        // Things that leave need the room, so its picture is never handed over.
        assert!(matches!(aside.step(&there, 3), Step::Draw));
        aside.drew(drawn(there, 3, Some(2)));
        aside.note(3, &old("green"));
        aside.lend();
        let shown = Past { view: view_of(&here, [64, 64], [64, 64], Vec2::ZERO), number: 4 };
        assert!(aside.turn_to(&here, 5, Some(shown)).is_none(), "nobody prepared that one");
        let (past, missed) = aside.turn_to(&there, 5, Some(shown)).unwrap();
        assert_eq!((past.number, missed.len(), missed[&MaterialId(3)].kind.as_str()), (1, 1, "red"));
        // From here on the camera that was shown is the one behind the picture.
        aside.note(5, &old("blue"));
        assert_eq!(kinds(&aside, &HashMap::new()), ["blue"]);
        let (past, missed) = aside.turn_to(&here, 6, None).unwrap();
        assert_eq!((past.number, missed[&MaterialId(3)].kind.as_str()), (4, "blue"));
    }

    #[test]
    fn nobody_remembers_paint_for_a_history_that_is_too_old() {
        let there = Camera::looking(Vec3::ZERO, Vec3::Y, 1.0);
        let mut aside = prepared(there);
        for number in 2..=1 + OLD {
            aside.note(number, &old("red"));
        }
        assert_eq!(aside.repaints.len(), OLD as usize);
        aside.note(2 + OLD, &old("red"));
        assert!(aside.repaints.is_empty());
        assert!(aside.turn_to(&there, 2 + OLD, None).is_none());
    }
}
