//! Soft-ground planting stability and thin penetrators (pointed tips, blades, brakes).

use glam::Vec3;

use crate::{About, Lay};

/// Properties of a deformable ground layer (mirrors `Soft.json` entries).
#[derive(Clone, Debug, PartialEq)]
pub struct SoftGround {
    pub kind: String,
    pub sinks: f32,
    pub deepest: f32,
    /// Effective lateral bearing strength (Pa) resisting tipping of a slender planted shaft.
    pub lateral_pa: f32,
}

impl SoftGround {
    pub fn of(kind: &str, sinks: f32, deepest: f32) -> Self {
        let lateral_pa = match kind.trim().to_ascii_lowercase().as_str() {
            "packed_snow" => 18_000.0,
            "powder_snow" => 4_000.0,
            "sand" => 14_000.0,
            "mud" => 5_000.0,
            "cushion" => 2_500.0,
            _ => 6_000.0,
        };
        Self { kind: kind.to_owned(), sinks: sinks.max(0.0), deepest: deepest.max(0.0), lateral_pa }
    }
}

/// A thin part on a prop that may sink into soft ground (a pointed tip or a narrow metal blade).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Penetrator {
    /// Endpoint that enters the ground, on the prop's local axes.
    pub tip: Vec3,
    /// Unit axis pointing from `tip` back into the prop body.
    pub axis: Vec3,
    /// Half-width / shaft radius in metres.
    pub radius: f32,
    /// Maximum length along `axis` that counts as the penetrator, in metres.
    pub length: f32,
    /// Extra bite beyond `soft.deepest` allowed for thin rigid blades on packed ground, in metres.
    pub extra_bite: f32,
}

impl Penetrator {
    /// Whether `local_point` lies inside this penetrator volume (within `margin` metres).
    pub fn contains(&self, local_point: Vec3, margin: f32) -> bool {
        let axis = self.axis.normalize_or(Vec3::Z);
        let rel = local_point - self.tip;
        let along = rel.dot(axis);
        if along < -margin || along > self.length + margin {
            return false;
        }
        let radial = (rel - axis * along).length();
        radial <= self.radius + margin
    }
}

/// Why a planted prop cannot stay upright in soft ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlantFault {
    NotEmbedded,
    TooDeep,
    TooShallow,
    TipsOver,
}

/// Outcome of testing whether a slender prop can stand planted in soft ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlantVerdict {
    Stable { depth: f32, margin: f32 },
    Unstable { depth: f32, max_depth: f32, min_depth: f32, torque: f32, resistance: f32, reason: PlantFault },
}

impl PlantVerdict {
    pub fn is_stable(&self) -> bool {
        matches!(self, Self::Stable { .. })
    }
}

/// Perturbation angle (radians) added to tilt so knife-edge vertical balancing cannot pass on thin ground.
const PERTURB_RAD: f32 = 4.0 * std::f32::consts::PI / 180.0;
const DEPTH_SLACK: f32 = 0.005;

/// Evaluates whether a prop planted via `penetrators` stays upright in `soft` ground at `ground_z`.
pub fn check_plant(about: &About, lay: &Lay, penetrators: &[Penetrator], ground_z: f32, ground_normal: Vec3, soft: &SoftGround) -> PlantVerdict {
    let normal = ground_normal.normalize_or(Vec3::Z);
    let best = penetrators
        .iter()
        .map(|p| {
            let world_tip = lay.point(p.tip);
            let depth = (ground_z - world_tip.z) * normal.z.max(0.2);
            (p, world_tip, depth)
        })
        .max_by(|a, b| a.2.total_cmp(&b.2));

    let Some((pen, world_tip, depth)) = best else {
        return PlantVerdict::Unstable { depth: 0.0, max_depth: soft.deepest, min_depth: 0.0, torque: 0.0, resistance: 0.0, reason: PlantFault::NotEmbedded };
    };

    if depth <= 0.002 {
        return PlantVerdict::Unstable { depth, max_depth: soft.deepest, min_depth: 0.03, torque: 0.0, resistance: 0.0, reason: PlantFault::NotEmbedded };
    }

    let heart = lay.point(about.heart);
    let pivot = world_tip + Vec3::Z * depth.max(0.0);
    let lever = heart - pivot;
    let height = lever.z.max(0.05);
    let min_depth = (height * 0.14).clamp(0.03, 0.14);

    if depth > soft.deepest + DEPTH_SLACK || depth > pen.length + DEPTH_SLACK {
        return PlantVerdict::Unstable { depth, max_depth: soft.deepest.min(pen.length), min_depth, torque: 0.0, resistance: 0.0, reason: PlantFault::TooDeep };
    }

    if depth < min_depth {
        return PlantVerdict::Unstable { depth, max_depth: soft.deepest, min_depth, torque: 0.0, resistance: 0.0, reason: PlantFault::TooShallow };
    }

    let horiz = lever.truncate().length();
    let tilt = horiz.atan2(height) + PERTURB_RAD;
    let torque = about.weight * 9.81 * lever.length() * tilt.sin();
    let width = (2.0 * pen.radius).max(0.012);
    let resistance = 1.5 * soft.lateral_pa * width * depth * depth;

    if resistance >= torque {
        PlantVerdict::Stable { depth, margin: resistance - torque }
    } else {
        PlantVerdict::Unstable { depth, max_depth: soft.deepest, min_depth, torque, resistance, reason: PlantFault::TipsOver }
    }
}

/// Allowed penetration below the surface for a single local point on a resting prop.
pub fn allowed_soft_depth(local_point: Vec3, penetrators: &[Penetrator], soft: &SoftGround) -> f32 {
    for pen in penetrators {
        if pen.contains(local_point, 0.01) {
            return (soft.deepest + pen.extra_bite).min(pen.length + soft.deepest);
        }
    }
    soft.deepest
}
