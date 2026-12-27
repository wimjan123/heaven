//! Balance a take on its whole timeline. Positions are in metres, Z is up and loads act on the body.
//! The contact schedule is prescribed. A support can be a point of a sole, a seat or a handhold.
//! Only the soles belong in [Touch].

use glam::{DVec3, Quat, Vec2, Vec3};

use crate::{
    BodyMass, Human, LEFT, Limb, Place, Pose, Posed, RIGHT, Take, Touch, repair,
    walk::{AIMS, Eyes},
    whole::{self, Goal, Part},
};

#[derive(Clone, Copy, Debug)]
pub struct Support {
    pub at: Vec3,
    pub normal: Vec3,
    pub friction: f32,
    /// Relative share of the reaction. Zero removes the point from the support polygon.
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExternalLoad {
    pub point: Vec3,
    /// Force to brace for in newtons. At lift-off this is the expected carried force.
    pub expected_force: Vec3,
    /// Force applied now, in newtons.
    pub actual_force: Vec3,
    /// Signed change in momentum at the onset of an unexpected load, in N s. Supply only once.
    pub mismatch_impulse: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct FrameConstraint {
    pub supports: Vec<Support>,
    pub goals: Vec<Goal>,
    pub load: Option<ExternalLoad>,
    pub com_hint: Option<Vec3>,
    pub gaze: Option<Vec3>,
    pub energy: f32,
    pub touches: Touch,
}

#[derive(Clone, Copy, Debug)]
pub struct SolveProfile {
    pub effort: f32,
    pub tension: f32,
    pub haste: f32,
    pub fatigue: f32,
    pub asymmetry: f32,
    pub spine_lag: f32,
    /// Maximum number of pressure projections over the horizon.
    pub iterations: usize,
}

impl Default for SolveProfile {
    fn default() -> Self {
        Self { effort: 0.5, tension: 0.35, haste: 0.5, fatigue: 0.0, asymmetry: 0.1, spine_lag: 0.25, iterations: 8 }
    }
}

#[derive(Clone, Debug)]
pub struct SpacetimePlan {
    pub fps: f32,
    pub gravity: Vec3,
    pub profile: SolveProfile,
    pub frames: Vec<FrameConstraint>,
}

#[derive(Clone, Debug)]
pub struct SpacetimeResult {
    pub take: Take,
    /// Measured on the final skeleton, including the limbs.
    pub com_trajectory: Vec<Vec3>,
    /// Required centre of pressure including the load. In flight there is no pressure, so this is zero.
    pub zmp_trajectory: Vec<Vec3>,
    /// Pressure projections in the final solve, excluding any forecasts for unexpected loads.
    pub iterations_run: usize,
    /// Metres by which each wrist missed its lock, per frame and side. Zero for a free hand.
    pub hand_misses: Vec<[f32; 2]>,
}

// Each least-squares term spans at most four consecutive frames (third differences).
// Keep just the upper band of A'A. At high frame rates the jerk terms scale as fps^6,
// so form and eliminate the normal equations in double precision.
#[derive(Clone)]
struct Band {
    rows: Vec<[f64; 4]>,
    rhs: Vec<DVec3>,
}

impl Band {
    fn new(count: usize) -> Self {
        Self { rows: vec![[0.0; 4]; count], rhs: vec![DVec3::ZERO; count] }
    }

    fn add(&mut self, from: usize, row: &[f64], target: Vec3, weight: f64) {
        for (i, &a) in row.iter().enumerate() {
            self.rhs[from + i] += target.as_dvec3() * (a * weight);
            for (j, b) in row[i..].iter().enumerate() {
                self.rows[from + i][j] += a * weight * b;
            }
        }
    }

    fn solve(mut self) -> Vec<Vec3> {
        let n = self.rows.len();
        for i in 0..n {
            let row = self.rows[i];
            let diagonal = row[0];
            let rhs = self.rhs[i] / diagonal;
            self.rhs[i] = rhs;
            for j in 1..4.min(n - i) {
                self.rhs[i + j] -= row[j] * rhs;
                self.rows[i][j] /= diagonal;
                for k in j..4.min(n - i) {
                    self.rows[i + j][k - j] -= row[k] * self.rows[i][j];
                }
            }
        }
        for i in (0..n).rev() {
            for j in 1..4.min(n - i) {
                let later = self.rhs[i + j];
                self.rhs[i] -= self.rows[i][j] * later;
            }
        }
        self.rhs.into_iter().map(|p| p.as_vec3()).collect()
    }
}

/// A horizontal pressure polygon with a preferred load split. For contacts at different
/// heights use the plane through the centre of their weighted reactions.
struct Patch {
    centre: Vec3,
    normal: Vec3,
    friction: f32,
    points: Vec<Vec2>,
}

impl Patch {
    fn new(frame: &FrameConstraint) -> Option<Self> {
        let active = frame.supports.iter().filter(|s| s.weight > 0.0);
        let sum: f32 = active.clone().map(|s| s.weight).sum();
        if sum == 0.0 {
            return None;
        }
        let centre = active.clone().map(|s| s.at * (s.weight / sum)).sum();
        let normal = active.clone().map(|s| s.normal * s.weight).sum::<Vec3>().normalize_or(Vec3::Z);
        let friction = active.clone().map(|s| s.friction * (s.weight / sum)).sum();
        let points = active.map(|s| s.at.truncate()).collect();
        Some(Self { centre, normal, friction, points })
    }

    /// The triangles between the weighted centre and each pair of points cover the hull.
    /// Outside it the nearest point lies on one of the segments, also for a line or one foot.
    fn project(&self, at: Vec2) -> Vec2 {
        let centre = self.centre.truncate();
        let mut nearest = self.points[0];
        let mut best = at.distance_squared(nearest);
        for (i, &a) in self.points.iter().enumerate() {
            for &b in &self.points[..i] {
                let edge = b - a;
                let area = (a - centre).perp_dot(b - centre);
                if area.abs() > 1e-10
                    && (a - centre).perp_dot(at - centre) * area >= 0.0
                    && edge.perp_dot(at - a) * area >= 0.0
                    && (centre - b).perp_dot(at - b) * area >= 0.0
                {
                    return at;
                }
                let point = a + edge * ((at - a).dot(edge) / edge.length_squared().max(1e-12)).clamp(0.0, 1.0);
                let d = at.distance_squared(point);
                if d < best {
                    (nearest, best) = (point, d);
                }
            }
        }
        nearest
    }

    fn reaction(&self, force: Vec3) -> Vec3 {
        let up = force.dot(self.normal);
        let tangent = force - self.normal * up;
        if tangent.length() <= self.friction * up {
            return force;
        }
        let push = ((up + self.friction * tangent.length()) / (1.0 + self.friction.powi(2))).max(0.0);
        push * (self.normal + tangent.normalize_or_zero() * self.friction)
    }
}

/// The angular momentum includes orbital motion and each segment's spin in its principal axes.
fn dynamics(take: &Take, human: &Human, body: &BodyMass) -> (Vec<Vec3>, Vec<Vec3>) {
    let mut com = Vec::with_capacity(take.poses.len());
    let mut rate = vec![Vec3::ZERO; take.poses.len()];
    let (mut before, mut now) = (Posed::default(), Posed::default());
    let mut previous = Vec3::ZERO;
    for (i, pose) in take.poses.iter().enumerate() {
        pose.place(&human.skeleton, &mut now);
        com.push(body.com(&now));
        if i > 0 {
            let angular = body.momentum_between(&before, &now, 1.0 / take.fps).angular;
            if i > 1 {
                rate[i - 1] = (angular - previous) * take.fps;
            }
            previous = angular;
        }
        std::mem::swap(&mut before, &mut now);
    }
    (com, rate)
}

fn acceleration(path: &[Vec3], i: usize, fps: f32) -> Vec3 {
    if i == 0 || i + 1 == path.len() {
        return Vec3::ZERO;
    }
    ((path[i + 1] - path[i]) - (path[i] - path[i - 1])) * fps.powi(2)
}

// With R = m(c'' - g) - F, the pressure p satisfies
// (p - c) x R = L' - (load.point - c) x F. Once height is fixed, both horizontal
// coordinates obey the same linear equation: p = scale * c + arm * c'' + bias.
struct Pressure {
    scale: f64,
    arm: f64,
    bias: Vec2,
}

impl Pressure {
    fn new(ground: f32, c: Vec3, a: Vec3, gravity: Vec3, angular_rate: Vec3, load: ExternalLoad, mass: f32) -> Self {
        let f = load.actual_force / mass;
        let up = a.z - gravity.z;
        let reaction = (up - f.z).max(0.01);
        let height = c.z - ground;
        let moment = angular_rate.truncate().perp() / mass + (load.point.z - ground) * f.truncate() - f.z * load.point.truncate();
        Self { scale: (up / reaction).into(), arm: (-height / reaction).into(), bias: (moment + height * gravity.truncate()) / reaction }
    }

    fn at(&self, c: Vec3, a: Vec3) -> Vec2 {
        self.scale as f32 * c.truncate() + self.arm as f32 * a.truncate() + self.bias
    }
}

/// Integrate the signed impulse through a compliant grip, then let the body damp the error.
/// Spreading it over a short reaction time avoids a one-sample velocity jump. The difference
/// penalties below act on voluntary motion, leaving this forced response causal.
fn recoil(plan: &SpacetimePlan, mass: f32) -> Vec<Vec3> {
    let mut response = Vec::with_capacity(plan.frames.len());
    let mut x = Vec3::ZERO;
    let mut v = Vec3::ZERO;
    let mut force = Vec3::ZERO;
    let duration = (0.14 * plan.fps).round().max(1.0) as usize;
    let impulse = |i: usize| plan.frames[i].load.unwrap_or_default().mismatch_impulse;
    // Exact step of x'' + 2 decay x' + stiffness x = force / mass with a constant force.
    // The undamped period is just under a second, with a stiffer brace damping the rebound.
    let decay = 2.5 + 2.0 * plan.profile.tension;
    let stiffness = 52.0;
    let omega = (stiffness - decay * decay).sqrt();
    let (sin, cos) = (omega / plan.fps).sin_cos();
    let fade = (-decay / plan.fps).exp();
    for i in 0..plan.frames.len() {
        response.push(x);
        force += impulse(i);
        if i >= duration {
            force -= impulse(i - duration);
        }
        let rest = force * (plan.fps / duration as f32 / mass / stiffness);
        let y = x - rest;
        x = rest + fade * (y * cos + (v + decay * y) * (sin / omega));
        v = fade * (v * cos - (stiffness * y + decay * v) * (sin / omega));
    }
    response
}

struct Horizon<'a> {
    plan: &'a SpacetimePlan,
    mass: f32,
    patches: Vec<Option<Patch>>,
    reference: Vec<Vec3>,
    free: Band,
}

impl<'a> Horizon<'a> {
    fn new(plan: &'a SpacetimePlan, seed: &[Vec3], mass: f32) -> Self {
        let profile = plan.profile;
        let fps = f64::from(plan.fps);
        let patches: Vec<_> = plan.frames.iter().map(Patch::new).collect();
        let mut free = Band::new(seed.len());
        let mut reference = Vec::with_capacity(seed.len());
        let response = recoil(plan, mass);
        let weight = mass * plan.gravity.length().max(0.01);
        for (i, frame) in plan.frames.iter().enumerate() {
            let hint = frame.com_hint.unwrap_or(seed[i]);
            let mut guide = seed[i] + (hint - seed[i]).clamp_length_max(0.12) * 0.16;
            let load = frame.load.unwrap_or_default();
            let brace = (0.075 + 0.05 * profile.effort + 0.04 * profile.fatigue) * (load.expected_force.length() / weight).min(1.0);
            if load.actual_force == Vec3::ZERO && load.mismatch_impulse == Vec3::ZERO {
                guide.z -= brace;
            }
            reference.push(guide);
            let end = i == 0 || i + 1 == seed.len();
            free.add(i, &[1.0], guide + response[i], if end && patches[i].is_none() { 1e5 } else { 1.0 });
            if i > 0 && (i == 1 || end) && patches[i].is_some() && patches[i - 1].is_some() {
                // A supported take comes to rest at its boundaries.
                free.add(i - 1, &[-fps, fps], Vec3::ZERO, 5.0);
            }
            if i > 0 && !end && patches[i].is_none() {
                free.add(i - 1, &[1.0, -2.0, 1.0], plan.gravity / plan.fps.powi(2), 100.0 * fps.powi(4));
            }
            if i >= 3 && patches[i - 2].is_some() && patches[i - 1].is_some() {
                // The time constant sets the crossover between following a cue and paying for jerk.
                let seconds = 0.105 + 0.03 * profile.fatigue - 0.04 * profile.haste - 0.012 * profile.tension - 0.01 * frame.energy;
                let forced = response[i] - 3.0 * response[i - 1] + 3.0 * response[i - 2] - response[i - 3];
                free.add(i - 3, &[-1.0, 3.0, -3.0, 1.0], forced, (fps * f64::from(seconds)).powi(6));
            }
        }
        Self { plan, mass, patches, reference, free }
    }

    /// Replan from each unexpected lift, keeping the incoming position and momentum.
    /// The anticipated load lasts until the next change of the applied force.
    fn anticipate(&mut self, com: &[Vec3], angular: &[Vec3]) {
        let mut start = 0;
        for (lift, frame) in self.plan.frames.iter().enumerate() {
            let Some(event) = frame.load.filter(|l| l.mismatch_impulse != Vec3::ZERO) else { continue };
            let mut anticipated = self.plan.clone();
            for frame in &mut anticipated.frames[lift..] {
                let Some(load) = &mut frame.load else { break };
                if load.actual_force != event.actual_force {
                    break;
                }
                load.actual_force = event.expected_force;
                load.expected_force = Vec3::ZERO;
                load.mismatch_impulse = Vec3::ZERO;
            }
            let (approach, _) = Horizon::new(&anticipated, com, self.mass).optimize(angular);
            for i in start..=lift {
                self.free.add(i, &[1.0], approach[i], 1e6);
            }
            start = lift + 1;
        }
    }

    fn optimize(&self, angular: &[Vec3]) -> (Vec<Vec3>, usize) {
        let fps = self.plan.fps;
        let gravity = self.plan.gravity;
        let mut path = self.free.clone().solve();
        // Keep contact reactions unilateral. A downward transient stronger than free
        // fall cannot be supplied by a floor. Refit height before forming the pressure rows.
        let mut height = None;
        for (i, frame) in self.plan.frames.iter().enumerate() {
            if i == 0 || i + 1 == path.len() || self.patches[i].is_none() {
                continue;
            }
            let free_fall = gravity + frame.load.unwrap_or_default().actual_force / self.mass;
            if acceleration(&path, i, fps).z < free_fall.z {
                let system = height.get_or_insert_with(|| self.free.clone());
                system.add(i - 1, &[1., -2., 1.], free_fall / fps.powi(2), f64::from(fps).powi(4));
            }
        }
        if let Some(system) = height {
            for (p, fixed) in path.iter_mut().zip(system.solve()) {
                p.z = fixed.z;
            }
        }
        let angular = repair::blur(angular, fps * 0.065);
        // Preview the transfer of pressure before the contact disappears. A backward
        // exponential average sees the next stance but never looks across free flight.
        let mut preferred = vec![Vec2::ZERO; path.len()];
        let lead = 0.18 - 0.08 * self.plan.profile.haste;
        let keep = (-1.0 / (lead * fps)).exp();
        let mut future = None;
        for i in (0..path.len()).rev() {
            if let Some(patch) = &self.patches[i] {
                let centre = patch.centre.truncate();
                let next = centre.lerp(future.unwrap_or(centre), keep);
                future = Some(next);
                preferred[i] = patch.project(self.reference[i].truncate()).lerp(patch.project(next), 0.72);
            } else {
                future = None;
            }
        }
        let mut iterations = 0;
        for _ in 0..self.plan.profile.iterations {
            let mut system = self.free.clone();
            for (i, frame) in self.plan.frames.iter().enumerate() {
                let Some(patch) = &self.patches[i] else { continue };
                let load = frame.load.unwrap_or_default();
                let c = path[i];
                let a = acceleration(&path, i, fps);
                let pressure = Pressure::new(patch.centre.z, c, a, gravity, angular[i], load, self.mass);
                let preferred = preferred[i];
                let at = pressure.at(c, a);
                let inside = patch.project(at);
                let mut aim = preferred;
                let mut importance = 3.0;
                if at.distance_squared(inside) > 1e-10 {
                    aim = inside.lerp(preferred, 0.12);
                    importance = 25.0;
                }
                let target = (aim - pressure.bias).extend(0.0);
                if i == 0 || i + 1 == path.len() {
                    system.add(i, &[pressure.scale], target, 80.0);
                } else {
                    let k = pressure.arm * f64::from(fps).powi(2);
                    system.add(i - 1, &[k, pressure.scale - 2.0 * k, k], target, importance);
                    let external = gravity + load.actual_force / self.mass;
                    let need = a - external;
                    let gives = patch.reaction(need);
                    if need.distance_squared(gives) > 1e-8 {
                        system.add(i - 1, &[1.0, -2.0, 1.0], (gives + external) / fps.powi(2), f64::from(fps).powi(4));
                    }
                }
            }
            let mut change = 0.0_f32;
            for (c, next) in path.iter_mut().zip(system.solve()) {
                change = change.max(c.truncate().distance(next.truncate()));
                *c = next.with_z(c.z);
            }
            iterations += 1;
            if change < 1e-5 {
                break;
            }
        }
        (path, iterations)
    }

    /// Re-evaluate the pressure on the realized skeleton. A shoulder or a knee can
    /// change angular momentum even if the body tracked its planned centre exactly.
    /// Solve for a small horizontal displacement with a margin for the subsequent IK pass.
    fn rebalance(&self, take: &Take, human: &Human, body: &BodyMass) -> Vec<Vec3> {
        let (com, rate) = dynamics(take, human, body);
        let mut correction = Band::new(com.len());
        let fps = self.plan.fps;
        for i in 0..com.len() {
            correction.add(i, &[1.0], Vec3::ZERO, 10.0);
            if i == 0 || i + 1 == com.len() {
                continue;
            }
            let a = acceleration(&com, i, fps);
            let Some(patch) = &self.patches[i] else {
                correction.add(i - 1, &[1.0, -2.0, 1.0], Vec3::ZERO, f64::from(fps).powi(4));
                continue;
            };
            let load = self.plan.frames[i].load.unwrap_or_default();
            let p = Pressure::new(patch.centre.z, com[i], a, self.plan.gravity, rate[i], load, self.mass);
            let centre = patch.centre.truncate();
            let at = p.at(com[i], a);
            const INSIDE: f32 = 0.8;
            let safe = centre.lerp(patch.project(centre + (at - centre) / INSIDE), INSIDE);
            let k = p.arm * f64::from(fps).powi(2);
            correction.add(i - 1, &[k, p.scale - 2.0 * k, k], (safe - at).extend(0.0), 1.0);
        }
        correction.solve()
    }

    fn pressure(&self, path: &[Vec3], rate: &[Vec3]) -> Vec<Vec3> {
        self.patches
            .iter()
            .enumerate()
            .map(|(i, patch)| {
                let Some(patch) = patch else { return Vec3::ZERO };
                let a = acceleration(path, i, self.plan.fps);
                let load = self.plan.frames[i].load.unwrap_or_default();
                let p = Pressure::new(patch.centre.z, path[i], a, self.plan.gravity, rate[i], load, self.mass);
                p.at(path[i], a).extend(patch.centre.z)
            })
            .collect()
    }
}

/// Average rotations locally on the sphere before fitting exact contacts. This also takes
/// the corners out of a seed when its IK changes between a loose arm and a straight one.
fn soften(poses: &mut [Pose], human: &Human, width: f32) {
    crate::retarget::steady(poses);
    let radius = (width * 3.0).ceil() as usize;
    let weights: Vec<_> = (0..=radius).map(|d| (-0.5 * (d as f32 / width).powi(2)).exp()).collect();
    let last = poses.len() - 1;
    let mut turns = Vec::with_capacity(poses.len());
    for bone in 0..human.skeleton.len() {
        turns.clear();
        turns.extend(poses.iter().map(|p| p.bones()[bone].turn));
        for (i, pose) in poses.iter_mut().enumerate() {
            let mut average = turns[i];
            for d in 1..=radius {
                average += (turns[i.saturating_sub(d)] + turns[(i + d).min(last)]) * weights[d];
            }
            pose.bone(bone as u16).turn = average.normalize();
        }
    }
    let locations: Vec<_> = poses.iter().map(|p| p.bones()[human.pelvis as usize].at).collect();
    for (pose, at) in poses.iter_mut().zip(repair::blur(&locations, width)) {
        pose.bone(human.pelvis).at = at;
    }
}

// A rotation arc between nearly parallel directions can round to identity. Finish the
// small residual using the tangents of the two links instead of another rotation arc.
fn lock(limb: Limb, human: &Human, pose: &mut Pose, posed: &mut Posed, goal: Place) -> bool {
    let short = limb.reach(&human.skeleton, pose, posed, goal.at, goal.turn);
    if short > 1e-5 {
        return false;
    }
    for _ in 0..2 {
        let [a, b, c] = limb.joints(posed);
        let off = goal.at - c;
        if off.length_squared() < 1e-12 {
            break;
        }
        let axis = (c - a).normalize_or_zero();
        let bends = (c - b).cross(axis);
        let bend = bends * (off.dot(axis) / bends.length_squared().max(1e-6));
        let swing = (c - a).cross(off - bend.cross(c - b)) / (c - a).length_squared().max(1e-6);
        let knee = posed.bone(limb.middle).turn;
        human.stand(pose, posed, limb.root, Quat::from_scaled_axis(swing) * posed.bone(limb.root).turn);
        pose.place(&human.skeleton, posed);
        human.stand(pose, posed, limb.middle, Quat::from_scaled_axis(bend + swing) * knee);
        pose.place(&human.skeleton, posed);
        human.stand(pose, posed, limb.end, goal.turn);
        pose.place(&human.skeleton, posed);
    }
    posed.bone(limb.end).at.distance(goal.at) < 1e-5
}

type Anchors = [Option<Place>; 2];

fn prepare(plan: &SpacetimePlan, seed: &Take, human: &Human, body: &BodyMass, path: &[Vec3], posed: &mut Posed) -> (Take, Vec<Anchors>, Vec<Vec3>) {
    let mut base = seed.clone();
    let fps = plan.fps;
    let style = plan.profile;
    base.touches = plan.frames.iter().map(|f| f.touches).collect();
    let mut anchors = Vec::with_capacity(path.len());
    let mut feet = [None; 2];
    let mut lean = Vec::with_capacity(path.len());
    for (i, pose) in base.poses.iter_mut().enumerate() {
        let frame = &plan.frames[i];
        pose.place(&human.skeleton, posed);
        for side in [LEFT, RIGHT] {
            let flat = frame.touches.has(Touch::HEEL[side]) && frame.touches.has(Touch::BALL[side]);
            if flat {
                feet[side].get_or_insert_with(|| {
                    let mut foot = *posed.bone(human.leg[side].end);
                    let height = human.sole(posed, side)[0].z;
                    if height.abs() < 0.001 {
                        foot.at.z -= height;
                    }
                    foot
                });
            } else {
                feet[side] = None;
            }
        }
        anchors.push(feet);
        // Trunk cues establish the preferred posture. After the trajectory solve the hands
        // and load-bearing contacts retain priority over the original position of the hips.
        whole::meet(human, pose, posed, &frame.goals);
        let a = acceleration(path, i, fps);
        let load = frame.load.unwrap_or_default();
        let weight = body.total() * plan.gravity.length().max(0.01);
        let counter = (load.point - path[i]).with_z(0.0) * load.actual_force.z / weight;
        let left = human.turned(posed, human.pelvis) * Vec3::X;
        let tilt = a.with_z(0.0) * (0.02 + 0.01 * style.effort) + counter * 0.65 + left * (0.055 * style.asymmetry * frame.energy);
        lean.push(Vec3::Z.cross(tilt).clamp_length_max(0.22));
    }

    soften(&mut base.poses, human, fps * (0.09 - 0.035 * style.haste + 0.03 * style.fatigue));
    let lag = (style.spine_lag * fps * 0.15).round() as usize;
    let lean = repair::blur(&lean, 0.1 * fps);
    let mut offsets = vec![Vec3::ZERO; path.len()];
    for i in (0..path.len()).rev() {
        let earlier = i.saturating_sub(lag);
        let n = human.spine.len().max(1) as f32;
        for (j, &bone) in human.spine.iter().enumerate() {
            let follow = (j + 1) as f32 / n;
            let delayed = base.poses[earlier].bones()[bone as usize].turn;
            let own = base.poses[i].bone(bone);
            own.turn = own.turn.slerp(delayed, follow).normalize();
        }
        let pose = &mut base.poses[i];
        pose.place(&human.skeleton, posed);
        let tilt = lean[earlier];
        for &bone in &human.spine {
            human.stand(pose, posed, bone, Quat::from_scaled_axis(tilt / n) * posed.bone(bone).turn);
            pose.place(&human.skeleton, posed);
        }
        offsets[i] = path[i] - body.com(posed);
    }
    (base, anchors, offsets)
}

fn reach(frame: &FrameConstraint, human: &Human, pose: &mut Pose, offset: Vec3, anchors: Anchors, posed: &mut Posed, goals: &mut Vec<Goal>) {
    human.shift(pose, offset);
    pose.place(&human.skeleton, posed);
    for (leg, foot) in human.leg.iter().zip(anchors) {
        if let Some(foot) = foot {
            leg.reach(&human.skeleton, pose, posed, foot.at, foot.turn);
        }
    }
    goals.clear();
    goals.extend(frame.goals.iter().copied().filter(|g| g.carries || matches!(g.part, Part::Hand(_) | Part::Elbow(_))));
    // Leave room for the wrist to turn and the shoulder to follow a smooth path.
    for goal in goals.iter_mut() {
        if let Part::Hand(side) = goal.part {
            let along = (goal.at - posed.bone(human.arm[side].root).at).normalize_or_zero();
            goal.at += along * (0.018 * goal.much);
        }
    }
    if goals.iter().any(|g| matches!(g.part, Part::Hand(_))) && !goals.iter().any(|g| g.part == Part::Hips) {
        goals.push(Goal { against: Some(Vec3::Z), gives: 0.25, ..Goal::new(Part::Hips, posed.bone(human.pelvis).at) });
    }
    whole::meet(human, pose, posed, goals);
}

fn posture(horizon: &Horizon, seed: &Take, human: &Human, body: &BodyMass, path: &[Vec3], posed: &mut Posed) -> (Take, Vec<[f32; 2]>) {
    let plan = horizon.plan;
    let (base, anchors, mut offsets) = prepare(plan, seed, human, body, path, posed);
    let mut take = base.clone();
    let mut misses = vec![[0.0; 2]; base.poses.len()];
    let mut goals = Vec::with_capacity(8);
    for pass in 0..=2 {
        take.clone_from(&base);
        for (i, pose) in take.poses.iter_mut().enumerate() {
            reach(&plan.frames[i], human, pose, offsets[i], anchors[i], posed, &mut goals);
        }
        soften(&mut take.poses, human, plan.fps * 0.055);
        // A load-bearing pelvis may slide tangentially on a seat, but must not sink
        // through it when the surrounding posture is smoothed.
        for (pose, frame) in take.poses.iter_mut().zip(&plan.frames) {
            for goal in frame.goals.iter().filter(|g| g.carries && g.part == Part::Hips && g.much > 0.0) {
                pose.place(&human.skeleton, posed);
                let error = goal.at - posed.bone(human.pelvis).at;
                let shift = goal.against.map_or(error, |n| error.project_onto_normalized(n));
                human.shift(pose, shift * goal.much);
            }
        }
        repair::plant(&mut take, human);
        for (i, pose) in take.poses.iter_mut().enumerate() {
            pose.place(&human.skeleton, posed);
            // Plant permits rolling onto the toes. A prescribed flat contact also fixes the heel.
            for (side, foot) in anchors[i].iter().enumerate() {
                if let Some(foot) = foot {
                    let leg = human.leg[side];
                    let reachable = posed.bone(leg.root).at.distance(foot.at) <= leg.longest(posed);
                    if reachable && lock(leg, human, pose, posed, *foot) {
                        take.touches[i] = take.touches[i].with(Touch::HEEL[side]);
                    }
                }
            }
            for goal in &plan.frames[i].goals {
                if let Part::Hand(side) = goal.part {
                    let arm = human.arm[side];
                    let mut wrist = *posed.bone(arm.end);
                    let to = goal.at - human.turned(posed, arm.end) * crate::grasp::meets(human, side, &goal.shape);
                    wrist.at = wrist.at.lerp(to, goal.much);
                    let drop = human.fingers[side].iter().flatten().map(|b| posed.bone(arm.end).at.z - posed.bone(*b).at.z);
                    wrist.at.z = wrist.at.z.max(0.01 + drop.fold(0.02, f32::max));
                    if !lock(arm, human, pose, posed, wrist) && pass == 2 {
                        misses[i][side] = posed.bone(arm.end).at.distance(wrist.at);
                    }
                }
            }
            if pass < 2 {
                // The limbs only partly follow a pelvis shift. Relax the second correction
                // where a nearly straight leg makes the response especially sensitive.
                let off = path[i] - body.com(posed);
                offsets[i] += off * if pass == 0 { 1.18 } else { 0.8 };
            }
        }
        flight(plan, seed, human, body, path, &mut take, posed);
        if pass == 1 {
            for (shift, delta) in offsets.iter_mut().zip(horizon.rebalance(&take, human, body)) {
                *shift += delta * 1.18;
            }
        }
    }
    crate::retarget::steady(&mut take.poses);
    (take, misses)
}

/// Refit the ballistic boundary conditions to the realized launch and landing. Carry the
/// joint corrections across the flight so foot repair cannot turn the body in midair.
fn flight(plan: &SpacetimePlan, seed: &Take, human: &Human, body: &BodyMass, path: &[Vec3], take: &mut Take, posed: &mut Posed) {
    for (first, end) in repair::runs(plan.frames.iter().map(|f| f.touches == Touch::NONE && !f.supports.iter().any(|s| s.weight > 0.0))) {
        let start = first.saturating_sub(1);
        let last = end.min(path.len() - 1);
        let com = |i: usize, buf: &mut Posed| {
            take.poses[i].place(&human.skeleton, buf);
            body.com(buf)
        };
        let from = if first == 0 { path[start] } else { com(start, posed) };
        let to = if last < end { path[last] } else { com(last, posed) };
        let duration = (last - start) as f32 / plan.fps;
        for i in first..end {
            let time = (i - start) as f32 / plan.fps;
            let share = time / duration.max(1e-8);
            let mut pose = seed.poses[i].clone();
            for bone in 0..human.skeleton.len() {
                let change = |at: usize| take.poses[at].bones()[bone].turn * seed.poses[at].bones()[bone].turn.conjugate();
                let a = if start < first { change(start) } else { Quat::IDENTITY };
                let b = if last == end { change(last) } else { Quat::IDENTITY };
                let joint = pose.bone(bone as u16);
                joint.turn = (a.slerp(b, share) * joint.turn).normalize();
            }
            pose.place(&human.skeleton, posed);
            whole::meet(human, &mut pose, posed, &plan.frames[i].goals);
            let target = from.lerp(to, share) + 0.5 * plan.gravity * time * (time - duration);
            human.shift(&mut pose, target - body.com(posed));
            take.poses[i] = pose;
        }
    }
}

/// Fit one take to the plan's clock. The seed supplies the pose, the initial placement of
/// planted feet and any animation curves unrelated to gaze. A frame with no supporting
/// points is in free fall. Provide one constraint per output frame and a nonempty seed
/// on the same skeleton. The rate and body mass must be positive.
#[must_use]
pub fn solve(plan: &SpacetimePlan, seed: &Take, human: &Human, body: &BodyMass) -> SpacetimeResult {
    assert!(plan.fps.is_finite() && plan.fps > 0.0 && !plan.frames.is_empty());
    assert!(body.total() > 0.0 && !seed.poses.is_empty());
    let sampled;
    let seed = if seed.fps == plan.fps && seed.poses.len() == plan.frames.len() {
        seed
    } else {
        let times: Vec<_> = (0..plan.frames.len()).map(|i| i as f32 / plan.fps).collect();
        sampled = seed.at_times(&times, plan.fps);
        &sampled
    };
    let (com, angular) = dynamics(seed, human, body);
    let mut horizon = Horizon::new(plan, &com, body.total());
    horizon.anticipate(&com, &angular);
    let (path, iterations_run) = horizon.optimize(&angular);
    let mut posed = Posed::default();
    let (mut take, hand_misses) = posture(&horizon, seed, human, body, &path, &mut posed);
    let eyes = Eyes::default();
    for (i, frame) in plan.frames.iter().enumerate() {
        if let Some(at) = frame.gaze {
            take.poses[i].place(&human.skeleton, &mut posed);
            let aim = eyes.aim(human, &posed, at);
            for (name, value) in AIMS.iter().zip(aim) {
                take.curves.entry((*name).to_owned()).or_insert_with(|| vec![0.0; plan.frames.len()])[i] = value;
            }
        }
    }
    let (com_trajectory, rate) = dynamics(&take, human, body);
    let zmp_trajectory = horizon.pressure(&com_trajectory, &rate);
    SpacetimeResult { take, com_trajectory, zmp_trajectory, iterations_run, hand_misses }
}
