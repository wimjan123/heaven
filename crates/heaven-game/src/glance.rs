//! Looks down once at what her hands begin with, so that somebody who does nothing sees it, and up again when they are done with it. Whoever
//! turns his head or walks looks for himself from then on.

use glam::{Vec3, Vec3Swizzles};

/// Seconds that she looks down at most, and that her hands may be empty meanwhile.
const LASTS: f32 = 4.0;
const EMPTY: f32 = 0.35;
/// Seconds of a cue in which it can begin, and that he does nothing before it does.
const BEGINS: f32 = 6.0;
const STILL: f32 = 0.3;
/// Radians below what she looks at that stay free under it, and the furthest down that she looks.
const OVER: f32 = 0.2;
const DEEPEST: f32 = -0.65;
/// Radians in a second at most, and how fast she comes to rest.
const TURNS: f32 = 1.6;
const SETTLES: f32 = 7.0;

#[derive(Default)]
pub struct Glance {
    cue: String,
    /// How far up she looked before it. None before it and after it.
    was: Option<f32>,
    done: bool,
    since: f32,
    still: f32,
    lasted: f32,
    empty: f32,
}

impl Glance {
    /// How far her view turns up in this picture. `cue` is the one in which he sees his hands, `works` what they hold, and `acts` whether he
    /// does anything himself.
    pub fn tick(&mut self, cue: Option<&str>, eye: Vec3, pitch: f32, works: Option<Vec3>, acts: bool, seconds: f32) -> f32 {
        if let Some(cue) = cue.filter(|it| *it != self.cue) {
            *self = Self { cue: cue.into(), was: self.was, still: self.still, ..Self::default() };
        }
        self.since += seconds;
        self.still = if acts { 0.0 } else { self.still + seconds };
        if acts && self.was.take().is_some() || self.was.is_none() && self.since > BEGINS {
            self.done = true;
        }
        let works = works.filter(|_| cue.is_some() && !self.done);
        if let Some(at) = works {
            let way = at - eye;
            let to = (way.z.atan2(way.xy().length()) + OVER).clamp(DEEPEST, 0.0);
            if self.was.is_some() || to < pitch && self.still > STILL {
                self.was.get_or_insert(pitch);
                self.empty = 0.0;
                self.lasted += seconds;
                self.done = self.lasted > LASTS;
                return eases(to - pitch, seconds);
            }
        }
        let Some(was) = self.was else { return 0.0 };
        self.empty += seconds;
        if self.empty < EMPTY && !self.done {
            return 0.0;
        }
        self.done = true;
        if (was - pitch).abs() < 0.005 {
            self.was = None;
        }
        eases(was - pitch, seconds)
    }
}

fn eases(way: f32, seconds: f32) -> f32 {
    (way * (1.0 - (-SETTLES * seconds).exp())).clamp(-TURNS * seconds, TURNS * seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYE: Vec3 = Vec3::new(0.0, 0.0, 1.6);
    const PACK: Vec3 = Vec3::new(0.0, 0.4, 1.3);

    fn plays(glance: &mut Glance, pitch: &mut f32, works: Option<Vec3>, acts: bool, seconds: f32) {
        for _ in 0..(seconds * 30.0) as usize {
            *pitch += glance.tick(Some("lights"), EYE, *pitch, works, acts, 1.0 / 30.0);
        }
    }

    #[test]
    fn she_looks_at_her_hands_once_and_up_again() {
        let (mut glance, mut pitch) = (Glance::default(), 0.1);
        plays(&mut glance, &mut pitch, Some(PACK), false, 1.5);
        assert!((-0.5..-0.4).contains(&pitch), "she sees the pack: {pitch}");
        plays(&mut glance, &mut pitch, None, false, 2.5);
        assert!((pitch - 0.1).abs() < 0.02, "her hands are at her lips: {pitch}");
        plays(&mut glance, &mut pitch, Some(PACK), false, 2.0);
        assert!((pitch - 0.1).abs() < 0.02, "she does not nod along with every drag: {pitch}");
    }

    #[test]
    fn it_does_not_last_and_whoever_looks_for_himself_keeps_his_view() {
        let (mut glance, mut pitch) = (Glance::default(), 0.0);
        plays(&mut glance, &mut pitch, Some(PACK), false, 7.0);
        assert!(pitch.abs() < 0.02, "{pitch}");
        let (mut glance, mut pitch) = (Glance::default(), 0.0);
        plays(&mut glance, &mut pitch, Some(PACK), false, 0.5);
        let was = pitch;
        plays(&mut glance, &mut pitch, Some(PACK), true, 0.1);
        plays(&mut glance, &mut pitch, Some(PACK), false, 3.0);
        assert_eq!(pitch, was);
        let (mut glance, mut pitch) = (Glance::default(), 0.0);
        plays(&mut glance, &mut pitch, Some(PACK), true, 0.5);
        assert_eq!(pitch, 0.0);
        plays(&mut glance, &mut pitch, Some(PACK), false, 1.8);
        assert!(pitch < -0.4, "he was still turning his head when it began: {pitch}");
    }
}
