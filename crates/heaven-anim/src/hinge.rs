//! Parts that turn or slide: lids, wheels, doors, handles and drawers. A finger pushes, a spring takes over, and an end stops it.
//!
//! Between two things that happen, such as a click or a bounce, the push of the spring and of the dry rubbing stay the same. So every
//! stretch is worked out in one go, and it ends exactly where something happens. That keeps it steady for any spring, and makes it the same
//! at any number of pictures a second.

use heaven_asset::prop::Joint;

/// The longest stretch that is worked out in one go, in seconds.
const STEP: f64 = 1.0 / 480.0;
/// Radians or metres between a finger and what it touches.
const TOUCHES: f64 = 1e-11;
/// A bounce that is over within this many seconds is none.
const SHORTEST: f64 = 0.0005;

/// How far one joint is, and how fast it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hinge {
    at: f64,
    speed: f64,
    /// The way that a finger pushes, and where it was at the end of the last step.
    tip: Option<(f64, f64)>,
    /// The way to the end that it met since it last lay still.
    met: Option<f64>,
}

/// What pushes it. Places are those of the joint, in radians or metres, at the end of the step. On the way there they go straight, so a
/// quick finger whose path bends is best given in smaller steps than one picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    /// Nothing but its own spring and rubbing.
    Free,
    /// A finger that can only push, and only the way that the sign of `way` says. It never pulls.
    Finger { at: f32, way: f32 },
    /// A hand that has it, and takes it along both ways.
    Held { at: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// It went over the point of its snap.
    Over,
    /// It met an end of its range.
    End,
    /// It met the same end again before it lay still.
    Bounce,
}

/// What was heard or felt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    /// Seconds after the beginning of the step.
    pub second: f32,
    pub what: Event,
    /// How fast it went then, a second. Above 0 on the way to the end of its range, and below 0 on the way back.
    pub speed: f32,
}

/// The sign of a number, and 0 for 0.
fn sign(it: f64) -> f64 {
    if it > 0.0 {
        1.0
    } else if it < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// What the joint does to itself.
struct Laws {
    heavy: f64,
    dry: f64,
    thick: f64,
    bounces: f64,
    range: Option<[f64; 2]>,
    snap: Option<(f64, [f64; 2])>,
}

impl Laws {
    fn new(joint: &Joint) -> Self {
        Self {
            heavy: f64::from(joint.heavy),
            dry: f64::from(joint.rubs[0]),
            thick: f64::from(joint.rubs[1]),
            bounces: f64::from(joint.bounces),
            range: joint.range.map(|it| it.map(f64::from)),
            snap: joint.snap.map(|it| (f64::from(it.over), it.pulls.map(f64::from))),
        }
    }

    fn end(&self, goes: f64) -> f64 {
        self.range.map_or(goes * f64::INFINITY, |[from, to]| if goes > 0.0 { to } else { from })
    }

    /// What draws it, without any rubbing. Right on the point of the snap it depends on the way it goes.
    fn pull(&self, at: f64, goes: f64) -> f64 {
        self.snap.map_or(0.0, |(over, [back, on])| if at > over || at == over && goes >= 0.0 { on } else { -back })
    }

    /// What is left to change its speed.
    fn drive(&self, at: f64, speed: f64) -> f64 {
        let goes = sign(speed);
        let pull = self.pull(at, goes);
        if goes == 0.0 { sign(pull) * (pull.abs() - self.dry).max(0.0) } else { pull - self.dry * goes - self.thick * speed }
    }

    /// Where something happens next on this way, and whether that is the point of the snap.
    fn next(&self, at: f64, goes: f64) -> (f64, bool) {
        match self.snap {
            Some((over, _)) if goes * (over - at) > 0.0 => (over, true),
            _ => (self.end(goes), false),
        }
    }
}

/// A stretch without anything that happens: the same push all the time, and rubbing that grows with its speed.
struct Flight {
    at: f64,
    speed: f64,
    /// What the push alone does to its speed, and which share of its speed it loses, both a second.
    gains: f64,
    loses: f64,
}

impl Flight {
    /// How far a speed of 1 takes it that slowly dies out, and how far a gain of 1 does.
    fn shares(&self, time: f64) -> (f64, f64) {
        let z = self.loses * time;
        if z < 0.01 {
            let slow = 1.0 - z / 2.0 + z * z / 6.0 - z * z * z / 24.0 + z * z * z * z / 120.0;
            let far = 0.5 - z / 6.0 + z * z / 24.0 - z * z * z / 120.0 + z * z * z * z / 720.0;
            (time * slow, time * time * far)
        } else {
            let slow = -(-z).exp_m1() / self.loses;
            (slow, (time - slow) / self.loses)
        }
    }

    fn place(&self, time: f64) -> f64 {
        let (slow, far) = self.shares(time);
        self.at + self.speed * slow + self.gains * far
    }

    fn pace(&self, time: f64) -> f64 {
        self.speed + (self.gains - self.loses * self.speed) * self.shares(time).0
    }

    /// When it comes to a stop, if it ever does.
    fn stops(&self) -> f64 {
        self.gets(0.0)
    }

    /// When its speed becomes `pace`, if it ever does. That happens once at the most, because its speed only grows or only shrinks.
    fn gets(&self, pace: f64) -> f64 {
        let (less, slows) = (self.speed - pace, self.loses * self.speed - self.gains);
        if less * slows <= 0.0 {
            return f64::INFINITY;
        }
        let share = less / slows;
        let z = self.loses * share;
        if z >= 1.0 {
            f64::INFINITY
        } else if z < 1e-9 {
            share
        } else {
            -(-z).ln_1p() / self.loses
        }
    }
}

/// The last moment before `until` at which something does not hold yet. It holds at `until`.
fn before(until: f64, holds: impl Fn(f64) -> bool) -> f64 {
    let (mut from, mut to) = (0.0, until);
    for _ in 0..60 {
        let half = 0.5 * (from + to);
        if holds(half) { to = half } else { from = half }
    }
    from
}

/// A finger in one step.
#[derive(Clone, Copy)]
struct Tip {
    way: f64,
    at: f64,
    speed: f64,
}

impl Tip {
    fn after(self, time: f64) -> Self {
        Self { at: self.at + self.speed * time, ..self }
    }

    /// How far something is in front of it.
    fn gap(&self, at: f64) -> f64 {
        self.way * (at - self.at)
    }
}

impl Hinge {
    /// Still, where the joint is when nobody touched it.
    pub fn new(joint: &Joint) -> Self {
        Self::moving(joint, joint.rest, 0.0)
    }

    /// At a place in its range, and with a speed a second.
    pub fn moving(joint: &Joint, at: f32, speed: f32) -> Self {
        let at = joint.range.map_or(at, |[from, to]| at.clamp(from, to));
        Self { at: f64::from(at), speed: f64::from(speed), tip: None, met: None }
    }

    /// Radians, or metres for something that slides.
    pub fn at(&self) -> f32 {
        self.at as f32
    }

    /// The same, a second.
    pub fn speed(&self) -> f32 {
        self.speed as f32
    }

    /// Goes on for some seconds, and says what happened in them, in order. `joint` comes out of a checked prop, and is the same one every
    /// time. A push or a time that is no number does nothing.
    pub fn step(&mut self, joint: &Joint, push: Push, seconds: f32) -> Vec<Click> {
        let mut heard = Vec::new();
        let whole = f64::from(seconds);
        if !(whole > 0.0 && whole.is_finite()) {
            return heard;
        }
        let laws = Laws::new(joint);
        let tip = match push {
            Push::Held { at } if at.is_finite() => {
                self.led(&laws, f64::from(at), whole, &mut heard);
                return heard;
            }
            Push::Finger { at, way } if at.is_finite() => self.finger(&laws, f64::from(at), sign(f64::from(way)), whole),
            _ => None,
        };
        let (mut gone, mut stuck) = (0.0, 0);
        while whole - gone > 1e-12 {
            let left = (whole - gone).min(STEP);
            let took = self.stretch(&laws, tip.map(|it| it.after(gone)), left, gone, &mut heard);
            gone += took;
            stuck = if took > 1e-12 { 0 } else { stuck + 1 };
            // A bounce or a touch takes no time, but never many of them in a row.
            if stuck > 16 {
                if cfg!(test) {
                    panic!("it does not get on: {self:?} {push:?} {joint:?}");
                }
                self.speed = 0.0;
                gone += left;
            }
        }
        self.tip = tip.map(|it| (it.way, it.after(whole).at));
        heard
    }

    /// Goes with a hand, as far as its range lets it.
    fn led(&mut self, laws: &Laws, want: f64, seconds: f64, heard: &mut Vec<Click>) {
        let speed = (want - self.at) / seconds;
        let goes = sign(speed);
        (self.tip, self.met) = (None, None);
        let mut hear = |what, at: f64| heard.push(Click { second: ((at - self.at) / speed) as f32, what, speed: speed as f32 });
        if let (over, true) = laws.next(self.at, goes) {
            if goes * (want - over) >= 0.0 {
                hear(Event::Over, over);
            }
        }
        let end = laws.end(goes);
        let blocked = goes != 0.0 && goes * (want - end) >= 0.0;
        if blocked && self.at != end {
            hear(Event::End, end);
        }
        (self.at, self.speed) = if blocked { (end, 0.0) } else { (want, speed) };
    }

    /// A finger on its way to `to`. One that was not there before comes from where it is, or from what it already pushed out of its way.
    fn finger(&self, laws: &Laws, to: f64, way: f64, seconds: f64) -> Option<Tip> {
        if way == 0.0 {
            return None;
        }
        let was = self.tip.filter(|it| it.0 == way).map_or(to, |it| it.1);
        let from = if way * (was - self.at) > 0.0 && self.at != laws.end(way) { self.at } else { was };
        Some(Tip { way, at: from, speed: (to - from) / seconds })
    }

    /// Goes on until something happens, but no longer than `left`. Gives the seconds that this took.
    fn stretch(&mut self, laws: &Laws, tip: Option<Tip>, left: f64, clock: f64, heard: &mut Vec<Click>) -> f64 {
        if let Some(tip) = tip {
            let goes = tip.way * tip.speed;
            let past = tip.way * (tip.at - laws.end(tip.way));
            if self.at == laws.end(tip.way) && (past > TOUCHES || past >= -TOUCHES && goes >= 0.0) {
                (self.speed, self.met) = (0.0, None);
                return if goes < 0.0 { (past / -goes).min(left) } else { left };
            }
            if tip.gap(self.at) <= TOUCHES && tip.way * (self.speed - tip.speed) <= 0.0 {
                // It takes the speed of the finger, and keeps it for as long as it would rather stay behind.
                self.speed = tip.speed;
                if tip.way * laws.drive(self.at, self.speed) <= 0.0 {
                    return self.ride(laws, tip, left, clock, heard);
                }
            }
        }
        self.fly(laws, tip, left, clock, heard)
    }

    /// Lies against a finger.
    fn ride(&mut self, laws: &Laws, tip: Tip, left: f64, clock: f64, heard: &mut Vec<Click>) -> f64 {
        let goes = sign(self.speed);
        if goes == 0.0 {
            self.met = None;
            return left;
        }
        let (mark, over) = laws.next(self.at, goes);
        let time = (mark - self.at) / self.speed;
        if time > left {
            self.at += self.speed * left;
            return left;
        }
        self.at = mark;
        self.reach(laws, goes, over, Some(tip.after(time)), clock + time, heard);
        time
    }

    /// Goes by itself, or lies still.
    fn fly(&mut self, laws: &Laws, tip: Option<Tip>, left: f64, clock: f64, heard: &mut Vec<Click>) -> f64 {
        let goes = if self.speed == 0.0 { sign(laws.drive(self.at, 0.0)) } else { sign(self.speed) };
        if goes == 0.0 || self.speed == 0.0 && self.at == laws.end(goes) {
            self.met = None;
            let comes = tip.filter(|it| it.way * it.speed > 0.0).map_or(left, |it| (it.gap(self.at) / it.speed.abs()).max(0.0));
            return comes.min(left);
        }
        let push = laws.pull(self.at, goes) - laws.dry * goes;
        let flight = Flight { at: self.at, speed: self.speed, gains: push / laws.heavy, loses: laws.thick / laws.heavy };
        let stops = flight.stops();
        let mut time = left.min(stops);
        let (mark, over) = laws.next(self.at, goes);
        let there = |time: f64| goes * (flight.place(time) - mark) >= 0.0;
        let reaches = there(time);
        if reaches {
            time = before(time, there);
        }
        if let Some(tip) = tip {
            let meets = |time: f64| tip.after(time).gap(flight.place(time)) < -TOUCHES;
            // They are nearest when both go equally fast. So a finger that a spring runs away from in the end may have met it before that.
            let nearest = flight.gets(tip.speed).min(time);
            if let Some(until) = [nearest, time].into_iter().find(|it| meets(*it)) {
                let time = before(until, meets);
                (self.at, self.speed) = (flight.place(time), flight.pace(time));
                return time;
            }
        }
        (self.at, self.speed) = (flight.place(time), if time == stops { 0.0 } else { flight.pace(time) });
        if reaches {
            self.at = mark;
            self.reach(laws, goes, over, tip.map(|it| it.after(time)), clock + time, heard);
        }
        time
    }

    /// It is at the point of its snap or at an end, on its way `goes`.
    fn reach(&mut self, laws: &Laws, goes: f64, over: bool, tip: Option<Tip>, clock: f64, heard: &mut Vec<Click>) {
        let what = match (over, self.met == Some(goes)) {
            (true, _) => Event::Over,
            (false, false) => Event::End,
            (false, true) => Event::Bounce,
        };
        heard.push(Click { second: clock as f32, what, speed: self.speed as f32 });
        self.met = if over { None } else { Some(goes) };
        if !over {
            let back = laws.bounces * self.speed.abs();
            let press = goes * laws.pull(self.at, goes) - laws.dry;
            let falls = press > 0.0 && 2.0 * back * laws.heavy < SHORTEST * press;
            // Between a finger and an end there is no room to bounce.
            let caught = tip.is_some_and(|it| it.way == goes && it.gap(self.at) <= TOUCHES + SHORTEST * (back + goes * it.speed));
            self.speed = if falls || caught || back == 0.0 { 0.0 } else { -goes * back };
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use heaven_asset::prop::{Snap, Way};

    use super::*;

    /// A small steel lid: 9 g, 19 mm high and 36 mm wide, on a hinge at its lower corner.
    fn lid() -> Joint {
        Joint {
            way: Way::Turns,
            at: Vec3::new(0.018, 0.0, 0.0),
            axis: Vec3::Y,
            range: Some([0.0, 2.5]),
            rest: 0.0,
            heavy: 0.009 * (0.019 * 0.019 + 0.036 * 0.036) / 3.0,
            rubs: [0.0002, 1e-6],
            snap: Some(Snap { over: 0.7, pulls: [0.006, 0.006] }),
            bounces: 0.35,
            on: None,
        }
    }

    fn drawer() -> Joint {
        Joint { way: Way::Slides, axis: Vec3::NEG_Y, at: Vec3::ZERO, range: Some([0.0, 0.4]), heavy: 3.0, rubs: [2.0, 4.0], snap: None, bounces: 0.1, ..lid() }
    }

    fn wheel() -> Joint {
        Joint { range: None, snap: None, heavy: 1e-7, rubs: [2e-5, 1e-7], ..lid() }
    }

    /// Numbers from 0 to 1 out of a seed.
    struct Dice(u64);

    impl Dice {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn from(&mut self, from: f32, to: f32) -> f32 {
            from + (to - from) * self.next()
        }
    }

    /// Everything that is heard in some frames, on the clock from the first one.
    fn play(hinge: &mut Hinge, joint: &Joint, fps: usize, frames: std::ops::Range<usize>, push: impl Fn(f32) -> Push) -> Vec<Click> {
        let mut all = Vec::new();
        for frame in frames {
            let heard = hinge.step(joint, push((frame + 1) as f32 / fps as f32), 1.0 / fps as f32);
            all.extend(heard.into_iter().map(|it| Click { second: it.second + frame as f32 / fps as f32, ..it }));
        }
        all
    }

    fn energy(hinge: &Hinge, joint: &Joint) -> f64 {
        let spring = joint.snap.map_or(0.0, |Snap { over, pulls: [back, on] }| {
            let [at, over, back, on] = [hinge.at, f64::from(over), f64::from(back), f64::from(on)];
            if at < over { back * (at - over) } else { on * (over - at) }
        });
        0.5 * f64::from(joint.heavy) * hinge.speed * hinge.speed + spring
    }

    #[test]
    fn a_lid_falls_back_before_its_point_and_goes_on_by_itself_beyond_it() {
        let lid = lid();
        for (to, ends, ways) in [(0.69, 0.0, vec![Event::End]), (0.71, 2.5, vec![Event::Over, Event::End])] {
            let mut hinge = Hinge::new(&lid);
            // A finger that stops at `to`, and is gone after 0.2 s.
            let push = |second: f32| if second < 0.201 { Push::Finger { at: to * (second / 0.2).min(1.0), way: 1.0 } } else { Push::Free };
            let heard = play(&mut hinge, &lid, 60, 0..60, push);
            let loud: Vec<_> = heard.iter().filter(|it| it.what != Event::Bounce).collect();
            assert_eq!(loud.iter().map(|it| it.what).collect::<Vec<_>>(), ways, "{heard:?}");
            let speeds: Vec<f32> = heard.iter().filter(|it| it.what != Event::Over).map(|it| it.speed.abs()).collect();
            assert!(speeds.len() > 2 && speeds.windows(2).all(|it| it[1] < 0.5 * it[0]), "{speeds:?}");
            assert!((hinge.at() - ends).abs().to_degrees() < 0.1 && hinge.speed() == 0.0, "{hinge:?}");
        }
    }

    #[test]
    fn a_small_steel_lid_opens_in_less_than_a_tenth_of_a_second() {
        for over in [0.5, 0.7, 1.0] {
            for pull in [0.004, 0.006, 0.008] {
                let lid = Joint { snap: Some(Snap { over, pulls: [pull; 2] }), ..lid() };
                let mut hinge = Hinge::moving(&lid, over, 0.0);
                let heard = play(&mut hinge, &lid, 120, 0..60, |_| Push::Free);
                assert!(heard[0].what == Event::End && (0.03..0.08).contains(&heard[0].second), "{heard:?}");
            }
        }
    }

    #[test]
    fn it_is_the_same_at_30_60_and_120_pictures_a_second() {
        let lid = lid();
        let run = |fps: usize| {
            let mut hinge = Hinge::new(&lid);
            // The thumb goes at 6 rad a second, and lets go at 0.2 s.
            let push = |second: f32| if second < 0.2001 { Push::Finger { at: 6.0 * second - 0.3, way: 1.0 } } else { Push::Free };
            let mut heard = Vec::new();
            let mut ats = Vec::new();
            for tenth in 0..15 {
                heard.extend(play(&mut hinge, &lid, fps, tenth * fps / 30..(tenth + 1) * fps / 30, push));
                ats.push(hinge.at());
            }
            (heard, ats)
        };
        let (heard, ats) = run(30);
        assert!(heard.len() > 3, "{heard:?}");
        for fps in [60, 120] {
            let (others, places) = run(fps);
            assert_eq!(heard.len(), others.len());
            for (one, other) in heard.iter().zip(&others) {
                assert_eq!(one.what, other.what);
                assert!((one.second - other.second).abs() < 1e-3 * one.second, "{one:?} {other:?}");
                assert!((one.speed - other.speed).abs() < 1e-3 * one.speed.abs(), "{one:?} {other:?}");
            }
            for (one, other) in ats.iter().zip(&places) {
                assert!((one - other).abs() <= 1e-3 * one.abs(), "{one} {other}");
            }
        }
    }

    #[test]
    fn nothing_gets_faster_without_a_push() {
        let mut dice = Dice(7);
        for case in 0..400 {
            let mut joint = [lid(), drawer(), wheel()][case % 3].clone();
            joint.heavy *= 10f32.powf(dice.from(-3.0, 3.0));
            joint.rubs = joint.rubs.map(|it| it * 10f32.powf(dice.from(-4.0, 4.0)));
            joint.bounces = dice.next();
            if let Some(snap) = &mut joint.snap {
                snap.pulls = snap.pulls.map(|it| it * 10f32.powf(dice.from(-3.0, 5.0)));
            }
            let mut hinge = Hinge::moving(&joint, dice.from(0.0, joint.range.map_or(3.0, |it| it[1])), dice.from(-50.0, 50.0));
            let mut had = energy(&hinge, &joint);
            for _ in 0..200 {
                hinge.step(&joint, Push::Free, dice.from(0.001, 0.05));
                let has = energy(&hinge, &joint);
                assert!(has <= had + 1e-9 * had.abs().max(1e-9), "{case}: {had} to {has}");
                had = has;
            }
        }
    }

    #[test]
    fn whatever_pushes_it_stays_in_its_range_and_in_front_of_the_finger() {
        let mut dice = Dice(11);
        for case in 0..300 {
            let joint = &[lid(), drawer(), wheel()][case % 3];
            let most = joint.range.map_or(3.0, |it| it[1]);
            let mut hinge = Hinge::new(joint);
            let (mut finger, way) = (dice.from(-0.2, 1.2) * most, if dice.next() < 0.5 { 1.0 } else { -1.0 });
            for _ in 0..200 {
                finger = (finger + dice.from(-0.2, 0.2) * most).clamp(-0.3 * most, 1.3 * most);
                let push = match (dice.next() * 8.0) as usize {
                    0 => Push::Free,
                    1 => Push::Held { at: finger },
                    _ => Push::Finger { at: finger, way },
                };
                let seconds = dice.from(0.002, 0.05);
                let heard = hinge.step(joint, push, seconds);
                assert!(hinge.at.is_finite() && hinge.speed.is_finite(), "{case}: {hinge:?}");
                assert!(heard.windows(2).all(|it| it[0].second <= it[1].second) && heard.iter().all(|it| (0.0..=seconds * 1.001).contains(&it.second)));
                if let Some([from, to]) = joint.range {
                    assert!((from..=to).contains(&hinge.at()), "{case}: {hinge:?}");
                }
                if let Push::Finger { at, way } = push {
                    let goal = joint.range.map_or(at, |[from, to]| at.clamp(from, to));
                    assert!(way * (hinge.at() - goal) > -1e-5, "{case}: {hinge:?} behind {at}");
                }
            }
        }
    }

    #[test]
    fn no_spring_bounce_or_finger_makes_it_rattle_for_ever() {
        let mut dice = Dice(99);
        for case in 0..10_000 {
            let mut joint = [lid(), drawer(), wheel()][case % 3].clone();
            joint.heavy *= 10f32.powf(dice.from(-3.0, 3.0));
            joint.rubs = if dice.next() < 0.3 { [0.0; 2] } else { joint.rubs.map(|it| it * 10f32.powf(dice.from(-4.0, 4.0))) };
            joint.bounces = if dice.next() < 0.3 { 1.0 } else { dice.next() };
            if let Some(snap) = &mut joint.snap {
                snap.pulls = snap.pulls.map(|it| it * 10f32.powf(dice.from(-3.0, 5.0)));
            }
            let end = joint.range.map_or(3.0, |it| it[1]);
            let mut hinge = Hinge::moving(&joint, dice.next() * end, dice.from(-50.0, 50.0));
            // Often right at an end or at the point of the snap.
            let places = [0.0, end, 0.7, 0.5 * end, -0.1, 1.1 * end];
            for _ in 0..40 {
                let at = if dice.next() < 0.6 { places[(dice.next() * 6.0) as usize] } else { dice.from(-0.2, 1.2) * end };
                let push = match (dice.next() * 6.0) as usize {
                    0 => Push::Free,
                    1 => Push::Held { at },
                    _ => Push::Finger { at, way: if dice.next() < 0.7 { 1.0 } else { -1.0 } },
                };
                let seconds = [1.0 / 30.0, 1.0 / 60.0, 0.007][(dice.next() * 3.0) as usize];
                let heard = hinge.step(&joint, push, seconds);
                assert!(hinge.at.is_finite() && hinge.speed.is_finite() && heard.len() < 1000, "{case}: {hinge:?}, {} events", heard.len());
            }
        }
    }

    #[test]
    fn a_finger_that_goes_back_leaves_it_and_a_hand_takes_it_along() {
        let door = Joint { snap: None, rubs: [0.001, 0.0], ..lid() };
        let there_and_back = |second: f32| if second < 0.5 { 2.0 * second } else { 2.0 - 2.0 * second };
        let mut pushed = Hinge::new(&door);
        play(&mut pushed, &door, 60, 0..60, |second| Push::Finger { at: there_and_back(second), way: 1.0 });
        assert!(pushed.at() >= 0.999 && pushed.speed() == 0.0, "{pushed:?}");
        let mut held = Hinge::new(&door);
        for frame in 0..60 {
            let at = there_and_back((frame + 1) as f32 / 60.0);
            held.step(&door, Push::Held { at }, 1.0 / 60.0);
            assert_eq!(held.at(), at);
        }
        // A spring does follow a finger that gives way.
        let lid = lid();
        let mut follows = Hinge::new(&lid);
        play(&mut follows, &lid, 60, 0..60, |second| Push::Finger { at: 0.6 * there_and_back(second), way: 1.0 });
        assert!(follows.at() < 1e-4, "{follows:?}");
    }

    #[test]
    fn an_end_is_heard_once_when_a_finger_or_a_hand_stays_on_it() {
        let door = Joint { snap: None, ..lid() };
        for held in [false, true] {
            let mut hinge = Hinge::new(&door);
            let push = |second: f32| if held { Push::Held { at: 4.0 * second } } else { Push::Finger { at: 4.0 * second, way: 1.0 } };
            let heard = play(&mut hinge, &door, 60, 0..120, push);
            assert!(heard.len() == 1 && heard[0].what == Event::End, "{heard:?}");
            assert!((heard[0].second - 0.625).abs() < 1e-3 && (heard[0].speed - 4.0).abs() < 1e-2, "{heard:?}");
            assert_eq!((hinge.at(), hinge.speed()), (2.5, 0.0));
        }
    }

    #[test]
    fn a_wheel_turns_on_after_the_thumb_and_stops_by_rubbing() {
        let wheel = wheel();
        let mut hinge = Hinge::new(&wheel);
        // 12 mm along a rim of 3 mm in 0.1 s, and then away.
        let push = |second: f32| if second < 0.1001 { Push::Finger { at: 0.12 * second / 0.003, way: 1.0 } } else { Push::Free };
        play(&mut hinge, &wheel, 60, 0..6, push);
        assert!((hinge.at() - 4.0).abs() < 1e-4 && (hinge.speed() - 40.0).abs() < 0.01, "{hinge:?}");
        // Both kinds of rubbing together, worked out by hand.
        let [dry, thick] = wheel.rubs;
        let stops = wheel.heavy / thick * (1.0 + thick * hinge.speed() / dry).ln();
        let far = (wheel.heavy * hinge.speed() - dry * stops) / thick;
        let mut time = 0.0;
        while hinge.speed() > 0.0 {
            hinge.step(&wheel, Push::Free, 0.001);
            time += 0.001;
        }
        assert!((time - stops).abs() < 0.0011, "{time} {stops}");
        assert!((hinge.at() - 4.0 - far).abs() < 1e-3 * far, "{hinge:?} {far}");
    }

    #[test]
    fn a_drawer_goes_by_itself_after_a_push() {
        let drawer = drawer();
        let mut hinge = Hinge::new(&drawer);
        play(&mut hinge, &drawer, 60, 0..12, |second| Push::Held { at: 0.5 * second });
        assert!((hinge.at() - 0.1).abs() < 1e-5 && (hinge.speed() - 0.5).abs() < 1e-3);
        play(&mut hinge, &drawer, 60, 12..120, |_| Push::Free);
        assert!(hinge.speed() == 0.0 && (0.12..0.3).contains(&hinge.at()), "{hinge:?}");
    }

    #[test]
    fn a_lid_that_springs_away_from_a_finger_meets_it_first_in_steps_of_any_size() {
        let lid = Joint { rubs: [0.0, 0.0], bounces: 0.0, ..lid() };
        // The finger is 0.1 mrad behind, and the spring pulls the lid away from it. They meet after 0.1 ms, and part again.
        let run = |steps: usize| {
            let mut hinge = Hinge::moving(&lid, 0.7001, 0.0);
            hinge.step(&lid, Push::Finger { at: 0.7, way: 1.0 }, 1e-7);
            for step in 1..=steps {
                let second = step as f32 / (480 * steps) as f32;
                hinge.step(&lid, Push::Finger { at: 0.7 + second, way: 1.0 }, 1.0 / (480 * steps) as f32);
            }
            hinge
        };
        let one = run(1);
        for steps in [2, 3, 10, 40] {
            let many = run(steps);
            assert!((one.speed - many.speed).abs() < 0.01 && (one.at - many.at).abs() < 1e-5, "{one:?} {many:?}");
        }
    }

    #[test]
    fn one_big_step_is_the_same_as_many_small_ones() {
        let mut dice = Dice(5);
        let (mut worst, mut met) = (0.0f64, 0);
        for case in 0..4000 {
            let mut joint = [lid(), drawer(), wheel()][case % 3].clone();
            joint.bounces = 0.0;
            joint.rubs = joint.rubs.map(|it| it * 10f32.powf(dice.from(-2.0, 1.0)));
            let most = joint.range.map_or(3.0, |it| it[1]);
            let start = Hinge::moving(&joint, dice.from(0.1, 0.9) * most, dice.from(-3.0, 3.0) * most);
            // A finger a little behind, that comes nearer or stays away.
            let from = start.at() - dice.from(0.0, 0.004) * most;
            let speed = f64::from(start.speed() + dice.from(-2.0, 4.0) * most);
            let whole = [1.0 / 480.0, 1.0 / 120.0, 1.0 / 60.0][case / 3 % 3];
            let run = |steps: usize, finger: bool| {
                let mut hinge = Hinge { tip: Some((1.0, f64::from(from))), ..start };
                for step in 1..=steps {
                    let at = (f64::from(from) + speed * whole * step as f64 / steps as f64) as f32;
                    hinge.step(&joint, if finger { Push::Finger { at, way: 1.0 } } else { Push::Free }, (whole / steps as f64) as f32);
                }
                hinge
            };
            let (one, many) = (run(1, true), run(16, true));
            met += usize::from((one.speed - run(1, false).speed).abs() > 1e-3);
            let off = (one.speed - many.speed).abs() / f64::from(most);
            worst = worst.max(off);
            assert!(off < 0.02 && (one.at - many.at).abs() < 2e-4 * f64::from(most), "{case}: {one:?} {many:?} {joint:?}, finger {from} at {speed}");
        }
        assert!(met > 1000);
    }
}
