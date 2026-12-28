//! Multi-prop 3D rigid-body world with kinematic character capsules, ballistic toss solver,
//! stability testing and hard-decor / body clearance checks.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};
use rapier3d::{
    parry::{
        query,
        shape::{Capsule as ParryCapsule, SharedShape, Triangle as ParryTriangle},
    },
    prelude::*,
};

use crate::{
    About, Lay,
    cells::{Cells, Cut},
    hull::{back, lay, pose, vector},
    solid::Solids,
};

/// Simulation step rate (240 Hz, deterministic across platforms).
const LOOK: f32 = 1.0 / 240.0;
const STEPS: usize = 2;
const SOLVES: usize = 4;
const NEAR: f32 = 0.08;
const AHEAD: f32 = 0.005;
const FARTHER: f32 = 1.5;
const GRAVITY: f32 = 9.81;
/// Seconds of continuous low velocity with supporting contact required to count as settled.
const SETTLE_HOLD: f32 = 0.15;

/// Physical reason a prop is not falling under gravity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Support {
    Held,
    Rest,
    Attached,
    Planted,
    Leaning,
}

/// A moving kinematic capsule representing part of a character's body (trunk, limb, head).
#[derive(Clone, Debug, PartialEq)]
pub struct Capsule {
    pub name: String,
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

impl Capsule {
    fn pose_and_half(&self) -> (Lay, f32) {
        let mid = (self.a + self.b) * 0.5;
        let diff = self.b - self.a;
        let len = diff.length();
        if len < 1e-6 {
            return (Lay::new(mid, Quat::IDENTITY), 0.0);
        }
        let turn = Quat::from_rotation_arc(Vec3::Y, diff / len);
        (Lay::new(mid, turn), len * 0.5)
    }

    fn shape(&self) -> SharedShape {
        let (_, half) = self.pose_and_half();
        SharedShape::capsule_y(half, self.radius.max(0.002))
    }

    fn is_valid(&self) -> bool {
        self.a.is_finite() && self.b.is_finite() && self.radius.is_finite() && self.radius > 0.0
    }
}

/// Initial state of one dynamic prop inside a multi-body simulation.
#[derive(Clone, Debug)]
pub struct BodySpec {
    pub about: About,
    pub from: Lay,
    pub speed: Vec3,
    pub spin: Vec3,
}

/// Recorded trajectories of every dynamic body in a multi-prop simulation.
#[derive(Clone, Debug)]
pub struct WorldResult {
    pub fps: f32,
    /// Indexed as `[body][frame]`.
    pub lays: Vec<Vec<Lay>>,
    pub settled: Vec<bool>,
}

/// Result of checking whether a placed prop stays still under gravity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StabilityVerdict {
    pub stable: bool,
    pub shift_m: f32,
    pub tilt_deg: f32,
    pub end: Lay,
}

/// Penetration of a prop into a kinematic body capsule.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyHit {
    pub obstacle: String,
    pub depth: f32,
    pub point: Vec3,
}

/// Closest clearance or worst penetration between a prop and hard 3D decor triangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceMeasure {
    /// Positive gap above the nearest surface (0 when touching or penetrating).
    pub gap: f32,
    /// Positive penetration depth into hard decor (0 when clear).
    pub penetration: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Computes the pure ballistic initial velocity needed to reach `to` from `from` in `flight_time`
/// seconds under standard gravity, failing if the launch speed exceeds `max_speed`.
pub fn solve_toss(from: Vec3, to: Vec3, flight_time: f32, max_speed: f32) -> Result<Vec3> {
    ensure!(from.is_finite() && to.is_finite(), "toss endpoints must be finite");
    ensure!(flight_time > 0.02 && flight_time.is_finite(), "flight_time must be positive");
    ensure!(max_speed > 0.0 && max_speed.is_finite(), "max_speed must be positive");
    let v = (to - from - Vec3::new(0.0, 0.0, -0.5 * GRAVITY * flight_time * flight_time)) / flight_time;
    let speed = v.length();
    ensure!(speed.is_finite() && speed <= max_speed, "toss requires {speed:.2} m/s, exceeding limit {max_speed:.2} m/s");
    Ok(v)
}

/// Simulates multiple rigid bodies simultaneously under pure gravity against 3D `solids` and
/// optional moving kinematic `Capsule` obstacles. Never applies post-release steering (`Rest::Free`).
pub fn simulate(specs: &[BodySpec], solids: &Solids, duration: f32, fps: f32, obstacles_at: &dyn Fn(f32) -> Vec<Capsule>) -> Result<WorldResult> {
    ensure!(duration > 0.0 && duration.is_finite(), "duration must be positive");
    ensure!(fps > 0.0 && fps.is_finite(), "fps must be positive");
    if specs.is_empty() {
        return Ok(WorldResult { fps, lays: Vec::new(), settled: Vec::new() });
    }
    for (idx, spec) in specs.iter().enumerate() {
        ensure!(
            spec.from.at.is_finite() && spec.from.turn.is_finite() && spec.from.turn.length_squared() > 1e-6 && spec.speed.is_finite() && spec.spin.is_finite(),
            "body {idx} has non-finite initial state"
        );
    }

    let mut about = IntegrationParameters {
        dt: LOOK / STEPS as f32,
        length_unit: 0.1,
        max_ccd_substeps: 1,
        friction_model: FrictionModel::Coulomb,
        num_solver_iterations: SOLVES,
        ..Default::default()
    };
    let (mut pipeline, mut islands, mut broad, mut narrow) = (PhysicsPipeline::new(), IslandManager::new(), DefaultBroadPhase::new(), NarrowPhase::new());
    let (mut bodies, mut colliders, mut joints) = (RigidBodySet::new(), ColliderSet::new(), ImpulseJointSet::new());
    let (mut limbs, mut soft, mut sweeps) = (MultibodyJointSet::new(), SoftBodySet::new(), CCDSolver::new());
    let cut: Cut = Default::default();
    let mut cells = Cells::of(cut);

    let handles: Vec<(RigidBodyHandle, ColliderHandle)> = specs
        .iter()
        .map(|spec| {
            let from = Lay::new(spec.from.at, spec.from.turn.normalize());
            let rb = RigidBodyBuilder::dynamic()
                .pose(pose(&from))
                .linvel(vector(spec.speed))
                .angvel(vector(spec.spin))
                .angular_damping(spec.about.settles)
                .ccd_enabled(true)
                .can_sleep(false);
            let handle = bodies.insert(rb);
            let col = ColliderBuilder::new(spec.about.shape.clone())
                .position(pose(&spec.about.sits()))
                .mass_properties(spec.about.mass())
                .friction(spec.about.grip)
                .restitution(spec.about.bounce)
                .restitution_combine_rule(CoefficientCombineRule::Max);
            let col_handle = colliders.insert_with_parent(col, handle, &mut bodies);
            (handle, col_handle)
        })
        .collect();

    let mut obs_handles: HashMap<String, (RigidBodyHandle, ColliderHandle)> = HashMap::new();
    let sync_obstacles = |t: f32,
                          obs_handles: &mut HashMap<String, (RigidBodyHandle, ColliderHandle)>,
                          bodies: &mut RigidBodySet,
                          colliders: &mut ColliderSet,
                          islands: &mut IslandManager,
                          joints: &mut ImpulseJointSet,
                          limbs: &mut MultibodyJointSet,
                          soft: &mut SoftBodySet|
     -> Result<()> {
        let caps = obstacles_at(t);
        let mut seen = HashSet::with_capacity(caps.len());
        for cap in &caps {
            ensure!(cap.is_valid(), "obstacle '{}' has invalid capsule geometry", cap.name);
            ensure!(seen.insert(cap.name.clone()), "duplicate obstacle name '{}'", cap.name);
        }
        obs_handles.retain(|name, (rb, _)| {
            if seen.contains(name) {
                true
            } else {
                bodies.remove(*rb, islands, colliders, joints, limbs, soft, true);
                false
            }
        });
        for cap in &caps {
            let (lay, _) = cap.pose_and_half();
            if let Some(&(rb, col)) = obs_handles.get(&cap.name) {
                if let Some(body) = bodies.get_mut(rb) {
                    body.set_next_kinematic_position(pose(&lay));
                }
                if let Some(collider) = colliders.get_mut(col) {
                    collider.set_shape(cap.shape());
                }
            } else {
                let rb = bodies.insert(RigidBodyBuilder::kinematic_position_based().pose(pose(&lay)));
                let col = colliders.insert_with_parent(ColliderBuilder::new(cap.shape()).friction(0.5).restitution(0.0), rb, bodies);
                obs_handles.insert(cap.name.clone(), (rb, col));
            }
        }
        Ok(())
    };

    // Place kinematic obstacles at t = 0 so the very first substep computes exact velocity to dt.
    sync_obstacles(0.0, &mut obs_handles, &mut bodies, &mut colliders, &mut islands, &mut joints, &mut limbs, &mut soft)?;

    let total_looks = (duration / LOOK).ceil() as usize;
    let total_frames = (duration * fps).ceil() as usize;
    let mut history: Vec<Vec<Lay>> = specs.iter().map(|s| vec![Lay::new(s.from.at, s.from.turn.normalize())]).collect();
    let mut now: Vec<Lay> = specs.iter().map(|s| Lay::new(s.from.at, s.from.turn.normalize())).collect();
    let mut calm_looks = vec![0usize; specs.len()];

    for look in 0..total_looks {
        for (spec, (own, (handle, _))) in specs.iter().zip(now.iter().zip(&handles)) {
            let vel = bodies.get(*handle).map_or(Vec3::ZERO, |b| back(b.linvel())) * LOOK * 2.0;
            let (low, high) = spec.about.bounds(own);
            cells.want(solids, low.min(low + vel) - NEAR, high.max(high + vel) + NEAR, &mut colliders);
        }
        let mut fastest = 0.0_f32;
        for (spec, (own, (handle, _))) in specs.iter().zip(now.iter().zip(&handles)) {
            if let Some(body) = bodies.get(*handle) {
                let speed = back(body.linvel()).length();
                let spin = spec.about.swings(own.turn.inverse() * back(body.angvel()));
                fastest = fastest.max(speed + spin);
            }
        }
        about.normalized_prediction_distance = (fastest * about.dt * FARTHER).max(AHEAD) / about.length_unit;

        let mut supported = vec![false; specs.len()];
        for sub in 0..STEPS {
            let next_t = (((look * STEPS + sub + 1) as f32) * about.dt).min(duration);
            sync_obstacles(next_t, &mut obs_handles, &mut bodies, &mut colliders, &mut islands, &mut joints, &mut limbs, &mut soft)?;
            pipeline.step(
                Vector::new(0.0, 0.0, -GRAVITY),
                &about,
                &mut islands,
                &mut broad,
                &mut narrow,
                &mut bodies,
                &mut colliders,
                &mut joints,
                &mut limbs,
                &mut soft,
                &mut sweeps,
                &(),
                &(),
            );
            ensure!(pipeline.quarantine().is_empty(), "simulation quarantined non-finite state at {:.3}s", next_t);
            for (idx, (rb_handle, col_handle)) in handles.iter().enumerate() {
                let body = bodies.get(*rb_handle).filter(|b| b.is_enabled());
                ensure!(body.is_some(), "body {idx} was disabled at {:.3}s", next_t);
                let has_upward_support = narrow.contact_pairs_with(*col_handle).any(|pair| {
                    let first = pair.collider1 == *col_handle;
                    pair.manifolds().iter().any(|m| {
                        let normal = if first { -back(m.data.normal) } else { back(m.data.normal) };
                        normal.z > 0.25 && m.points.iter().any(|p| p.dist <= 0.005)
                    })
                });
                if has_upward_support {
                    supported[idx] = true;
                }
            }
        }

        for (idx, (handle, _)) in handles.iter().enumerate() {
            let Some(body) = bodies.get(*handle) else { continue };
            let next = lay(body.position());
            let lin = back(body.linvel());
            let ang = back(body.angvel());
            ensure!(next.at.is_finite() && next.turn.is_finite() && lin.is_finite() && ang.is_finite(), "body {idx} diverged");
            let motion = lin.length() + specs[idx].about.swings(next.turn.inverse() * ang);
            if supported[idx] && motion < 0.03 {
                calm_looks[idx] += 1;
            } else {
                calm_looks[idx] = 0;
            }
            now[idx] = next;
            history[idx].push(next);
        }
    }

    let mut lays = vec![Vec::with_capacity(total_frames + 1); specs.len()];
    for frame in 0..=total_frames {
        let t = (frame as f32 / fps).min(duration);
        let at = (t / LOOK).min((history[0].len() - 1) as f32);
        let i = at.floor() as usize;
        let j = (i + 1).min(history[0].len() - 1);
        let share = at - i as f32;
        for b in 0..specs.len() {
            lays[b].push(history[b][i].mix(&history[b][j], share));
        }
    }

    let need_calm = (SETTLE_HOLD / LOOK).ceil() as usize;
    let settled = calm_looks.into_iter().map(|c| duration >= SETTLE_HOLD && c >= need_calm).collect();

    Ok(WorldResult { fps, lays, settled })
}

/// Tests whether each placed prop remains stationary under gravity for `duration` seconds
/// (standard check uses `0.5` s). A tiny lateral tilt nudge breaks knife-edge unstable equilibria
/// such as a vertical rod balanced on a hard floor, while genuinely stable bodies settle back.
pub fn check_stability(specs: &[BodySpec], solids: &Solids, obstacles: &[Capsule], duration: f32) -> Result<Vec<StabilityVerdict>> {
    let nudge = Vec3::new(0.35, 0.2, 0.0);
    let still_specs: Vec<BodySpec> = specs.iter().map(|s| BodySpec { about: s.about.clone(), from: s.from, speed: Vec3::ZERO, spin: nudge }).collect();
    let res = simulate(&still_specs, solids, duration.max(0.1), 30.0, &|_| obstacles.to_vec())?;
    let mut verdicts = Vec::with_capacity(specs.len());
    for ((spec, track), &is_settled) in specs.iter().zip(&res.lays).zip(&res.settled) {
        let end = *track.last().unwrap_or(&spec.from);
        let shift_m = spec.from.point(spec.about.middle).distance(end.point(spec.about.middle));
        let tilt_rad = spec.from.turned(&end).length();
        let tilt_deg = tilt_rad.to_degrees();
        let stable = is_settled && shift_m <= 0.008 && tilt_deg <= 3.0;
        verdicts.push(StabilityVerdict { stable, shift_m, tilt_deg, end });
    }
    Ok(verdicts)
}

/// Checks whether a prop intersects any kinematic character capsule, returning the deepest overlap
/// with its world-space contact point.
pub fn check_capsules(about: &About, prop_lay: &Lay, obstacles: &[Capsule]) -> Option<BodyHit> {
    let prop_pose = pose(&about.sits().within(prop_lay));
    let mut worst: Option<BodyHit> = None;
    for obs in obstacles {
        if !obs.is_valid() {
            continue;
        }
        let (obs_lay, half) = obs.pose_and_half();
        let cap = ParryCapsule::new_y(half, obs.radius.max(0.002));
        if let Ok(Some(contact)) = query::contact(&prop_pose, about.shape.as_ref(), &pose(&obs_lay), &cap, 0.0) {
            let depth = -contact.dist;
            if depth > 0.0 && worst.as_ref().is_none_or(|w| depth > w.depth) {
                // Parry already returns `contact.point1` in world space.
                worst = Some(BodyHit { obstacle: obs.name.clone(), depth, point: back(contact.point1) });
            }
        }
    }
    worst
}

/// Measures clearance (`gap`) and penetration (`penetration`) between a prop and 3D decor triangles
/// within `margin` metres. Normals are oriented outward from the triangle toward the prop centre,
/// so two-sided meshes behave consistently regardless of triangle winding.
pub fn measure_decor(about: &About, prop_lay: &Lay, solids: &Solids, margin: f32) -> Option<SurfaceMeasure> {
    let margin = margin.max(0.0);
    let (low, high) = about.bounds(prop_lay);
    let prop_center = prop_lay.point(about.middle);
    let prop_pose = pose(&about.sits().within(prop_lay));
    let identity = pose(&Lay::new(Vec3::ZERO, Quat::IDENTITY));
    let pad = Vec3::splat(margin + 0.02);

    let mut min_dist = f32::INFINITY;
    let mut max_pen = 0.0_f32;
    let mut best_point = prop_center;
    let mut best_normal = Vec3::Z;
    let mut pen_point = best_point;
    let mut pen_normal = Vec3::Z;
    let mut found = false;

    solids.triangles(low - pad, high + pad, |[a, b, c]| {
        let tri = ParryTriangle::new(vector(a), vector(b), vector(c));
        if let Ok(Some(contact)) = query::contact(&prop_pose, about.shape.as_ref(), &identity, &tri, margin) {
            found = true;
            let hit_pt = back(contact.point2);
            let mut tri_normal = (b - a).cross(c - a).normalize_or(Vec3::Z);
            if tri_normal.dot(prop_center - hit_pt) < 0.0 {
                tri_normal = -tri_normal;
            }
            if contact.dist < 0.0 {
                let depth = -contact.dist;
                if depth > max_pen {
                    max_pen = depth;
                    pen_point = hit_pt;
                    pen_normal = tri_normal;
                }
                min_dist = 0.0;
            } else if contact.dist < min_dist {
                min_dist = contact.dist;
                best_point = hit_pt;
                best_normal = tri_normal;
            }
        }
    });

    if !found {
        return None;
    }
    if max_pen > 0.0 {
        Some(SurfaceMeasure { gap: 0.0, penetration: max_pen, point: pen_point, normal: pen_normal })
    } else {
        Some(SurfaceMeasure { gap: min_dist, penetration: 0.0, point: best_point, normal: best_normal })
    }
}
