//! Helps somebody who does not know where to go, without anything that floats in the picture: a line of what she thinks, then a soft pull of
//! her view, and only when there is no way at all a cut to where the story waits for her.

use glam::{Vec2, Vec3, Vec3Swizzles, vec2};

use crate::{
    Roam,
    ride::Sounds,
    walker::{around, course},
    way::Search,
};

/// What a cue says to somebody who walks, under `aim` in the staging.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aim {
    /// What she thinks when he may walk, and what she thinks later when he gets no nearer.
    pub says: String,
    pub again: String,
    /// A sound that comes from there once he looks for it, by its name in BuildData/Sounds.json.
    pub sound: String,
}

/// Seconds after which she thinks of it, thinks of it again, and looks that way.
const BEGINS: f32 = 1.0;
const AGAIN: f32 = 20.0;
const PULLS: f32 = 30.0;
/// Seconds without a way there and without a step nearer, after which the story comes to him.
const LOST: f32 = 40.0;
/// Seconds that he does nothing before his view moves by itself.
const RESTS: f32 = 1.2;
/// Metres that count as nearer.
const NEARER: f32 = 1.0;
/// Seconds that a thought stays, and that it takes to come and go.
const STAYS: f32 = 5.0;
const FADES: f32 = 0.6;
/// Radians in a second that her view turns by itself at most, and how near is good enough.
const TURNS: f32 = 0.45;
const THERE: f32 = 0.12;
/// Seconds between two looks for a way, and spots in one picture.
const LOOKS: f32 = 1.5;
const SPOTS: usize = 260;
/// This near to a corner he goes on to the next one.
const CORNER: f32 = 0.35;
/// Metres that he can have walked while it was looking.
const CATCHES: f32 = 3.0;
/// Metres ahead on the way that she looks at.
const AHEAD: f32 = 2.2;

/// Where he has to be: a point at the height of eyes or of a thing, and how near.
pub type Goal = (Vec3, f32);

#[derive(Default)]
pub struct Guide {
    cue: String,
    /// The corners of the way to where he has to be, from where he was a moment ago.
    pub way: Vec<Vec3>,
    search: Option<Search>,
    searched: f32,
    /// The doors that it reckons with, and whether he has to push an open one aside because there is no other way.
    opens: Vec<usize>,
    pushes: bool,
    /// Nobody can walk there. None as long as nobody knows.
    no_way: Option<bool>,
    least: f32,
    /// Seconds since he came nearer, and since he did anything.
    quiet: f32,
    rests: f32,
    said: u8,
    called: f32,
    thinks: Option<(String, f32)>,
}

/// What it wants of whoever walks.
#[derive(Default)]
pub struct Helps {
    /// Radians to the left and up.
    pub turns: Vec2,
    pub sound: Option<Sounds>,
    /// He is stuck for good, and has to be put there.
    pub cuts: bool,
}

/// How far it is along the corners of a way.
fn long(from: Vec3, way: &[Vec3]) -> f32 {
    way.iter().fold((0.0, from), |(sum, last), at| (sum + (*at - last).xy().length(), *at)).0
}

impl Guide {
    /// What she thinks now, and how much of it is there.
    pub fn thinks(&self) -> Option<(&str, f32)> {
        let (text, since) = self.thinks.as_ref()?;
        Some((text, (since / FADES).min((STAYS - since) / FADES).clamp(0.0, 1.0)))
    }

    /// The next corner that he walks to, or none when nothing is known of a way.
    pub fn next(&self) -> Option<Vec3> {
        self.way.first().copied()
    }

    /// Lets go of the corners that he has behind him, also those he passed while it was still looking.
    fn passes_corners(&mut self, feet: Vec3) {
        let behind = |way: &[Vec3]| {
            let (Some(at), Some(on)) = (way.first(), way.get(1)) else { return false };
            let (own, on) = ((feet - *at).xy(), (*on - *at).xy().normalize_or_zero());
            // He is at it, or already walks along what comes after it.
            own.length() < CORNER || own.dot(on) > 0.0 && own.perp_dot(on).abs() < CORNER
        };
        while behind(&self.way) {
            self.way.remove(0);
        }
    }

    /// Takes a way that began where he stood when it started to look, and lets go of the part that he walked meanwhile.
    fn takes(&mut self, way: Vec<Vec3>, feet: Vec3) {
        let (mut gone, mut long) = (0, 0.0);
        for (index, leg) in way.windows(2).enumerate() {
            if long > CATCHES {
                break;
            }
            let on = (leg[1] - leg[0]).xy();
            let share = ((feet - leg[0]).xy().dot(on) / on.length_squared().max(1e-6)).clamp(0.0, 1.0);
            if (leg[0].xy() + on * share).distance(feet.xy()) < CORNER * 0.8 && (leg[0].z - feet.z).abs() < 1.2 {
                gone = index + 1;
            }
            long += on.length();
        }
        self.way = way;
        self.way.drain(..gone);
    }

    /// Seconds since he last came nearer.
    pub fn stalls(&self) -> f32 {
        self.quiet
    }

    /// Whether somebody can walk there. None as long as nobody knows.
    pub fn has_way(&self) -> Option<bool> {
        self.no_way.map(|it| !it)
    }

    /// He stands somewhere else at once, so whatever it knew of the way is worth nothing.
    pub fn starts_over(&mut self) {
        (self.way, self.search, self.no_way) = (Vec::new(), None, None);
        (self.searched, self.pushes) = (LOOKS, false);
        (self.least, self.quiet) = (f32::INFINITY, 0.0);
    }

    /// A thought goes on while the story has the view.
    pub fn passes(&mut self, seconds: f32) {
        self.thinks = self.thinks.take().map(|(text, since)| (text, since + seconds)).filter(|it| it.1 < STAYS);
    }

    /// Lets time pass for somebody who walks. `busy` is while anybody speaks or he can answer, and `acts` while he does something.
    /// On something that he drives only the thoughts are left.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        roam: &Roam,
        people: &[Vec3],
        cue: &str,
        aim: Option<&Aim>,
        goal: Option<Goal>,
        drives: bool,
        busy: bool,
        acts: bool,
        seconds: f32,
    ) -> Helps {
        self.passes(seconds);
        if self.cue != cue {
            *self = Self { cue: cue.into(), least: f32::INFINITY, searched: LOOKS, thinks: self.thinks.take(), ..Default::default() };
        }
        let mut out = Helps::default();
        self.rests = if acts || busy { 0.0 } else { self.rests + seconds };
        let feet = roam.walker.feet;
        if let Some(goal) = goal {
            if !drives {
                self.finds(roam, people, goal, seconds);
                self.passes_corners(feet);
            }
            let far = (goal.0 - feet).xy().length() - goal.1;
            if far <= 0.0 && (goal.0.z - feet.z).abs() < 3.0 {
                (self.quiet, self.no_way) = (0.0, None);
                return out;
            }
            let left = if self.way.is_empty() { far } else { long(feet, &self.way) };
            if left < self.least - NEARER {
                (self.least, self.quiet) = (left, 0.0);
            }
        }
        self.quiet += if busy { 0.0 } else { seconds };
        if let Some(aim) = aim.filter(|_| !busy && self.thinks.is_none()) {
            if self.said == 0 && (self.quiet > BEGINS || aim.says.is_empty()) {
                (self.said, self.thinks) = (1, Some((aim.says.clone(), 0.0)).filter(|it| !it.0.is_empty()));
            } else if self.said == 1 && self.quiet > AGAIN {
                let text = if aim.again.is_empty() { &aim.says } else { &aim.again };
                (self.said, self.thinks) = (2, Some((text.clone(), 0.0)).filter(|it| !it.0.is_empty()));
            } else if self.said == 2 && self.quiet > 3.0 * AGAIN {
                (self.said, self.thinks) = (1, None);
                self.quiet = PULLS;
            }
        }
        let Some(goal) = goal.filter(|_| self.quiet > PULLS && !busy && !drives) else { return out };
        out.cuts = self.no_way == Some(true) && self.quiet > LOST;
        let to = self.ahead(feet).unwrap_or(goal.0);
        self.called += seconds;
        if let Some(name) = aim.map(|it| &it.sound).filter(|it| !it.is_empty() && self.called > 9.0) {
            self.called = 0.0;
            out.sound = Some(Sounds { name: name.clone(), loud: 1.0, at: Some(to.with_z(feet.z + 1.2)) });
        }
        if self.rests > RESTS {
            let way = to - feet;
            let aside = around(course(way) - roam.walker.yaw);
            if aside.abs() > THERE {
                // It begins softly and ends softly, so that it feels like a glance of her own.
                let much = (self.rests - RESTS).min(1.0) * (aside.abs() * 1.4).min(TURNS);
                out.turns = vec2(aside.signum() * much, (-0.05 - roam.walker.pitch) * much) * seconds;
            }
        }
        out
    }

    /// A point on the way that is worth looking at, some metres on.
    fn ahead(&self, feet: Vec3) -> Option<Vec3> {
        let mut last = feet;
        let mut left = AHEAD;
        for at in &self.way {
            let step = (*at - last).xy().length();
            if step >= left {
                return Some(last.lerp(*at, left / step));
            }
            (left, last) = (left - step, *at);
        }
        (!self.way.is_empty()).then_some(last)
    }

    fn finds(&mut self, roam: &Roam, people: &[Vec3], (at, within): Goal, seconds: f32) {
        let solids = &roam.ground.solids;
        self.searched += seconds;
        let feet = roam.walker.feet;
        if self.search.is_none() && self.searched >= LOOKS {
            self.searched = 0.0;
            solids.fetch_ahead((feet + at) / 2.0, feet.distance(at) / 2.0 + 6.0);
            // A thing stands on something, and eyes are over a floor.
            let to = solids.floor(at, 0.1, 3.0, 0.1).map_or(at.with_z(feet.z), |it| at.with_z(it.high));
            self.search = Some(Search::new(feet, to, within, people));
        }
        let opens = roam.opens(false);
        // A door that opened or fell shut meanwhile makes another floor of it.
        if std::mem::replace(&mut self.opens, opens.clone()) != opens {
            (self.search, self.searched, self.pushes) = (None, LOOKS, false);
        }
        let opens = if self.pushes { roam.opens(true) } else { opens };
        let Some(found) = self.search.as_mut().and_then(|it| it.goes(solids, SPOTS, &|it| opens.contains(&it))) else { return };
        self.search = None;
        if found.is_none() && !self.pushes {
            (self.pushes, self.searched) = (true, LOOKS);
            return;
        }
        // The next time it may do without again.
        self.pushes = false;
        if found.is_some() && self.no_way != Some(false) {
            // The way is longer than the line that it measured until now.
            self.least = f32::INFINITY;
        }
        self.no_way = Some(found.is_none());
        self.takes(found.unwrap_or_default(), feet);
    }
}

#[cfg(test)]
mod tests {
    use heaven_scene::Lies;

    use super::*;
    use crate::roam::tests::room;

    const STEP: f32 = 1.0 / 30.0;

    /// Lets so many seconds pass and gives what she thought of meanwhile, how far her view went, and the second of a cut.
    fn plays(guide: &mut Guide, roam: &mut Roam, aim: &Aim, goal: Goal, seconds: f32, busy: bool) -> (Vec<String>, f32, Option<f32>) {
        let (mut out, mut turned, mut cut) = (Vec::new(), 0.0, None);
        for step in 0..(seconds / STEP) as usize {
            let was = guide.thinks().map(|it| it.0.to_owned());
            let helps = guide.tick(roam, &[], "cue", Some(aim), Some(goal), false, busy, false, STEP);
            out.extend(guide.thinks().map(|it| it.0.to_owned()).filter(|it| was.as_ref() != Some(it)));
            roam.walker.yaw += helps.turns.x;
            turned += helps.turns.x.abs();
            cut = cut.or(helps.cuts.then_some(step as f32 * STEP));
        }
        (out, turned, cut)
    }

    #[test]
    fn she_thinks_of_it_twice_and_then_looks_there() {
        let mut roam = room();
        roam.put(Lies::new(Vec3::ZERO, 0.0));
        let aim = Aim { says: "Out.".into(), again: "The door.".into(), sound: String::new() };
        // Behind him, in the same room.
        let goal = (Vec3::new(0.0, -4.0, 1.3), 0.5);
        let mut guide = Guide::default();
        assert!(plays(&mut guide, &mut roam, &aim, goal, 10.0, true).0.is_empty(), "nobody thinks aloud while somebody speaks");
        let (thought, turned, _) = plays(&mut guide, &mut roam, &aim, goal, 28.0, false);
        assert_eq!((thought, turned), (vec!["Out.".to_owned(), "The door.".to_owned()], 0.0));
        let (_, turned, cut) = plays(&mut guide, &mut roam, &aim, goal, 12.0, false);
        assert!(around(roam.walker.yaw - std::f32::consts::PI).abs() < 0.2, "she looks where the way goes, and turned {turned}");
        assert_eq!(cut, None, "he can walk there, so nobody puts him there");
    }

    #[test]
    fn whoever_cannot_get_there_is_put_there_and_nobody_else() {
        let mut roam = room();
        roam.put(Lies::new(Vec3::ZERO, 0.0));
        // Behind the wall, which has no door.
        let goal = (Vec3::new(0.0, 4.5, 1.3), 0.5);
        let (_, _, cut) = plays(&mut Guide::default(), &mut roam, &Aim::default(), goal, 60.0, false);
        assert!(cut.is_some_and(|it| (LOST..LOST + 1.0).contains(&it)), "{cut:?}");
    }

    #[test]
    fn in_another_map_it_looks_again_at_once() {
        let mut roam = room();
        roam.put(Lies::new(Vec3::ZERO, 0.0));
        let goal = (Vec3::new(0.0, -4.0, 1.3), 0.5);
        let mut guide = Guide::default();
        plays(&mut guide, &mut roam, &Aim::default(), goal, 3.0, false);
        assert!(guide.next().is_some());
        guide.starts_over();
        assert_eq!((guide.next(), guide.has_way()), (None, None), "corners of the other map are nowhere here");
        plays(&mut guide, &mut roam, &Aim::default(), goal, 0.2, false);
        assert!(guide.next().is_some());
    }

    #[test]
    fn a_corner_behind_him_is_no_corner_any_more() {
        let mut guide = Guide { way: [[0.0, 0.0], [0.0, 2.0], [2.0, 2.0]].map(|it| Vec3::new(it[0], it[1], 0.0)).to_vec(), ..Default::default() };
        // It found this way from where he was a moment ago, and he walked on.
        for (y, next) in [(0.6, 2.0), (1.5, 2.0)] {
            guide.passes_corners(Vec3::new(0.1, y, 0.0));
            assert_eq!(guide.next(), Some(Vec3::new(0.0, next, 0.0)));
        }
        guide.passes_corners(Vec3::new(0.1, 1.8, 0.0));
        assert_eq!(guide.next(), Some(Vec3::new(2.0, 2.0, 0.0)));
        guide.passes_corners(Vec3::new(2.0, 2.0, 0.0));
        assert_eq!(guide.next(), Some(Vec3::new(2.0, 2.0, 0.0)), "the last one stays");
        // He went around two corners before it had found them.
        let long = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, -2.0]].map(|it| Vec3::new(it[0], it[1], 0.0));
        guide.takes(long.to_vec(), Vec3::new(1.05, 0.4, 0.0));
        assert_eq!(guide.next(), Some(long[3]));
    }
}
