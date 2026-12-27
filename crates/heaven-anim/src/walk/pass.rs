//! How a foot in the air goes around the leg that stands, instead of through it. Somebody who steps aside crosses in front of it or
//! behind it, as her recording does.

use glam::{Quat, Vec2};

use super::{Print, look::smooth};
use crate::human::AHEAD;

/// A foot between the end of its heel and its toes, from its ball, in metres.
const FOOT: [f32; 2] = [-0.2, 0.05];
/// Metres between the middles of both feet for somebody who turns while she walks, and for one who goes aside, where a shin passes
/// the other one. Straight ahead her recording knows best.
const TURNS: f32 = 0.09;
const ASIDE: f32 = 0.14;
/// Metres of room that a foot makes over its whole way when it leaves or lands closer to the other one.
const OPENS: f32 = 0.25;
/// The furthest that a foot goes around.
const MOST: f32 = 0.3;
/// How many places on its way it looks at.
const LOOKS: usize = 12;

/// The way from one print to the next, as its recording has it.
pub struct Way<'a> {
    pub from: &'a Print,
    pub to: &'a Print,
    /// Metres aside from the straight line at a share of its time, and how much of the line lies behind it.
    pub aside: &'a dyn Fn(f32) -> (f32, f32),
    /// How much she turns on her way and how much of that way goes aside, from 0 to 1.
    pub turns: f32,
    pub goes_aside: f32,
}

/// How much of that counts: nothing where the foot leaves and lands.
pub fn ends(share: f32) -> f32 {
    smooth(share / 0.2) * smooth((1.0 - share) / 0.35)
}

fn ahead(print: &Print) -> Vec2 {
    (Quat::from_rotation_z(print.turn) * AHEAD).truncate()
}

fn between(a: [Vec2; 2], b: [Vec2; 2]) -> f32 {
    let to = |at: Vec2, [from, until]: [Vec2; 2]| {
        let way = until - from;
        at.distance(from + way * ((at - from).dot(way) / way.length_squared().max(1e-9)).clamp(0.0, 1.0))
    };
    let turn = |a: Vec2, b: Vec2, c: Vec2| (b - a).perp_dot(c - a);
    if turn(a[0], a[1], b[0]) * turn(a[0], a[1], b[1]) < 0.0 && turn(b[0], b[1], a[0]) * turn(b[0], b[1], a[1]) < 0.0 {
        return 0.0;
    }
    to(a[0], b).min(to(a[1], b)).min(to(b[0], a)).min(to(b[1], a))
}

impl Way<'_> {
    fn across(&self) -> Vec2 {
        let line = (self.to.ball - self.from.ball).truncate();
        Vec2::new(-line.y, line.x).normalize_or_zero()
    }

    fn at(&self, share: f32) -> Vec2 {
        let (aside, along) = (self.aside)(share);
        self.from.ball.truncate().lerp(self.to.ball.truncate(), along) + self.across() * aside
    }

    /// How much she goes aside and not ahead or back, from 0 to 1.
    fn crosses(&self) -> f32 {
        smooth((ahead(self.to).dot(self.across()).abs() - 0.35) / 0.4)
    }

    /// The side on which it passes the foot that stands: 1 to the left of its way and -1 to the right.
    pub fn side(&self, stands: &Print) -> f32 {
        let across = self.across();
        let middle = |print: &Print| print.ball.truncate() + ahead(print) * (FOOT[0] + FOOT[1]) / 2.0;
        let line = (self.to.ball - self.from.ball).truncate();
        let share = ((middle(stands) - middle(self.from)).dot(line) / line.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let off = (self.at(share) + ahead(self.to) * (FOOT[0] + FOOT[1]) / 2.0 - middle(stands)).dot(across);
        // When it goes straight at the other foot it passes in front, where one sees where one steps.
        let front = ahead(self.to).dot(across) * self.crosses();
        if off + 0.05 * front < 0.0 { -1.0 } else { 1.0 }
    }

    /// Metres that it goes around the foot that stands, at a share of its time.
    pub fn around(&self, stands: &Print, side: f32, share: f32) -> Vec2 {
        let across = self.across() * side;
        let room = (TURNS * self.turns).max(ASIDE * self.crosses() * self.goes_aside);
        if room <= 0.0 {
            return Vec2::ZERO;
        }
        let foot = |at: Vec2, way: Vec2| FOOT.map(|by| at + way * by);
        let other = foot(stands.ball.truncate(), ahead(stands));
        // Where it leaves and where it lands it may be closer to the other foot, and there it has nothing to go around.
        let [leaves, lands] = [(0.0, self.from), (1.0, self.to)].map(|(share, print)| between(foot(self.at(share), ahead(print)), other));
        let much = (1..LOOKS).fold(0.0f32, |most, look| {
            let when = look as f32 / LOOKS as f32;
            let bump = smooth(1.0 - ((share - when).abs() - 0.04).max(0.0) / 0.34);
            if bump <= 0.0 {
                return most;
            }
            let (at, way) = (self.at(when), ahead(self.from).lerp(ahead(self.to), when).normalize_or(ahead(self.to)));
            let room = room.min(leaves + OPENS * when).min(lands + OPENS * (1.0 - when));
            let mut by = 0.0;
            while by < MOST && between(foot(at + across * by, way), other) < room {
                by += 0.01;
            }
            most.max(by * bump)
        });
        across * much
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn a_foot_that_crosses_goes_around_the_other_one() {
        let print = |x: f32| Print { ball: Vec3::new(x, 0.0, 0.0), ..Print::default() };
        let (from, to, stands) = (print(-0.4), print(0.4), print(0.0));
        // A recorded one passes a hand's width in front, which is not enough for a whole shoe.
        let way = Way { from: &from, to: &to, aside: &|share| (-0.12 * (std::f32::consts::PI * share).sin(), share), turns: 0.0, goes_aside: 1.0 };
        let side = way.side(&stands);
        let foot = |at: Vec2| FOOT.map(|by| at + Vec2::new(0.0, -1.0) * by);
        for share in (0..=100).map(|it| it as f32 / 100.0) {
            let at = way.at(share) + way.around(&stands, side, share) * ends(share);
            assert!(at.y < 1e-6, "it passes in front");
            assert!(between(foot(at), foot(Vec2::ZERO)) > 0.12, "{share}: {}", between(foot(at), foot(Vec2::ZERO)));
        }
    }

    #[test]
    fn a_foot_that_goes_ahead_beside_the_other_one_goes_as_it_was_recorded() {
        let print = |x: f32, y: f32| Print { ball: Vec3::new(x, y, 0.0), ..Print::default() };
        let (from, to, stands) = (print(0.1, 0.4), print(0.1, -0.4), print(-0.05, 0.0));
        let way = Way { from: &from, to: &to, aside: &|share| (0.0, share), turns: 0.0, goes_aside: 1.0 };
        assert!((0..=20).all(|it| way.around(&stands, way.side(&stands), it as f32 / 20.0) == Vec2::ZERO));
    }
}
