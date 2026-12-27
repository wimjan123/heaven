//! Blinks, eye movements and small changes in the mouth and brows while a character listens.
//! A given seed and set of mannerisms reproduce the same motion.

use glam::Vec2;

use crate::walk::smooth;

/// Seconds that lids take to shut, and until they are open again.
const SHUT: f32 = 0.09;
const OPEN: f32 = 0.29;
/// Seconds between two blinks, and the least between two of any kind. Two close together look like a twitch.
const BLINKS: [f32; 2] = [2.6, 5.8];
const APART: f32 = 1.4;
/// Seconds that eyes need for a small jump, and a brow for another place.
const JUMP: f32 = 0.05;
const SLOW: f32 = 0.7;

/// How much somebody does by herself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Manner {
    /// Degrees that her eyes wander, and seconds that they stay on one spot.
    pub dart: f32,
    pub stay: f32,
}

impl Default for Manner {
    fn default() -> Self {
        Self { dart: 0.5, stay: 1.1 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Small {
    /// How far her lids are closed, from 0 to 1.
    pub shut: f32,
    /// Degrees that her eyes are beside what she looks at, to the left and up.
    pub dart: Vec2,
    /// From -1 to 1: down or up, and pressed or loose.
    pub brow: f32,
    pub mouth: f32,
}

/// A value that holds and now and then goes to another one.
#[derive(Clone, Debug, Default)]
struct Holds {
    from: Vec2,
    to: Vec2,
    since: f32,
    until: f32,
}

#[derive(Clone, Debug)]
pub struct Life {
    manner: Manner,
    dice: u32,
    eyes: Holds,
    mood: Holds,
    /// Seconds since her lids began to shut, and until they do again.
    blinks: f32,
    next: f32,
}

impl Life {
    pub fn new(manner: Manner, seed: u32) -> Self {
        let mut made = Self { manner, dice: seed.wrapping_mul(0x9e37_79b9) | 1, eyes: Holds::default(), mood: Holds::default(), blinks: 9.0, next: 0.0 };
        made.next = 0.6 + made.roll() * BLINKS[1];
        made
    }

    /// From 0 to 1.
    fn roll(&mut self) -> f32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        (self.dice >> 8) as f32 / (1 << 24) as f32
    }

    /// Her eyes jump to something else, and most people blink with that.
    pub fn jumps(&mut self, degrees: f32) {
        if degrees > 14.0 && self.blinks > APART && self.roll() < if degrees > 30.0 { 0.85 } else { 0.4 } {
            self.blinks = 0.0;
        }
    }

    pub fn go(&mut self, seconds: f32) -> Small {
        self.blinks += seconds;
        self.next -= seconds;
        if self.next <= 0.0 {
            if self.blinks > APART {
                self.blinks = 0.0;
            }
            self.next = BLINKS[0] + (BLINKS[1] - BLINKS[0]) * self.roll();
        }
        let dice = [(); 6].map(|()| 2.0 * self.roll() - 1.0);
        let eyes = self.eyes.go(seconds, JUMP, self.manner.stay * (1.0 + 0.45 * dice[0]), Vec2::new(dice[1], dice[2]));
        let mood = self.mood.go(seconds, SLOW, 2.6 * self.manner.stay * (1.0 + 0.35 * dice[3]) + 1.0, Vec2::new(dice[4], dice[5]));
        Small {
            shut: smooth((self.blinks / SHUT).min((OPEN - self.blinks) / (OPEN - SHUT))),
            dart: eyes * Vec2::new(1.0, 0.6) * self.manner.dart,
            brow: mood.x,
            mouth: mood.y,
        }
    }
}

impl Holds {
    fn go(&mut self, seconds: f32, takes: f32, holds: f32, next: Vec2) -> Vec2 {
        self.since += seconds;
        if self.since >= self.until {
            (self.from, self.to, self.since, self.until) = (self.to, next, 0.0, holds.max(takes));
        }
        self.from.lerp(self.to, smooth(self.since / takes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn she_blinks_as_often_as_people_do_and_never_twice_at_once() {
        for seed in 1..8 {
            let mut life = Life::new(Manner::default(), seed);
            let (mut shut, mut times, mut last) = (false, Vec::new(), Small::default());
            for tick in 0..60 * 120 {
                if tick % 700 == 0 {
                    life.jumps(40.0);
                }
                let now = life.go(1.0 / 60.0);
                if now.shut > 0.9 && !shut {
                    times.push(tick as f32 / 60.0);
                }
                shut = now.shut > 0.9;
                assert!(now.dart.length() < 0.7 && now.brow.abs() <= 1.0 && now.mouth.abs() <= 1.0);
                assert!((now.brow - last.brow).abs() < 0.08, "a brow does not jump");
                last = now;
            }
            assert!((20..50).contains(&times.len()), "{} blinks in two minutes", times.len());
            assert!(times.windows(2).all(|it| it[1] - it[0] > APART), "{times:?}");
        }
    }
}
