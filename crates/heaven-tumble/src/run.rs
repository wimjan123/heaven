//! One thing that falls on its own, in Rapier, from the moment somebody lets go until it lies still. Stiff or limp, and always in steps
//! of the same length, so the same start gives the same end to the last bit.

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};
use heaven_asset::Prop;
use rapier3d::{prelude::*, utils::OrthonormalBasis};

use crate::{
    About, Lay,
    cells::{Cells, Cut},
    hull::{back, lay, pose, vector},
    solid::Solids,
};

/// Seconds between two looks at a fall. Shorter than in a whole place, because a blow and the rocking after it are over soon.
pub(crate) const LOOK: f32 = 1.0 / 240.0;
/// Nobody waits longer than this for one thing to lie still, in seconds. From the first on it turns less easily.
const TIRES: f32 = 3.0;
const ENDS: f32 = 10.0;
/// No point of it goes faster than this while it lies still, in metres a second, and that for so many seconds.
const CALM: f32 = 0.02;
const QUIET: f32 = 0.2;
/// It also lies still when it only trembles or creeps: no point of it went further than this in so many seconds. In metres.
const TREMBLES: f32 = 0.004;
const WHILE: f32 = 0.5;
/// What lies still loses the ground for no longer than this, in seconds.
const LOOSE: f32 = 0.05;
/// No point of it is further than this from where it ends, once it lies still. In metres.
const STILL: f32 = 0.0004;
/// What rolls over a floor loses this much speed every second, in metres a second. Something thin loses more, because its weight has less
/// of a lever: this one, in metres.
const ROLLS: f32 = 0.18;
const LEVER: f32 = 0.0006;
/// How much more than that it loses for every second after it should lie still.
const MORE: f32 = 4.0;
/// Steps of the physics in one look. In each of them it looks anew for what touches, so that nothing thin goes through anything. And how
/// often it solves in each of those, for something stiff and for something limp. With fewer the ground takes too little speed out of a
/// long thing that lands, and joints bend beyond their end.
const STEPS: usize = 2;
const SOLVES: [usize; 2] = [3, 8];
/// So far ahead the solver knows the ground, in metres: at least this, and otherwise this many times as far as anything goes in one step. So
/// nothing has to be stopped halfway a step, which takes long and pulls the pieces of something limp apart.
const AHEAD: f32 = 0.005;
const FARTHER: f32 = 1.5;
/// Everything this near something that moves is there for it, in metres.
const NEAR: f32 = 0.06;
/// Metres below where it began at which it fell out of the place.
const DEEP: f32 = 60.0;

/// How a piece hangs on another one.
struct Hinge {
    on: usize,
    at: Vec3,
    stiff: f32,
    damp: f32,
    bends: f32,
}

/// What falls: one stiff thing, or several that hang on each other.
pub(crate) struct Load {
    pub bodies: Vec<About>,
    hinges: Vec<Option<Hinge>>,
}

/// What presses on the ground in one look.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Touch {
    pub body: usize,
    /// On the axes of that body.
    pub on: Vec3,
    /// Out of the ground.
    pub normal: Vec3,
    /// What the thing gives to the ground, in newton seconds.
    pub impulse: Vec3,
    /// How far that point is over the ground at the end of the look, in metres.
    pub over: f32,
}

pub(crate) struct Run {
    /// Where every body is, look by look. The last row is where it lies.
    pub lays: Vec<Vec<Lay>>,
    /// Between each look and the next one.
    pub touches: Vec<Vec<Touch>>,
}

impl Load {
    pub fn of(prop: &Prop, joints: &[f32]) -> Result<Self> {
        if !prop.is_limp() {
            return Ok(Self { bodies: vec![About::posed(prop, joints)?], hinges: vec![None] });
        }
        ensure!(joints.is_empty(), "something limp has no joints");
        let (pieces, weight) = (prop.pieces(), prop.weight());
        let bodies = pieces.iter().map(|it| About::together(&[(&it.hull, Lay::new(it.middle, Quat::IDENTITY))], it.share * weight, prop.feel(), it.middle));
        let hinge = |on: usize, it: &heaven_asset::prop::Piece| Hinge { on, at: it.at, stiff: it.stiff, damp: it.damp, bends: it.bends };
        let on = |name: &String| pieces.iter().position(|it| it.name == *name);
        let hinges = pieces.iter().map(|it| it.on.as_ref().and_then(on).map(|other| hinge(other, it))).collect();
        Ok(Self { bodies: bodies.collect::<Result<_>>()?, hinges })
    }

    /// Where its weight is.
    pub fn heart(&self, lays: &[Lay]) -> Vec3 {
        let sum: Vec3 = self.bodies.iter().zip(lays).map(|(it, lay)| lay.point(it.heart) * it.weight).sum();
        sum / self.bodies.iter().map(|it| it.weight).sum::<f32>()
    }

    /// How far any point of it is from where it is in the other row, at the most.
    fn apart(&self, a: &[Lay], b: &[Lay]) -> f32 {
        let each = self.bodies.iter().zip(a.iter().zip(b));
        each.map(|(it, (a, b))| a.point(it.middle).distance(b.point(it.middle)) + it.swings(a.turned(b))).fold(0.0, f32::max)
    }
}

/// Solver contacts as what the thing gives to the ground. `first` when the thing is the first of the two.
fn touches(body: usize, own: &Lay, manifold: &ContactManifold, first: bool, each: &mut Vec<Touch>) {
    // The solver pushes the first one this way, and the second one the other way.
    let push = -back(manifold.data.normal);
    let normal = if first { push } else { -push };
    // The two ways along the ground that it counts its rubbing in. The solver takes them out of this one alone.
    let along = back(vector(push).orthonormal_vector());
    let across = push.cross(along);
    for solved in &manifold.data.solver_contacts {
        let Some(point) = manifold.points.get((solved.contact_id[0] & !NEW_CONTACT_BIT) as usize) else { continue };
        let rubs = along * point.data.tangent_impulse.x + across * point.data.tangent_impulse.y;
        let impulse = push * point.data.impulse + rubs;
        if point.data.impulse <= 0.0 {
            continue;
        }
        // The place that stands still has its side of it in the world.
        let ground = back(if first { solved.anchor2 } else { solved.anchor1 });
        let on = own.inverse().point(ground + normal * solved.dist);
        each.push(Touch { body, on, normal, impulse: if first { -impulse } else { impulse }, over: ground.dot(normal) });
    }
}

/// The turn from its rest that a hinge has now.
fn bent(on: &Lay, own: &Lay) -> Quat {
    let turn = on.turn.inverse() * own.turn;
    if turn.w < 0.0 { -turn } else { turn }
}

/// A joint that only bends about the axis it is bent about now. So its spring and its end count for the whole bend, whichever way that is.
/// `goes` is how much further it bends in one step, so that it stops at its end and not after that.
fn joint(hinge: &Hinge, turn: Quat, goes: Vec3) -> GenericJoint {
    let axis = turn.to_scaled_axis().normalize_or(Vec3::X);
    let frame = Lay::new(hinge.at, Quat::from_rotation_arc(Vec3::X, axis));
    let mut made = SphericalJointBuilder::new().local_frame1(pose(&frame)).local_frame2(pose(&frame)).contacts_enabled(false);
    for axis in [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ] {
        made = made.motor_model(axis, MotorModel::ForceBased).motor_position(axis, 0.0, hinge.stiff, hinge.damp);
    }
    if hinge.bends < std::f32::consts::PI {
        let ends = hinge.bends - goes.dot(axis).clamp(0.0, 0.5 * hinge.bends);
        made = made.limits(JointAxis::AngX, [-ends, ends]);
    }
    made.build().into()
}

impl Run {
    /// `speed` is that of the middle of its weight, and `spin` goes around that.
    pub fn new(load: &Load, from: &[Lay], speed: Vec3, spin: Vec3, solids: &Solids, cut: &Cut) -> Result<Self> {
        // Once in a while something thin and fast needs the physics to sweep it along its way. That takes ten times as long.
        Self::swept(load, from, speed, spin, solids, cut, 0).or_else(|_| Self::swept(load, from, speed, spin, solids, cut, 1))
    }

    fn swept(load: &Load, from: &[Lay], speed: Vec3, spin: Vec3, solids: &Solids, cut: &Cut, sweeps_a_step: usize) -> Result<Self> {
        let mut about = IntegrationParameters {
            dt: LOOK / STEPS as f32,
            length_unit: 0.1,
            max_ccd_substeps: sweeps_a_step,
            // Every point rubs by itself, so that each region of it has its own share.
            friction_model: FrictionModel::Coulomb,
            num_solver_iterations: SOLVES[usize::from(load.bodies.len() > 1)],
            ..Default::default()
        };
        let (mut pipeline, mut islands, mut broad, mut narrow) = (PhysicsPipeline::new(), IslandManager::new(), DefaultBroadPhase::new(), NarrowPhase::new());
        let (mut bodies, mut colliders, mut joints) = (RigidBodySet::new(), ColliderSet::new(), ImpulseJointSet::new());
        let (mut limbs, mut soft, mut sweeps) = (MultibodyJointSet::new(), SoftBodySet::new(), CCDSolver::new());
        let mut cells = Cells::of(cut.clone());
        let heart = load.heart(from);
        // Its pieces go through each other, as two folds of cloth nearly do.
        let groups = InteractionGroups::new(Group::GROUP_2, !Group::GROUP_2, InteractionTestMode::And);
        let handles: Vec<(RigidBodyHandle, ColliderHandle)> = load
            .bodies
            .iter()
            .zip(from)
            .map(|(it, own)| {
                let made = RigidBodyBuilder::dynamic()
                    .pose(pose(own))
                    .linvel(vector(speed + spin.cross(own.point(it.heart) - heart)))
                    .angvel(vector(spin))
                    .angular_damping(it.settles)
                    .can_sleep(false);
                let handle = bodies.insert(made);
                let shape = ColliderBuilder::new(it.shape.clone())
                    .position(pose(&it.sits()))
                    .mass_properties(it.mass())
                    .friction(it.grip)
                    .restitution(it.bounce)
                    .restitution_combine_rule(CoefficientCombineRule::Max)
                    .collision_groups(groups);
                (handle, colliders.insert_with_parent(shape, handle, &mut bodies))
            })
            .collect();
        let hinges: Vec<(usize, &Hinge, ImpulseJointHandle)> = load
            .hinges
            .iter()
            .enumerate()
            .filter_map(|(index, it)| it.as_ref().map(|it| (index, it)))
            .map(|(index, it)| (index, it, joints.insert(handles[it.on].0, handles[index].0, joint(it, bent(&from[it.on], &from[index]), Vec3::ZERO), true)))
            .collect();

        let mut made = Self { lays: vec![from.to_vec()], touches: Vec::new() };
        let (mut now, mut calm, mut loose) = (from.to_vec(), 0, usize::MAX);
        let each = load.bodies.iter().zip(from).zip(&handles);
        let speeds =
            each.map(|((it, own), (handle, _))| bodies.get(*handle).map_or(0.0, |body| back(body.linvel()).length() + it.swings(own.turn.inverse() * spin)));
        let mut fastest = speeds.fold(0.0, f32::max);
        let quiet = (QUIET / LOOK) as usize;
        while calm < quiet {
            let look = made.touches.len();
            ensure!((look as f32) * LOOK < ENDS, "it does not lie still within {ENDS} seconds");
            for ((it, own), (handle, _)) in load.bodies.iter().zip(&now).zip(&handles) {
                let way = bodies.get(*handle).map_or(Vec3::ZERO, |it| back(it.linvel())) * LOOK * 2.0;
                let (low, high) = it.bounds(own);
                cells.want(solids, low.min(low + way) - NEAR, high.max(high + way) + NEAR, &mut colliders);
            }
            let mut pressed = Vec::new();
            for _ in 0..STEPS {
                about.normalized_prediction_distance = (fastest * about.dt * FARTHER).max(AHEAD) / about.length_unit;
                for (index, hinge, handle) in &hinges {
                    let spin = |body: usize| bodies.get(handles[body].0).map_or(Vec3::ZERO, |it| back(it.angvel()));
                    let goes = now[hinge.on].turn.inverse() * (spin(*index) - spin(hinge.on)) * about.dt;
                    if let Some(it) = joints.get_mut(*handle, false) {
                        it.data = joint(hinge, bent(&now[hinge.on], &now[*index]), goes);
                    }
                }
                pipeline.step(
                    Vector::new(0.0, 0.0, -9.81),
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
                let since = pressed.len();
                for (index, (_, shape)) in handles.iter().enumerate() {
                    for pair in narrow.contact_pairs_with(*shape) {
                        pair.solver_manifolds().iter().for_each(|it| touches(index, &now[index], it, pair.collider1 == *shape, &mut pressed));
                    }
                }
                fastest = 0.0;
                for (index, (handle, _)) in handles.iter().enumerate() {
                    let Some(own) = bodies.get_mut(*handle) else { continue };
                    let (it, next) = (&load.bodies[index], lay(own.position()));
                    let (speed, spin) = (back(own.linvel()), back(own.angvel()));
                    ensure!(next.at.is_finite() && speed.is_finite() && spin.is_finite(), "it flies apart");
                    let (was, is) = (now[index].point(it.middle), next.point(it.middle));
                    let through = was != is && solids.ray(was, is).is_some();
                    ensure!(!through, "it goes through the ground at {is}, {:.2} s after it began", look as f32 * LOOK);
                    ensure!(is.z > from[0].at.z - DEEP, "there is no ground under it");
                    fastest = fastest.max(speed.length() + it.swings(next.turn.inverse() * spin));
                    // Whatever rolls slows down on every floor. Only its spin does, and the floor takes the speed out of it.
                    if pressed[since..].iter().any(|it: &Touch| it.body == index) && spin.length() > 1e-4 {
                        let thin = it.half.min_element();
                        let slows = ROLLS.max(9.81 * LEVER / thin) * (1.0 + MORE * (look as f32 * LOOK - TIRES).max(0.0));
                        // A third of what is taken out of its spin comes out of its speed.
                        let less = (1.0 - 3.0 * slows * about.dt / (spin.length() * thin).max(speed.length()).max(1e-4)).max(0.0);
                        own.set_angvel(vector(spin * less), false);
                    }
                    if look == (TIRES / LOOK) as usize {
                        own.set_angular_damping(it.settles * 6.0 + 4.0);
                    }
                    now[index] = next;
                }
            }
            // Until here this was how high the ground is.
            pressed.iter_mut().for_each(|it| it.over = now[it.body].point(it.on).dot(it.normal) - it.over);
            loose = if pressed.is_empty() { loose.saturating_add(1) } else { 0 };
            let lies = (loose as f32) * LOOK < LOOSE;
            calm = if fastest < CALM && lies { calm + 1 } else { 0 };
            made.lays.push(now.clone());
            made.touches.push(pressed);
            let (long, looks) = ((WHILE / LOOK) as usize, made.touches.len());
            let stays = |back: usize| load.apart(&now, &made.lays[looks - back]) < TREMBLES;
            if lies && looks > long && (0..=long).step_by(8).all(stays) {
                break;
            }
        }
        made.settle(load);
        Ok(made)
    }

    /// Ends at the first look from which it lies still, right where it lies.
    fn settle(&mut self, load: &Load) {
        let end = self.lays[self.lays.len() - 1].clone();
        let still = self.lays.iter().rposition(|it| load.apart(it, &end) > STILL).map_or(0, |it| it + 1);
        self.lays.truncate(still + 1);
        self.touches.truncate(still);
        // What it still would have moved is less than anybody sees, and goes into the looks right before.
        let row = self.lays[still].clone();
        let few = still.min(12);
        for back in 0..=few {
            let share = 1.0 - back as f32 / (few + 1) as f32;
            for (it, (from, to)) in self.lays[still - back].iter_mut().zip(row.iter().zip(&end)) {
                *it = if back == 0 {
                    *to
                } else {
                    Lay::new(it.at + (to.at - from.at) * share, (from.turn.slerp(to.turn, share) * from.turn.inverse() * it.turn).normalize())
                };
            }
        }
    }

    /// The first look in which it touches anything.
    pub fn lands(&self) -> usize {
        self.touches.iter().position(|it| !it.is_empty()).unwrap_or(self.touches.len())
    }

    pub fn end(&self) -> &[Lay] {
        &self.lays[self.lays.len() - 1]
    }
}
