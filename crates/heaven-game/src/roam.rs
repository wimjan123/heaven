//! Somebody who walks through a place by himself while a scene plays around him: his body, the doors he opens, and the thing in front of
//! him that he can use or look at.

use std::path::Path;

use anyhow::Result;
use glam::{Affine3A, Quat, Vec2, Vec3, Vec3Swizzles, vec2};
use heaven_asset::Camera;
use heaven_scene::{Atlas, Ground, Lies, Store, atlas::ahead, ground::Control, solid::Solids, tracks::Footfall};

use crate::{
    About,
    pad::Pad,
    traces::{Ajar, Moved, is_sound},
    walker::{EYES, Gait, STILL, Steer, Walker, around, course},
};

/// The keys that he holds down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub ahead: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub hurries: bool,
    /// The button for whatever is in front of him, for something that takes time or that turns in his hands.
    pub uses: bool,
    /// Where a stick goes, to the right and ahead.
    pub way: Vec2,
    /// Pressure on the left and right triggers, independent of movement and of each other.
    pub triggers: [f32; 2],
}

impl Held {
    /// Where all of it together leads him, to the right and ahead of what he sees, up to a length of 1.
    pub fn goes(&self) -> Vec2 {
        let side = |yes: bool, no: bool| f32::from(u8::from(yes)) - f32::from(u8::from(no));
        (vec2(side(self.right, self.left), side(self.ahead, self.back)).normalize_or_zero() + self.way).clamp_length_max(1.0)
    }

    /// These keys together with the controller in his hands, if there is one.
    pub fn with(self, pad: Option<&Pad>) -> Self {
        Self {
            way: pad.map_or(Vec2::ZERO, Pad::way),
            triggers: pad.map_or([0.0; 2], |it| it.triggers),
            hurries: self.hurries || pad.is_some_and(Pad::hurries),
            uses: self.uses || pad.is_some_and(|it| it.uses),
            ..self
        }
    }
}

/// The longest step in which he is moved, in seconds.
const STEP: f32 = 1.0 / 30.0;
/// The shapes this far around him are there before he comes near them, in metres.
const AROUND: f32 = 14.0;
/// He uses a door from this near, and has to look at a thing within this many radians.
const DOOR: f32 = 1.7;
const AIM: f32 = 0.6;
/// Doors that are this near to each other stand side by side.
const BESIDE: f32 = 3.5;
/// Seconds in which a door swings open or shut.
const SWINGS: f32 = 0.9;
/// Degrees that somebody can push it open at most.
const WIDE: f32 = 170.0;
/// Seconds in which a door that he keeps from opening swings back a little, and in which it then waits until he made room.
const RECOILS: f32 = 0.25;
const YIELDS: f32 = 0.9;
/// Metres from the middle of him to that of each foot, in a walk and when he stands.
const ASIDE: f32 = 0.09;
/// Whoever stands sets his feet anew when he turned so far on the spot, in radians, or was moved so far, in metres.
const TURNS: f32 = 0.7;
const SHIFTS: f32 = 0.15;

/// A door, and how far it is open from 0 to 1.
#[derive(Clone, Debug, Default)]
struct Door {
    open: f32,
    wants: bool,
    /// How far it was open when somebody last opened or shut it.
    from: f32,
    /// It opens to the other side than its place says, because whoever opened it stood there.
    other: bool,
    /// The scene moves it, so he leaves it alone.
    staged: bool,
    /// Somebody walked against it, so it stands where he left it.
    pushed: bool,
    /// Seconds that it still leaves room for whoever stood in its way.
    yields: f32,
    /// Its parts among the solids, and where each of them is on the leaf while it is shut.
    pieces: Vec<(usize, Affine3A)>,
}

impl Door {
    /// Where it stands when it is this far open.
    fn stands(&self, control: &Control, open: f32) -> Affine3A {
        stands(control, if self.other { -open } else { open })
    }
}

/// Something in front of him, by its number in the list that he was given, or a door.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aims {
    Thing(usize),
    Door(usize),
    /// What he drives.
    Ride,
    /// What he does with his hands.
    Hands,
}

pub struct Roam {
    pub ground: Ground,
    pub walker: Walker,
    pub held: Held,
    /// Radians to the left and up that he turned since the last step.
    pub look: Vec2,
    doors: Vec<Door>,
    /// He put a foot down in the last step, and where.
    pub trod: Vec<Vec3>,
    /// Where each foot came down in the last step, for the prints that he leaves. Whoever moves his legs may say it better, before [`crate::Game`]
    /// takes them.
    pub feet: Vec<Footfall>,
    /// Where he set both feet when he came to a stand.
    rests: Option<(Vec3, f32)>,
    /// The middle of a door that wants to open and cannot, because he stands where it goes.
    pub jams: Option<Vec3>,
    fetched: Vec3,
    /// Where the map has each loose thing that a scene has now.
    homes: Vec<Option<Affine3A>>,
    /// Where the map itself has each of them, and where he put it.
    mapped: Vec<Affine3A>,
    put: Vec<Option<Affine3A>>,
}

impl Roam {
    pub fn open(root: &Path, store: &Store, own: &Path, atlas: &Atlas, about: &About, place: &str, lies: Option<Lies>) -> Result<Self> {
        let ground = Ground::open(store, &root.join("BuildData"), own, atlas, place)?;
        let start = lies.or(ground.start).unwrap_or_default();
        let doors = ground.controls.iter().map(|it| hung(it, &ground.solids)).collect();
        let mut made = Self {
            walker: Walker::new(Gait::open(root, about)?, start),
            ground,
            held: Held::default(),
            look: Vec2::ZERO,
            doors,
            trod: Vec::new(),
            feet: Vec::new(),
            rests: None,
            jams: None,
            fetched: Vec3::INFINITY,
            homes: Vec::new(),
            mapped: Vec::new(),
            put: Vec::new(),
        };
        made.walker.leans_over = about.walk.body;
        made.maps();
        made.put(start);
        Ok(made)
    }

    /// Puts him somewhere at once, on the floor there and beside whatever stands in the way.
    pub fn put(&mut self, lies: Lies) {
        self.ground.solids.fetch(lies.at, 6.0);
        self.fetched = lies.at;
        let feet = free(self, lies.at);
        self.walker.put(Lies::new(feet, lies.yaw));
        self.rests = None;
    }

    /// Remembers where the map has what may move.
    fn maps(&mut self) {
        self.mapped = self.ground.loose.iter().map(|it| self.ground.solids.place(it.2)).collect();
        self.put.resize(self.mapped.len(), None);
    }

    /// Puts a loose thing of the place elsewhere, by the name of its actor. False when there is none, or when nothing can stand like that. While a
    /// scene has it, it goes there when that lets go of it.
    pub fn moves(&mut self, name: &str, to: Affine3A) -> bool {
        let Some(index) = self.ground.loose.iter().position(|it| it.0 == name).filter(|_| is_sound(&to)) else { return false };
        self.moves_to(index, to);
        true
    }

    fn moves_to(&mut self, index: usize, to: Affine3A) {
        self.put[index] = Some(to).filter(|it| *it != self.mapped[index]);
        match self.homes.get_mut(index).and_then(Option::as_mut) {
            Some(home) => *home = to,
            None => self.ground.solids.shift(self.ground.loose[index].2, to),
        }
    }

    /// Everything that he left elsewhere than the map has it.
    pub fn left(&self) -> Vec<Moved> {
        let doors = self.ground.controls.iter().zip(&self.doors).filter(|it| it.1.open > 0.0 || it.1.wants);
        let doors = doors.map(|(control, door)| {
            let ajar = Ajar { open: door.open, wants: door.wants, other: door.other, pushed: door.pushed };
            Moved::new(&control.name, control.place, door.stands(control, door.open), Some(ajar))
        });
        let things = self.ground.loose.iter().zip(&self.mapped).zip(&self.put);
        doors.chain(things.filter_map(|((thing, from), to)| Some(Moved::new(&thing.0, *from, (*to)?, None)))).collect()
    }

    /// Everything stands as he left it, and the rest as the map has it. He stands free of it.
    pub fn restores(&mut self, left: &[Moved]) {
        for (door, control) in self.doors.iter_mut().zip(&self.ground.controls) {
            let ajar = left.iter().find(|it| it.is(&control.name, control.place)).and_then(|it| it.door);
            if ajar.is_none() && door.open == 0.0 && !door.wants {
                continue;
            }
            let Ajar { open, wants, other, pushed } = ajar.unwrap_or_default();
            (door.open, door.wants, door.other, door.pushed, door.from, door.yields) = (open, wants, other, pushed, open, 0.0);
            if !door.staged {
                let place = door.stands(control, open);
                door.pieces.iter().for_each(|(piece, on)| self.ground.solids.shift(*piece, place * *on));
            }
        }
        for index in 0..self.ground.loose.len() {
            let from = self.mapped.get(index).copied().unwrap_or_default();
            let to = left.iter().find(|it| it.door.is_none() && it.is(&self.ground.loose[index].0, from)).map(Moved::place);
            if to.is_some() || self.put[index].is_some() {
                self.moves_to(index, to.unwrap_or(from));
            }
        }
        if !left.is_empty() {
            self.put(Lies::new(self.walker.feet, self.walker.yaw));
        }
    }

    /// Goes on from the eyes of a camera that had him until now.
    pub fn takes_over(&mut self, camera: &Camera) {
        let ahead = camera.turn * Vec3::Y;
        self.ground.solids.fetch(camera.eye, 6.0);
        // On the floor below his eyes, however low the camera was.
        let down = camera.eye.with_z(camera.eye.z - EYES);
        let floor = self.ground.solids.floor(down.with_z(camera.eye.z - 0.3), 0.0, EYES + 1.0, 0.1).map_or(down, |it| down.with_z(it.high));
        self.put(Lies::new(floor, course(ahead)));
        self.walker.pitch = ahead.z.atan2(ahead.xy().length()).clamp(-0.8, 0.8);
    }

    /// Lets time pass. `others` are the feet of everybody else.
    pub fn tick(&mut self, others: &[Vec3], seconds: f32) {
        if self.fetched.distance(self.walker.feet) > AROUND / 3.0 {
            self.fetched = self.walker.feet;
            self.ground.solids.fetch(self.fetched, AROUND);
        }
        self.trod.clear();
        self.feet.clear();
        self.swing(others, seconds);
        let parts = (seconds / STEP).ceil().max(1.0);
        for part in 0..parts as usize {
            let look = if part == 0 { std::mem::take(&mut self.look) } else { Vec2::ZERO };
            let steer = Steer { way: self.held.goes(), look, hurries: self.held.hurries, faces: None };
            let flew = self.walker.on.is_none();
            let falls = self.walker.step(&self.ground.solids, others, &steer, seconds / parts);
            if falls {
                self.trod.push(self.walker.feet);
            }
            self.sets(falls, flew);
        }
        self.pushes(seconds);
    }

    /// Where his feet come down: one of them in a step, and both when he lands or comes to a stand.
    fn sets(&mut self, falls: bool, flew: bool) {
        let walker = &self.walker;
        if walker.on.is_none() {
            self.rests = None;
            return;
        }
        let (at, yaw) = (walker.feet, walker.faces());
        let foot = |side: f32| Footfall { at: at + ahead(yaw + std::f32::consts::FRAC_PI_2) * side * ASIDE, yaw };
        let both = if walker.pace() < STILL {
            let again = self.rests.is_none_or(|(was, faced)| was.distance(at) > SHIFTS || around(yaw - faced).abs() > TURNS);
            if again {
                self.rests = Some((at, yaw));
            }
            again
        } else {
            self.rests = None;
            flew
        };
        if both {
            self.feet.extend([foot(1.0), foot(-1.0)]);
        } else if falls {
            // The left one lands at every whole pair, and the right one halfway.
            let left = (walker.paces * 2.0).floor().rem_euclid(2.0) == 0.0;
            self.feet.push(foot(if left { 1.0 } else { -1.0 }));
        }
    }

    /// Whoever walks against the leaf of an open door takes it along, so that no leaf ever shuts him in.
    fn pushes(&mut self, seconds: f32) {
        let goes = self.held.goes();
        if goes == Vec2::ZERO {
            return;
        }
        let at = self.walker.feet + Vec2::from_angle(self.walker.yaw).rotate(goes.normalize()).extend(0.0) * 0.05;
        for (door, control) in self.doors.iter_mut().zip(&self.ground.controls) {
            let rests = door.pushed || door.open == f32::from(u8::from(door.wants));
            if door.staged || !rests || door.open < 0.02 || control.middle.distance(at) > control.half.x * 2.0 + 1.5 {
                continue;
            }
            let solids = &mut self.ground.solids;
            let other = door.other;
            let step = seconds / SWINGS;
            // Pushed on it goes further than somebody opens it, up to whatever it meets.
            let most = if control.slide == 0.0 { (WIDE / control.swing.abs().max(1.0)).max(1.0) } else { 1.0 };
            let on = (door.open + step).min(most);
            let goes_on = on <= 1.0 || clears(solids, control, if other { -on } else { on }, at.z);
            let mut deep = |open: f32| {
                door.pieces.iter().for_each(|(piece, on)| solids.shift(*piece, stands(control, if other { -open } else { open }) * *on));
                solids.push(at, &crate::walker::BODY, &|it| door.pieces.iter().all(|own| own.0 != it)).map_or(0.0, |it| it.length())
            };
            let was = deep(door.open);
            if was > 0.0 {
                let to = [(door.open - step).max(0.0), if goes_on { on } else { door.open }];
                let [back, on] = to.map(&mut deep);
                let to = if back < on { to[0] } else { to[1] };
                if back.min(on) < was {
                    // The last bit it falls shut by itself.
                    (door.open, door.pushed, door.wants) = (to, to >= 0.08, to >= 0.08);
                }
            }
            let _ = deep(door.open);
        }
    }

    fn swing(&mut self, others: &[Vec3], seconds: f32) {
        self.jams = None;
        for (index, door) in self.doors.iter_mut().enumerate().filter(|it| !it.1.staged && !it.1.pushed) {
            let control = &self.ground.controls[index];
            door.yields = (door.yields - seconds).max(0.0);
            let mut goal = f32::from(u8::from(door.wants));
            if door.yields > 0.0 {
                self.jams = Some(control.middle);
                // Between a leaf that stays against him and whatever is behind him he could never take a step again.
                // It goes back to where there was room for it, and somebody can have pushed it further than it opens by itself.
                let back = if door.wants { 0.0 } else { door.from.max(1.0) };
                goal = if door.yields > YIELDS - RECOILS { back } else { door.open };
            }
            if door.open == goal {
                continue;
            }
            // It starts and ends softly.
            let step = seconds / SWINGS * (0.5 + 3.2 * door.open * (1.0 - door.open)).max(0.5);
            let next = door.open + (goal - door.open).clamp(-step, step);
            // It waits for whoever stands in its way.
            let other = door.other;
            let leaf = |open: f32| stands(control, if other { -open } else { open });
            let far = control.half.x * 2.0;
            let hits = |at: &Vec3| {
                let own = leaf(next).inverse().transform_point3(*at + Vec3::Z * 0.8) - leaf(0.0).inverse().transform_point3(control.middle);
                own.x.abs() < control.half.x && own.y.abs() < control.half.y + 0.22 && at.distance(control.middle) < far + 1.0
            };
            if others.iter().any(hits) {
                continue;
            }
            let solids = &mut self.ground.solids;
            let mut shift = |open: f32| door.pieces.iter().for_each(|(piece, on)| solids.shift(*piece, leaf(open) * *on));
            shift(next);
            if hits(&self.walker.feet) {
                // The leaf takes him along, unless there is no room for him behind it.
                let Some(feet) = gives_way(&self.ground.solids, self.walker.feet) else {
                    let solids = &mut self.ground.solids;
                    door.pieces.iter().for_each(|(piece, on)| solids.shift(*piece, leaf(door.open) * *on));
                    self.jams = Some(control.middle);
                    if door.yields == 0.0 {
                        door.yields = YIELDS;
                    }
                    continue;
                };
                self.walker.feet = feet;
            }
            door.open = next;
        }
    }

    /// Every door and thing that stands elsewhere than its map has it, for whoever draws it.
    pub fn moved(&self) -> Vec<(String, Affine3A)> {
        let doors = self.ground.controls.iter().zip(&self.doors).filter(|(_, door)| door.open > 0.0 && !door.staged);
        let doors = doors.map(|(control, door)| (control.name.clone(), door.stands(control, door.open)));
        let things = self.ground.loose.iter().zip(&self.put).filter_map(|(thing, to)| Some((thing.0.clone(), (*to)?)));
        self.ground.arranged.iter().cloned().chain(doors).chain(things).collect()
    }

    /// Where a scene has the things of this place, by the names of their actors. Nobody walks through them, and he leaves its doors alone.
    pub fn staged(&mut self, things: &[(String, Affine3A)]) {
        for (index, control) in self.ground.controls.iter().enumerate() {
            let found = things.iter().find(|(name, _)| control.is(name));
            let door = &mut self.doors[index];
            let was = std::mem::replace(&mut door.staged, found.is_some());
            // When the scene lets go of it, it is drawn where he had it before, and that is where he bumps into it.
            let place = found.map(|it| it.1).or_else(|| was.then(|| door.stands(control, door.open)));
            for (piece, on) in place.iter().flat_map(|_| &door.pieces) {
                self.ground.solids.shift(*piece, place.unwrap_or_default() * *on);
            }
        }
        self.homes.resize(self.ground.loose.len(), None);
        for ((actor, _, piece), home) in self.ground.loose.iter().zip(&mut self.homes) {
            let found = things.iter().find(|(name, _)| name == actor || name.strip_suffix("_0") == Some(actor)).map(|it| it.1);
            if found.is_some() && home.is_none() {
                *home = Some(self.ground.solids.place(*piece));
            }
            if let Some(place) = found.or_else(|| home.take()) {
                self.ground.solids.shift(*piece, place);
            }
        }
    }

    /// The thing that he looks at and is near enough to: one of `things`, each with how near he has to be, or a door.
    pub fn aims(&self, things: &[(Vec3, f32)]) -> Option<Aims> {
        let (eye, ahead) = (self.walker.eye(), self.walker.aim());
        // Near what he looks at straight counts more than near his feet.
        let off = |at: Vec3, within: f32| {
            let way = at - eye;
            let near = (at - self.walker.feet).xy().length() <= within;
            let angle = way.normalize_or(ahead).angle_between(ahead);
            // From close by a thing is wide, so he does not have to look at the middle of it.
            let wide = (0.35 / way.length().max(0.35)).atan();
            (near && angle < AIM + wide).then_some(angle)
        };
        let doors = self.ground.controls.iter().enumerate().filter(|(index, it)| !self.doors[*index].staged && !it.locked);
        let doors = doors.filter_map(|(index, it)| Some((off(it.middle, DOOR)? + 0.15, Aims::Door(index))));
        let things = things.iter().enumerate().filter_map(|(index, (at, within))| Some((off(*at, *within)?, Aims::Thing(index))));
        things.chain(doors).min_by(|a, b| a.0.total_cmp(&b.0)).map(|it| it.1)
    }

    /// What he walks into with the next step that way, by its mesh.
    pub fn against(&self, ahead: Vec3) -> Option<&str> {
        let next = self.walker.feet + ahead.with_z(0.0).normalize_or_zero() * 0.12;
        self.ground.solids.against(next, &crate::walker::BODY, &|_| false).map(|it| self.ground.solids.name(it.0))
    }

    /// Opens a door, or shuts it. It opens away from him, unless something stands there.
    pub fn uses(&mut self, index: usize) {
        let Some(control) = self.ground.controls.get(index) else { return };
        let door = &self.doors[index];
        if !door.wants && door.open == 0.0 && control.slide == 0.0 {
            let aside = |at: Vec3| control.place.inverse().transform_vector3(at - Vec3::from(control.place.translation)).y;
            let far = stands(control, 1.0).transform_point3(control.place.inverse().transform_point3(control.middle));
            let near = aside(far) * aside(self.walker.feet) > 0.0;
            let free = [-0.5, -1.0].iter().all(|it| clears(&self.ground.solids, control, *it, self.walker.feet.z));
            self.doors[index].other = near && free;
        }
        let door = &mut self.doors[index];
        (door.wants, door.pushed, door.from) = (!door.wants, false, door.open);
    }

    /// The parts of all doors that are shut and that he can open himself. The leaf of an open one stands in the way like anything else,
    /// unless he `pushes` it aside.
    pub fn opens(&self, pushes: bool) -> Vec<usize> {
        let own = self.ground.controls.iter().zip(&self.doors).filter(|(it, door)| !it.locked && !door.staged && (pushes || door.open < 0.5));
        own.flat_map(|(it, _)| it.pieces.iter().copied()).collect()
    }

    /// The scene has this door, so nobody else opens it.
    pub fn held_open(&self, index: usize) -> bool {
        self.doors[index].staged
    }

    /// What a door is called for whoever opens it. It has its own name only where he could take another one for it.
    pub fn calls(&self, index: usize) -> &str {
        let own = &self.ground.controls[index];
        let others = self.ground.controls.iter().filter(|it| it.prompt != own.prompt && it.middle.distance(own.middle) < BESIDE);
        if own.prompt.is_empty() || others.count() == 0 { "door" } else { &own.prompt }
    }

    /// How far each door is open, for whoever looks for what is wrong.
    pub fn ajar(&self) -> impl Iterator<Item = (&str, f32)> {
        self.ground.controls.iter().zip(&self.doors).filter(|it| it.1.open > 0.0).map(|(it, door)| (it.name.as_str(), door.open))
    }

    pub fn door(&self, index: usize) -> (&Control, bool) {
        (&self.ground.controls[index], self.doors[index].wants)
    }

    /// What he sees now. Call it once for every picture, `seconds` after the last one.
    pub fn view(&mut self, others: &[Vec3], seconds: f32) -> Camera {
        self.walker.view(&self.ground.solids, others, seconds)
    }
}

/// Whether a leaf that is this far open stands free of everything but its own frame.
fn clears(solids: &Solids, control: &Control, open: f32, floor: f32) -> bool {
    let shut = control.place.inverse();
    let slim = [(0.3, 0.6, 0.1), (0.6, 1.2, 0.1), (1.2, 1.7, 0.1)];
    [control.middle, control.middle * 1.8 - Vec3::from(control.place.translation) * 0.8].iter().all(|at| {
        let at = stands(control, open).transform_point3(shut.transform_point3(*at));
        solids.push(at.with_z(floor), &slim, &|it| control.pieces.contains(&it)).is_none()
    })
}

/// A door that is shut, with everything that hangs on it.
fn hung(control: &Control, solids: &Solids) -> Door {
    let shut = control.place.inverse();
    let on = |(index, piece): (usize, &usize)| (*piece, if index == 0 { Affine3A::IDENTITY } else { shut * solids.place(*piece) });
    Door { pieces: control.pieces.iter().enumerate().map(on).collect(), ..Default::default() }
}

/// Where a door stands that is this far open.
fn stands(control: &Control, open: f32) -> Affine3A {
    control.place * Affine3A::from_rotation_translation(Quat::from_rotation_z((control.swing * open).to_radians()), Vec3::X * control.slide * open)
}

/// The nearest place to this one where a body fits.
fn free(roam: &Roam, at: Vec3) -> Vec3 {
    beside(roam, at, 0.4).unwrap_or(at)
}

/// Where somebody goes who is pushed out of what he stands in. None when that is no place to stand.
fn gives_way(solids: &heaven_scene::solid::Solids, at: Vec3) -> Option<Vec3> {
    let mut feet = at;
    for _ in 0..6 {
        let Some(way) = solids.push(feet, &crate::walker::BODY, &|_| false) else {
            let floor = solids.floor(feet, 0.2, 0.2, 0.1)?;
            return (feet.distance(at) < 0.3).then_some(feet.with_z(floor.high));
        };
        feet += (way + way.normalize_or_zero() * 0.002).extend(0.0);
    }
    None
}

/// The nearest spot on the floor there where somebody can stand, on nothing that is higher than `up` over `at`.
pub(crate) fn beside(roam: &Roam, at: Vec3, up: f32) -> Option<Vec3> {
    let solids = &roam.ground.solids;
    let fits = |at: Vec3| {
        let floor = solids.floor(at, up, 0.6, 0.12)?;
        let feet = at.with_z(floor.high);
        solids.push(feet, &crate::walker::BODY, &|_| false).is_none().then_some(feet)
    };
    let rings = (0..=10).flat_map(|ring| (0..if ring == 0 { 1 } else { 12 }).map(move |turn| (ring as f32 * 0.12, turn as f32 * std::f32::consts::TAU / 12.0)));
    rings.map(|(far, turn)| at + (Vec2::from_angle(turn) * far).extend(0.0)).find_map(fits)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A floor with a wall at Y 3, and a table that he can look at.
    pub(crate) fn room() -> Roam {
        let folder = std::env::temp_dir().join(format!("heaven-roam-{}-{:?}", std::process::id(), std::thread::current().id()));
        let write = |name: &str, text: &str| {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "BuildData/Places/Box.json",
            r#"{"spots": {"start": {"at": [0, 0, 0]}}, "boxes": [{"at": [0, 0, -0.1], "size": [10, 10, 0.2]}, {"at": [0, 3, 1.5], "size": [10, 0.2, 3]},
                {"at": [0, 0, -50], "size": [1, 0.06, 2]}, {"at": [0, 0, -50], "size": [0.1, 2, 2]}]}"#,
        );
        write("BuildData/Motion/leaps.json", include_str!("../tests/leaps.json"));
        let about = About {
            about: String::new(),
            player: "One".into(),
            first: "Any".into(),
            names: Default::default(),
            standins: Default::default(),
            walk: Default::default(),
            talk: Default::default(),
        };
        let atlas = Atlas::open(&folder.join("BuildData")).unwrap();
        let made = Roam::open(&folder, &Store::new(&folder), &folder, &atlas, &about, "Box", None).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        made
    }

    #[test]
    fn nobody_walks_on_with_what_he_let_go_of() {
        let mut pad = Pad::default();
        pad.left = vec2(0.0, 1.0);
        pad.press(crate::pad::Button::LeftTrigger, true);
        pad.triggers = [0.27, 0.8];
        assert_eq!(Held::default().with(Some(&pad)).triggers, [0.27, 0.8]);
        let keys = Held { left: true, ..Default::default() };
        assert!(keys.with(Some(&pad)).goes().y > 0.5);
        assert_eq!(keys.with(None).goes(), vec2(-1.0, 0.0), "a controller that lies there does nothing");
        // The window lost the keys, and nobody says when one comes up.
        pad.rest();
        assert_eq!(Held::default().with(Some(&pad)), Held::default());
    }

    #[test]
    fn he_walks_to_a_wall_and_no_further() {
        for rate in [30.0, 144.0] {
            let mut roam = room();
            roam.held.ahead = true;
            for _ in 0..(6.0 * rate) as usize {
                roam.tick(&[], 1.0 / rate);
            }
            let y = roam.walker.feet.y;
            assert!((2.4..2.72).contains(&y), "he stands at {y} at {rate} pictures a second");
            assert!(roam.walker.feet.z.abs() < 0.01);
        }
    }

    #[test]
    fn everything_on_a_door_turns_as_far_as_the_door() {
        let mut roam = room();
        // A leaf of a metre that hinges on its left, and a bolt at its far edge.
        let hinge = Affine3A::from_translation(Vec3::new(3.0, -3.0, 1.0));
        let on = Affine3A::from_translation(Vec3::X * 0.9);
        let size = (Vec3::splat(-0.05), Vec3::splat(0.05));
        let pieces = [hinge, hinge * on].map(|it| roam.ground.solids.stand("box/Leaf#0", it, size, true));
        let door = Control {
            swing: 90.0,
            half: Vec3::new(0.5, 0.05, 1.0),
            middle: hinge.translation.into(),
            place: hinge,
            pieces: pieces.into(),
            ..Default::default()
        };
        roam.doors.push(hung(&door, &roam.ground.solids));
        roam.ground.controls.push(door);
        for open in [1.0, 0.0] {
            roam.uses(0);
            (0..120).for_each(|_| roam.tick(&[], 1.0 / 60.0));
            let leaf = stands(&roam.ground.controls[0], open);
            for (piece, wants) in pieces.into_iter().zip([leaf, leaf * on]) {
                let place = roam.ground.solids.place(piece);
                assert!(place.abs_diff_eq(wants, 1e-4), "at {open} it stands at {place} and belongs at {wants}");
            }
        }
    }

    #[test]
    fn a_door_never_wedges_him_against_a_wall() {
        let mut roam = room();
        // A leaf of a metre that opens towards him, and he stands between it and a wall that is close to its hinge.
        let hinge = Affine3A::from_translation(Vec3::new(-0.5, 0.0, 1.0));
        let block =
            |roam: &mut Roam, number: usize, at: Affine3A, half: Vec3, moves| roam.ground.solids.stand(&format!("box/Any#{number}"), at, (-half, half), moves);
        let own = hinge * Affine3A::from_translation(Vec3::X * 0.5);
        let leaf = block(&mut roam, 2, own, Vec3::new(0.5, 0.03, 1.0), true);
        block(&mut roam, 3, Affine3A::from_translation(Vec3::new(-0.6, 1.0, 1.0)), Vec3::new(0.05, 1.0, 1.0), true);
        let door = Control { swing: 90.0, half: Vec3::new(0.5, 0.03, 1.0), middle: Vec3::Z, place: hinge, pieces: vec![leaf], ..Default::default() };
        roam.doors.push(hung(&door, &roam.ground.solids));
        roam.doors[0].pieces[0].1 = Affine3A::from_translation(Vec3::X * 0.5);
        roam.ground.controls.push(door);
        roam.put(Lies::new(Vec3::new(-0.2, 0.7, 0.0), 0.0));
        // On the other side there is no room for it.
        block(&mut roam, 3, Affine3A::from_translation(Vec3::new(-0.4, -1.1, 1.0)), Vec3::new(0.05, 1.0, 1.0), true);
        roam.uses(0);
        let mut jammed = false;
        for _ in 0..90 {
            roam.tick(&[], 1.0 / 60.0);
            jammed |= roam.jams.is_some();
        }
        assert!(jammed && roam.doors[0].open < 1.0, "he stands where it goes");
        // Whoever walks away from it gets away, and then it opens.
        roam.held.ahead = true;
        (0..180).for_each(|_| roam.tick(&[], 1.0 / 60.0));
        assert!(roam.walker.feet.y > 1.4 && roam.doors[0].open == 1.0, "he stands at {} and it is {} open", roam.walker.feet, roam.doors[0].open);
    }

    #[test]
    fn a_door_opens_away_from_whoever_opens_it() {
        for y in [-1.0, 1.0] {
            let mut roam = room();
            let hinge = Affine3A::from_translation(Vec3::new(-0.5, 0.0, 1.0));
            roam.ground.controls.push(Control { swing: 90.0, half: Vec3::new(0.5, 0.03, 1.0), middle: Vec3::Z, place: hinge, ..Default::default() });
            roam.doors.push(Door::default());
            roam.put(Lies::new(Vec3::new(0.0, y, 0.0), 0.0));
            roam.uses(0);
            (0..90).for_each(|_| roam.tick(&[], 1.0 / 60.0));
            let tip = roam.moved()[0].1.transform_point3(Vec3::X);
            assert!((tip.y + y).abs() < 0.01, "he stands at {y} and it opens to {tip}");
        }
    }

    #[test]
    fn whoever_walks_against_an_open_leaf_takes_it_along() {
        for (y, goes, wants) in [(-0.6, 1.0, 1.0), (0.6, -1.0, 0.0)] {
            let mut roam = room();
            // Half open it lies along X, right across his way, and he comes from below or from above.
            let hinge = Affine3A::from_rotation_translation(Quat::from_rotation_z(-1.0), Vec3::new(-0.5, 0.0, 1.0));
            let half = Vec3::new(0.5, 0.03, 1.0);
            let on = Affine3A::from_translation(Vec3::X * 0.5);
            let leaf = roam.ground.solids.stand("box/Any#2", hinge * on, (-half, half), true);
            let door = Control { swing: 2.0_f32.to_degrees(), half, middle: Vec3::Z, place: hinge, ..Default::default() };
            roam.doors.push(Door { open: 0.5, wants: true, pushed: true, pieces: vec![(leaf, on)], ..Default::default() });
            roam.ground.controls.push(door);
            roam.put(Lies::new(Vec3::new(0.1, y, 0.0), 0.0));
            roam.held = Held { ahead: goes > 0.0, back: goes < 0.0, ..Default::default() };
            (0..120).for_each(|_| roam.tick(&[], 1.0 / 60.0));
            let open = roam.doors[0].open;
            assert!((open - wants).abs() < 0.45 && roam.walker.feet.y * goes > 0.8, "it is {open} open and he stands at {}", roam.walker.feet);
        }
    }

    #[test]
    fn a_door_that_the_scene_opens_lets_him_through() {
        let mut roam = room();
        let shut = Affine3A::from_translation(Vec3::new(0.0, 1.0, 1.0));
        let half = Vec3::new(5.0, 0.05, 1.0);
        let piece = roam.ground.solids.stand("box/Leaf#0", shut, (-half, half), true);
        let door = Control {
            name: "Leaf".into(),
            mesh: "/Game/Hall/Meshes/Leaf".into(),
            half,
            middle: shut.translation.into(),
            place: shut,
            pieces: vec![piece],
            ..Default::default()
        };
        roam.doors.push(hung(&door, &roam.ground.solids));
        roam.ground.controls.push(door);
        // The plan has a number behind the name of everything that it moves.
        let open = Affine3A::from_translation(Vec3::new(0.0, 1.0, 40.0));
        roam.staged(&[("Leaf_0".into(), open)]);
        assert!(roam.ground.solids.place(piece).abs_diff_eq(open, 1e-4), "he would walk into a door that nobody sees there");
        assert!(roam.held_open(0) && roam.aims(&[]).is_none(), "the scene has it, so he leaves it alone");
        roam.staged(&[]);
        assert!(!roam.held_open(0));
    }

    #[test]
    fn a_door_that_the_scene_lets_go_of_is_solid_where_it_is_drawn() {
        let mut roam = room();
        let half = Vec3::new(0.5, 0.03, 1.0);
        let shut = Affine3A::from_translation(Vec3::new(0.0, 1.0, 1.0));
        let latch = shut * Affine3A::from_translation(Vec3::X * 0.4);
        let pieces = vec![
            roam.ground.solids.stand("box/Any#2", shut, (-half, half), true),
            roam.ground.solids.stand("box/Any#3", latch, (Vec3::splat(-0.05), Vec3::splat(0.05)), true),
        ];
        let door =
            Control { name: "Leaf".into(), swing: 90.0, half, middle: shut.translation.into(), place: shut, pieces: pieces.clone(), ..Default::default() };
        roam.doors.push(hung(&door, &roam.ground.solids));
        roam.ground.controls.push(door);
        let own = roam.ground.solids.stand("box/Any#1", shut, (-half, half), true);
        roam.ground.loose.push(("Chair".into(), "Chair".into(), own));
        let at = |roam: &Roam| [pieces[0], pieces[1], own].map(|it| roam.ground.solids.place(it));
        let before = at(&roam);
        let away = Affine3A::from_rotation_translation(Quat::from_rotation_z(1.0), Vec3::new(3.0, 2.0, 1.0));
        roam.staged(&[("Leaf".into(), away), ("Chair".into(), away)]);
        let staged = at(&roam);
        assert!(staged[1].abs_diff_eq(away * Affine3A::from_translation(Vec3::X * 0.4), 1e-4), "the latch goes along with the leaf");
        assert!(staged[0].abs_diff_eq(away, 1e-4) && staged[2].abs_diff_eq(away, 1e-4));
        roam.staged(&[]);
        assert!(at(&roam).iter().zip(before).all(|(it, was)| it.abs_diff_eq(was, 1e-4)), "nobody bumps into where the scene had them");
    }

    #[test]
    fn a_door_that_was_pushed_wide_goes_back_there_when_he_stands_in_its_way() {
        let mut roam = room();
        let hinge = Affine3A::from_translation(Vec3::new(-0.5, 0.0, 1.0));
        roam.ground.controls.push(Control { swing: 90.0, half: Vec3::new(0.5, 0.03, 1.0), middle: Vec3::Z, place: hinge, ..Default::default() });
        roam.doors.push(Door { open: 1.6, wants: true, pushed: true, ..Default::default() });
        roam.uses(0);
        // It cannot shut any more, and then it leaves him room.
        (roam.doors[0].open, roam.doors[0].yields) = (1.3, YIELDS);
        roam.put(Lies::new(Vec3::new(3.0, -3.0, 0.0), 0.0));
        let mut most = 0.0_f32;
        for _ in 0..15 {
            roam.tick(&[], 1.0 / 60.0);
            most = most.max(roam.doors[0].open);
        }
        assert!(most > 1.3, "it came to {most:.2}, which is nearer to him");
    }

    #[test]
    fn a_door_has_a_name_only_beside_another_one() {
        let mut roam = room();
        for (at, prompt) in [(0.0, "door"), (1.0, "door"), (30.0, "basement door"), (32.0, "staff door"), (90.0, "rear door")] {
            roam.ground.controls.push(Control { prompt: prompt.into(), middle: Vec3::X * at, ..Default::default() });
        }
        let names: Vec<&str> = (0..5).map(|it| roam.calls(it)).collect();
        assert_eq!(names, ["door", "door", "basement door", "staff door", "door"]);
    }

    #[test]
    fn he_only_uses_what_he_is_near_and_looks_at() {
        let mut roam = room();
        let table = [(Vec3::new(0.0, 2.5, 0.8), 1.4)];
        assert_eq!(roam.aims(&table), None, "too far away");
        roam.put(Lies::new(Vec3::new(0.0, 1.4, 0.0), 0.0));
        assert_eq!(roam.aims(&table), Some(Aims::Thing(0)));
        roam.put(Lies::new(Vec3::new(0.0, 1.4, 0.0), std::f32::consts::PI));
        assert_eq!(roam.aims(&table), None, "behind him");
    }
}
