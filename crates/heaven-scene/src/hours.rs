//! What the hour and the weather do to a place: its sky, sun and moon, its haze and rain, how bright the picture is, and which
//! lamps and windows burn. `day` in BuildData/Air.json has the hours, and `day` in the air.json of a place says that it follows
//! them and with which lamps. A place without it, such as a cellar, looks the same at noon.
//!
//! The approved night is one moment of this. Then [`Hours::now`] gives nothing, and the picture is made exactly as it always was.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use glam::{DVec3, Vec2, Vec3};
use heaven_asset::trail;
use heaven_render::{Fog, Frame, Lamp, LampKind, Outside, Rain};
use serde::Deserialize;

use crate::climate::{Climate, STILL};

/// One row of the table of hours. Light is in the units of the place they were made for, and stops count from the approved night.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    hour: f32,
    /// How much of the approved night there is, with its moon and its haze.
    night: f32,
    zenith: Vec3,
    horizon: Vec3,
    /// What the sun, or the moon, sends to the clouds.
    light: Vec3,
    stops: f32,
    lamps: f32,
    windows: f32,
}

/// How a place follows the hours.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Day {
    /// Its units of light against those of the place they were made for.
    #[serde(default = "one")]
    scale: f32,
    /// Pieces whose lamps and glow go on in the evening, and pieces with windows.
    #[serde(default)]
    pub lanterns: Vec<String>,
    #[serde(default)]
    pub windows: Vec<String>,
    /// How far around such a piece a lamp belongs to it, in metres.
    #[serde(default = "beside")]
    pub beside: f32,
}

fn one() -> f32 {
    1.0
}

fn beside() -> f32 {
    0.8
}

#[derive(Clone, Debug, Default)]
pub struct Hours {
    rows: Vec<Row>,
}

/// A curve through all rows that never swings past any of them, so that a night that is given twice stays a night (Fritsch and
/// Carlson, 1980). It goes round the clock.
fn curve(rows: &[Row], hour: f32, what: impl Fn(&Row) -> f32) -> f32 {
    let count = rows.len() as i64;
    let at = |index: i64| {
        let it = &rows[index.rem_euclid(count) as usize];
        (it.hour + 24.0 * index.div_euclid(count) as f32, what(it))
    };
    let first = rows.iter().rposition(|it| it.hour <= hour).map_or(-1, |it| it as i64);
    let [a, b, c, d] = [first - 1, first, first + 1, first + 2].map(at);
    let slope = |from: (f32, f32), to: (f32, f32)| (to.1 - from.1) / (to.0 - from.0);
    let bend = |one: f32, two: f32| if one * two <= 0.0 { 0.0 } else { 2.0 * one * two / (one + two) };
    let (before, here, after) = (slope(a, b), slope(b, c), slope(c, d));
    let (out, into, whole) = (bend(before, here), bend(here, after), c.0 - b.0);
    let t = (hour - b.0) / whole;
    let (t2, t3) = (t * t, t * t * t);
    b.1 * (2.0 * t3 - 3.0 * t2 + 1.0) + out * whole * (t3 - 2.0 * t2 + t) + c.1 * (3.0 * t2 - 2.0 * t3) + into * whole * (t3 - t2)
}

/// Eyes and pictures count light in stops, so that is how it goes from one row to the next.
const LEAST: f32 = 1e-3;

/// Towards the sun: out of Lantern Hill in the morning, over the canal, and down behind Kiln End.
fn sun(hour: f32) -> Vec3 {
    use std::f32::consts::PI;
    let turn = (hour - 6.6) / 12.0 * PI;
    let high = (27f32.to_radians() * turn.sin()).clamp(-0.35, 0.6);
    let around = turn.clamp(-0.5, PI + 0.5);
    Vec3::new(around.cos() * high.cos(), -around.sin() * high.cos(), high.sin())
}

/// What a place is like now, beyond its approved night.
#[derive(Clone, Debug)]
pub struct Moment {
    pub outside: Outside,
    /// How much of the lamps that stand for the moon and the clouds is left.
    pub night: f32,
    sun: Option<Lamp>,
    haze: Vec3,
    thick: f32,
    fall: Vec3,
}

impl Hours {
    pub fn open(data: &Path) -> Result<Self> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct File {
            day: Vec<Row>,
        }
        let path = data.join("Air.json");
        if !heaven_asset::trail::exists(&path) {
            return Ok(Self::default());
        }
        let rows = serde_json::from_slice::<File>(&trail::read(&path)?).with_context(|| path.display().to_string())?.day;
        ensure!(
            rows.is_empty() || rows.len() > 3 && rows.windows(2).all(|it| it[0].hour < it[1].hour) && rows.iter().all(|it| (0.0..24.0).contains(&it.hour)),
            "{}: the hours of `day` stand in order, and there are at least four",
            path.display()
        );
        Ok(Self { rows })
    }

    /// Nothing in the approved night.
    pub fn now(&self, day: &Day, climate: &Climate, moon: Option<&Lamp>) -> Option<Moment> {
        if climate.is_tonight() || self.rows.is_empty() {
            return None;
        }
        let hour = climate.hour();
        let plain = |what: fn(&Row) -> f32| curve(&self.rows, hour, what);
        let light = |what: fn(&Row) -> Vec3| {
            Vec3::from_array(std::array::from_fn(|axis| curve(&self.rows, hour, |it| (what(it)[axis] + LEAST).log2()).exp2() - LEAST)).max(Vec3::ZERO)
        };
        let sort = &climate.now;
        let night = plain(|it| it.night).clamp(0.0, 1.0);
        // Rain and storm take light away, and mist spreads what is left.
        let dark = 1.0 - 0.2 * sort.rain.min(1.0) * (1.0 - night) - 0.4 * (sort.rain - 1.0).clamp(0.0, 1.0);
        let (zenith, horizon) = (light(|it| it.zenith) * dark, light(|it| it.horizon) * dark);
        let shines = light(|it| it.light);
        let up = sun(hour);
        let by_moon = night > 0.5;
        let moon_way = moon.map_or(Vec3::new(0.4, 0.5, 0.7), |it| -it.ahead);
        let toward = if by_moon { moon_way } else { up };
        // The two change places while neither of them shines.
        let shines = shines * if by_moon { ((night - 0.5) * 2.0).powi(2) } else { ((0.5 - night) * 2.0).powi(2) };
        let gaps = 1.0 - sort.clouds;
        let outside = Outside {
            toward,
            light: shines * dark,
            // Another weather has clouds of its own, also at night.
            share: (1.0 - night).max(gaps * 4.0).max((sort.rain - 1.0) * 2.0).max(sort.mist * 2.0).max((1.0 - sort.rain) * 1.5).min(1.0),
            cover: sort.clouds,
            zenith,
            horizon,
            stars: 7.0 * night.powi(3),
            moon_way,
            moon: 9.0 * night,
            scale: day.scale,
            blown: Vec2::new(rounds(climate.blown.x, CLOUDS), rounds(climate.blown.y, CLOUDS)),
            day: 1.0 - night,
            rain: sort.rain,
            wet: climate.wet,
            pools: climate.pools,
            // Somebody lights them as well when a storm makes it dark at noon.
            lamps: plain(|it| it.lamps).max((0.78 - dark) * 4.0).clamp(0.0, 1.0),
            windows: plain(|it| it.windows).clamp(0.0, 1.0),
            // Eyes open again when a storm takes the light away.
            stops: plain(|it| it.stops) - 0.75 * dark.log2() * (1.0 - night),
            // An hour that hurries leaves old light behind.
            filter: 0.5 + 0.5 * night,
            patience: (128.0 / (1.0 + climate.rate() as f32 * 250.0)).clamp(8.0, if climate.turns() { 48.0 } else { 128.0 }),
        };
        // Through closed clouds the sun is a wide and faint spot, and through a gap it throws a shadow.
        let straight = 0.05 + 0.95 * (gaps * 1.9).min(1.0).powf(1.4);
        let low = (up.z / 0.14).clamp(0.0, 1.0);
        let low = low * low * (3.0 - 2.0 * low);
        let power = shines * dark * day.scale * straight * low * (1.0 - night) * 1.6;
        let sun = (power.max_element() > 1e-4).then(|| Lamp {
            kind: LampKind::Sun,
            at: Vec3::ZERO,
            ahead: -up,
            power,
            radius: (13.0 - 11.5 * (gaps * 2.0).min(1.0)).to_radians(),
            reach: 1e4,
            shadow: true,
            people_only: false,
            mirrored: 0.6,
            housing: 0.0,
        });
        let blows = climate.wind() - STILL;
        Some(Moment {
            outside,
            night,
            sun,
            haze: horizon.lerp(zenith, 0.4) * day.scale * (0.62 + 0.28 * night - 0.1 * (sort.rain - 1.0).clamp(0.0, 1.0)),
            thick: 1.0 + 7.0 * sort.mist + 0.9 * (sort.rain - 1.0).max(0.0) - 0.45 * (1.0 - sort.rain).clamp(0.0, 1.0) * (1.0 - sort.mist).max(0.0),
            fall: blows * SLANTS,
        })
    }
}

/// Metres after which the clouds in shaders/sky.slang are the same again: a hundred of their widths, at the pace of 18 of the wind.
const CLOUDS: f64 = 7000.0 * 100.0 / 18.0;
/// The part of the wind that rain goes along with.
const SLANTS: f32 = 0.55;

/// What is left of a way after all whole rounds, so that a number for the card stays small however long somebody plays.
pub(crate) fn rounds(way: f64, round: f64) -> f32 {
    way.rem_euclid(round) as f32
}

/// How far the streaks of rain are on their way through the box around the eye that they repeat in. The approved night is no other
/// rain, so this goes on when a storm is over and everything else is as it always was.
pub fn fallen(fall: Vec3, seconds: f64, climate: &Climate) -> Vec3 {
    let way = fall.as_dvec3() * seconds + climate.swept * f64::from(SLANTS);
    let DVec3 { x, y, z } = way;
    Vec3::new(rounds(x, f64::from(Rain::BOX.x)), rounds(y, f64::from(Rain::BOX.y)), rounds(z, f64::from(Rain::BOX.z)))
}

impl Moment {
    pub fn fill(&self, frame: &mut Frame) {
        frame.outside = Some(self.outside);
        if let Some(fog) = &mut frame.fog {
            *fog = Fog { color: fog.color.lerp(self.haze, 1.0 - self.night), thick: fog.thick * self.thick, ..*fog };
        }
        if let Some(rain) = &mut frame.rain {
            let much = self.outside.rain;
            *rain = Rain { fall: rain.fall + self.fall, many: rain.many * much, landing: rain.landing * much, ..*rain };
        }
        frame.rain = frame.rain.filter(|_| self.outside.rain > 0.004);
        frame.lamps.extend(self.sun);
    }

    /// Whether a lamp with its own switch burns, from 0 to 1.
    pub fn burns(&self, own: f32) -> f32 {
        ((self.outside.lamps * 1.1 - own) * 10.0).clamp(0.0, 1.0)
    }
}

/// The part of the evening at which something with its own switch goes on. shaders/looks/wet.slang says the same.
pub fn own_hour(at: Vec3) -> f32 {
    let cell = (at * 4.0).round().as_ivec3();
    let mixed = (cell.x as u32).wrapping_mul(73_856_093) ^ (cell.y as u32).wrapping_mul(19_349_663) ^ (cell.z as u32).wrapping_mul(83_492_791);
    (mixed.wrapping_mul(2_654_435_761) >> 16) as f32 / 65535.0
}
