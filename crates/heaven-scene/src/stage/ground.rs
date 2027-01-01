//! Soft-ground sinking, player walking body, vehicle mounting, runners, and footprints for [`Stage`].

use std::{collections::HashMap, path::Path};

use glam::{Affine3A, Quat, Vec2, Vec3};
use heaven_anim::{
    mount::{hold, standing},
    own::{Beat, Goes},
};

use super::{Stage, build, goes_along};
use crate::{
    before::{at_lips, brought, follows},
    body::Body,
    own::{Held, Walks, busy},
    prints::{bring, pads},
    snow::Snow,
    tracks::Footfall,
};

/// Something that can be on the ground: a runner, or what has a point.
pub(super) struct Part {
    pub(super) mesh: String,
    pub(super) place: heaven_anim::Place,
    /// It lies on the ground, and is not in somebody's hand.
    pub(super) rests: bool,
}

impl Part {
    /// Whether a foot is on it and not on the ground.
    fn holds(&self, snow: &Snow, foot: Vec3) -> bool {
        self.rests && snow.carries(&self.mesh, &self.place, foot, 0.03)
    }
}

/// A foot on the ground of somebody whom a vehicle carries.
pub(super) struct Foot {
    at: Vec3,
    /// Where it left its last print, and which way that points.
    print: Option<(Vec3, f32)>,
}

impl Foot {
    /// How it goes on when it is here now, and whether it leaves a print there. A foot that slides or still comes down does not, and neither does
    /// one that stands where its last print is.
    pub(super) fn goes(before: Option<&Self>, to: &Footfall, passed: Option<f32>) -> (Self, bool) {
        let stands = passed.is_none_or(|passed| before.is_some_and(|it| it.at.distance(to.at) <= SLOW * passed + 0.001));
        let print = before.and_then(|it| it.print);
        let turned = |yaw: f32| Quat::from_rotation_z(yaw).angle_between(Quat::from_rotation_z(to.yaw));
        let new = stands && print.is_none_or(|(at, yaw)| at.distance(to.at) > 0.04 || turned(yaw) > 0.2);
        (Self { at: to.at, print: if new { Some((to.at, to.yaw)) } else { print } }, new)
    }
}

/// Whether the strip went on to this second by itself in so many seconds. Somebody can hurry on it a little. A line that the player skips, an
/// answer and a wait that begins again all go on elsewhere, and nothing slides there.
pub(super) fn goes_on(last: Option<f64>, second: f64, passed: f32) -> bool {
    last.is_some_and(|last| (-1e-6..=f64::from(passed) * 2.0 + 0.01).contains(&(second - last)))
}

/// A foot that is slower than this stands, in metres a second.
const SLOW: f32 = 0.5;
/// Metres over soft ground from which a foot begins to go in, and at which it does so all the way.
const COMES_DOWN: [f32; 2] = [0.035, 0.005];

/// How much lower the feet of somebody have to be who stands in soft ground, and not on it. The vehicle that has her there knows nothing of it.
pub(super) fn goes_in(snow: &Snow, human: &heaven_anim::Human, posed: &heaven_anim::Posed, sole: f32, parts: &[Part]) -> [f32; 2] {
    let soles: Vec<Vec3> = pads(human, sole).iter().filter(|it| it.sole.is_some()).map(|it| it.lies(posed).at).collect();
    let mut each = soles.chunks_exact(soles.len() / 2).map(|soles| {
        if parts.iter().any(|it| it.holds(snow, soles[0])) {
            return 0.0;
        }
        snow.ground.solids.fetch(soles[0], 2.0);
        let gaps = soles.iter().filter_map(|at| snow.gives(*at).map(|(high, sinks)| (at.z - high, sinks)));
        let Some((gap, sinks)) = gaps.min_by(|a, b| a.0.total_cmp(&b.0)) else { return 0.0 };
        let share = ((COMES_DOWN[0] - gap) / (COMES_DOWN[0] - COMES_DOWN[1])).clamp(0.0, 1.0);
        (gap + sinks).clamp(-0.03, 0.05) * share * share * (3.0 - 2.0 * share)
    });
    std::array::from_fn(|_| each.next().unwrap_or(0.0))
}

impl Stage {
    /// Whoever stands in soft ground sinks, with what she holds. What the staging moves by itself goes along as far as a hand is at it, and no
    /// deeper than the ground, so that nobody's fingers are under the thing that she takes.
    pub(super) fn sink(&mut self, second: f64) {
        let Some(prints) = self.prints.iter().find(|it| it.place == self.was) else { return };
        let mut along = vec![0.0f32; self.moment.things.len()];
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, who) in self.plan.cast().enumerate() {
            let sinks = prints.sinks(index, second);
            let rides = self.moves.iter().any(|it| it.0 == who.name) || self.mounts.iter().any(|it| it.0 == who.name);
            let person = &mut self.moment.people[index];
            if sinks == 0.0 || rides || person.body.is_empty() {
                continue;
            }
            build(&mut self.built[index], who, &self.people);
            if let Some(built) = self.built[index].as_ref().filter(|_| person.present) {
                let (human, posed) = (&built.human, built.human.place(&built.pose(&person.body)));
                let palms = [0, 1].map(|side| posed.bone(human.arm[side].end).at.midpoint(posed.bone(human.fingers[side][2][0]).at));
                for (along, (thing, _)) in along.iter_mut().zip(self.moment.things.iter().zip(&self.holds)).filter(|it| it.1.0.visible && it.1.1.is_none()) {
                    let near = palms.iter().map(|it| it.distance(thing.place.at)).fold(f32::INFINITY, f32::min);
                    let goes = goes_along(near) * sinks.min((thing.place.at.z - person.body[0].at.z).max(0.0));
                    *along = if goes.abs() > along.abs() { goes } else { *along };
                }
            }
            person.body[0].at.z -= sinks;
            self.moment.things.iter_mut().zip(&self.holds).filter(|(_, by)| by.as_ref() == Some(&who.name)).for_each(|(it, _)| it.place.at.z -= sinks);
            if let Some(view) = self.moment.view.as_mut().filter(|_| who.viewer) {
                view.at.z -= sinks;
            }
        }
        self.moment.things.iter_mut().zip(along).for_each(|(it, along)| it.place.at.z -= along);
    }

    /// From now on the one whose eyes the camera is has a body while he walks himself. `data` is the folder BuildData. It takes a moment the
    /// first time, because all his recordings have to fit him.
    /// With `None` his body walks without recordings and opens no clips.
    pub fn embodies(&mut self, data: Option<&Path>) -> bool {
        if std::mem::replace(&mut self.embodied, true) {
            return self.stride.is_some();
        }
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return false };
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], who, &self.people);
        self.stride = self.built[index].as_ref().map(|built| Walks::open(who, data, &self.people, &built.human));
        self.stride.is_some()
    }

    /// Press the soles that came down in the last call to `walks` into the same ground the player walks on.
    pub fn footprints(&mut self, solids: &crate::solid::Solids) {
        let (Some(walks), Some(tracks)) = (&self.stride, &mut self.tracks) else { return };
        for foot in walks.footfalls() {
            tracks.steps(solids, &foot);
        }
    }

    /// Where he is in the next picture, or none when he does not walk himself. `ground` gives the height of what a foot stands on there. Say it
    /// for every picture after `passed` and `mounts`. Gives how his steps go.
    pub fn walks(&mut self, to: Option<&Goes>, ground: &dyn Fn(Vec2) -> f32) -> Option<Beat> {
        let walks = self.stride.as_mut()?;
        let (index, who) = self.plan.cast().enumerate().find(|(_, it)| it.viewer)?;
        let rides = self.mounts.iter().any(|it| it.0 == who.name && it.1.much >= 1.0);
        walks.step(to.filter(|_| !rides), ground, self.bodies[index].as_ref().map_or(0.0, Body::lift), self.passed);
        walks.beat()
    }

    /// Whether the staging has his hands, his body, or nothing of him in this picture.
    fn held(&self, who: &str) -> Held {
        Held {
            directed: !self.alone,
            glide: self.plan.glide(),
            staged: self.carry.as_ref().is_some_and(|it| it.staged.is_some()),
            rides: self.mounts.iter().any(|it| it.0 == who),
        }
    }

    /// Lays how he walks over how the staging has him. Whatever has its hands on him comes after this.
    pub(super) fn strides(&mut self) {
        let Some(walks) = self.stride.as_ref().filter(|it| self.alone && it.is_on()) else { return };
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let held = self.held(&who.name);
        let person = &mut self.moment.people[index];
        // Staged hands belong to the staged body, and only his legs go on below that.
        if let Some(built) = self.built[index].as_ref().filter(|_| !held.staged || held.rides) {
            if walks.lay(built, person) {
                (person.present, person.head) = (true, self.whole);
            }
        }
    }

    /// From a body that somebody else has to his own, and back.
    pub(super) fn melt(&mut self) {
        let Some((index, who)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let held = self.held(&who.name);
        let (Some(walks), Some(Some(built))) = (&mut self.stride, self.built.get(index)) else { return };
        if self.alone && self.carry.is_none() && !held.rides && !walks.is_on() {
            // Nobody sees anything of him, so there is nothing to come from.
            return walks.cut();
        }
        let things = self.moment.things.iter_mut().zip(&self.holds).filter(|(it, by)| it.visible && by.as_ref() == Some(&who.name)).map(|it| it.0);
        walks.shows(held, built, &mut self.moment.people[index], things, self.passed);
    }

    /// Puts everybody whom a vehicle carries on it.
    pub(super) fn mount(&mut self) {
        self.built.resize_with(self.plan.cast().len(), || None);
        for (who, mount) in &self.mounts {
            let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.name == *who) else { continue };
            let person = &mut self.moment.people[index];
            if person.body.is_empty() {
                continue;
            }
            build(&mut self.built[index], about, &self.people);
            let Some(built) = &self.built[index] else { continue };
            if about.viewer && self.alone {
                (person.present, person.head) = (true, self.whole);
            }
            let human = &built.human;
            let before = built.pose(&person.body);
            let stood = human.place(&before);
            let (mut pose, mut posed) = (before.clone(), stood.clone());
            let lift = self.bodies[index].as_ref().map_or(0.0, Body::lift);
            heaven_anim::mount::mount(human, &mut pose, &mut posed, mount, lift);
            if let Some(snow) = self.snow.iter().find(|it| it.place == self.was) {
                let sole = self.bodies[index].as_ref().map_or(0.0, Body::sole);
                let deeper = goes_in(snow, human, &posed, sole, &self.parts);
                if deeper != [0.0; 2] {
                    let mut mount = *mount;
                    mount.soles.iter_mut().zip(deeper).for_each(|(sole, deeper)| sole.at.z -= deeper);
                    (pose, posed) = (before.clone(), stood.clone());
                    heaven_anim::mount::mount(human, &mut pose, &mut posed, &mount, lift);
                }
            }
            built.put(&pose, &before, &mut person.body);
            person.busy = [1.0; 2];
            // What is at a foot goes with that foot, and what is in a hand with that hand.
            let ends = [human.arm, human.leg].concat();
            for (thing, _) in self.moment.things.iter_mut().zip(&self.holds).filter(|(thing, by)| thing.visible && by.as_ref() == Some(who)) {
                let far = |bone: u16| stood.bone(bone).at.distance_squared(thing.place.at);
                let Some(bone) = ends.iter().map(|it| it.end).min_by(|a, b| far(*a).total_cmp(&far(*b))) else { continue };
                thing.place = thing.place.against(stood.bone(bone)).within(posed.bone(bone));
            }
        }
    }

    /// Puts the hands of the one who looks round what he lifts. On foot he has no staged body, so then he stands under his own eyes.
    pub(super) fn carries(&mut self) {
        let Some(carry) = &self.carry else { return };
        let Some((index, about)) = self.plan.cast().enumerate().find(|(_, it)| it.viewer) else { return };
        let person = &mut self.moment.people[index];
        if person.body.is_empty() {
            return;
        }
        self.built.resize_with(self.plan.cast().len(), || None);
        build(&mut self.built[index], about, &self.people);
        let Some(built) = &self.built[index] else { return };
        (person.present, person.head) = (true, self.whole);
        let human = &built.human;
        let before = built.pose(&person.body);
        let (mut pose, mut posed) = (before.clone(), human.place(&before));
        if let Some(stays) = carry.staged {
            let head = posed.bone(human.head());
            let turn = human.turned(&posed, human.head());
            let eyes = heaven_anim::Place::new(head.at + turn * heaven_anim::mount::EYES, turn);
            let mut moved = brought(eyes, carry.eyes, (!stays).then_some(carry.feet.turn));
            // A body at rest faces the other way than a view does.
            let round = Quat::from_rotation_z(std::f32::consts::PI);
            let (view, looks) = (heaven_anim::Place::new(eyes.at, eyes.turn * round), carry.looks * round);
            if !stays {
                let low = human.arm.iter().map(|it| eyes.at.z - posed.bone(it.end).at.z).fold(f32::INFINITY, f32::min);
                moved = follows(moved, carry.eyes, looks, low);
            }
            person.body[0] = person.body[0].within(&moved);
            person.busy = [1.0; 2];
            for (thing, _) in self.moment.things.iter_mut().zip(&self.holds).filter(|(_, by)| by.as_ref() == Some(&about.name)) {
                let lips = at_lips(thing.place, view, carry.eyes, looks);
                thing.place = lips.unwrap_or(heaven_anim::Place { scale: thing.place.scale, ..thing.place.within(&moved) });
            }
            for (lamp, _) in self.moment.lamps.iter_mut().zip(&self.shines).filter(|(_, by)| by.0.as_ref() == Some(&about.name)) {
                lamp.place = lamp.place.within(&moved);
            }
            // Hands at something that has its place keep the body that belongs to them.
            if let Some(walks) = self.stride.as_ref().filter(|_| !stays) {
                walks.steps_under(built, person);
            }
            return;
        }
        let rides = self.mounts.iter().any(|it| it.0 == about.name);
        let walks = !rides && self.stride.as_ref().is_some_and(Walks::is_on);
        if !rides && !walks {
            let lift = self.bodies[index].as_ref().map_or(0.0, Body::lift);
            heaven_anim::mount::mount(human, &mut pose, &mut posed, &standing(human, carry.feet, carry.eyes, carry.looks), lift);
        }
        // The arm of somebody who walks swings until it is at something.
        hold(human, &mut pose, &mut posed, &carry.hands, carry.feet.turn, !rides && !walks);
        built.put(&pose, &before, &mut person.body);
        person.busy = if walks { busy(&carry.hands) } else { [1.0; 2] };
    }

    /// Lays the parts of a vehicle that glide on the snow that one sees at a second, and whoever stands on them goes along. Call it after
    /// `mounts` is set.
    pub fn glide<'a>(&mut self, second: f64, parts: impl Iterator<Item = (&'a str, &'a mut Affine3A)>) {
        self.parts.clear();
        let here = self.plan.place_at(second);
        let Some(at) = self.snow.iter().position(|it| it.place == here) else { return };
        if !self.brought[at].is_empty()
            && let Some(ground) = self.snow[at].ground.as_mut()
        {
            // The picture itself comes after this, and what it brings along has to carry a runner already.
            let mut moment = self.plan.at(second);
            if let Some(next) = self.next.iter().find(|it| it.name == here) {
                moment.go(&next.lies);
            }
            let way = self.played.clone().unwrap_or_else(|| self.plan.beat_at(second).map(|beat| self.plan.way(beat)).unwrap_or_default());
            bring(ground, &self.brought[at], &self.plan, &moment, &way, second);
        }
        let snow = &self.snow[at];
        let mut lain = Vec::new();
        let mut others = Vec::new();
        // Whatever has no size is nowhere.
        for (mesh, place) in parts.filter(|it| it.1.matrix3.determinant().abs() > 1e-9) {
            let (scale, turn, at) = place.to_scale_rotation_translation();
            let was = heaven_anim::Place { at, turn, scale };
            if snow.is_runner(mesh) {
                let mut lies = snow.lay(mesh, was);
                if let Some(lies) = &mut lies {
                    // Into the snow that fell since, as its track goes.
                    lies.at.z -= self.tracks.as_ref().filter(|it| it.place == snow.place).map_or(0.0, |it| it.deeper(&snow.ground.solids, lies.at));
                    *place = lies.matrix();
                    lain.push((mesh, was, *lies));
                }
                self.parts.push(Part { mesh: mesh.into(), place: lies.unwrap_or(was), rests: lies.is_some() });
            } else if snow.under(mesh).is_none() {
                others.push((was, place));
            }
        }
        // What is fixed on a runner goes along with it, such as the parts of a binding.
        for (was, place) in others {
            if let Some((_, from, to)) = snow.carrier(&lain, was.at, 0.06) {
                *place = was.against(from).within(to).matrix();
            }
        }
        let lain: Vec<_> = lain.into_iter().map(|it| (it.1, it.2)).collect();
        for (_, mount) in &mut self.mounts {
            let soles = mount.soles.map(|sole| {
                let far = |it: &(heaven_anim::Place, heaven_anim::Place)| it.0.at.distance(sole.at);
                let runner = lain.iter().filter(|it| far(it) < 0.2).min_by(|a, b| far(a).total_cmp(&far(b)));
                runner.map_or(sole, |(was, lies)| sole.against(was).within(lies))
            });
            // Her knees take the bumps, so her hips and her eyes stay calm.
            mount.soles = soles;
        }
    }

    /// Leaves everything in the ground of whoever plays that the plan does not work out: the runners and poles of the staging, and the feet of
    /// whoever a vehicle carries. What the vehicle itself has on the ground is not in it, because the game leaves that. `passed` counts the seconds
    /// since the last picture, and is none after a cut. `strip` is the same for what the strip moves, and also none when that went on elsewhere.
    /// `lifted` is from [`Self::rest`].
    pub(super) fn tread(&mut self, way: &[usize], second: f64, passed: Option<f32>, strip: Option<f32>, lifted: &HashMap<usize, heaven_anim::Place>) {
        if passed.is_none() {
            self.stands.clear();
        }
        let mut parts = std::mem::take(&mut self.parts);
        let Some(snow) = self.snow.iter().find(|it| it.place == self.was) else { return };
        let Some(tracks) = self.tracks.as_mut().filter(|it| it.place == self.was && it.is_soft()) else { return };
        let solids = &snow.ground.solids;
        // What somebody puts down later is not there before that moment.
        let worn = self.plan.worn(way, second);
        let there =
            |name: &str| worn.iter().find(|it| it.who.strip_prefix("Prop_") == Some(name) && it.switch == "there").is_none_or(|it| it.state == Some("yes"));
        let seen = |(_, ((name, mesh, _), it)): &(usize, ((&str, &str, _), &crate::plan::Thing))| it.visible && snow.under(mesh).is_some() && there(name);
        let things: Vec<_> = self.plan.things().zip(&self.moment.things).enumerate().filter(seen).collect();
        // The tracks lay a runner on the ground themselves, so they get it as it was before that.
        let places = things.iter().map(|(index, ((name, mesh, _), it))| (*name, *mesh, lifted.get(index).unwrap_or(&it.place).matrix()));
        tracks.staged(solids, places, strip);
        let walks = self.stride.as_ref().is_some_and(Walks::is_on);
        let driven = |who: &str| self.mounts.iter().any(|it| it.0 == who) || self.moves.iter().any(|it| it.0 == who);
        if !self.plan.cast().any(|it| driven(&it.name)) {
            return self.stands.clear();
        }
        let staged = things.into_iter().filter(|(_, ((_, mesh, _), _))| snow.is_runner(mesh));
        parts.extend(staged.map(|(index, ((_, mesh, _), it))| Part { mesh: mesh.into(), place: it.place, rests: lifted.contains_key(&index) }));
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, about) in self.plan.cast().enumerate() {
            let person = &self.moment.people[index];
            let carried = driven(&about.name) && !(walks && about.viewer) && person.present && !person.body.is_empty();
            if carried {
                build(&mut self.built[index], about, &self.people);
            }
            let Some(built) = self.built[index].as_ref().filter(|_| carried) else {
                self.stands.retain(|it, _| it.0 != index);
                continue;
            };
            let posed = built.human.place(&built.pose(&person.body));
            let soles = pads(&built.human, self.bodies[index].as_ref().map_or(0.0, Body::sole));
            let soles: Vec<Vec3> = soles.iter().filter(|it| it.sole.is_some()).map(|it| it.lies(&posed).at).collect();
            for (side, soles) in soles.chunks_exact(soles.len() / 2).enumerate() {
                let on = |at: &Vec3| snow.gives(*at).is_some_and(|it| at.z - it.0 < COMES_DOWN[1]);
                // A foot on a runner has that between it and the ground.
                if parts.iter().any(|it| it.holds(snow, soles[0])) || !soles.iter().any(on) {
                    self.stands.remove(&(index, side));
                    continue;
                }
                let [heel, ball] = built.human.sole(&posed, side);
                let along = ball - heel;
                let to = Footfall { at: heel.midpoint(ball), yaw: (-along.x).atan2(along.y) };
                let (foot, new) = Foot::goes(self.stands.get(&(index, side)), &to, passed);
                self.stands.insert((index, side), foot);
                if new {
                    tracks.steps(solids, &to);
                }
            }
        }
    }

    /// Lays every runner of the staging on the snow. Whoever stands on them goes along, and her knees take what differs between both. Gives where
    /// each of those things was before that.
    pub(super) fn rest(&mut self) -> HashMap<usize, heaven_anim::Place> {
        let mut lifted = HashMap::new();
        let Some(snow) = self.snow.iter().find(|it| it.place == self.was) else { return lifted };
        let meshes: Vec<bool> = self.plan.things().map(|it| snow.is_runner(it.1)).collect();
        if !meshes.contains(&true) {
            return lifted;
        }
        let names: Vec<&str> = self.plan.things().map(|it| it.1).collect();
        let shown = |things: &[crate::plan::Thing], it: usize| meshes[it] && things[it].visible;
        let mut trod = vec![false; names.len()];
        self.built.resize_with(self.plan.cast().len(), || None);
        for (index, about) in self.plan.cast().enumerate() {
            let person = &mut self.moment.people[index];
            if person.body.is_empty() || !person.present {
                continue;
            }
            build(&mut self.built[index], about, &self.people);
            let Some(built) = &self.built[index] else { continue };
            let human = &built.human;
            let before = built.pose(&person.body);
            let mut posed = human.place(&before);
            let held = |it: usize| self.holds[it].as_ref() == Some(&about.name);
            let mut feet: [Option<(usize, heaven_anim::Place)>; 2] = [None; 2];
            for it in 0..names.len() {
                if !shown(&self.moment.things, it) || trod[it] || !(held(it) || self.holds[it].is_none()) {
                    continue;
                }
                let place = self.moment.things[it].place;
                // Her ankle is right over the middle of a runner that she stands on. The one in her hand is none, and neither is one beside her.
                let side = (0..2).find(|side| {
                    let ankle: Vec3 = heaven_anim::Place::new(posed.bone(human.leg[*side].end).at, Quat::IDENTITY).against(&place).at;
                    ankle.truncate().length() < 0.1 && (0.0..0.25).contains(&ankle.z)
                });
                if let (Some(side), Some(lies)) = (side, snow.lay(names[it], place)) {
                    (feet[side], trod[it]) = (Some((it, lies)), true);
                    lifted.insert(it, place);
                }
            }
            if feet.iter().all(Option::is_none) {
                continue;
            }
            let goals = [0, 1].map(|side| {
                let (it, lies) = feet[side]?;
                Some(posed.bone(human.leg[side].end).against(&self.moment.things[it].place).within(&lies))
            });
            // Her body goes up or down with the lower one of both, and a foot without a runner stays. While a ride carries her, her knees take it all.
            let rides = self.mounts.iter().find(|it| it.0 == about.name).map_or(0.0, |it| it.1.much);
            let up = [0, 1]
                .map(|side| goals[side].map_or(0.0, |it: heaven_anim::Place| it.at.z - posed.bone(human.leg[side].end).at.z))
                .into_iter()
                .fold(f32::INFINITY, f32::min)
                * (1.0 - rides);
            person.body[0].at.z += up;
            for it in (0..names.len()).filter(|it| held(*it)) {
                self.moment.things[it].place.at.z += up;
            }
            if let Some(view) = self.moment.view.as_mut().filter(|_| about.viewer) {
                view.at.z += up;
            }
            let raised = built.pose(&person.body);
            let mut pose = raised.clone();
            pose.place(&human.skeleton, &mut posed);
            for side in [0, 1] {
                let goal = goals[side].unwrap_or_else(|| {
                    let foot = *posed.bone(human.leg[side].end);
                    heaven_anim::Place { at: foot.at - Vec3::Z * up, ..foot }
                });
                human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, goal.at, goal.turn);
            }
            built.put(&pose, &raised, &mut person.body);
            for (it, lies) in feet.into_iter().flatten() {
                self.moment.things[it].place = lies;
            }
        }
        for it in 0..names.len() {
            let place = self.moment.things[it].place;
            let lies = if shown(&self.moment.things, it) && !trod[it] { snow.lay(names[it], place) } else { None };
            if let Some(lies) = lies {
                self.moment.things[it].place = lies;
                lifted.insert(it, place);
            }
        }
        lifted
    }
}
