//! The hour and the weather of the game. There is one of these, in the world, and everything that depends on the time of day or on
//! the rain asks it. BuildData/Air.json says what each weather is and how the clock begins.
//!
//! A new one stands still in the rain of the night in which everything was approved. Nothing looks different until somebody
//! changes the hour or the weather.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use glam::{DVec3, Vec3};
use heaven_asset::trail;
use serde::{Deserialize, Serialize};

/// How much of everything there is. 1 is what there was when the places were approved, except for mist and wind, of which there was none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sort {
    pub rain: f32,
    /// How closed the clouds are. 1 has no gaps.
    pub clouds: f32,
    pub mist: f32,
    /// Metres a second, and the way that it blows.
    pub wind: f32,
    pub from: f32,
    pub thunder: f32,
}

impl Default for Sort {
    fn default() -> Self {
        Self { rain: 1.0, clouds: 1.0, mist: 0.0, wind: 0.0, from: 65.0, thunder: 1.0 }
    }
}

impl Sort {
    fn is_sound(&self) -> bool {
        [self.rain, self.clouds, self.mist, self.wind, self.thunder].iter().all(|it| it.is_finite() && *it >= 0.0) && self.from.is_finite()
    }

    fn between(&self, to: &Self, share: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * share;
        Self {
            rain: mix(self.rain, to.rain),
            clouds: mix(self.clouds, to.clouds),
            mist: mix(self.mist, to.mist),
            wind: mix(self.wind, to.wind),
            from: mix(self.from, to.from),
            thunder: mix(self.thunder, to.thunder),
        }
    }
}

impl Sorts {
    /// Minutes of the player for an hour of the game. 0 lets the clock stand still.
    pub fn minutes(&self) -> f64 {
        self.clock.minutes
    }

    /// Lets the clock go at another pace than the data says, for somebody who tries something at an hour of his own.
    pub fn go_at(&mut self, minutes: f64) {
        self.clock.minutes = minutes;
    }
}

/// How the clock of a new game stands.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Clock {
    /// The hour at which a game begins.
    hour: f64,
    /// Minutes of the player for an hour of the game. 0 lets the clock stand still.
    minutes: f64,
    /// Seconds that one weather takes to become another when nobody says so, and in which it comes back after a scene that had its own.
    over: f32,
    after: f32,
}

impl Default for Clock {
    fn default() -> Self {
        Self { hour: NIGHT, minutes: 0.0, over: 90.0, after: 20.0 }
    }
}

/// The hour of the approved night.
pub const NIGHT: f64 = 23.0;
/// The weather of the approved night.
pub const RAIN: &str = "rain";
/// How streets follow the weather, from BuildData/Air.json.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Streets {
    /// Seconds in which one gets wet in rain and dry without it, and the same for its puddles.
    wets: [f32; 2],
    pools: [f32; 2],
}

impl Default for Streets {
    fn default() -> Self {
        Self { wets: [70.0, 420.0], pools: [200.0, 800.0] }
    }
}

/// Even a still night moves a little, as steam shows.
pub const STILL: Vec3 = Vec3::new(-0.16, 0.07, 0.0);
/// Seconds in which a weather gets the numbers that somebody just wrote.
const FOLLOWS: f32 = 0.5;

/// Every weather there is, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sorts {
    pub sorts: BTreeMap<String, Sort>,
    clock: Clock,
    streets: Streets,
}

impl Sorts {
    pub fn open(data: &Path) -> Result<Self> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct File {
            weathers: BTreeMap<String, Sort>,
            clock: Clock,
            streets: Streets,
        }
        let path = data.join("Air.json");
        trail::note(&path);
        if !heaven_asset::trail::exists(&path) {
            return Ok(Self { sorts: BTreeMap::from([(RAIN.into(), Sort::default())]), clock: Clock::default(), streets: Streets::default() });
        }
        let File { weathers, clock, streets } = serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())?;
        ensure!(weathers.get(RAIN) == Some(&Sort::default()), "{}: `{RAIN}` is the weather that everything was approved in, so it stays empty", path.display());
        for (name, sort) in &weathers {
            ensure!(sort.is_sound(), "{}: the weather {name} has a number that is none, or less than nothing", path.display());
        }
        ensure!(
            (0.0..=24.0).contains(&clock.hour) && clock.minutes.is_finite() && clock.minutes >= 0.0,
            "{}: the clock begins at an hour of the day and goes on in minutes",
            path.display()
        );
        ensure!(
            [clock.over, clock.after].iter().all(|it| (0.0..=86400.0).contains(it))
                && streets.wets.iter().chain(&streets.pools).all(|it| it.is_finite() && *it > 0.0),
            "{}: nothing changes in less than no time",
            path.display()
        );
        Ok(Self { sorts: weathers, clock, streets })
    }

    /// Seconds in which the weather comes back after a scene that had its own.
    pub fn after(&self) -> f32 {
        self.clock.after
    }

    pub fn names(&self) -> String {
        self.sorts.keys().cloned().collect::<Vec<_>>().join(", ")
    }
}

/// What a scene, a walk or a tester asks for.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Asks {
    /// The clock goes on to this hour, never back.
    pub hour: Option<f64>,
    pub weather: Option<String>,
    /// Seconds that it takes. Without it an hour is there at once, and a weather takes `over` of the clock in Air.json.
    pub over: Option<f32>,
}

impl Asks {
    /// Whether this can be done at all. Nothing changes before that is sure.
    pub fn check(&self, sorts: &Sorts) -> Result<()> {
        if let Some(hour) = self.hour {
            ensure!((0.0..=24.0).contains(&hour), "{hour} is no hour of a day");
        }
        if let Some(over) = self.over {
            // Longer than a day is a mistake as well, and more than a number can hold becomes infinite.
            ensure!((0.0..=86400.0).contains(&over), "nothing takes {over} seconds");
        }
        if let Some(name) = &self.weather {
            ensure!(sorts.sorts.contains_key(name), "there is no weather {name}. There is {}", sorts.names());
        }
        Ok(())
    }
}

/// `climate` in the montage of a scene: what it asks for, and in which line, choice or cue. An empty name is its beginning.
pub fn asked(montage: &serde_json::Value) -> Result<Vec<(String, Asks)>> {
    let one = |it: &serde_json::Value| {
        let mut it = it.clone();
        let at = it.as_object_mut().and_then(|it| it.remove("at")).and_then(|it| it.as_str().map(str::to_owned)).unwrap_or_default();
        let at = at.strip_prefix("line:").or_else(|| at.strip_prefix("choice:")).unwrap_or(&at).to_owned();
        Ok((at, serde_json::from_value(it).context("`climate` of a montage")?))
    };
    match &montage["climate"] {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::Array(all) => all.iter().map(one).collect(),
        only => Ok(vec![one(only)?]),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Climate {
    /// Hours since the midnight before the game began.
    pub hours: f64,
    /// Hours that go by in a second.
    pub pace: f64,
    /// An hour that the clock hurries to, and how fast.
    pub(crate) hurries: Option<(f64, f64)>,
    /// The name of the weather that is, or that comes.
    pub weather: String,
    pub now: Sort,
    pub(crate) was: Sort,
    pub(crate) comes: Sort,
    pub(crate) gone: f32,
    pub(crate) over: f32,
    /// How wet the ground is, and how full its puddles. 1 is the approved night.
    pub wet: f32,
    pub pools: f32,
    /// How far the wind went so far, in metres. Clouds and mist go along with it.
    pub blown: DVec3,
    /// The part of that which a still night would not have had. Rain slants by it.
    pub swept: DVec3,
    /// Seconds since somebody asked for this weather.
    pub lasts: f64,
    #[serde(skip)]
    pub streets: Streets,
    /// How often the hour or the weather was another one at once. The picture then begins anew, as at a cut.
    pub jumps: u32,
}

impl Default for Climate {
    fn default() -> Self {
        let sort = Sort::default();
        Self {
            hours: NIGHT,
            pace: 0.0,
            hurries: None,
            weather: RAIN.into(),
            now: sort,
            was: sort,
            comes: sort,
            gone: 0.0,
            over: 0.0,
            wet: 1.0,
            pools: 1.0,
            blown: DVec3::ZERO,
            swept: DVec3::ZERO,
            lasts: 0.0,
            streets: Streets::default(),
            jumps: 0,
        }
    }
}

/// How wet a street gets in so much rain when it lasts, and how far its puddles fill.
fn soaked(rain: f32) -> [f32; 2] {
    [(rain * 2.5).clamp(0.0, 1.0), if rain <= 1.0 { rain } else { 1.0 + (rain - 1.0) * 1.5 }]
}

impl Climate {
    /// As a new game begins.
    pub fn new(sorts: &Sorts) -> Self {
        Self {
            hours: sorts.clock.hour,
            pace: if sorts.clock.minutes > 0.0 { 1.0 / (60.0 * sorts.clock.minutes) } else { 0.0 },
            streets: sorts.streets,
            ..Self::default()
        }
    }

    /// A saved one does not say how streets dry, because the data does.
    pub fn goes_by(&mut self, sorts: &Sorts) {
        self.streets = sorts.streets;
    }

    /// The hour of the day, from 0 to 24.
    pub fn hour(&self) -> f32 {
        self.hours.rem_euclid(24.0) as f32
    }

    /// 0 is the day on which the game began.
    pub fn day(&self) -> i64 {
        self.hours.div_euclid(24.0) as i64
    }

    /// `23:05`, for whoever reads it.
    pub fn clock(&self) -> String {
        let minutes = (self.hours.rem_euclid(24.0) * 60.0) as u32;
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }

    /// Whether everything is as it was approved.
    pub fn is_tonight(&self) -> bool {
        let hour = f64::from(self.hour());
        self.now == Sort::default() && self.wet == 1.0 && self.pools == 1.0 && !(5.0..21.0).contains(&hour)
    }

    /// The first moment from now on at which it is this hour.
    fn next(&self, hour: f64) -> f64 {
        self.hours + (hour - self.hours).rem_euclid(24.0)
    }

    pub fn ask(&mut self, sorts: &Sorts, asks: &Asks) -> Result<()> {
        asks.check(sorts)?;
        let was = (self.hours, self.now);
        if let Some(hour) = asks.hour {
            let to = self.next(hour);
            match asks.over.filter(|it| *it > 0.0) {
                Some(over) if to > self.hours => self.hurries = Some((to, (to - self.hours) / f64::from(over))),
                _ => (self.hours, self.hurries) = (to, None),
            }
        }
        if let Some(name) = &asks.weather {
            let sort = *sorts.sorts.get(name).with_context(|| format!("there is no weather {name}. There is {}", sorts.names()))?;
            let over = asks.over.unwrap_or(sorts.clock.over);
            self.lasts = 0.0;
            (self.was, self.comes, self.gone, self.over, self.weather) = (self.now, sort, 0.0, over, name.clone());
            if over <= 0.0 {
                // It has been like this for a while already.
                self.now = sort;
                [self.wet, self.pools] = soaked(sort.rain);
            }
        }
        if (self.hours, self.now) != was {
            self.jumps = self.jumps.wrapping_add(1);
        }
        Ok(())
    }

    /// Goes back to the clock and the weather that somebody left for a while. The hour is there at once, and the weather comes in
    /// so many seconds. Streets stay as wet as they are now, and dry or fill from there.
    pub fn back_to(&mut self, before: Self, over: f32) {
        let here = std::mem::replace(self, before);
        let apart = (self.hours - here.hours).abs() * 60.0;
        self.jumps = here.jumps.wrapping_add(u32::from(apart > 5.0));
        (self.wet, self.pools, self.blown, self.swept) = (here.wet, here.pools, here.blown, here.swept);
        if here.now != self.now || here.comes != self.comes {
            (self.was, self.now, self.gone, self.over) = (here.now, here.now, 0.0, over);
        }
    }

    /// Somebody changed Air.json. The weather that is on gets its new numbers in a moment, and the clock of a new game counts for as
    /// long as nobody else set it.
    pub fn follow(&mut self, before: &Sorts, now: &Sorts) {
        self.goes_by(now);
        let new = Self::new(now);
        let was = Self::new(before);
        if new.pace != was.pace && self.pace == was.pace {
            self.pace = new.pace;
        }
        if new.hours != was.hours && self.hours == was.hours {
            self.hours = new.hours;
            self.jumps = self.jumps.wrapping_add(1);
        }
        let Some(sort) = now.sorts.get(&self.weather).filter(|it| before.sorts.get(&self.weather) != Some(it)) else { return };
        let left = if self.turns() { self.over - self.gone } else { FOLLOWS };
        (self.was, self.comes, self.gone, self.over) = (self.now, *sort, 0.0, left);
        [self.wet, self.pools] = soaked(sort.rain);
    }

    pub fn tick(&mut self, seconds: f32) {
        self.lasts += f64::from(seconds);
        let hours = f64::from(seconds) * self.hurries.map_or(self.pace, |it| it.1);
        self.hours += hours;
        if let Some((to, _)) = self.hurries.filter(|it| self.hours >= it.0) {
            (self.hours, self.hurries) = (to, None);
        }
        if self.gone < self.over {
            self.gone += seconds;
            let t = (self.gone / self.over).min(1.0);
            self.now = if t >= 1.0 { self.comes } else { self.was.between(&self.comes, t * t * (3.0 - 2.0 * t)) };
        }
        let [wet, pools] = soaked(self.now.rain);
        // Wind dries, and so does a day.
        let dries = 1.0 + self.now.wind * 0.12;
        let goes = |is: f32, to: f32, [fills, empties]: [f32; 2]| {
            if is == to {
                to
            } else if is < to {
                (is + seconds / fills * (0.4 + self.now.rain)).min(to)
            } else {
                (is - seconds * dries / empties).max(to)
            }
        };
        // An hour that hurries takes the water along.
        let (wet, pools) = (goes(self.wet, wet, self.streets.wets), goes(self.pools, pools, self.streets.pools));
        (self.wet, self.pools) = (wet, pools);
        self.blown += self.wind().as_dvec3() * f64::from(seconds);
        self.swept += (self.wind() - STILL).as_dvec3() * f64::from(seconds);
    }

    /// What blows in the street between the houses, with its gusts. Nothing when nobody asked for wind.
    pub fn gust(&self, seconds: f32) -> Vec3 {
        let gusts = 0.65 + 0.35 * (seconds * 0.9).sin() + 0.25 * (seconds * 2.3 + 1.0).sin();
        (self.wind() - STILL) * (0.3 * gusts)
    }

    /// Hours that go by in a second now.
    pub fn rate(&self) -> f64 {
        self.hurries.map_or(self.pace, |it| it.1)
    }

    /// Whether the weather is on its way to another one.
    pub fn turns(&self) -> bool {
        self.gone < self.over
    }

    /// What the wind does at height, without its gusts.
    pub fn wind(&self) -> Vec3 {
        let (sin, cos) = self.now.from.to_radians().sin_cos();
        STILL + Vec3::new(-sin, -cos, 0.0) * self.now.wind
    }
}

/// A part of the way through a scene: a line, a choice or a cue, or a bridge between two of them, which has no name.
#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    pub name: String,
    pub seconds: f64,
}

/// The hour and the weather along a scene. While somebody plays, they go on with his seconds, also where the strip of the scene goes
/// round and waits. For a second by itself they are worked out from the beginning, so it is the same from every side.
#[derive(Clone, Debug, Default)]
pub struct Reel {
    asks: Vec<(String, Asks)>,
    sorts: Sorts,
    /// As it is now, with the names that had their say.
    now: Option<(Climate, Vec<String>)>,
}

impl Reel {
    pub fn new(sorts: Sorts, asks: Vec<(String, Asks)>) -> Result<Self> {
        asks.iter().try_for_each(|(at, it)| it.check(&sorts).with_context(|| format!("`climate` {}", if at.is_empty() { "at the beginning" } else { at })))?;
        Ok(Self { asks, sorts, now: None })
    }

    pub fn is_empty(&self) -> bool {
        self.asks.is_empty()
    }

    fn say(&self, name: &str, it: &mut Climate) {
        for (_, asks) in self.asks.iter().filter(|(at, _)| at == name) {
            // What a scene begins with was there before it.
            let asks = if name.is_empty() { Asks { over: Some(asks.over.unwrap_or(0.0)), ..asks.clone() } } else { asks.clone() };
            it.ask(&self.sorts, &asks).expect("all of them were checked");
        }
    }

    /// `way` ends with the part that is on now, and `inside` is how many seconds of that are over. `passed` counts the seconds since the
    /// last picture, or is none when this one does not follow it.
    pub fn at(&mut self, way: &[Leg], inside: f64, passed: Option<f32>) -> Climate {
        let go = |it: &mut Climate, seconds: f64| {
            let mut left = seconds;
            while left > 1e-9 {
                let step = left.min(0.1);
                it.tick(step as f32);
                left -= step;
            }
        };
        let (mut it, mut said) = match (self.now.take(), passed) {
            (Some(now), Some(_)) => now,
            _ => {
                let mut it = Climate::default();
                it.goes_by(&self.sorts);
                self.say("", &mut it);
                let mut said = Vec::new();
                for (index, leg) in way.iter().enumerate() {
                    if !leg.name.is_empty() && !said.contains(&leg.name) {
                        self.say(&leg.name, &mut it);
                        said.push(leg.name.clone());
                    }
                    go(&mut it, if index + 1 == way.len() { inside.clamp(0.0, leg.seconds.max(0.0)) } else { leg.seconds });
                }
                return self.now.insert((it, said)).0.clone();
            }
        };
        go(&mut it, f64::from(passed.unwrap_or(0.0)));
        for leg in way.iter().filter(|it| !it.name.is_empty()) {
            if !said.contains(&leg.name) {
                self.say(&leg.name, &mut it);
                said.push(leg.name.clone());
            }
        }
        self.now.insert((it, said)).0.clone()
    }
}
