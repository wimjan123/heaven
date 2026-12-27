//! The seconds of a game that somebody plays.

use std::time::Instant;

/// Further apart than this, the sound jumps to the picture. Closer by the picture drifts to the sound, a little in each
/// second. Nobody sees that, and everybody would hear it the other way around.
pub(crate) const APART: f64 = 0.1;

/// No picture lets more seconds pass than this. When the first one of a scene waits half a minute for its shaders, the story waits as
/// well, and nobody misses what was said and done meanwhile.
const LONGEST: f64 = 0.5;

pub struct Clock {
    second: f64,
    seen: Instant,
    pub paused: bool,
    /// 1 is as fast as life. Anything else has no sound to follow.
    pub speed: f64,
}

impl Clock {
    pub fn new(second: f64) -> Self {
        Self { second, seen: Instant::now(), paused: false, speed: 1.0 }
    }

    pub fn second(&self) -> f64 {
        self.second
    }

    /// Seconds that count since the last picture.
    pub fn since(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.seen).as_secs_f64().min(LONGEST)
    }

    /// Something took long that no time of the game went by in, such as loading a scene.
    pub fn waited(&mut self) {
        self.seen = Instant::now();
    }

    /// Lets the time since the last picture pass. `heard` is the second that sounds now, when there is a sound card.
    pub fn tick(&mut self, now: Instant, heard: Option<f64>) -> f64 {
        let passed = self.since(now);
        self.seen = now;
        if !self.paused {
            self.second += passed * self.speed;
            let apart = heard.map_or(0.0, |heard| heard - self.second);
            if apart.abs() < APART {
                self.second += apart.clamp(-0.05 * passed, 0.05 * passed);
            }
        }
        self.second
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn loading_takes_no_time_of_the_game() {
        let mut clock = Clock::new(5.0);
        std::thread::sleep(Duration::from_millis(30));
        clock.waited();
        assert!(clock.since(Instant::now()) < 0.02);
        assert!(clock.tick(Instant::now(), None) < 5.02);
    }

    #[test]
    fn a_picture_that_took_half_a_minute_lets_no_story_go_by() {
        let mut clock = Clock::new(5.0);
        clock.speed = 3.0;
        let now = clock.seen + Duration::from_secs(34);
        assert!(clock.tick(now, Some(39.0)) < 6.51);
        // The next one is as any other.
        assert!((clock.tick(now + Duration::from_millis(20), None) - 6.56).abs() < 0.001);
    }

    #[test]
    fn a_game_that_was_loaded_from_a_page_begins_at_its_first_second() {
        let mut clock = Clock::new(5.0);
        clock.paused = true;
        std::thread::sleep(Duration::from_millis(30));
        clock.waited();
        // The page is gone now.
        clock.paused = false;
        assert!(clock.tick(Instant::now(), None) < 5.02);
    }

    #[test]
    fn it_drifts_to_the_sound_and_never_goes_back() {
        let mut clock = Clock::new(0.0);
        let (begin, mut before) = (clock.seen, 0.0);
        for picture in 1..=600 {
            let now = begin + Duration::from_millis(16) * picture;
            // The sound card runs a little fast, and began 50 ms behind.
            let heard = (now - begin).as_secs_f64() * 1.0001 - 0.05;
            let second = clock.tick(now, Some(heard));
            assert!(second > before);
            before = second;
            assert!(picture < 200 || (second - heard).abs() < 0.001, "{second} against {heard}");
        }
    }

    #[test]
    fn a_pause_takes_no_time() {
        let mut clock = Clock::new(3.0);
        clock.paused = true;
        assert_eq!(clock.tick(Instant::now() + Duration::from_secs(9), None), 3.0);
    }
}
