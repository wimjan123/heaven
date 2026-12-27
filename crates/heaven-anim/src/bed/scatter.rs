//! Reconstruct each flight from its launch. The order and spacing of queries never enter the trajectory.

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};
use heaven_asset::{Contact, Grain, Ground, Puff};

use super::{Bed, sinks};
use crate::mass::GRAVITY;

fn random(seed: u64) -> f32 {
    let n = (seed ^ seed >> 30).wrapping_mul(0xbf58476d1ce4e5b9);
    let n = (n ^ n >> 27).wrapping_mul(0x94d049bb133111eb);
    (n >> 40) as f32 / 16777216.0
}

/// No breath of dust hangs longer than this after its contact, in seconds.
const HANGS: f32 = 1.7;
/// Whatever flew up has come down after this many seconds, and what does not stay there is gone.
const FLIES: f32 = 10.0;
/// So many times its own size a grain goes down until nobody sees it any more.
const DOWN: f32 = 1.5;

struct Spray {
    id: u64,
    clods: u64,
    puffs: u64,
    dust: f32,
    speed: f32,
}

/// The share of its speed that something that slides gives to what it throws up.
const PLOUGHS: f32 = 0.5;

impl Spray {
    fn new(ground: &Ground, contact: &Contact, duplicate: u64) -> Option<Self> {
        let id = super::key(contact).into_iter().map(u64::from).chain([duplicate]).fold(0xcbf29ce484222325u64, |h, x| (h ^ x).wrapping_mul(0x100000001b3));
        let depth = sinks(ground, contact);
        let lifted = depth * (1.0 - ground.packs) * ground.throws;
        if lifted <= 0.0 {
            return None;
        }
        // A blow displaces a footprint once. A slide displaces strips as wide as the leading edge.
        // Count a continuous stream in the time it takes a grain to fall its own size, so rounding
        // to whole grains or puffs happens on the scene clock, never once per input sample.
        let sliding = contact.comes == Some(0.0);
        let span = (2.0 * ground.grain / -GRAVITY.z).sqrt();
        let area = if sliding {
            let slip = contact.slip.truncate();
            // Solver jitter that cannot shift a quarter grain in this time stays in the bed.
            if contact.seconds == 0.0 || slip.length() * span <= 0.25 * ground.grain * contact.seconds {
                return None;
            }
            let axis = Vec2::from_angle(contact.print.yaw);
            let across = Vec2::new(axis.perp_dot(slip), axis.dot(slip)) * contact.print.half;
            let swept = if contact.print.oval { across.length() } else { across.abs().element_sum() };
            2.0 * swept * span / contact.seconds
        } else {
            contact.print.area()
        };
        let volume = lifted * area;
        let count = |amount: f32, cap: u64| {
            let number = amount.sqrt();
            if sliding {
                let rate = (number / span).min(cap as f32 * 30.0);
                let through = |t: f32| (t * rate).round();
                let count = ((through(contact.until()) - through(contact.from)) as u64).min(cap);
                (count, (rate * span).min(cap as f32 * span / contact.seconds))
            } else {
                let count = (number.ceil() as u64).min(cap);
                (count, count as f32)
            }
        };
        let (clods, _) = count(volume * (1.0 - ground.dust) / ground.grain.powi(3), 96);
        let dust = volume * ground.dust;
        let (puffs, per_span) = count(dust / 0.000001, 12);
        if clods == 0 && puffs == 0 {
            return None;
        }
        let dust = if puffs > 0 { dust / per_span } else { 0.0 };
        let speed = contact.comes.unwrap_or(contact.presses() / (contact.print.area() * ground.density * ground.loose)).min(6.0);
        // What slides ploughs, and throws up a part of its own speed.
        let speed = speed.max(PLOUGHS * (contact.slip.truncate().length() / contact.seconds.max(0.001)).min(6.0));
        // The faster the surface gives way, the more of the approach speed reaches a grain.
        let speed = speed.min(2.0 * depth / contact.seconds.max(0.001) + (depth * -GRAVITY.z).sqrt());
        Some(Self { id, clods, puffs, dust, speed })
    }

    fn clod(&self, index: u64) -> u64 {
        (self.id & !1023) + index * 8
    }

    fn launch(&self, contact: &Contact, id: u64, second: f32) -> (Vec3, Vec3, f32) {
        let when = random(id);
        let edge = Vec2::from_angle(TAU * random(id + 1));
        let unit = if contact.print.oval { edge } else { edge / edge.abs().max_element() };
        let offset = Vec2::from_angle(contact.print.yaw).rotate(unit * contact.print.half);
        let at = contact.at + contact.slip * when + offset.extend(0.0);
        let speed = self.speed * (0.25 + 0.65 * random(id + 2));
        let slip = (contact.slip.truncate() / contact.seconds.max(0.001)).clamp_length_max(6.0);
        let velocity = (offset.normalize_or_zero() * speed + 0.4 * slip).extend(speed * (0.3 + random(id + 3)));
        (at, velocity, second - (contact.from + when * contact.seconds))
    }
}

/// Whether a clod is still there long after it came down.
fn stays(id: u64) -> bool {
    random(id + 5) < 0.3
}

impl Bed {
    /// What flies up from every contact that began before a second and was over less than `long` ago, with the number of that contact. The
    /// newest come first.
    fn sprays(&self, second: f32, long: f32) -> impl Iterator<Item = (usize, &Contact, Spray)> {
        let all = self.contacts.iter().enumerate().rev().filter(move |(_, c)| second >= c.from);
        all.take_while(move |(_, c)| second - c.until() < long).filter_map(|(index, c)| {
            let twins = self.contacts[..index].iter().rev().take_while(|it| *it == c).count();
            Spray::new(&self.ground, c, twins as u64).map(|spray| (index, c, spray))
        })
    }

    /// The same for clods, with which share of its way into the ground those that stay have gone. It ends where nothing older is left.
    fn heaps(&self, second: f32) -> impl Iterator<Item = (usize, &Contact, Spray, f32)> {
        let mut lying = 0;
        let long = self.limit.map_or(f32::INFINITY, |it| (it.lies + it.sinks).max(FLIES));
        self.sprays(second, long).map_while(move |(index, c, spray)| {
            let Some(limit) = self.limit else { return Some((index, c, spray, 0.0)) };
            let age = second - c.until();
            lying += (0..spray.clods).filter(|it| stays(spray.clod(*it))).count();
            let late = (age - limit.lies) / limit.sinks.max(0.001);
            let crowded = 4.0 * lying as f32 / limit.most.max(1) as f32 - 3.0;
            let sunk = late.max(crowded).clamp(0.0, 1.0);
            (sunk < 1.0 || age < FLIES).then_some((index, c, spray, sunk))
        })
    }

    /// How many of the forgotten contacts have nothing left of what flew up from them, from a second on.
    pub(super) fn spent(&self, second: f32) -> usize {
        let clods = self.ground.throws > 0.0 && self.ground.dust < 1.0;
        let first = match (clods, self.limit) {
            (true, None) => return 0,
            (true, Some(_)) => self.heaps(second).last().map(|it| it.0),
            (false, _) => self.sprays(second, HANGS).last().map(|it| it.0),
        };
        first.unwrap_or(self.base).min(self.base)
    }

    /// Append the grains in flight or at rest at a second. `under` gives the untouched surface height in metres.
    pub fn grains(&self, second: f32, under: &dyn Fn(Vec2) -> f32, wind: Vec3, out: &mut Vec<Grain>) {
        let g = self.ground;
        if g.throws == 0.0 || g.dust == 1.0 {
            return;
        }
        let replay;
        let surface = if self.shows(second) {
            self
        } else {
            replay = self.replay(second);
            &replay
        };
        // The ground as it lies now, with every hollow and rim.
        let lies = |at: Vec2| under(at) + surface.high(at);
        let first = out.len();
        for (_, c, spray, sunk) in self.heaps(second) {
            for id in (0..spray.clods).rev().map(|it| spray.clod(it)) {
                let (start, velocity, age) = spray.launch(c, id, second);
                if age < 0.0 {
                    continue;
                }
                let radius = g.grain * (0.3 + 0.4 * random(id + 4));
                let base = start.truncate().extend(under(start.truncate()));
                let velocity = velocity + wind * (0.04 * (1.0 - g.sticks));
                let fly = |t: f32| base + velocity * t + GRAVITY * (0.5 * t * t);
                // Solve against the ground with its hollows, with the flight time over flat ground as the first estimate.
                let mut hit = (2.0 * velocity.z / -GRAVITY.z).max(0.0);
                for _ in 0..5 {
                    let p = fly(hit);
                    let error = p.z - lies(p.truncate());
                    if error.abs() < 0.00001 {
                        break;
                    }
                    hit = (hit + error / (-velocity.z - GRAVITY.z * hit).max(0.1)).max(0.0);
                }
                let rest = (age - hit).max(0.0);
                let mut at = fly(age.min(hit));
                let slide = 0.1 * (1.0 - g.sticks);
                let t = rest.min(slide);
                at += velocity.with_z(0.0) * (0.25 * t * (1.0 - 0.5 * t / slide.max(0.001)));
                let floor = lies(at.truncate());
                if age >= hit {
                    at.z = floor;
                }
                let left = if stays(id) { 1.0 } else { (1.5 - rest).clamp(0.0, 1.0) };
                let sunk = if stays(id) && age >= hit { sunk } else { 0.0 };
                if left == 0.0 || sunk == 1.0 {
                    continue;
                }
                let size = 2.0 * radius * left;
                at.z = at.z.max(floor) + (0.5 - DOWN * sunk) * size;
                let turn = Quat::from_rotation_x(random(id + 6) * TAU + (age.min(hit) + t) * velocity.length() * 12.0);
                out.push(Grain { id, at, size, turn });
            }
        }
        // The oldest first, as they came.
        out[first..].reverse();
    }

    /// Append the breaths of dust in the air at a second. Wind is in metres per second.
    pub fn puffs(&self, second: f32, wind: Vec3, out: &mut Vec<Puff>) {
        if self.ground.dust == 0.0 {
            return;
        }
        let first = out.len();
        for (_, c, spray) in self.sprays(second, HANGS) {
            for i in (0..spray.puffs).rev() {
                let id = (spray.id & !1023) + 768 + i * 8;
                let (start, velocity, gone) = spray.launch(c, id, second);
                let age = gone / (0.7 + random(id + 4));
                if !(0.0..1.0).contains(&age) {
                    continue;
                }
                let radius = 0.012 + (0.06 + spray.speed * 0.06) * gone;
                let at = start + velocity * (0.12 * (1.0 - (-gone / 0.12).exp())) + (wind + Vec3::Z * 0.08) * gone;
                let thick = spray.dust * (1.0 - age).powi(2) / radius.powi(3);
                out.push(Puff { id, at, radius, thick, gone, age });
            }
        }
        out[first..].reverse();
    }
}
