//! What the body of a player does off the ground: he jumps, falls and lands. The numbers are in BuildData/Motion/leaps.json, and how that
//! looks is up to [`heaven_anim::walk`]. He never comes down where he could not have walked to, or next to that.

use std::path::Path;

use anyhow::{Context, Result};
use glam::{Vec2, Vec3, Vec3Swizzles, vec2};
use heaven_scene::solid::{Floor, Solids};
use serde::Deserialize;

/// See `body_note` in leaps.json.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
    pub high: f32,
    pub winds: f32,
    pub early: f32,
    pub late: f32,
    pub falls: f32,
    pub steers: f32,
    pub catches: f32,
    pub head: f32,
    pub steps_off: f32,
    pub runs_off: f32,
    pub strays: f32,
    pub above: f32,
    pub hard: f32,
    pub rests: f32,
    pub settles: f32,
    pub crouches: f32,
    pub climbs: [f32; 2],
    pub grasps: f32,
    pub hauls: [f32; 2],
}

/// An edge that he can climb onto: a point on it, the way in over it, how high it is over his feet, where he comes to stand and whether
/// he has to stay low there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub at: Vec3,
    pub way: Vec2,
    pub high: f32,
    pub to: Vec3,
    pub low: bool,
}

/// He is on his way up onto one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climb {
    pub edge: Edge,
    pub from: Vec3,
    /// How fast he came to it.
    pub speed: Vec2,
    pub since: f32,
    pub long: f32,
}

impl Climb {
    /// How far he still comes along on the speed that he had.
    pub fn carries(&self) -> Vec2 {
        let share = (self.since / self.long).clamp(0.0, 1.0);
        self.speed * self.long * share * (1.0 - share).powi(4)
    }

    /// Where his body is: up first, and then in over the edge.
    pub fn feet(&self) -> Vec3 {
        let share = (self.since / self.long).clamp(0.0, 1.0);
        let soft = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let flat = self.from.xy().lerp(self.edge.to.xy(), soft(share)) + self.carries();
        flat.extend(self.from.z + (self.edge.to.z - self.from.z) * soft(share / 0.8))
    }
}

impl Numbers {
    pub fn open(root: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            body: Numbers,
        }
        let path = root.join("BuildData/Motion/leaps.json");
        let read = || -> Result<File> { Ok(serde_json::from_slice(&heaven_asset::trail::read(&path)?)?) };
        Ok(read().with_context(|| path.display().to_string())?.body)
    }

    /// Metres a second up with which he gets as high as he can.
    pub fn springs(&self) -> f32 {
        (2.0 * self.falls * self.high).sqrt()
    }
}

/// What he is doing off the ground, or just before and after that.
#[derive(Clone, Debug)]
pub struct Leap {
    pub numbers: Numbers,
    /// Solids that he never comes down on.
    pub shuns: Vec<usize>,
    /// Seconds that his wish to jump still counts.
    asked: f32,
    /// Seconds that he has been getting ready for it.
    pub winds: Option<f32>,
    /// Seconds in the air, and whether he jumped.
    pub flies: Option<f32>,
    pub jumped: bool,
    pub climbs: Option<Climb>,
    /// Seconds until he lands and how high that ground is, as far as one can see now.
    pub lands: Option<(f32, f32)>,
    /// How often he landed, and how fast he came down the last time.
    pub landings: u32,
    pub hit: f32,
    /// Seconds that he still needs after a hard landing.
    pub rests: f32,
    /// The ground that counts as his own, and how far he has walked on another one.
    base: Vec3,
    /// The height he jumped from.
    pub from: f32,
    strolled: f32,
}

impl Leap {
    pub fn new(numbers: Numbers, at: Vec3) -> Self {
        Self {
            numbers,
            shuns: Vec::new(),
            asked: 0.0,
            winds: None,
            flies: None,
            jumped: false,
            climbs: None,
            lands: None,
            landings: 0,
            hit: 0.0,
            rests: 0.0,
            base: at,
            from: at.z,
            strolled: 0.0,
        }
    }

    /// Somebody put him here.
    pub fn put(&mut self, at: Vec3) {
        *self = Self { shuns: std::mem::take(&mut self.shuns), landings: self.landings, ..Self::new(self.numbers, at) };
    }

    /// The world lies elsewhere, and he goes on as he was.
    pub fn shift(&mut self, by: &heaven_scene::Lies) {
        self.base = by.point(self.base);
        self.lands = self.lands.map(|(left, high)| (left, high + by.at.z));
    }

    /// He wants to jump.
    pub fn ask(&mut self) {
        self.asked = self.numbers.early;
    }

    pub fn is_asked(&self) -> bool {
        self.asked > 0.0
    }

    /// He may not now, such as in a conversation.
    pub fn forget(&mut self) {
        (self.asked, self.winds) = (0.0, None);
    }

    pub fn tick(&mut self, seconds: f32) {
        self.asked = (self.asked - seconds).max(0.0);
        self.rests = (self.rests - seconds).max(0.0);
        self.winds = self.winds.map(|it| it + seconds);
        self.flies = self.flies.map(|it| it + seconds);
    }

    /// Whether he gets ready to jump now, from the ground.
    pub fn begins(&mut self) -> bool {
        let begins = self.asked > 0.0 && self.winds.is_none() && self.flies.is_none() && self.rests <= 0.0;
        if begins {
            (self.asked, self.winds) = (0.0, Some(0.0));
        }
        begins
    }

    /// Whether he goes up in this moment: he got ready long enough, or he has only just left an edge.
    pub fn goes_up(&mut self) -> bool {
        let ready = self.winds.is_some_and(|it| it >= self.numbers.winds);
        let late = self.asked > 0.0 && !self.jumped && self.flies.is_some_and(|it| it <= self.numbers.late);
        if !ready && !late {
            return false;
        }
        (self.asked, self.winds, self.flies, self.jumped) = (0.0, None, Some(0.0), true);
        true
    }

    /// He takes hold of an edge and goes up.
    pub fn climbs(&mut self, edge: Edge, from: Vec3, speed: Vec2) {
        let [base, more] = self.numbers.hauls;
        self.climbs = Some(Climb { edge, from, speed, since: 0.0, long: base + more * edge.high });
        (self.asked, self.winds, self.flies, self.jumped, self.lands) = (0.0, None, None, false, None);
    }

    /// He walked over an edge.
    pub fn drops(&mut self) {
        (self.flies, self.jumped) = (self.flies.or(Some(0.0)), false);
    }

    /// His feet are on something again, and he came down this fast.
    pub fn touches(&mut self, speed: f32) {
        if self.flies.take().is_some() {
            (self.hit, self.landings) = (speed, self.landings + 1);
            self.rests = if speed > self.numbers.hard { self.numbers.rests } else { 0.0 };
        }
        (self.jumped, self.lands) = (false, None);
    }

    /// He went from here to there on his feet.
    pub fn strolls(&mut self, from: Vec3, to: Vec3) {
        let level = (to.z - self.base.z).abs() < 0.05;
        self.strolled = if level { 0.0 } else { self.strolled + from.xy().distance(to.xy()) };
        // Over a stair or a slope it comes along with every step. What he jumped on counts later.
        if level || self.strolled > self.numbers.settles || (to.z - from.z).abs() > 1e-4 && (from.z - self.base.z).abs() < 0.05 {
            (self.base, self.strolled) = (to, 0.0);
        }
    }

    /// Whether there is ground under this point that he may come down on. `deep` is how far below his own ground that may be.
    pub fn may_land(&self, solids: &Solids, at: Vec3, deep: f32, wide: f32) -> Option<Floor> {
        let down = at.z - (self.base.z - deep);
        let floor =
            solids.floor(at, self.numbers.catches, down.max(0.0) + 0.02, wide).filter(|it| !solids.is_unseen(it.piece) && !self.shuns.contains(&it.piece))?;
        self.is_near_home(at.with_z(floor.high), 0.0).then_some(floor)
    }

    /// `high` is how much higher than usual that may be, for whoever climbs.
    pub fn is_near_home(&self, at: Vec3, high: f32) -> bool {
        let Numbers { above, .. } = self.numbers;
        at.z - self.base.z < above.max(high)
    }

    /// Looks ahead along his way through the air for where he lands.
    pub fn looks_ahead(&mut self, solids: &Solids, feet: Vec3, speed: Vec3, wide: f32) {
        const STEP: f32 = 0.04;
        self.lands = None;
        let (mut at, mut up) = (feet, speed.z);
        for index in 1..=30 {
            let was = at;
            at += (speed.xy() * STEP).extend((up - 0.5 * self.numbers.falls * STEP) * STEP);
            up -= self.numbers.falls * STEP;
            if up >= 0.0 {
                continue;
            }
            if let Some(floor) = solids.floor(at.with_z(was.z), 0.02, was.z - at.z, wide) {
                let share = ((was.z - floor.high) / (was.z - at.z).max(1e-4)).clamp(0.0, 1.0);
                self.lands = Some(((index as f32 - 1.0 + share) * STEP, floor.high));
                return;
            }
        }
    }
}

/// Around his middle, for looks up.
const AROUND: [Vec2; 5] = [Vec2::ZERO, vec2(0.13, 0.0), vec2(-0.13, 0.0), vec2(0.0, 0.13), vec2(0.0, -0.13)];

/// Whether nothing is over somebody at `feet` up to this height.
pub fn clear(solids: &Solids, feet: Vec3, high: f32) -> bool {
    AROUND.iter().all(|it| solids.clear(feet + it.extend(0.5), feet + it.extend(high), &|_| false))
}

/// How far his head can go up from `feet`, and no further than `most`.
pub fn headroom(solids: &Solids, feet: Vec3, head: f32, most: f32) -> f32 {
    const FROM: f32 = 1.2;
    AROUND
        .iter()
        .filter_map(|it| {
            let from = feet + it.extend(FROM);
            let long = head - FROM + most;
            solids.ray(from, from + Vec3::Z * long, &|_| false).map(|hit| hit.share * long - (head - FROM))
        })
        .fold(most, f32::min)
        .max(0.0)
}
