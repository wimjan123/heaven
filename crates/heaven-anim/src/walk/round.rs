//! One round of recorded steps, from one landing of the left foot to the next, ready to be mixed with others.

use anyhow::{Context, Result};
use glam::{Quat, Vec2, Vec3};

use crate::{
    Place, Pose, Posed,
    human::{AHEAD, Human, LEFT, RIGHT, heading},
    repair::runs,
    take::Take,
};

/// Poses in a round, and rows in the way of a foot.
pub const ROWS: usize = 48;

/// How a foot stands and flies. It stands on `flat`, turned by `pitch` about its heel or its ball and lifted by `clear`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Swing {
    /// From where it left to where it lands, from 0 to 1.
    pub along: f32,
    /// Metres to the left of that line.
    pub aside: f32,
    /// Metres between the ground and the lowest point of the sole.
    pub clear: f32,
    /// Radians. More than 0 is on the toes, less is on the heel.
    pub pitch: f32,
}

impl Swing {
    fn mix(self, to: Self, share: f32) -> Self {
        let go = |a: f32, b: f32| a + (b - a) * share;
        Self { along: go(self.along, to.along), aside: go(self.aside, to.aside), clear: go(self.clear, to.clear), pitch: go(self.pitch, to.pitch) }
    }

    pub fn scaled(self, much: f32) -> Self {
        Self { along: self.along * much, aside: self.aside * much, clear: self.clear * much, pitch: self.pitch * much }
    }

    pub fn plus(self, other: Self) -> Self {
        Self { along: self.along + other.along, aside: self.aside + other.aside, clear: self.clear + other.clear, pitch: self.pitch + other.pitch }
    }
}

#[derive(Clone, Debug)]
pub struct Round {
    /// Metres a second, on the axes of somebody who faces [`AHEAD`].
    pub speed: Vec2,
    pub seconds: f32,
    /// Against a root that goes along evenly and faces where the face points.
    pub poses: Vec<Pose>,
    /// The part of a round for which a foot stays down after it landed.
    pub stands: f32,
    /// The pitch of each foot while it stands, from landing to leaving.
    pub roll: [Vec<f32>; 2],
    /// Where the ball of each foot is against the root half way that time.
    pub rests: [Vec2; 2],
    /// And its way through the air.
    pub swing: [Vec<Swing>; 2],
}

/// Heel and ball of a foot on the ground, and the turn about the ankle that lays it flat.
pub fn sole(human: &Human, posed: &Posed, side: usize) -> (Vec3, Vec3, f32) {
    let heel = human.sole(posed, side)[0];
    let ball = posed.bone(human.ball[side]).at - Vec3::Z * human.still.bone(human.ball[side]).at.z;
    let still = human.still.bone(human.ball[side]).at - Vec3::Z * human.still.bone(human.ball[side]).at.z - human.sole(&human.still, side)[0];
    let way = human.turned(posed, human.leg[side].end) * still;
    (heel, ball, (-way.z / way.length()).clamp(-1.0, 1.0).asin())
}

/// Where the ball would be with the whole foot on the ground.
fn flat(heel: Vec3, ball: Vec3, pitch: f32) -> Vec3 {
    let way = (ball - heel).with_z(0.0).normalize_or(AHEAD);
    if pitch < 0.0 { heel.with_z(0.0) + way * heel.distance(ball) } else { ball.with_z(0.0) }
}

pub fn between_rows<T: Copy>(rows: &[T], at: f32, mix: impl Fn(T, T, f32) -> T) -> T {
    let last = rows.len() - 1;
    let at = at.clamp(0.0, 1.0) * last as f32;
    let first = (at as usize).min(last);
    mix(rows[first], rows[(first + 1).min(last)], at - first as f32)
}

impl Round {
    /// The most even round of a take that goes over the ground.
    pub fn of(take: &Take, human: &Human) -> Result<Self> {
        let posed: Vec<Posed> = take.poses.iter().map(|pose| human.place(pose)).collect();
        let count = posed.len();
        let soles = [LEFT, RIGHT].map(|side| posed.iter().map(|posed| sole(human, posed, side)).collect::<Vec<_>>());
        let gone = (human.hips(&posed[count - 1]) - human.hips(&posed[0])).with_z(0.0);
        let pace = gone.length() / take.seconds();
        // A foot stands while it hardly moves against how fast she goes. Somebody who runs has hardly any time to stand still.
        let down = soles.each_ref().map(|soles| {
            let low = |at: usize| soles[at].0.z.min(soles[at].1.z);
            let floor = (0..count).map(low).fold(f32::MAX, f32::min);
            let speed = |at: usize, of: fn(&(Vec3, Vec3, f32)) -> Vec3| {
                let (a, b) = (at.saturating_sub(1), (at + 1).min(count - 1));
                (of(&soles[b]) - of(&soles[a])).with_z(0.0).length() * take.fps / (b - a) as f32
            };
            runs((0..count).map(|at| low(at) < floor + 0.035 && speed(at, |it| it.0).min(speed(at, |it| it.1)) < (0.4 * pace).max(0.3)))
        });
        let landings = down.each_ref().map(|down| down.iter().filter(|(from, until)| *from > 0 && until - from > 1).copied().collect::<Vec<_>>());
        let near = |a: usize, b: usize| {
            take.poses[a].bones().iter().zip(take.poses[b].bones()).skip(1).map(|(a, b)| a.turn.angle_between(b.turn).powi(2)).sum::<f32>()
        };
        let rounds = landings[LEFT].windows(2).filter_map(|pair| {
            let right = landings[RIGHT].iter().find(|(from, _)| *from > pair[0].0 && *from < pair[1].0)?;
            Some((pair[0], *right, pair[1]))
        });
        let (left, right, next) = rounds.min_by(|a, b| near(a.0.0, a.2.0).total_cmp(&near(b.0.0, b.2.0))).context("no whole round of steps in it")?;
        let (from, until) = (left.0, next.0);

        let face: Vec3 = (from..until).map(|at| (human.turned(&posed[at], human.head()) * AHEAD).with_z(0.0).normalize_or_zero()).sum();
        let turn = Quat::from_rotation_z(heading(face));
        // The way of her hips without their sway: straight on through the whole round.
        let mean = |at: usize| {
            let near = at.saturating_sub(2)..(at + 3).min(count);
            let long = near.len() as f32;
            near.map(|at| human.hips(&posed[at])).sum::<Vec3>().with_z(0.0) / long
        };
        let (begin, end) = (mean(from), mean(until));
        let middle = (from..until).map(|at| human.hips(&posed[at]).with_z(0.0) - begin.lerp(end, (at - from) as f32 / (until - from) as f32)).sum::<Vec3>()
            / (until - from) as f32;
        let seconds = (until - from) as f32 / take.fps;
        // The right foot lands half way, whatever the recording did.
        let half = right.0 as f32;
        let mut poses: Vec<Pose> = (0..=ROWS)
            .map(|row| {
                let phase = row as f32 / ROWS as f32;
                let at = if phase < 0.5 { from as f32 + (half - from as f32) * 2.0 * phase } else { half + (until as f32 - half) * (2.0 * phase - 1.0) };
                let mut pose = take.poses[0].clone();
                take.fill(at / take.fps, &mut pose);
                let root = Place::new(begin.lerp(end, (at - from as f32) / (until - from) as f32) + middle, turn);
                let hips = pose.bones()[usize::from(human.pelvis)].within(&pose.bones()[usize::from(human.root)]);
                *pose.bone(human.root) = Place::HERE;
                *pose.bone(human.pelvis) = hips.against(&root);
                pose
            })
            .collect();
        close(&mut poses);
        poses.pop();

        let stand = |span: &(usize, usize)| (span.1 - span.0) as f32 / (until - from) as f32;
        let stands = (stand(&left) + stand(&right)) / 2.0;
        let long = (until - from) as f32;
        let rows = |side: usize, span: (usize, usize)| {
            let foot = &soles[side];
            let read = |at: f32| {
                let at = at.clamp(0.0, (count - 1) as f32);
                let (first, share) = (at as usize, at.fract());
                let next = (first + 1).min(count - 1);
                (foot[first].0.lerp(foot[next].0, share), foot[first].1.lerp(foot[next].1, share), foot[first].2 + (foot[next].2 - foot[first].2) * share)
            };
            let (landed, leaves) = (span.0 as f32, span.1 as f32 - 1.0);
            // When the next landing is not in the recording any more, the one a round earlier is as good.
            let again = if landed + long < count as f32 { 0.0 } else { -long };
            let (lifted, lands) = (leaves + again, landed + long + again);
            let lying = |at: f32| {
                let (heel, ball, pitch) = read(at);
                flat(heel, ball, pitch)
            };
            let (a, b) = (lying(lifted), lying(lands));
            let line = b - a;
            let across = Vec3::new(-line.y, line.x, 0.0).normalize_or_zero();
            let roll = (0..ROWS).map(|row| read(landed + (leaves - landed) * row as f32 / (ROWS - 1) as f32).2).collect();
            let swing = (0..ROWS)
                .map(|row| {
                    let share = row as f32 / (ROWS - 1) as f32;
                    let (heel, ball, pitch) = read(lifted + (lands - lifted) * share);
                    let here = flat(heel, ball, pitch) - a;
                    Swing { along: here.dot(line) / line.length_squared().max(1e-6), aside: here.dot(across), clear: heel.z.min(ball.z).max(0.0), pitch }
                })
                .collect::<Vec<_>>();
            (roll, settled(swing))
        };
        let rests = [(LEFT, left), (RIGHT, right)].map(|(side, span)| {
            let at = (span.0 + span.1 - 1) / 2;
            let (heel, ball, pitch) = soles[side][at];
            let root = begin.lerp(end, (at as f32 - from as f32) / long) + middle;
            (turn.conjugate() * (flat(heel, ball, pitch) - root)).truncate()
        });
        let (left, right) = (rows(LEFT, left), rows(RIGHT, right));
        let way = turn.conjugate() * (end - begin) / seconds;
        Ok(Self { speed: way.truncate(), seconds, poses, stands: stands.clamp(0.2, 0.7), roll: [left.0, right.0], rests, swing: [left.1, right.1] })
    }

    /// The pose at a part of the round.
    pub fn row(&self, phase: f32) -> (&Pose, &Pose, f32) {
        let at = phase.rem_euclid(1.0) * self.poses.len() as f32;
        let first = at as usize % self.poses.len();
        (&self.poses[first], &self.poses[(first + 1) % self.poses.len()], at.fract())
    }

    pub fn fly(&self, side: usize, share: f32) -> Swing {
        between_rows(&self.swing[side], share, Swing::mix)
    }

    pub fn rolls(&self, side: usize, share: f32) -> f32 {
        between_rows(&self.roll[side], share, |a, b, share| a + (b - a) * share)
    }
}

/// A swing begins on the ground where the foot left and ends on it where the foot lands, however the recording was cut.
fn settled(mut rows: Vec<Swing>) -> Vec<Swing> {
    let last = rows.len() - 1;
    let (begin, end) = (rows[0], rows[last]);
    for (index, row) in rows.iter_mut().enumerate() {
        let share = index as f32 / last as f32;
        let off = |a: f32, b: f32| a + (b - a) * share;
        row.along -= off(begin.along, end.along - 1.0);
        row.aside -= off(begin.aside, end.aside);
        row.clear = (row.clear - off(begin.clear, end.clear)).max(0.0);
    }
    rows
}

/// Spreads what the end differs from the beginning over the whole round.
fn close(poses: &mut [Pose]) {
    let last = poses.len() - 1;
    let (begin, end) = (poses[0].clone(), poses[last].clone());
    for (index, pose) in poses.iter_mut().enumerate() {
        let share = index as f32 / last as f32;
        for bone in 0..begin.bones().len() {
            let (from, to) = (end.bones()[bone], begin.bones()[bone]);
            let own = pose.bone(bone as u16);
            own.turn = (own.turn * Quat::IDENTITY.slerp(from.turn.conjugate() * to.turn, share)).normalize();
            own.at += (to.at - from.at) * share;
        }
    }
    crate::retarget::steady(poses);
}
