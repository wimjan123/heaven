//! Simple shapes around things.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_asset::{Prop, prop::Hull};
use rapier3d::parry::{mass_properties::MassProperties, shape::SharedShape};

use crate::Lay;

/// Nothing of a prop is thinner than twice this, in metres.
const LEAST: f32 = 0.0005;
/// Two points of a hull nearer than this share of its size are the same one.
const SAME: f32 = 1e-5;
/// Corners of what is round, for whoever wants to know where it touches.
const ROUND: usize = 32;

/// What a thing is, for whoever only throws it around.
#[derive(Clone)]
pub struct About {
    pub weight: f32,
    pub grip: f32,
    pub bounce: f32,
    /// How soon it stops rolling and tumbling, a second.
    pub settles: f32,
    /// The middle of the box around it, on its own axes.
    pub middle: Vec3,
    /// Half of the size of that box.
    pub half: Vec3,
    pub(crate) shape: SharedShape,
    /// From the axes of the shape to those of the thing.
    pub(crate) turn: Quat,
    /// Where its weight is, on its own axes.
    pub heart: Vec3,
    /// The parts without dents that it is made of, on its own axes.
    pub(crate) forms: Vec<Form>,
}

/// The outside of one part without dents, for whoever wants to know which piece of it touches something.
#[derive(Clone, Debug)]
pub(crate) enum Form {
    /// Corners, and the edges between them.
    Corners(Vec<Vec3>, Vec<[u32; 2]>),
    /// Two balls with everything between them.
    Pill(Vec3, Vec3, f32),
}

impl Form {
    fn moved(self, by: &Lay) -> Self {
        match self {
            Self::Corners(points, edges) => Self::Corners(points.into_iter().map(|it| by.point(it)).collect(), edges),
            Self::Pill(a, b, radius) => Self::Pill(by.point(a), by.point(b), radius),
        }
    }

    /// The box around it.
    fn bounds(&self) -> (Vec3, Vec3) {
        match self {
            Self::Corners(points, _) => points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(*it), high.max(*it))),
            Self::Pill(a, b, radius) => (a.min(*b) - *radius, a.max(*b) + *radius),
        }
    }
}

impl std::fmt::Debug for About {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "{} kg of {:?}", self.weight, self.half * 2.0)
    }
}

pub(crate) fn vector(it: Vec3) -> rapier3d::math::Vector {
    it.to_array().into()
}

pub(crate) fn back(it: rapier3d::math::Vector) -> Vec3 {
    it.to_array().into()
}

pub(crate) fn pose(lay: &Lay) -> rapier3d::math::Pose {
    rapier3d::math::Pose::from_parts(vector(lay.at), rapier3d::math::Rotation::from_array(lay.turn.to_array()))
}

pub(crate) fn lay(pose: &rapier3d::math::Pose) -> Lay {
    Lay { at: back(pose.translation), turn: Quat::from_array(pose.rotation.to_array()) }
}

/// So many points spread evenly over a ball.
fn ways(count: usize) -> impl Iterator<Item = Vec3> {
    (0..count).map(move |index| {
        let high = 1.0 - (2.0 * index as f32 + 1.0) / count as f32;
        let (turn, wide) = (index as f32 * PI * (3.0 - 5f32.sqrt()), (1.0 - high * high).sqrt());
        Vec3::new(turn.cos() * wide, turn.sin() * wide, high)
    })
}

/// The furthest points each way are enough, and keep a bush from having thousands of corners.
fn furthest(points: &[Vec3]) -> Vec<Vec3> {
    // Something flat may have a corner that no way in the list sees. These four always give it its height.
    let mut kept: Vec<Vec3> = Hull::corners(points).map_or(Vec::new(), Vec::from);
    let (low, high) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(*it), high.max(*it)));
    let near = low.distance(high) * SAME;
    for way in ways(64) {
        let Some(at) = points.iter().max_by(|a, b| a.dot(way).total_cmp(&b.dot(way))) else { continue };
        if kept.iter().all(|it| it.distance(*at) > near) {
            kept.push(*at);
        }
    }
    kept
}

/// A block between eight corners.
fn block(half: Vec3) -> Form {
    let corner =
        |it: u32| Vec3::new(if it & 1 > 0 { half.x } else { -half.x }, if it & 2 > 0 { half.y } else { -half.y }, if it & 4 > 0 { half.z } else { -half.z });
    let edges = (0..8u32).flat_map(|it| [1, 2, 4].into_iter().filter(move |bit| it & bit == 0).map(move |bit| [it, it | bit])).collect();
    Form::Corners((0..8).map(corner).collect(), edges)
}

/// A shape of the physics on its own axes with how it is turned, and its outside. Nothing is thinner than twice [`LEAST`].
fn made(hull: &Hull) -> Result<(SharedShape, Quat, Form)> {
    let upright = Quat::from_rotation_x(FRAC_PI_2);
    Ok(match hull {
        Hull::Box(half) => {
            let half = half.max(Vec3::splat(LEAST));
            (SharedShape::cuboid(half.x, half.y, half.z), Quat::IDENTITY, block(half))
        }
        // Its shape stands along Y there.
        Hull::Round(radius, half) => {
            let (radius, half) = (radius.max(LEAST), half.max(LEAST));
            let ring = |high: f32| {
                (0..ROUND).map(move |it| {
                    let (sin, cos) = (it as f32 * TAU / ROUND as f32).sin_cos();
                    Vec3::new(radius * cos, radius * sin, high)
                })
            };
            let many = ROUND as u32;
            let edges = (0..many).flat_map(|it| [[it, (it + 1) % many], [many + it, many + (it + 1) % many], [it, many + it]]).collect();
            (SharedShape::cylinder(half, radius), upright, Form::Corners(ring(-half).chain(ring(half)).collect(), edges))
        }
        Hull::Pill(radius, half) => {
            let radius = radius.max(LEAST);
            (SharedShape::capsule_y(*half, radius), upright, Form::Pill(Vec3::NEG_Z * *half, Vec3::Z * *half, radius))
        }
        Hull::Ball(radius) => (SharedShape::ball(*radius), Quat::IDENTITY, Form::Pill(Vec3::ZERO, Vec3::ZERO, *radius)),
        Hull::Tight(points) => {
            let kept: Vec<_> = furthest(points).into_iter().map(vector).collect();
            let shape = SharedShape::convex_hull(&kept).context("its points make no shape")?;
            let form = {
                let own = shape.as_convex_polyhedron().context("its points make no shape")?;
                Form::Corners(own.points().iter().map(|it| back(*it)).collect(), own.edges().iter().map(|it| it.vertices).collect())
            };
            (shape, Quat::IDENTITY, form)
        }
    })
}

impl About {
    /// Every shape of a prop as one stiff thing, with its joints at these values, by `JointId::index`. They stand still there.
    pub fn posed(prop: &Prop, joints: &[f32]) -> Result<Self> {
        let many = prop.joints().len();
        ensure!(joints.len() == many && joints.iter().all(|it| it.is_finite()), "it has {many} joints, and there are {} values", joints.len());
        let on = |id| {
            let (at, turn) = prop.part(joints, id);
            Lay::new(at, turn)
        };
        let solids: Vec<(&Hull, Lay)> = prop.solids().iter().map(|(it, id)| (&it.hull, Lay::new(it.at, it.turn).within(&on(*id)))).collect();
        Self::together(&solids, prop.weight(), prop.feel(), prop.middle())
    }

    /// Builds a rigid body from explicit hulls, weight, `[grip, bounce, settles]` and optional centre of mass.
    pub fn from_hulls(solids: &[(&Hull, Lay)], weight: f32, feel: [f32; 3], heart: Option<Vec3>) -> Result<Self> {
        ensure!(weight > 0.0 && weight.is_finite(), "weight must be positive");
        ensure!(
            feel.iter().all(|v| v.is_finite()) && feel[0] >= 0.0 && (0.0..=1.0).contains(&feel[1]) && feel[2] >= 0.0,
            "feel [grip, bounce, settles] out of range: {feel:?}"
        );
        if let Some(h) = heart {
            ensure!(h.is_finite(), "centre of mass must be finite");
        }
        for (hull, lay) in solids {
            ensure!(lay.at.is_finite() && lay.turn.is_finite() && lay.turn.is_normalized(), "hull transform must be finite and normalized");
            match hull {
                Hull::Box(half) => ensure!(half.is_finite() && half.min_element() > 0.0, "box half-extents must be positive and finite"),
                Hull::Round(r, h) => ensure!(r.is_finite() && h.is_finite() && *r > 0.0 && *h > 0.0, "cylinder dimensions must be positive and finite"),
                Hull::Pill(r, h) => ensure!(r.is_finite() && h.is_finite() && *r > 0.0 && *h >= 0.0, "capsule dimensions must be valid and finite"),
                Hull::Ball(r) => ensure!(r.is_finite() && *r > 0.0, "ball radius must be positive and finite"),
                Hull::Tight(pts) => ensure!(!pts.is_empty() && pts.iter().all(|p| p.is_finite()), "convex hull points must be non-empty and finite"),
            }
        }
        let built = Self::together(solids, weight, feel, Vec3::ZERO)?;
        let heart = heart.unwrap_or(built.middle);
        Ok(Self { heart, ..built })
    }

    /// Derives a rigid body automatically from raw mesh vertices, falling back to a box when the mesh is flat.
    pub fn from_points(points: &[Vec3], weight: f32, feel: [f32; 3], heart: Option<Vec3>) -> Result<Self> {
        ensure!(weight > 0.0 && weight.is_finite(), "weight must be positive");
        ensure!(
            feel.iter().all(|v| v.is_finite()) && feel[0] >= 0.0 && (0.0..=1.0).contains(&feel[1]) && feel[2] >= 0.0,
            "feel [grip, bounce, settles] out of range: {feel:?}"
        );
        if let Some(h) = heart {
            ensure!(h.is_finite(), "centre of mass must be finite");
        }
        let valid: Vec<Vec3> = points.iter().copied().filter(|it| it.is_finite()).collect();
        ensure!(!valid.is_empty(), "mesh needs finite vertices");
        let (low, high) = valid.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), it| (lo.min(*it), hi.max(*it)));
        let middle = (low + high) * 0.5;
        let half = ((high - low) * 0.5).max(Vec3::splat(LEAST));
        let (hull, lay) = if Hull::corners(&valid).is_some() {
            (Hull::Tight(valid), Lay::new(Vec3::ZERO, Quat::IDENTITY))
        } else {
            (Hull::Box(half), Lay::new(middle, Quat::IDENTITY))
        };
        let built = Self::together(&[(&hull, lay)], weight, feel, middle)?;
        let heart = heart.unwrap_or(built.middle);
        Ok(Self { heart, ..built })
    }

    /// World-space sample points covering the outer boundary of every sub-shape.
    pub fn vertices(&self, lay: &Lay) -> Vec<Vec3> {
        let mut out = Vec::new();
        for form in &self.forms {
            match form {
                Form::Corners(points, _) => out.extend(points.iter().map(|it| lay.point(*it))),
                Form::Pill(a, b, radius) => {
                    let (wa, wb) = (lay.point(*a), lay.point(*b));
                    for dir in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
                        out.push(wa + dir * *radius);
                        if wa != wb {
                            out.push(wb + dir * *radius);
                        }
                    }
                }
            }
        }
        out
    }

    /// Lowest Z coordinate of the body in world space.
    pub fn lowest_z(&self, lay: &Lay) -> f32 {
        self.vertices(lay).into_iter().map(|it| it.z).fold(f32::INFINITY, f32::min)
    }

    /// Several shapes as one, with its weight in one place.
    pub(crate) fn together(solids: &[(&Hull, Lay)], weight: f32, [grip, bounce, settles]: [f32; 3], heart: Vec3) -> Result<Self> {
        let (mut parts, mut forms) = (Vec::new(), Vec::new());
        for (hull, at) in solids {
            let (shape, turn, form) = made(hull)?;
            parts.push((Lay::new(at.at, at.turn * turn), shape));
            forms.push(form.moved(at));
        }
        let (low, high) = forms.iter().map(Form::bounds).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(it.0), high.max(it.1)));
        ensure!(low.is_finite() && high.is_finite(), "it needs a shape");
        let (middle, half) = ((low + high) / 2.0, (high - low) / 2.0);
        let (shape, turn) = if let [(at, shape)] = &parts[..]
            && at.at.distance(middle) < 1e-6
        {
            (shape.clone(), at.turn)
        } else {
            (SharedShape::compound(parts.into_iter().map(|(at, it)| (pose(&Lay::new(at.at - middle, at.turn)), it)).collect()), Quat::IDENTITY)
        };
        Ok(Self { weight, grip, bounce, settles, middle, half, shape, turn, heart, forms })
    }

    /// Where the shape of the physics is on the axes of the thing.
    pub(crate) fn sits(&self) -> Lay {
        Lay::new(self.middle, self.turn)
    }

    /// Its weight and how that is spread, on the axes of its shape.
    pub(crate) fn mass(&self) -> MassProperties {
        let mut all = self.shape.mass_properties(1.0);
        all.set_mass(self.weight, true);
        all.local_com = vector(self.turn.inverse() * (self.heart - self.middle));
        all
    }

    /// How far a corner of the box around it goes at the most when it turns like that around its middle, by a turn on its own axes. The same
    /// goes for a spin and a speed.
    pub(crate) fn swings(&self, turn: Vec3) -> f32 {
        let Vec3 { x, y, z } = self.half;
        [Vec3::new(x, y, z), Vec3::new(-x, y, z), Vec3::new(x, -y, z), Vec3::new(x, y, -z)].into_iter().map(|it| turn.cross(it).length()).fold(0.0, f32::max)
    }

    /// The lowest and highest corner of the box around it.
    pub fn bounds(&self, lay: &Lay) -> (Vec3, Vec3) {
        let axes = glam::Mat3::from_quat(lay.turn);
        let by = (axes.x_axis * self.half.x).abs() + (axes.y_axis * self.half.y).abs() + (axes.z_axis * self.half.z).abs();
        let middle = lay.point(self.middle);
        (middle - by, middle + by)
    }
}
