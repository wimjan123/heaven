//! Two rigid bones with an explicit side for the bend.

use glam::{Quat, Vec3};
use heaven_asset::prop::facing;

use super::{Ask, Human, Pose, Posed};
use crate::{AHEAD, LEFT, Limb, anatomy};

pub(super) fn project(v: Vec3, axis: Vec3) -> Vec3 {
    (v - axis * axis.dot(v)).normalize_or(axis.any_orthonormal_vector())
}

#[derive(Clone, Copy)]
pub(super) struct Bend {
    pub joints: [Vec3; 3],
    pub pole: Vec3,
}

impl Bend {
    pub fn new([a, b]: [f32; 2], root: Vec3, end: Vec3, pole: Vec3) -> Self {
        let span = end - root;
        let way = span.normalize_or(Vec3::NEG_Z);
        let pole = project(pole, way);
        let length = span.length().clamp((a - b).abs().max(1e-6), a + b);
        let along = ((a * a - b * b + length * length) / (2.0 * length)).clamp(-a, a);
        let middle = root + along * way + (a * a - along * along).max(0.0).sqrt() * pole;
        Self { joints: [root, middle, root + way * length], pole }
    }

    /// The two bones turn in the same plane. Its normal also fixes the roll of a straight limb.
    pub fn put(&self, h: &Human, pose: &mut Pose, limb: Limb, mut parent: Quat, turn: Quat) {
        let [a, b, c] = limb.joints(&h.still);
        let [x, y, z] = self.joints;
        let way = (c - a).normalize();
        let side = b - a - way.dot(b - a) * way;
        let side = side.normalize_or(project(if limb.hinge { AHEAD } else { -AHEAD }, way));
        let normal = way.cross(side);
        let new_normal = (z - x).normalize().cross(self.pole);
        let rotate = |old: Vec3, new: Vec3| facing(new.normalize(), new_normal) * facing(old.normalize(), normal).conjugate();
        for (bone, delta) in [(limb.root, rotate(b - a, y - x)), (limb.middle, rotate(c - b, z - y)), (limb.end, turn)] {
            let world = delta * h.still.bone(bone).turn;
            pose.bone(bone).turn = (parent.conjugate() * world).normalize();
            parent = world;
        }
    }
}

pub(super) struct Arm {
    lengths: [f32; 2],
    base: Vec3,
    collar: Vec3,
    chest: Quat,
    pole: Vec3,
    previous: Option<Vec3>,
    pub side: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Reach {
    pub bend: Bend,
    pub turn: Quat,
    collar: Quat,
    pub cost: f32,
    pub far: f32,
    pub excess: f32,
}

impl Arm {
    pub fn new(h: &Human, posed: &Posed, side: usize, ask: &Ask) -> Self {
        let [a, b, c] = h.arm[side].joints(&h.still);
        let bone = h.clavicle[side];
        let chest = h.turned(posed, h.chest());
        // Start at the unloaded shoulder each time, even if the incoming pose was itself a reach.
        let collar = chest * (a - h.still.bone(bone).at);
        let relaxed = chest * Vec3::new(if side == LEFT { 0.65 } else { -0.65 }, 0.55, -1.0);
        let pole = ask.elbow.and_then(Vec3::try_normalize).unwrap_or_else(|| relaxed.normalize());
        let previous = ask.before.and_then(|last| last.elbow);
        Self { previous, lengths: [a.distance(b), b.distance(c)], base: posed.bone(bone).at, collar, chest, pole, side }
    }

    /// Ease the collarbone in before the elbow locks. The cosine rule finds how much turn buys the missing length.
    fn shoulder(&self, target: Vec3) -> Quat {
        let span = target - self.base;
        let length = self.lengths[0] + self.lengths[1];
        let reach = (span - self.collar).length() / length;
        if reach <= 0.90 {
            return Quat::IDENTITY;
        }
        let Some(axis) = self.collar.cross(span).try_normalize() else { return Quat::IDENTITY };
        let free = length * if reach < 0.98 { reach - (reach - 0.90).powi(2) / 0.16 } else { 0.94 };
        let cosine = (span.length_squared() + self.collar.length_squared() - free * free) / (2.0 * span.length() * self.collar.length());
        let delta = self.collar.angle_between(span) - cosine.clamp(-1.0, 1.0).acos();
        Quat::from_axis_angle(axis, delta.clamp(0.0, 0.35))
    }

    pub fn aim(&self, target: Vec3) -> Vec3 {
        let start = self.base + self.collar;
        let elbow = Bend::new(self.lengths, start, target, self.pole).joints[1];
        (target - elbow).normalize_or(AHEAD)
    }

    pub fn reach(&self, target: Vec3, turn: Quat, axes: [Vec3; 3], ask: &Ask, coarse: bool, palm: bool) -> Reach {
        let collar = self.shoulder(target);
        let mut best = self.swivel(target, turn, axes, ask, coarse, collar);
        // As the wrist reaches its lateral limit, let the shoulder follow the thumb.
        // Small rotations here can preserve both contact points without any slide.
        if self.previous.is_some() && best.excess > 0.0 && best.far < 1e-5 {
            let thumb = turn * axes[1];
            let axis = self.collar.cross(thumb).normalize_or(Vec3::Z);
            let lean = anatomy::measure_wrist(self.side, best.bend.joints, axes.map(|v| turn * v)).leans;
            let sign = if lean > 0.0 { -1.0 } else { 1.0 };
            for step in [0.025, 0.05, 0.075, 0.1] {
                let extra = Quat::from_axis_angle(axis, step * sign) * collar;
                if extra.angle_between(Quat::IDENTITY) > 0.35 {
                    continue;
                }
                let mut trial = self.swivel(target, turn, axes, ask, coarse, extra);
                trial.cost += step * step * 8.0;
                if trial.excess == 0.0 && trial.far < 1e-5 {
                    return trial;
                }
                if trial.cost < best.cost {
                    best = trial;
                }
            }
        }
        // A palm cannot roll around its contacts. If the thumb alone cannot
        // guide the shoulder, try a wider arc around its resting direction.
        // Keep the same elbow velocity cost, and the same 20 degree bound.
        if palm && best.excess > 0.0 && !coarse && best.far < 1e-5 && ask.room.is_none() {
            let axis = self.collar.cross(self.chest * Vec3::Z).normalize_or_zero();
            let other = self.collar.cross(axis).normalize_or_zero();
            for step in [0.05, 0.10, 0.15, 0.20, 0.25, 0.30, 0.349] {
                for i in 0..16 {
                    let (x, y) = (std::f32::consts::TAU * i as f32 / 16.).sin_cos();
                    let extra = Quat::from_scaled_axis((axis * x + other * y) * step);
                    let mut trial = self.swivel(target, turn, axes, ask, false, extra);
                    trial.cost += step * step * 8.;
                    if trial.far < 1e-5 && trial.cost < best.cost {
                        best = trial;
                    }
                }
                if best.excess == 0. {
                    break;
                }
            }
        }
        best
    }
    fn swivel(&self, target: Vec3, turn: Quat, axes: [Vec3; 3], ask: &Ask, coarse: bool, collar: Quat) -> Reach {
        let root = self.base + collar * self.collar;
        let natural = Bend::new(self.lengths, root, target, self.pole);
        let [a, b, c] = natural.joints;
        let distance = target.distance(root);
        let [upper, lower] = self.lengths;
        let far = (distance - upper - lower).max((upper - lower).abs() - distance).max(0.0);
        let way = (c - a).normalize();
        let axes = axes.map(|axis| turn * axis);
        // The elbow can swivel about the shoulder to wrist line. A requested pole carries
        // more weight and may never end up on the other side of that line.
        let swivel = if ask.elbow.is_some() { 4.0 } else { 0.75 };
        let seconds = ask.elapsed();
        // Score elbow speed in metres per second, with a steep penalty above 0.72 m/s.
        let moving = |speed: f32| (750.0 * speed * speed + 80000.0 * (speed - 0.72).max(0.0).powi(2)) / 3600.0;
        let cost = |bend: Bend, angle: f32, budget: f32| {
            let motion = self.previous.map_or(0.0, |elbow| moving(bend.joints[1].distance(elbow) / seconds));
            if motion >= budget {
                return (motion, f32::INFINITY);
            }
            let wrist = anatomy::measure_wrist(self.side, bend.joints, axes);
            let excess = ask.limits.beyond_wrist(&wrist);
            // Leave a small margin for interpolation at the limits of radial and ulnar deviation.
            let edge = (wrist.leans - ask.limits.wrist_leans[1] + 0.15).max(ask.limits.wrist_leans[0] + 0.15 - wrist.leans).max(0.0);
            let comfort = (wrist.bends / 50.0).powi(2) + ((wrist.leans + 9.0) / 20.0).powi(2) + (wrist.twists.unwrap_or(0.0) / 75.0).powi(2);
            (comfort + motion + angle.powi(2) * swivel + excess * (3.0 + excess) + edge * 2.0, excess)
        };
        let (initial, excess) = cost(natural, 0.0, f32::INFINITY);
        let mut best = Reach { bend: natural, turn, collar, cost: initial, far, excess };
        let swing = |angle: f32| {
            let q = Quat::from_axis_angle(way, angle);
            Bend { joints: [a, a + q * (b - a), c], pole: q * natural.pole }
        };
        let mut angle = 0.0;
        let limit = if ask.elbow.is_some() { 1.48 } else { std::f32::consts::PI };
        let mut nearest = 0.0;
        let mut speed_bound = 0.0;
        if let Some(last) = self.previous {
            // On the elbow circle a chord is at least 2/pi times its shorter arc.
            // This lower bound rules out large swings before measuring the wrist.
            let old = (last - a).reject_from_normalized(way);
            nearest = natural.pole.cross(old).dot(way).atan2(natural.pole.dot(old));
            let radius = (b - a).dot(natural.pole).max(0.0);
            speed_bound = std::f32::consts::FRAC_2_PI * (radius * old.length()).sqrt() / seconds;
            let start = nearest.clamp(-limit, limit);
            let bend = swing(start);
            let (score, excess) = cost(bend, start, best.cost);
            if score < best.cost {
                best = Reach { bend, turn, collar, cost: score, far, excess };
                angle = start;
            }
        }
        // Find the best side around the reach, then refine the same arc to a tenth of a degree.
        for (step, n) in [(0.52, 6), (0.17, 2), (0.055, 2), (0.018, 2), (0.006, 2), (0.002, 2)] {
            if coarse && step < 0.05 {
                break;
            }
            let centre = angle;
            for step in (1..=n).flat_map(|i| [step * i as f32, -step * i as f32]) {
                let trial = centre + step;
                if trial.abs() > limit || swivel * trial * trial >= best.cost {
                    continue;
                }
                if speed_bound > 0.0 {
                    let arc = (trial - nearest).abs();
                    if moving(speed_bound * arc.min(std::f32::consts::TAU - arc)) >= best.cost {
                        continue;
                    }
                }
                let bend = swing(trial);
                let (score, excess) = cost(bend, trial, best.cost);
                if score < best.cost {
                    best.cost = score;
                    best.excess = excess;
                    best.bend = bend;
                    angle = trial;
                }
            }
        }
        best.cost += far * (5000.0 + 1e6 * far);
        best
    }

    pub fn put(&self, h: &Human, pose: &mut Pose, posed: &mut Posed, reach: &Reach) {
        let collar = h.clavicle[self.side];
        let world = reach.collar * self.chest * h.still.bone(collar).turn;
        h.stand(pose, posed, collar, world);
        reach.bend.put(h, pose, h.arm[self.side], world, reach.turn);
        pose.place(&h.skeleton, posed);
    }
}
