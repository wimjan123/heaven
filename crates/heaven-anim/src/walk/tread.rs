//! Where a foot finds room on ground that is not flat, and how high it has to go over what lies on its way.

use std::sync::LazyLock;

use glam::{Quat, Vec2, Vec3, Vec3Swizzles};

use super::{Print, look::smooth};
use crate::human::AHEAD;

/// How far a foot reaches before and behind its ball, and to either side, in metres.
const TOES: f32 = 0.07;
const HEEL: f32 = 0.17;
const SIDE: f32 = 0.035;
/// Where a shoe ends behind the ball.
const END: f32 = 0.215;
/// Steeper than this the ground is an edge, and nobody stands on one.
const EDGE: f32 = 0.6;
/// The furthest that a foot leans to a side, in radians.
const LEANS: f32 = 0.35;
/// Metres between two looks at the ground, and how many looks a foot goes aside at most: along itself and across.
const LOOK: f32 = 0.043;
const FAR: [i32; 2] = [6, 3];
/// The same for somebody who stands still and looks for room on the level of the other foot.
const WIDE: i32 = 8;
/// Metres from which on it is another level, how many she would rather go than stand on two, and how far over the middle a foot may come for that.
const STEP: f32 = 0.04;
const OTHER: f32 = 0.35;
const OWN: f32 = -0.06;
/// Metres of a way that somebody would rather go than let her heel or her toes hang over an edge.
const HANGS: f32 = 0.09;
/// Metres that lie between a sole and the highest point below it at most.
const LEVEL: f32 = 0.012;
/// How far the heel still comes behind the ball when the toes point down to the next tread, and how far they do, in radians.
const TRAILS: f32 = 0.07;
const DOWN: f32 = 0.45;
/// Metres of a sole that may touch what it passes.
const CLOSE: f32 = 0.01;
/// Higher than this nobody lifts a foot in passing, in metres.
const HIGHEST: f32 = 0.45;
/// Where else below a foot an edge or something thin can be: along it, and to which side.
const MORE: [(f32, f32); 13] = [
    (0.085, 0.0),
    (-END, 0.0),
    (-0.13, 0.0),
    (-0.045, 0.0),
    (0.035, 0.0),
    (-HEEL, 1.0),
    (-HEEL, -1.0),
    (-0.13, 1.0),
    (-0.13, -1.0),
    (-0.045, 1.0),
    (-0.045, -1.0),
    (0.035, 1.0),
    (0.035, -1.0),
];
/// How many places on its way a foot looks at.
pub const LOOKS: usize = 24;

/// Puts a foot down on what is there, with all of its sole when there is room nearby. Otherwise its heel or its toes hang over an
/// edge, but nothing comes up through it. On flat ground it stays where it was going.
///
/// `ground` is infinitely high where a wall stands and infinitely low where there is nothing. `home` is below her hips, on what she
/// stands on. Somebody who `stays` there puts both feet on that level when there is room for them. It is
/// 1 for her left foot and -1 for her right one.
pub fn settle(spot: Vec2, turn: f32, home: Vec3, stays: Option<f32>, ground: &dyn Fn(Vec2) -> f32) -> Print {
    let way = (Quat::from_rotation_z(turn) * AHEAD).truncate();
    let left = Vec2::new(-way.y, way.x);
    let row = [-HEEL, -0.09, 0.0, TOES].map(|at| ground(spot + way * at));
    let sides = [(-0.09, SIDE), (-0.09, -SIDE), (0.0, SIDE), (0.0, -SIDE)].map(|(at, side)| ground(spot + way * at + left * side));
    if fits(&row, &sides)
        && !(stays.is_some() && apart(&print(spot, turn, &row, &sides), home))
        && MORE.iter().all(|(at, side)| (ground(spot + way * *at + left * *side * SIDE) - level(&row, *at)).abs() < EDGE * SIDE)
    {
        return print(spot, turn, &row, &sides);
    }
    // Far inside a wall or past a quay there is no room at all, so it looks nearer to her.
    [0.0, 0.35, 0.7].iter().find_map(|share| search(spot.lerp(home.xy(), *share), turn, stays.map(|side| (home, side)), ground)).unwrap_or(Print {
        ball: home,
        turn,
        tilt: 0.0,
        roll: 0.0,
    })
}

/// Whether a foot that lies like this is on another level than a point beside it. A slope that goes on from one to the other is one level.
pub fn apart(print: &Print, at: Vec3) -> bool {
    let way = (Quat::from_rotation_z(print.turn) * AHEAD).truncate();
    let off = at.xy() - print.ball.xy();
    let there = print.ball.z - print.tilt.tan() * off.dot(way) + print.roll.tan() * off.dot(Vec2::new(-way.y, way.x));
    (there - at.z).abs() > STEP
}

/// Every place a foot can go to from where it wants to be, the nearest first: how far that is, along itself and across. It goes
/// further along itself than aside, where the other one is.
static NEAR: LazyLock<[Vec<(f32, i32, i32)>; 2]> = LazyLock::new(|| {
    [FAR[1], WIDE].map(|wide| {
        let mut all: Vec<_> =
            (-FAR[0]..=FAR[0]).flat_map(|a| (-wide..=wide).map(move |b| (LOOK * ((a * a) as f32 + 2.5 * (b * b) as f32).sqrt(), a, b))).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    })
});

/// The best place around `spot`, or none when a wall is everywhere.
fn search(spot: Vec2, turn: f32, stays: Option<(Vec3, f32)>, ground: &dyn Fn(Vec2) -> f32) -> Option<Print> {
    let way = (Quat::from_rotation_z(turn) * AHEAD).truncate();
    let left = Vec2::new(-way.y, way.x);
    // Every look at the ground counts for many places, so each is taken once.
    const LONG: usize = (2 * (FAR[0] + 5) + 1) as usize;
    const ACROSS: usize = (2 * (WIDE + 1) + 1) as usize;
    let mut seen = [[f32::NAN; ACROSS]; LONG];
    let mut high = |a: i32, b: i32| {
        let known = &mut seen[(a + FAR[0] + 5) as usize][(b + WIDE + 1) as usize];
        if known.is_nan() {
            *known = ground(spot + (way * a as f32 + left * b as f32) * LOOK);
        }
        *known
    };
    let mut best: Option<(f32, Print)> = None;
    for (far, a, b) in NEAR[usize::from(stays.is_some())].iter().copied() {
        if best.as_ref().is_some_and(|it| it.0 <= far) {
            break;
        }
        // Nobody crosses her feet to stand.
        if stays.is_some_and(|(home, side)| ((spot - home.xy()).dot(left) + LOOK * b as f32) * side < OWN) {
            continue;
        }
        let row = [-4, -2, 0, 2].map(|at| high(a + at, b));
        let more = [(-5, 0), (-3, 0), (-1, 0), (1, 0), (-4, 1), (-4, -1), (-3, 1), (-3, -1), (-1, 1), (-1, -1), (1, 1), (1, -1)];
        let more = more.map(|(at, side)| (at as f32 * LOOK, high(a + at, b + side)));
        let sides = [(-2, 1), (-2, -1), (0, 1), (0, -1)].map(|(at, side)| high(a + at, b + side));
        let there = spot + (way * a as f32 + left * b as f32) * LOOK;
        let made = if fits(&row, &sides) && more.iter().all(|(at, high)| (high - level(&row, *at)).abs() < EDGE * SIDE) {
            (far, print(there, turn, &row, &sides))
        } else {
            let top = row.iter().chain(&sides).copied().chain(more.map(|it| it.1)).fold(f32::MIN, f32::max);
            if !top.is_finite() || !row[2].is_finite() {
                continue;
            }
            // Her ball carries her, with her heel or her toes, and with both sides of the foot.
            let holds = |at: f32| top - at < LEVEL;
            let carried = holds(row[2]) && (holds(row[1]) || holds(row[3])) && holds(sides[2]) && holds(sides[3]);
            // Where nothing carries her the least evil counts, and that is never something inside her foot.
            let hollow = if carried { 0.0 } else { 0.3 + 4.0 * (top - row[2]).min(1.0) };
            (far + HANGS + hollow, Print { ball: there.extend(row[2]), turn, tilt: 0.0, roll: 0.0 })
        };
        let made = (made.0 + if stays.is_some_and(|(home, _)| apart(&made.1, home)) { OTHER } else { 0.0 }, made.1);
        if best.as_ref().is_none_or(|it| made.0 < it.0) {
            best = Some(made);
        }
    }
    best.map(|it| it.1)
}

/// Whether the ground below a foot goes on without an edge. The sides are of the heel and of the ball, left and right.
fn fits(row: &[f32; 4], sides: &[f32; 4]) -> bool {
    let along = [(row[0], row[1], 0.08), (row[1], row[2], 0.09), (row[2], row[3], TOES)].iter().all(|(a, b, far)| (a - b).abs() < EDGE * far);
    along && [(sides[0], row[1]), (sides[1], row[1]), (sides[2], row[2]), (sides[3], row[2])].iter().all(|(a, b)| (a - b).abs() < EDGE * SIDE)
}

/// The height at a place along a foot, between the four that are known.
fn level(row: &[f32; 4], at: f32) -> f32 {
    let [a, b, from, until] = match at {
        _ if at < -0.09 => [row[0], row[1], -HEEL, -0.09],
        _ if at < 0.0 => [row[1], row[2], -0.09, 0.0],
        _ => [row[2], row[3], 0.0, TOES],
    };
    a + (b - a) * ((at - from) / (until - from)).clamp(0.0, 1.0)
}

/// A foot that lies along the ground below it, on the highest points of that.
fn print(spot: Vec2, turn: f32, row: &[f32; 4], sides: &[f32; 4]) -> Print {
    let tilt = ((row[0] - row[3]) / (HEEL + TOES)).atan();
    let roll = ((sides[0] - sides[1] + sides[2] - sides[3]) / (4.0 * SIDE)).atan().clamp(-LEANS, LEANS);
    // Rough stone comes up in between, and a sole lies on top of it.
    let (along, across) = (-tilt.tan(), roll.tan());
    let over = [
        (-HEEL, 0.0, row[0]),
        (-0.09, 0.0, row[1]),
        (TOES, 0.0, row[3]),
        (-0.09, SIDE, sides[0]),
        (-0.09, -SIDE, sides[1]),
        (0.0, SIDE, sides[2]),
        (0.0, -SIDE, sides[3]),
    ];
    let up = over.iter().map(|(at, side, high)| high - (row[2] + along * at + across * side)).fold(0.0, f32::max);
    Print { ball: spot.extend(row[2] + up), turn, tilt, roll }
}

/// How much of the height from one print to the next a foot has at a share of its way. Up a tread it rises first, and down one it
/// sinks last.
pub fn rise(from: &Print, to: &Print, share: f32) -> f32 {
    if to.ball.z > from.ball.z { smooth(share * 1.4) } else { 1.0 - smooth((1.0 - share) * 1.4) }
}

/// How high the ground comes below a foot on its way from one print to the next, against the first one, at places in between.
pub fn between(from: &Print, to: &Print, ground: &dyn Fn(Vec2) -> f32) -> [f32; LOOKS + 1] {
    let line = (to.ball - from.ball).truncate();
    let heights: [f32; LOOKS + 1] = std::array::from_fn(|at| ground(from.ball.truncate() + line * at as f32 / LOOKS as f32));
    let step = (line.length() / LOOKS as f32).max(1e-3);
    // Its heel comes behind the ball and its toes go ahead of it, whichever way it points.
    let points = (to.turned() * AHEAD).truncate().dot(line.normalize_or_zero());
    // Down a tread the toes go first and the heel hangs above them, so it needs no room of its own.
    let drops = smooth((from.ball.z - to.ball.z) / 0.15);
    let (heel, toes) = (-(END + (TRAILS - END) * drops) * points, TOES * points);
    let reach = |by: f32| (((by + SIDE) / step).ceil().max(0.0) as usize).min(LOOKS);
    let (back, ahead) = (reach(-heel.min(toes)), reach(heel.max(toes)));
    let most = from.ball.z.max(to.ball.z) + HIGHEST;
    std::array::from_fn(|at| {
        let near = &heights[at.saturating_sub(back)..(at + ahead + 1).min(LOOKS + 1)];
        let top = near.iter().copied().filter(|high| *high < most).fold(f32::MIN, f32::max);
        (if top == f32::MIN { from.ball.z } else { top }) - from.ball.z
    })
}

/// How far a foot has to come up from `high`, counted from where it left, over what `between` found. `ends` is the higher print, `along`
/// how much of the way it has behind it and `share` how much of its time. It comes up before what it goes over.
pub fn over(tops: &[f32; LOOKS + 1], ends: f32, high: f32, along: f32, share: f32) -> f32 {
    /// Shares of the way in which it gets there.
    const SOON: f32 = 0.3;
    // Beside something that lies right behind its heel or before its toes it goes up and down steeply.
    let beside = |at: usize| if tops[at] > ends + 0.015 { 0.16 } else { 0.25 };
    let ends = smooth(share / beside(0)) * smooth((1.0 - share) / beside(LOOKS));
    let need = |(at, top): (usize, &f32)| (top - high).max(0.0) * smooth(1.0 - ((along - at as f32 / LOOKS as f32).abs() - 0.04).max(0.0) / SOON);
    tops.iter().enumerate().map(need).fold(0.0, f32::max) * ends
}

/// How much of its way a foot may have behind it that is this `high` now, when it would like to have `along` of it. Only what is higher
/// than both prints counts, and `ends` is the higher one. In the first half of its time it waits before that until it is high enough. In
/// the second one it is past it before it comes down.
pub fn clears(tops: &[f32; LOOKS + 1], ends: f32, high: f32, along: f32, share: f32) -> f32 {
    /// Metres that are missing from which on it waits entirely. Less than that holds it back less, so that it never leaps.
    const WAITS: f32 = 0.03;
    let short = |at: usize| if tops[at] < ends + 0.015 { 0.0 } else { (tops[at] - high - CLOSE).max(0.0) };
    let place = |at: usize| at as f32 / LOOKS as f32;
    // At the middle of its time it is as high as it gets and goes on from waiting to being past.
    let much = |missing: f32| smooth(missing / WAITS) * smooth((share - 0.5).abs() / 0.12);
    let blocked = |at: &usize| short(*at) > 0.0;
    let most = |row: &mut dyn Iterator<Item = usize>| row.map(short).fold(0.0, f32::max);
    if share < 0.5 {
        let Some(at) = (0..=LOOKS).find(blocked) else { return along };
        let missing = most(&mut (at..=LOOKS).take_while(|at| place(*at) <= along + 0.05));
        along - (along - place(at.saturating_sub(1))).max(0.0) * much(missing)
    } else {
        let Some(at) = (0..LOOKS).rev().find(|at| blocked(at) && !blocked(&(at + 1))) else { return along };
        let missing = most(&mut (0..=at).rev().take_while(|at| place(*at) >= along - 0.05));
        along + (place(at + 1) - along).max(0.0) * much(missing)
    }
}

/// How much further the toes point down at a share of the way to a lower tread, in radians.
pub fn points(from: &Print, to: &Print, share: f32) -> f32 {
    DOWN * smooth((from.ball.z - to.ball.z - 0.06) / 0.15) * smooth(share / 0.5) * smooth((1.0 - share) / 0.25)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How deep the ground comes into a foot, over the whole of its sole.
    fn deep(print: &Print, ground: &dyn Fn(Vec2) -> f32) -> f32 {
        let way = (Quat::from_rotation_z(print.turn) * AHEAD).truncate();
        let left = Vec2::new(-way.y, way.x);
        // The toes of a shoe are round.
        let points = (-8..=3).flat_map(|at| [-1.0, 0.0, 1.0].map(|side| (at as f32 * 0.02, side * if at > 2 { 0.0 } else { 0.03 })));
        points
            .map(|(at, side)| ground(print.ball.truncate() + way * at + left * side) - (print.ball.z - print.tilt.tan() * at + print.roll.tan() * side))
            .fold(f32::MIN, f32::max)
    }

    #[test]
    fn a_foot_on_flat_ground_stays_where_it_was_going() {
        let spot = Vec2::new(0.123, -4.56);
        assert_eq!(settle(spot, 0.7, Vec3::ZERO, None, &|_| 0.25), Print { ball: spot.extend(0.25), turn: 0.7, tilt: 0.0, roll: 0.0 });
    }

    #[test]
    fn nothing_comes_up_through_a_foot_at_a_curb_a_rail_or_a_wall() {
        let curb = |at: Vec2| if at.x > 0.0 { 0.14f32 } else { 0.0 };
        let rail = |at: Vec2| if at.x.abs() < 0.03 { 0.5f32 } else { 0.0 };
        let wall = |at: Vec2| if at.x > 0.0 { f32::INFINITY } else { 0.0 };
        for (name, ground) in [("curb", &curb as &dyn Fn(Vec2) -> f32), ("rail", &rail), ("wall", &wall)] {
            for turn in 0..12 {
                for off in -10..=10 {
                    let made = settle(Vec2::new(off as f32 * 0.02, 0.0), turn as f32 * 0.52, Vec3::new(-0.4, 0.0, 0.0), None, ground);
                    assert!(deep(&made, ground) < 0.015, "{name}: {:.3} deep, turned {turn}, from {off}: {made:?}", deep(&made, ground));
                    assert!(made.ball.z < 0.2, "{name}: nobody stands on that");
                }
            }
        }
    }

    #[test]
    fn beside_a_quay_a_foot_stands_on_the_stone_and_never_on_the_air() {
        let quay = |at: Vec2| if at.x > 0.0 { f32::NEG_INFINITY } else { 0.0 };
        for turn in 0..12 {
            for off in -4..=6 {
                let made = settle(Vec2::new(off as f32 * 0.04, 0.0), turn as f32 * 0.52, Vec3::new(-0.05, 0.0, 0.0), None, &quay);
                assert!(made.ball.is_finite() && made.ball.x <= 0.0 && made.ball.z == 0.0, "turned {turn}, from {off}: {made:?}");
            }
        }
    }

    #[test]
    fn whoever_stays_puts_a_foot_on_her_own_level() {
        let curb = |at: Vec2| if at.x > 0.02 { 0.14 } else { 0.0 };
        let made = settle(Vec2::new(0.1, 0.0), 0.0, Vec3::new(-0.05, 0.0, 0.0), Some(1.0), &curb);
        assert!(made.ball.z == 0.0 && made.ball.x > 0.0 - 0.06, "{made:?}");
        assert!(settle(Vec2::new(0.1, 0.0), 0.0, Vec3::new(-0.05, 0.0, 0.0), None, &curb).ball.z == 0.14, "on her way she takes what is there");
    }

    #[test]
    fn a_foot_over_a_plank_never_leaps() {
        let plank = |at: Vec2| if at.y < -0.4 && at.y > -0.48 { 0.09f32 } else { 0.0 };
        let (from, to) = (Print::default(), Print { ball: Vec3::new(0.0, -1.24, 0.0), ..Print::default() });
        let tops = between(&from, &to, &plank);
        // Each of the three changes a little, and so may the answer.
        for share in (0..100).map(|it| it as f32 / 100.0) {
            for high in (0..30).map(|it| it as f32 * 0.005) {
                for along in (0..50).map(|it| it as f32 / 50.0) {
                    let at = |share: f32, high: f32, along: f32| clears(&tops, 0.0, high, along, share);
                    let here = at(share, high, along);
                    for (there, name) in
                        [(at(share + 0.01, high, along), "time"), (at(share, high + 0.005, along), "height"), (at(share, high, along + 0.02), "way")]
                    {
                        assert!((there - here).abs() < 0.2, "{:.2} of its way in one {name} at {share} {high} {along}", (there - here).abs());
                    }
                }
            }
        }
    }

    #[test]
    fn a_foot_waits_before_a_plank_until_it_is_high_enough() {
        let mut tops = [0.0; LOOKS + 1];
        tops[8..12].fill(0.09);
        for step in 0..=100 {
            let along = step as f32 / 100.0;
            let (before, after) = (clears(&tops, 0.0, 0.02, along, 0.3) * LOOKS as f32, clears(&tops, 0.0, 0.02, along, 0.7) * LOOKS as f32);
            assert!(before < 7.1 && after > 11.9, "{before} and {after} at {along}");
            assert_eq!([0.3, 0.7].map(|share| clears(&tops, 0.0, 0.09, along, share)), [along; 2]);
        }
    }

    #[test]
    fn a_foot_lies_along_a_slope_whichever_way_it_points() {
        let slope = |at: Vec2| 0.2 * at.x + 0.1 * at.y;
        for turn in 0..12 {
            let made = settle(Vec2::new(0.3, 0.2), turn as f32 * 0.52, Vec3::ZERO, None, &slope);
            let way = (Quat::from_rotation_z(made.turn) * AHEAD).truncate();
            assert!(deep(&made, &slope).abs() < 0.002 && (made.tilt.tan() + slope(way)).abs() < 1e-3, "{made:?}");
        }
    }

    #[test]
    fn a_foot_goes_over_what_lies_on_its_way() {
        let ground = |at: Vec2| if (at.y + 0.4).abs() < 0.05 { 0.2f32 } else { 0.0 };
        let (from, to) = (Print::default(), Print { ball: Vec3::new(0.0, -0.8, 0.0), ..Print::default() });
        let need = between(&from, &to, &ground);
        assert!((0..=100).all(|at| over(&need, 0.0, 0.0, at as f32 / 100.0, at as f32 / 100.0) >= ground(Vec2::new(0.0, -0.008 * at as f32)) - 1e-4));
        assert_eq!(over(&between(&from, &to, &|_| 0.0), 0.0, 0.0, 0.5, 0.5), 0.0);
    }
}
