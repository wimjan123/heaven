//! Live mocap performance application and isolated studio preview mode for [`Stage`].

use std::{collections::HashMap, sync::Arc};

use anyhow::Result;
use glam::{Quat, Vec3};
use heaven_anim::Shell;
use heaven_gpu::Gpu;
use heaven_render::{Frame, Renderer};

use super::{Stage, Wears, build};
use crate::{
    Mood,
    body::Body,
    plan::Moment,
    studio::{Room, Studio},
};

impl Stage {
    /// How everybody is staged at a second, on the axes of the map in which one is now.
    pub(super) fn staged_at(&self, second: f64) -> Moment {
        let mut out = self.plan.at(second);
        if let Some(next) = self.next.iter().find(|it| it.name == self.was) {
            out.go(&next.lies);
        }
        out
    }

    /// Gives somebody what is performed now, on top of how she was staged.
    pub(super) fn perform(&mut self, way: &[usize], second: f64) {
        let Some(live) = &self.performed else { return };
        let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.name == live.who) else { return };
        let walks = live.body.as_ref().filter(|it| it.is_there() && it.has_legs());
        // Whoever walks away from her chair is not carried back to it by the scene that goes on.
        let goes = live.acted.is_some() || walks.is_some_and(|it| it.at.is_some());
        let from = live.from.filter(|it| goes && self.plan.place_at(*it) == self.was);
        let began = from.map_or_else(Vec::new, |it| std::mem::take(&mut self.staged_at(it).people[index].body));
        let switches: HashMap<&str, &str> =
            self.plan.worn(way, second).iter().filter(|it| it.who == live.who).filter_map(|it| Some((it.switch, it.state?))).collect();
        let person = &mut self.moment.people[index];
        live.lay(self.plan.controls(), &mut person.face);
        if live.head.is_none() && live.body.is_none() && live.acted.is_none() || person.body.is_empty() {
            return;
        }
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], about, &self.people);
        let Some(built) = &self.built[index] else { return };
        let human = &built.human;
        if !began.is_empty() {
            person.body = began;
        }
        let before = built.pose(&person.body);
        let mut pose = before.clone();
        let staged = human.place(&pose);
        let body = self.bodies[index].as_ref();
        let lift = body.map_or(0.0, Body::sole);
        let has = body.iter().flat_map(|it| it.person.worn.iter().filter(|one| one.is_on(&it.person.switches, &switches)));
        let mut on = Wears { who: index, lift, soft: Vec::new(), hard: Vec::new() };
        for one in has {
            match &one.hangs {
                Some((bone, lies)) => on.hard.push((one.asset.clone(), bone.clone(), *lies)),
                None => on.soft.push((one.asset.clone(), one.head)),
            }
        }
        if (live.body.is_some() || live.acted.is_some()) && self.shell.as_ref().is_none_or(|it| it.0 != on) {
            let shell = self.people.shell(human, &on.soft, &on.hard);
            self.shell = Some((on.clone(), shell));
        }
        let none = Shell::default();
        let shell = self.shell.as_ref().filter(|it| it.0 == on).map_or(&none, |it| &it.1);
        if let Some(acted) = &live.acted {
            if self.take.as_ref().is_none_or(|it| it.0 != on || !Arc::ptr_eq(&it.1, &acted.seen)) {
                let rows: Vec<_> = acted.seen.rows.iter().map(|it| (it.1, it.2)).collect();
                let boots = self.people.boots(human, &on.hard);
                let take = heaven_anim::act(human, &rows, acted.seen.fps, lift, shell, &boots);
                self.take = Some((on, acted.seen.clone(), take));
            }
            let Some((.., take)) = &self.take else { return };
            take.fill((acted.second - acted.seen.rows[0].0).max(0.0) as f32, &mut pose);
            if !acted.walks {
                let hips = human.hips(&human.place(&pose)) - human.hips(&human.still);
                human.shift(&mut pose, -hips.with_z(0.0));
            }
        } else {
            live.pose(human, &mut pose, shell);
        }
        let mut posed = human.place(&pose);
        if walks.is_some() || live.acted.is_some() {
            // As high as she was staged, unless the ground of the place says otherwise.
            let low = heaven_anim::repair::shoes(&staged, human, lift).iter().flatten().map(|it| it.z).fold(f32::INFINITY, f32::min);
            let place = self.next.iter().position(|it| it.name == self.was).map_or(0, |it| it + 1);
            let solid = self.shelters.get(place).and_then(Option::as_ref).filter(|_| self.studio.is_none());
            let ground = |at: Vec3| {
                let found = solid.and_then(|(ground, _)| {
                    let at = at.with_z(low);
                    ground.solids.fetch(at, 1.0);
                    ground.solids.floor(at, 0.5, 1.5, 0.05)
                });
                found.map_or(low, |it| it.high)
            };
            if live.acted.is_some() {
                // She begins where she was staged, the way that she faced there.
                let faces = heaven_anim::heading(human.turned(&staged, human.pelvis) * heaven_anim::AHEAD);
                let from = human.hips(&staged) - Quat::from_rotation_z(faces) * human.hips(&human.still);
                pose = heaven_anim::placed(human, &pose, from.with_z(low), faces);
                pose.place(&human.skeleton, &mut posed);
                heaven_anim::over(human, &mut pose, &mut posed, low, &ground);
            } else if let Some(walks) = walks {
                walks.tread(human, &mut pose, &mut posed, lift, &ground);
            }
        }
        if let Some(body) = live.body.as_ref().filter(|_| live.acted.is_none()) {
            shell.clear(human, &mut pose, &mut posed, &body.rests());
        }
        built.put(&pose, &before, &mut person.body);
    }

    /// From now on one of the cast stands before a plain background, or all of them in their scene again.
    pub fn enter_studio(&mut self, gpu: &mut Gpu, renderer: &mut Renderer, studio: Option<Studio>) -> Result<()> {
        if let Some(studio) = &studio {
            if self.room.is_none() {
                self.room = Some(Room::open(gpu, renderer)?);
            }
            if let Some(room) = &self.room {
                room.paint(renderer, studio.color);
            }
        }
        self.studio = studio;
        Ok(())
    }

    /// Only her, whole, with nobody and nothing around her.
    pub(super) fn stand_in_studio(&mut self, way: &[usize], second: f64, passed: Option<f32>, frame: &mut Frame) {
        let (Some(studio), Some(room)) = (&self.studio, &self.room) else { return };
        let index = self.plan.cast().position(|it| it.name == studio.who);
        let (mut feet, mut faces) = (Vec3::ZERO, 0.0);
        if let Some(index) = index.filter(|it| !self.moment.people[*it].body.is_empty()) {
            if self.built.get(index).is_none_or(Option::is_none) {
                self.built.resize_with(self.plan.cast().len(), || None);
                if let Some(about) = self.plan.cast().nth(index) {
                    build(&mut self.built[index], about, &self.people);
                }
            }
            // The floor and the side from which one looks are those with which she began, so that one sees her walk, turn and jump.
            let from = self.performed.as_ref().filter(|it| it.who == studio.who).and_then(|it| it.from).filter(|it| self.plan.place_at(*it) == self.was);
            let began = from.map(|it| std::mem::take(&mut self.staged_at(it).people[index].body)).filter(|it| !it.is_empty());
            let began = began.unwrap_or_else(|| self.staged.clone());
            let person = &mut self.moment.people[index];
            // Also when the shot does not have her.
            person.present = true;
            if let Some(built) = &self.built[index] {
                let human = &built.human;
                let lift = self.bodies[index].as_ref().map_or(0.0, Body::sole);
                let first = human.place(&built.pose(&began));
                let low = heaven_anim::repair::shoes(&first, human, lift).iter().flatten().map(|it| it.z).fold(f32::INFINITY, f32::min);
                faces = heaven_anim::heading(human.turned(&first, human.pelvis) * heaven_anim::AHEAD);
                feet = human.hips(&human.place(&built.pose(&person.body))).with_z(low);
            }
            let worn = self.plan.worn(way, second);
            let who = &studio.who;
            let switches = worn.iter().filter(|it| it.who == who.as_str()).filter_map(|it| Some((it.switch, it.state?))).collect();
            room.fill(studio, feet, faces, frame);
            if let Some(body) = &mut self.bodies[index] {
                body.stand(person, &switches, Some(frame.camera.eye), passed, frame);
            }
        } else {
            room.fill(studio, feet, faces, frame);
        }
        (self.lit, self.climate) = (Mood::default(), None);
    }
}
