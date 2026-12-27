//! What each part of a body weighs, and which part of its motion no ground can explain.
//!
//! The shares are the means of the women and men in table 4 of P. de Leva, "Adjustments to Zatsiorsky-Seluyanov's segment inertia
//! parameters", Journal of Biomechanics 29 (1996). The lengths come from the bones. Everything is in metres, kilograms and seconds, on
//! the axes of the body: up is Z.
//!
//! A body that moves asks for a force and a torque. The ground only pushes, holds a sole back no more than it grips, and presses
//! somewhere between the points that stand on it. What is left over is the ghost: a hand of nobody that carries the hips.

use glam::{Mat3, Quat, Vec2, Vec3};

use crate::{
    Human, Place, Posed,
    grasp::tips,
    human::{AHEAD, LEFT, RIGHT},
    repair::find_touches,
    take::{Take, Touch},
};

pub const GRAVITY: Vec3 = Vec3::new(0.0, 0.0, -9.81);

/// Kilograms for each square metre of stature, the mean of the people whom de Leva describes.
const BUILD: f32 = 22.3;
/// Kilograms in a cubic metre of a body.
const DENSITY: f32 = 1050.0;
/// Shares of the stature: from the base of the neck to the crown, and from the wrist to the end of the middle finger.
const HEAD: f32 = 0.14;
const HAND: f32 = 0.103;
/// Shares of the way from the hips to the base of the neck: where the belly begins, and where the ribs do.
const BELLY: f32 = 0.268;
const RIBS: f32 = 0.614;

/// A sole against the way from its ankle to the joint of its toes: how far the heel is behind the ankle, how far the toes go beyond
/// their joint, and half the width of both. The heel is that of the gait2354 model of OpenSim, the toes make its foot as long as de
/// Leva says for its 1.8 metres, and the widths are an estimate.
const HEEL: f32 = 0.375;
const TOES: f32 = 0.56;
const HEEL_WIDE: f32 = 0.25;
const TOES_WIDE: f32 = 0.35;

/// How much of what presses on the ground it holds sideways, as a shoe does on a dry floor.
const GRIP: f32 = 0.7;
/// How high the middle of a joint lies when it rests on the ground, as in [`crate::repair`], and the metres it may be off.
const KNEE: f32 = 0.07;
const HIPS: f32 = 0.09;
const WRIST: f32 = 0.03;
const FINGER: f32 = 0.01;
const NEAR: f32 = 0.02;
/// What rests is slower than this, in metres a second.
const SLOW: f32 = 0.35;
/// Shares of the weight. With less than the first on the ground it cannot turn anybody, and with less than the second it says nothing
/// about balance, because the point where it presses runs away.
const LIFTED: f32 = 0.001;
const STANDS: f32 = 0.2;

/// A part of the body that does not bend. The number is its side, [`LEFT`] or [`RIGHT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SegmentId {
    Pelvis,
    Abdomen,
    Thorax,
    /// With the neck.
    Head,
    UpperArm(usize),
    Forearm(usize),
    Hand(usize),
    Thigh(usize),
    Shank(usize),
    Foot(usize),
}

/// What de Leva says about one segment.
struct Shares {
    /// Of the whole body.
    mass: f32,
    /// Of its length, from where it begins to its centre of mass. Trunk and head begin below, and a foot at its heel.
    com: f32,
    /// Radii of gyration as shares of its length, on the axes of [`Segment::axes_local`].
    gyration: Vec3,
}

impl SegmentId {
    /// In the order of [`BodyMass::segments`].
    pub const ALL: [Self; 16] = [
        Self::Pelvis,
        Self::Abdomen,
        Self::Thorax,
        Self::Head,
        Self::UpperArm(LEFT),
        Self::UpperArm(RIGHT),
        Self::Forearm(LEFT),
        Self::Forearm(RIGHT),
        Self::Hand(LEFT),
        Self::Hand(RIGHT),
        Self::Thigh(LEFT),
        Self::Thigh(RIGHT),
        Self::Shank(LEFT),
        Self::Shank(RIGHT),
        Self::Foot(LEFT),
        Self::Foot(RIGHT),
    ];

    fn shares(self) -> Shares {
        let (mass, com, gyration) = match self {
            Self::Pelvis => (0.1182, 0.4483, [0.524, 0.4765, 0.5155]),
            Self::Abdomen => (0.1549, 0.5493, [0.4575, 0.3685, 0.4415]),
            Self::Thorax => (0.15705, 0.4942, [0.4855, 0.317, 0.457]),
            Self::Head => (0.0681, 0.5078, [0.287, 0.305, 0.261]),
            Self::UpperArm(_) => (0.0263, 0.5763, [0.2815, 0.2645, 0.153]),
            Self::Forearm(_) => (0.015, 0.4567, [0.2685, 0.261, 0.1075]),
            Self::Hand(_) => (0.00585, 0.3526, [0.266, 0.2215, 0.169]),
            Self::Thigh(_) => (0.1447, 0.3854, [0.349, 0.3465, 0.1555]),
            Self::Shank(_) => (0.0457, 0.4374, [0.259, 0.2545, 0.097]),
            Self::Foot(_) => (0.0133, 0.4215, [0.278, 0.262, 0.1315]),
        };
        Shares { mass, com, gyration: Vec3::from_array(gyration) }
    }
}

/// One part of the body that moves with one bone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub id: SegmentId,
    pub bone: u16,
    /// The bone at its other end.
    pub child: Option<u16>,
    /// Kilograms.
    pub mass: f32,
    /// Its centre of mass on the axes of the bone, in metres.
    pub com_local: Vec3,
    /// Its principal axes against the bone. At rest X looks ahead, Y to a side and Z along the segment. X comes out of the palm of a
    /// hand, and goes up from a foot.
    pub axes_local: Quat,
    /// How hard it is to turn about each of these axes through its centre of mass, in kg m2.
    pub inertia_local: Vec3,
    pub length: f32,
    /// Of a round rod that is as long and as heavy.
    pub radius: f32,
}

/// How one segment moves halfway between two pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentState {
    /// Its centre of mass.
    pub com: Vec3,
    /// Its principal axes.
    pub axes: Quat,
    /// Metres a second.
    pub velocity: Vec3,
    /// Radians a second about each axis of the world.
    pub spin: Vec3,
}

impl Segment {
    pub fn com(&self, posed: &Posed) -> Vec3 {
        posed.bone(self.bone).point(self.com_local)
    }

    pub fn axes(&self, posed: &Posed) -> Quat {
        posed.bone(self.bone).turn * self.axes_local
    }

    /// `to` comes `dt` seconds behind `from`.
    pub fn state(&self, from: &Posed, to: &Posed, dt: f32) -> SegmentState {
        let (a, b) = (self.com(from), self.com(to));
        let (first, then) = (self.axes(from), self.axes(to));
        let then = if first.dot(then) < 0.0 { -then } else { then };
        SegmentState { com: a.midpoint(b), axes: first.lerp(then, 0.5), velocity: (b - a) / dt, spin: (then * first.conjugate()).to_scaled_axis() / dt }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Momentum {
    /// In kg m/s.
    pub linear: Vec3,
    /// About the centre of mass of the whole body, in kg m2/s.
    pub angular: Vec3,
}

/// Where the ground has to press so that nobody falls over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zmp {
    pub at: Vec3,
    /// Metres that it lies outside everything that stands on the ground. Below 0 it lies inside, that far from the edge.
    pub outside: f32,
}

/// What one picture asks for, and who gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Residual {
    /// What the ground gives, in newtons.
    pub ground: Vec3,
    /// The ghost force: what still has to pull at the hips, in newtons. No smaller force would do.
    pub force: Vec3,
    /// The size of the ghost force against the weight of the body. Somebody who hangs still in the air has 1.
    pub share: f32,
    /// The ghost torque about the hips, in newton metres, once the ghost force is there.
    pub torque: Vec3,
    /// Nothing for somebody who flies, or whom the ground carries for less than a fifth.
    pub zmp: Option<Zmp>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResidualReport {
    /// Newtons.
    pub weight: f32,
    /// One for each pose. The first and the last ones have no neighbours on one side, so they repeat the nearest one that does.
    pub frames: Vec<Residual>,
}

/// The mass of a whole body, by the bones that carry it.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyMass {
    segments: [Segment; 16],
    total: f32,
}

/// From the ground to the crown, by the height of the base of the neck.
fn stature(human: &Human) -> f32 {
    human.still.bone(human.neck[0]).at.z / (1.0 - HEAD)
}

impl BodyMass {
    /// Somebody of ordinary build who is as tall as these bones.
    pub fn standard(human: &Human) -> Self {
        Self::of(human, BUILD * stature(human).powi(2))
    }

    pub fn of(human: &Human, total_mass_kg: f32) -> Self {
        let at = |bone: u16| human.still.bone(bone).at;
        let stature = stature(human);
        let (hips, neck) = (human.hips(&human.still), at(human.neck[0]));
        let trunk = |share: f32| hips.lerp(neck, share);
        // A part of the trunk goes with the highest bone of the back that is not above its middle.
        let carries = |from: f32, until: f32, id: SegmentId| {
            let middle = trunk(from + (until - from) * id.shares().com);
            human.spine.iter().rev().copied().find(|bone| (at(*bone) - middle).dot(neck - hips) <= 0.0).unwrap_or(human.pelvis)
        };
        let (belly, ribs) = (carries(BELLY, RIBS, SegmentId::Abdomen), carries(RIBS, 1.0, SegmentId::Thorax));
        let between = |bone: u16, child: u16| (bone, Some(child), at(bone), at(child));
        let whole: f32 = SegmentId::ALL.iter().map(|id| id.shares().mass).sum();
        let segments = SegmentId::ALL.map(|id| {
            let (bone, child, from, until) = match id {
                SegmentId::Pelvis => (human.pelvis, Some(belly), hips, trunk(BELLY)),
                SegmentId::Abdomen => (belly, Some(ribs), trunk(BELLY), trunk(RIBS)),
                SegmentId::Thorax => (ribs, Some(human.neck[0]), trunk(RIBS), neck),
                SegmentId::Head => {
                    let low = at(human.head()).with_z(neck.z);
                    (human.head(), None, low, low + Vec3::Z * HEAD * stature)
                }
                SegmentId::UpperArm(side) => between(human.arm[side].root, human.arm[side].middle),
                SegmentId::Forearm(side) => between(human.arm[side].middle, human.arm[side].end),
                SegmentId::Hand(side) => {
                    let (hand, tip) = (human.arm[side].end, tips(human, &human.still, side)[2]);
                    // A hand without fingers goes on as its forearm does.
                    let along = (at(hand) - at(human.arm[side].middle)).normalize_or(Vec3::NEG_Z);
                    let tip = if tip.distance(at(hand)) > 0.01 { tip } else { at(hand) + along * HAND * stature };
                    (hand, None, at(hand), tip)
                }
                SegmentId::Thigh(side) => between(human.leg[side].root, human.leg[side].middle),
                SegmentId::Shank(side) => between(human.leg[side].middle, human.leg[side].end),
                SegmentId::Foot(side) => {
                    let (foot, ball) = (human.leg[side].end, human.ball[side]);
                    let way = (at(ball) - at(foot)).with_z(0.0);
                    let middle = at(foot).with_z(at(foot).z / 2.0);
                    (foot, Some(ball), middle - way * HEEL, middle + way * (1.0 + TOES))
                }
            };
            let shares = id.shares();
            let (mass, length) = (total_mass_kg * shares.mass / whole, from.distance(until));
            let along = (until - from).normalize_or(Vec3::Z);
            let front = match id {
                SegmentId::Hand(side) => crate::grasp::palm(human, &human.still, side).1,
                SegmentId::Foot(_) => Vec3::Z,
                _ => AHEAD,
            };
            let front = front.reject_from_normalized(along).try_normalize().unwrap_or_else(|| along.any_orthonormal_vector());
            let axes = Quat::from_mat3(&Mat3::from_cols(front, along.cross(front), along));
            let local = Place::new(from.lerp(until, shares.com), axes).against(human.still.bone(bone));
            Segment {
                id,
                bone,
                child: child.filter(|child| *child != bone),
                mass,
                com_local: local.at,
                axes_local: local.turn,
                inertia_local: mass * (shares.gyration * length).powf(2.0),
                length,
                radius: (mass / (DENSITY * std::f32::consts::PI * length.max(0.01))).sqrt(),
            }
        });
        Self { segments, total: total_mass_kg }
    }

    /// In the order of [`SegmentId::ALL`].
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn segment(&self, id: SegmentId) -> &Segment {
        self.segments.iter().find(|segment| segment.id == id).expect("a side is LEFT or RIGHT")
    }

    /// Kilograms.
    pub fn total(&self) -> f32 {
        self.total
    }

    /// The centre of mass of the whole body.
    pub fn com(&self, posed: &Posed) -> Vec3 {
        self.segments.iter().map(|segment| segment.com(posed) * segment.mass).sum::<Vec3>() / self.total
    }

    /// How a segment moves halfway between two pictures, of which `to` comes `dt` seconds behind `from`.
    pub fn segment_state(&self, id: SegmentId, from: &Posed, to: &Posed, dt: f32) -> SegmentState {
        self.segment(id).state(from, to, dt)
    }

    /// The momentum halfway between two pictures, of which `to` comes `dt` seconds behind `from`.
    pub fn momentum_between(&self, from: &Posed, to: &Posed, dt: f32) -> Momentum {
        let states = self.segments.map(|segment| (segment, segment.state(from, to, dt)));
        let linear: Vec3 = states.iter().map(|(segment, state)| state.velocity * segment.mass).sum();
        let com = states.iter().map(|(segment, state)| state.com * segment.mass).sum::<Vec3>() / self.total;
        let angular = states
            .iter()
            .map(|(segment, state)| {
                let own = state.axes * (segment.inertia_local * (state.axes.conjugate() * state.spin));
                (state.com - com).cross(segment.mass * (state.velocity - linear / self.total)) + own
            })
            .sum();
        Momentum { linear, angular }
    }

    /// The momentum in every picture of a row that is `dt` seconds apart, from the pictures around it.
    ///
    /// The poses have to be of the skeleton of `human`. Those of the whole MetaHuman have other bones at the same numbers.
    pub fn momentum(&self, human: &Human, poses: &[Posed], dt: f32) -> Vec<Momentum> {
        assert!(poses.iter().all(|posed| posed.bones().len() == human.skeleton.len()), "these poses are of another skeleton");
        let last = poses.len().saturating_sub(1);
        (0..poses.len())
            .map(|frame| {
                let (from, to) = (frame.saturating_sub(1), (frame + 1).min(last));
                if from == to { Momentum::default() } else { self.momentum_between(&poses[from], &poses[to], (to - from) as f32 * dt) }
            })
            .collect()
    }

    /// Which force and torque at the hips the motion needs beyond what the ground can give.
    ///
    /// The touches of the take say when a heel or a ball stands. As long as nobody looked for them, [`find_touches`] does. Hands, knees
    /// and hips count when they rest on the ground at height 0. A chair or a wall is not in a take, so whoever leans on one gets a ghost.
    /// Nor does a back or a head that lies on the ground count, so [`Residual::zmp`] means little for somebody who lies down.
    ///
    /// Speeds are taken over a thirtieth of a second, as [`crate::measure`] does, and whatever stood within that time could push.
    #[must_use]
    pub fn inverse_dynamics_residual(&self, human: &Human, take: &Take, gravity: Vec3) -> ResidualReport {
        let weight = self.total * gravity.length();
        let count = take.poses.len();
        if count == 0 {
            return ResidualReport { weight, frames: Vec::new() };
        }
        let looked = take.touches.is_empty().then(|| {
            let mut take = take.clone();
            find_touches(&mut take, human);
            take.touches
        });
        let touches = looked.as_ref().unwrap_or(&take.touches);
        let last = count - 1;
        // Without a picture on both sides nobody can say how a speed changes, so then the body counts as still.
        let reach = ((take.fps / 30.0).round() as usize).max(1).min(last / 2);
        if reach == 0 {
            let posed: Vec<Posed> = take.poses.iter().map(|pose| human.place(pose)).collect();
            return self.inverse_dynamics_on_posed(human, &posed, touches, take.fps, gravity);
        }

        let dt = reach as f32 / take.fps;
        let prints = [LEFT, RIGHT].map(|side| print(human, side));
        let rests = rest_points(human);
        let ring_len = 2 * reach + 3;
        let stand_len = 2 * reach + 1;
        let mut ring = vec![Posed::default(); ring_len];
        let mut stands_ring = vec![Vec::new(); stand_len];
        let mut step_ring = vec![Momentum::default(); reach];
        let mut support = Vec::with_capacity(64);
        let mut frames = Vec::with_capacity(count);

        for k in 0..=(2 * reach + 1).min(last) {
            take.poses[k].place(&human.skeleton, &mut ring[k % ring_len]);
        }
        for k in 0..=2 * reach {
            let (from, to) = (k.saturating_sub(1), (k + 1).min(last));
            fill_stand(
                &prints,
                &rests,
                &ring[from % ring_len],
                &ring[k % ring_len],
                &ring[to % ring_len],
                (to - from) as f32,
                touches.get(k).copied().unwrap_or_default(),
                take.fps,
                &mut stands_ring[k % stand_len],
            );
        }
        for s in 0..reach {
            step_ring[s] = self.momentum_between(&ring[s % ring_len], &ring[(s + reach) % ring_len], dt);
        }

        let mut final_res = Residual::default();
        for f in reach..=last - reach {
            if f > reach {
                let place_at = f + reach + 1;
                if place_at <= last {
                    take.poses[place_at].place(&human.skeleton, &mut ring[place_at % ring_len]);
                }
                let k = f + reach;
                let (from, to) = (k - 1, (k + 1).min(last));
                fill_stand(
                    &prints,
                    &rests,
                    &ring[from % ring_len],
                    &ring[k % ring_len],
                    &ring[to % ring_len],
                    (to - from) as f32,
                    touches.get(k).copied().unwrap_or_default(),
                    take.fps,
                    &mut stands_ring[k % stand_len],
                );
            }
            let before = step_ring[(f - reach) % reach];
            let after = self.momentum_between(&ring[f % ring_len], &ring[(f + reach) % ring_len], dt);
            step_ring[f % reach] = after;
            let change = Momentum { linear: (after.linear - before.linear) / dt, angular: (after.angular - before.angular) / dt };
            support.clear();
            for k in (f - reach)..=(f + reach) {
                support.extend_from_slice(&stands_ring[k % stand_len]);
            }
            let needs = Momentum { linear: change.linear - self.total * gravity, angular: change.angular };
            let now = &ring[f % ring_len];
            final_res = explain(needs, self.com(now), now.bone(human.pelvis).at, &support, weight);
            if f == reach {
                frames.resize(reach + 1, final_res);
            } else {
                frames.push(final_res);
            }
        }
        frames.resize(count, final_res);
        ResidualReport { weight, frames }
    }

    /// Same calculation as [`Self::inverse_dynamics_residual`], reusing already-placed frames.
    pub(crate) fn inverse_dynamics_on_posed(&self, human: &Human, posed: &[Posed], touches: &[Touch], fps: f32, gravity: Vec3) -> ResidualReport {
        let weight = self.total * gravity.length();
        if posed.is_empty() {
            return ResidualReport { weight, frames: Vec::new() };
        }
        let last = posed.len() - 1;
        let reach = ((fps / 30.0).round() as usize).max(1).min(last / 2);
        let dt = reach as f32 / fps;
        let steps: Vec<Momentum> =
            if reach == 0 { Vec::new() } else { posed.windows(reach + 1).map(|it| self.momentum_between(&it[0], &it[reach], dt)).collect() };
        let prints = [LEFT, RIGHT].map(|side| print(human, side));
        let rests = rest_points(human);
        let mut stands_all = vec![Vec::new(); posed.len()];
        for (frame, out) in stands_all.iter_mut().enumerate() {
            let (from, to) = (frame.saturating_sub(1), (frame + 1).min(last));
            fill_stand(&prints, &rests, &posed[from], &posed[frame], &posed[to], (to - from) as f32, touches.get(frame).copied().unwrap_or_default(), fps, out);
        }
        let mut support = Vec::with_capacity(64);
        let mut frames = Vec::with_capacity(posed.len());
        for at in 0..posed.len() {
            let frame = at.clamp(reach, last - reach);
            let change = if reach == 0 {
                Momentum::default()
            } else {
                let (before, after) = (steps[frame - reach], steps[frame]);
                Momentum { linear: (after.linear - before.linear) / dt, angular: (after.angular - before.angular) / dt }
            };
            support.clear();
            for row in &stands_all[frame - reach..=frame + reach] {
                support.extend_from_slice(row);
            }
            let needs = Momentum { linear: change.linear - self.total * gravity, angular: change.angular };
            frames.push(explain(needs, self.com(&posed[frame]), posed[frame].bone(human.pelvis).at, &support, weight));
        }
        ResidualReport { weight, frames }
    }
}

/// The corners below a heel and below the toes, each on the bone that carries them.
fn print(human: &Human, side: usize) -> [[(u16, Vec3); 4]; 2] {
    let bones = [human.leg[side].end, human.ball[side]];
    let [ankle, ball] = bones.map(|bone| human.still.bone(bone).at.truncate());
    let way = ball - ankle;
    let patch = |bone: u16, from: Vec2, ahead: [f32; 2], wide: f32| {
        [(0, wide), (0, -wide), (1, wide), (1, -wide)].map(|(end, aside)| {
            let corner = from + way * ahead[end] + way.perp() * aside;
            (bone, Place::new(corner.extend(0.0), Quat::IDENTITY).against(human.still.bone(bone)).at)
        })
    };
    [patch(bones[0], ankle, [-HEEL, 0.0], HEEL_WIDE), patch(bones[1], ball, [0.0, TOES], TOES_WIDE)]
}

fn rest_points(human: &Human) -> Vec<(u16, f32)> {
    let mut rests = vec![(human.pelvis, HIPS)];
    for side in [LEFT, RIGHT] {
        rests.extend([(human.leg[side].middle, KNEE), (human.arm[side].end, WRIST)]);
        rests.extend(human.fingers[side].iter().flatten().map(|bone| (*bone, FINGER)));
    }
    rests
}

/// The points that stand on the ground in one picture, written into a reusable buffer.
#[allow(clippy::too_many_arguments)]
fn fill_stand(
    prints: &[[[(u16, Vec3); 4]; 2]; 2],
    rests: &[(u16, f32)],
    prev: &Posed,
    now: &Posed,
    next: &Posed,
    span: f32,
    touch: Touch,
    fps: f32,
    out: &mut Vec<Vec3>,
) {
    out.clear();
    for side in [LEFT, RIGHT] {
        for (what, patch) in [(Touch::HEEL[side], prints[side][0]), (Touch::BALL[side], prints[side][1])] {
            if touch.has(what) {
                out.extend(patch.map(|(bone, corner)| now.bone(bone).point(corner)));
            }
        }
    }
    for &(bone, high) in rests {
        let at = now.bone(bone).at;
        if at.z < high + NEAR && prev.bone(bone).at.distance(next.bone(bone).at) * fps <= SLOW * span {
            out.push(at - Vec3::Z * high);
        }
    }
}

/// The force nearest to what somebody needs that a ground can give.
fn push(needs: Vec3) -> Vec3 {
    let (aside, up) = (needs.truncate(), needs.z);
    if aside.length() <= GRIP * up {
        return needs;
    }
    let up = ((up + GRIP * aside.length()) / (1.0 + GRIP * GRIP)).max(0.0);
    (aside.normalize_or_zero() * GRIP * up).extend(up)
}

/// Shares out what a body needs, as a force and as a torque about its centre of mass. First the ground gives as much of the force as it
/// can, and then as much of the torque as it can with that force.
fn explain(needs: Momentum, com: Vec3, hips: Vec3, support: &[Vec3], weight: f32) -> Residual {
    let ground = if support.is_empty() { Vec3::ZERO } else { push(needs.linear) };
    let force = needs.linear - ground;
    let mut torque = needs.angular - (hips - com).cross(force);
    let mut zmp = None;
    if ground.z > LIFTED * weight {
        let height = support.iter().map(|at| at.z).sum::<f32>() / support.len() as f32;
        let down = height - com.z;
        let asks = com.truncate() + Vec2::new(down * ground.x - torque.y, down * ground.y + torque.x) / ground.z;
        let edge = hull(support);
        let (at, outside) = nearest(&edge, asks);
        torque -= (at.extend(height) - com).cross(ground);
        // What is left of the grip turns the soles about the point where they press, as if every corner carried as much.
        let arm = edge.iter().map(|corner| corner.distance(at)).sum::<f32>() / edge.len() as f32;
        let holds = arm * ((GRIP * ground.z).powi(2) - ground.truncate().length_squared()).max(0.0).sqrt();
        torque.z -= torque.z.clamp(-holds, holds);
        zmp = (ground.z >= STANDS * weight).then(|| Zmp { at: asks.extend(height), outside });
    }
    Residual { ground, force, share: force.length() / weight.max(f32::EPSILON), torque, zmp }
}

/// The corners of the area that points on the ground span, seen from above and to the left all around. A line has two.
fn hull(points: &[Vec3]) -> Vec<Vec2> {
    let mut points: Vec<Vec2> = points.iter().map(|at| at.truncate()).collect();
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = &Vec2>| {
        let mut out: Vec<Vec2> = Vec::new();
        for at in points {
            while let [.., a, b] = out[..]
                && (b - a).perp_dot(*at - b) <= 0.0
            {
                out.pop();
            }
            out.push(*at);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter());
    out.extend(half(&mut points.iter().rev()));
    out
}

/// The point of an area that is nearest to another one, and how far that one lies outside. Inside it is less than 0.
fn nearest(hull: &[Vec2], to: Vec2) -> (Vec2, f32) {
    let mut out = (to, f32::MAX);
    let mut inside = hull.len() > 2;
    for (index, a) in hull.iter().enumerate() {
        let edge = hull[(index + 1) % hull.len()] - a;
        inside &= edge.perp_dot(to - a) >= 0.0;
        let at = a + edge * ((to - a).dot(edge) / edge.length_squared().max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
        if at.distance(to) < out.1 {
            out = (at, at.distance(to));
        }
    }
    if inside { (to, -out.1) } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hull_leaves_out_what_lies_inside_and_measures_to_its_edge() {
        let square = [(0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (2.0, 2.0), (0.0, 2.0), (1.0, 0.0), (0.0, 0.0)].map(|(x, y)| Vec3::new(x, y, 0.3));
        let edge = hull(&square);
        assert_eq!(edge.len(), 4);
        assert_eq!(nearest(&edge, Vec2::new(0.5, 1.0)), (Vec2::new(0.5, 1.0), -0.5));
        assert_eq!(nearest(&edge, Vec2::new(3.0, 1.0)), (Vec2::new(2.0, 1.0), 1.0));
        assert_eq!(nearest(&edge, Vec2::new(5.0, 6.0)), (Vec2::new(2.0, 2.0), 5.0));
    }

    #[test]
    fn a_line_and_a_point_have_no_inside() {
        let line = hull(&[Vec3::ZERO, Vec3::X, Vec3::X * 2.0]);
        assert_eq!(line, [Vec2::ZERO, Vec2::X * 2.0]);
        assert_eq!(nearest(&line, Vec2::new(1.0, 0.0)), (Vec2::X, 0.0));
        assert_eq!(nearest(&line, Vec2::new(1.0, 3.0)), (Vec2::X, 3.0));
        assert_eq!(nearest(&hull(&[Vec3::X]), Vec2::ZERO), (Vec2::X, 1.0));
    }

    #[test]
    fn the_ground_pushes_and_never_pulls() {
        assert_eq!(push(Vec3::new(3.0, 0.0, 10.0)), Vec3::new(3.0, 0.0, 10.0));
        assert_eq!(push(Vec3::new(0.0, 0.0, -10.0)), Vec3::ZERO);
        assert_eq!(push(Vec3::new(1.0, 0.0, -10.0)), Vec3::ZERO);
        let slips = push(Vec3::new(0.0, 10.0, 10.0));
        assert!((slips.y - GRIP * slips.z).abs() < 1e-5);
        assert!((Vec3::new(0.0, 10.0, 10.0) - slips).dot(slips).abs() < 1e-4, "no force of the ground is nearer");
    }
}
