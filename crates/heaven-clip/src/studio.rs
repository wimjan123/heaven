//! Motion Studio grading gate for evaluating and comparing imported motion clips.
//!
//! Imports external `.bvh`, `.glb`/`.gltf`, or `.heav` clips onto a target [`Human`], evaluates
//! kinematic and inverse-dynamics telemetry via [`measure_with_mass`], and produces deterministic
//! JSON-serializable pass/fail scorecards and raw-vs-tracked comparisons.

use std::{fmt, path::Path};

use anyhow::{Context, Result, bail, ensure};
use heaven_anim::{BodyMass, Human, Report, Roles, Skeleton, Take, measure_with_mass, repair, retarget};
use heaven_asset::pack;
use serde::{Deserialize, Serialize};

use crate::{Controls, Inputs, People, Source, read};

/// Biomechanical pass/fail thresholds enforced by [`grade_take`].
///
/// The [`Default`] values are an uncalibrated starting baseline suited to grounded stance and
/// lift motions where feet carry the body. Dynamic single-support walks and motions supported
/// by furniture or carried props are not yet calibrated here because [`measure_with_mass`] only
/// models floor-foot contacts; prefer [`compare_takes`] deltas when grading those clips.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradeThresholds {
    /// Maximum worst-case planted foot slide, in millimetres.
    pub max_slide_mm: f32,
    /// Maximum ground penetration by feet, knees, or hands, in millimetres.
    pub max_below_mm: f32,
    /// Maximum joint-limit excess beyond anatomical reach, in degrees.
    pub max_beyond_deg: f32,
    /// Maximum 30 Hz velocity jolt at any tracked joint, in centimetres.
    pub max_jolt_cm: f32,
    /// Maximum worst-case unexplained ghost force at the hips, in newtons.
    pub max_ghost_force_n: f32,
    /// Maximum unexplained ghost torque about the hips, in newton metres.
    pub max_ghost_torque_nm: f32,
    /// Maximum Zero-Moment Point distance outside the support polygon, in millimetres.
    pub max_zmp_out_mm: f32,
}

impl Default for GradeThresholds {
    fn default() -> Self {
        Self {
            max_slide_mm: 15.0,
            max_below_mm: 5.0,
            max_beyond_deg: 5.0,
            max_jolt_cm: 12.0,
            max_ghost_force_n: 75.0,
            max_ghost_torque_nm: 40.0,
            max_zmp_out_mm: 30.0,
        }
    }
}

/// JSON-serializable snapshot of a [`heaven_anim::Report`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GradeMetrics {
    pub slide_median_mm: f32,
    pub slide_worst_mm: f32,
    pub slide_worst_s: f32,
    pub below_mm: f32,
    pub beyond_deg: f32,
    pub beyond_joint: String,
    pub jolt_cm: f32,
    pub jolt_joint: String,
    pub jolt_at_s: f32,
    pub ghost_force_median_n: f32,
    pub ghost_force_worst_n: f32,
    pub ghost_at_s: f32,
    pub ghost_torque_nm: f32,
    pub zmp_out_mm: f32,
    pub summary: String,
}

impl From<Report> for GradeMetrics {
    fn from(report: Report) -> Self {
        Self::from(&report)
    }
}

impl From<&Report> for GradeMetrics {
    fn from(report: &Report) -> Self {
        Self {
            slide_median_mm: report.slide[0],
            slide_worst_mm: report.slide[1],
            slide_worst_s: report.slid,
            below_mm: report.below,
            beyond_deg: report.beyond.0,
            beyond_joint: report.beyond.1.to_owned(),
            jolt_cm: report.jump.0,
            jolt_joint: report.jump.1.to_owned(),
            jolt_at_s: report.jump.2,
            ghost_force_median_n: report.ghost_force[0],
            ghost_force_worst_n: report.ghost_force[1],
            ghost_at_s: report.ghost_at,
            ghost_torque_nm: report.ghost_torque,
            zmp_out_mm: report.zmp_out,
            summary: report.to_string(),
        }
    }
}

/// Pass/fail scorecard for a single take against [`GradeThresholds`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grade {
    pub passed: bool,
    pub reasons: Vec<String>,
    pub report: GradeMetrics,
}

impl fmt::Display for Grade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = if self.passed { "PASS" } else { "FAIL" };
        writeln!(f, "Grade: {status}")?;
        writeln!(f, "  Metrics: {}", self.report.summary)?;
        for reason in &self.reasons {
            writeln!(f, "  - {reason}")?;
        }
        Ok(())
    }
}

/// Side-by-side grading comparison between a raw clip and a physics-tracked clip.
///
/// Delta fields are computed as `tracked - raw`, so negative values indicate error reduction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub raw: Grade,
    pub tracked: Grade,
    pub delta_slide_mm: f32,
    pub delta_below_mm: f32,
    pub delta_jolt_cm: f32,
    pub delta_ghost_force_n: f32,
    pub delta_ghost_torque_nm: f32,
    pub delta_zmp_out_mm: f32,
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let raw_status = if self.raw.passed { "PASS" } else { "FAIL" };
        let tracked_status = if self.tracked.passed { "PASS" } else { "FAIL" };
        writeln!(f, "Motion Studio Comparison  (raw: {raw_status} -> tracked: {tracked_status})")?;
        writeln!(f, "{:<22} {:>12} {:>12} {:>12}", "Metric", "Raw", "Tracked", "Delta")?;
        writeln!(f, "{:-<62}", "")?;
        writeln!(
            f,
            "{:<22} {:>9.1} mm {:>9.1} mm {:>+9.1} mm",
            "Foot slide (worst)", self.raw.report.slide_worst_mm, self.tracked.report.slide_worst_mm, self.delta_slide_mm
        )?;
        writeln!(
            f,
            "{:<22} {:>9.1} mm {:>9.1} mm {:>+9.1} mm",
            "Ground penetration", self.raw.report.below_mm, self.tracked.report.below_mm, self.delta_below_mm
        )?;
        writeln!(
            f,
            "{:<22} {:>8.1} deg {:>8.1} deg {:>+8.1} deg",
            "Joint limit excess",
            self.raw.report.beyond_deg,
            self.tracked.report.beyond_deg,
            self.tracked.report.beyond_deg - self.raw.report.beyond_deg
        )?;
        writeln!(f, "{:<22} {:>9.1} cm {:>9.1} cm {:>+9.1} cm", "Peak 30 Hz jolt", self.raw.report.jolt_cm, self.tracked.report.jolt_cm, self.delta_jolt_cm)?;
        writeln!(
            f,
            "{:<22} {:>10.1} N {:>10.1} N {:>+10.1} N",
            "Ghost force (worst)", self.raw.report.ghost_force_worst_n, self.tracked.report.ghost_force_worst_n, self.delta_ghost_force_n
        )?;
        writeln!(
            f,
            "{:<22} {:>9.1} Nm {:>9.1} Nm {:>+9.1} Nm",
            "Ghost torque (max)", self.raw.report.ghost_torque_nm, self.tracked.report.ghost_torque_nm, self.delta_ghost_torque_nm
        )?;
        writeln!(
            f,
            "{:<22} {:>9.1} mm {:>9.1} mm {:>+9.1} mm",
            "ZMP outside (max)", self.raw.report.zmp_out_mm, self.tracked.report.zmp_out_mm, self.delta_zmp_out_mm
        )?;
        if !self.raw.reasons.is_empty() {
            writeln!(f, "Raw failures:")?;
            for reason in &self.raw.reasons {
                writeln!(f, "  - {reason}")?;
            }
        }
        if !self.tracked.reasons.is_empty() {
            writeln!(f, "Tracked failures:")?;
            for reason in &self.tracked.reasons {
                writeln!(f, "  - {reason}")?;
            }
        }
        Ok(())
    }
}

/// Evaluate a take with [`measure_with_mass`] and check every metric against `thresholds`.
///
/// If `take.touches` is empty on a non-empty take, stance contacts are inferred on a temporary
/// copy so foot sliding and ground support are measured consistently.
#[must_use]
pub fn grade_take(take: &Take, human: &Human, body: &BodyMass, thresholds: &GradeThresholds) -> Grade {
    let inferred = (take.touches.is_empty() && !take.poses.is_empty()).then(|| {
        let mut copy = take.clone();
        repair::find_touches(&mut copy, human);
        copy
    });
    let measured = inferred.as_ref().unwrap_or(take);
    let report = measure_with_mass(measured, human, body);
    let metrics = GradeMetrics::from(&report);
    let mut reasons = Vec::new();

    if !(metrics.slide_worst_mm <= thresholds.max_slide_mm) {
        reasons.push(format!("foot slide {:.1} mm at {:.2} s exceeds {:.1} mm limit", metrics.slide_worst_mm, metrics.slide_worst_s, thresholds.max_slide_mm));
    }
    if !(metrics.below_mm <= thresholds.max_below_mm) {
        reasons.push(format!("ground penetration {:.1} mm exceeds {:.1} mm limit", metrics.below_mm, thresholds.max_below_mm));
    }
    if !(metrics.beyond_deg <= thresholds.max_beyond_deg) {
        let joint = if metrics.beyond_joint.is_empty() { "joint" } else { metrics.beyond_joint.as_str() };
        reasons.push(format!("{joint} exceeds limit by {:.1} deg (max {:.1} deg)", metrics.beyond_deg, thresholds.max_beyond_deg));
    }
    if !(metrics.jolt_cm <= thresholds.max_jolt_cm) {
        let joint = if metrics.jolt_joint.is_empty() { "joint" } else { metrics.jolt_joint.as_str() };
        reasons.push(format!("jolt {:.1} cm on {joint} at {:.2} s exceeds {:.1} cm limit", metrics.jolt_cm, metrics.jolt_at_s, thresholds.max_jolt_cm));
    }
    if !(metrics.ghost_force_worst_n <= thresholds.max_ghost_force_n) {
        reasons.push(format!(
            "ghost force {:.1} N at {:.2} s exceeds {:.1} N limit",
            metrics.ghost_force_worst_n, metrics.ghost_at_s, thresholds.max_ghost_force_n
        ));
    }
    if !(metrics.ghost_torque_nm <= thresholds.max_ghost_torque_nm) {
        reasons.push(format!("ghost torque {:.1} Nm exceeds {:.1} Nm limit", metrics.ghost_torque_nm, thresholds.max_ghost_torque_nm));
    }
    if !(metrics.zmp_out_mm <= thresholds.max_zmp_out_mm) {
        reasons.push(format!("ZMP {:.1} mm outside support exceeds {:.1} mm limit", metrics.zmp_out_mm, thresholds.max_zmp_out_mm));
    }

    Grade { passed: reasons.is_empty(), reasons, report: metrics }
}

/// Grade a raw take and a physics-tracked take on the same body and compute signed metric deltas.
#[must_use]
pub fn compare_takes(raw: &Take, tracked: &Take, human: &Human, body: &BodyMass, thresholds: &GradeThresholds) -> Comparison {
    let raw_grade = grade_take(raw, human, body, thresholds);
    let tracked_grade = grade_take(tracked, human, body, thresholds);
    let delta_slide_mm = tracked_grade.report.slide_worst_mm - raw_grade.report.slide_worst_mm;
    let delta_below_mm = tracked_grade.report.below_mm - raw_grade.report.below_mm;
    let delta_jolt_cm = tracked_grade.report.jolt_cm - raw_grade.report.jolt_cm;
    let delta_ghost_force_n = tracked_grade.report.ghost_force_worst_n - raw_grade.report.ghost_force_worst_n;
    let delta_ghost_torque_nm = tracked_grade.report.ghost_torque_nm - raw_grade.report.ghost_torque_nm;
    let delta_zmp_out_mm = tracked_grade.report.zmp_out_mm - raw_grade.report.zmp_out_mm;
    Comparison {
        raw: raw_grade,
        tracked: tracked_grade,
        delta_slide_mm,
        delta_below_mm,
        delta_jolt_cm,
        delta_ghost_force_n,
        delta_ghost_torque_nm,
        delta_zmp_out_mm,
    }
}

#[derive(Default)]
struct Standalone {
    inputs: Inputs,
}

impl People for Standalone {
    fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    fn bones(&self, who: &str) -> Result<Vec<pack::Bone>> {
        bail!("external character skeleton `{who}` is unavailable in studio::import_clip")
    }

    fn lift(&self, _: &str) -> f32 {
        0.0
    }

    fn eyes(&self, _: &str) -> heaven_anim::walk::Eyes {
        heaven_anim::walk::Eyes::default()
    }

    fn trunk(&self, _: &str) -> Option<heaven_anim::repair::Trunk> {
        None
    }

    fn unreal(&self, name: &str) -> Result<Take> {
        bail!("external Unreal clip `{name}` is unavailable in studio::import_clip")
    }
}

fn same_skeleton(a: &Skeleton, b: &Skeleton) -> bool {
    a.names() == b.names()
        && a.rest().bones().iter().zip(b.rest().bones()).all(|(left, right)| left.at.distance(right.at) < 1e-5 && left.turn.angle_between(right.turn) < 1e-3)
}

/// Import a `.bvh`, `.glb`/`.gltf`, or `.heav` motion clip onto `human`.
///
/// External skeletons are mapped via [`Roles::of`], stood upright with [`retarget::stand_up`], and
/// retargeted with [`retarget::retarget`]. When `repair_feet` is `true`, [`repair::ground`],
/// [`repair::find_touches`], and [`repair::plant`] are applied; otherwise touches are inferred if
/// absent without modifying the underlying motion so raw errors remain visible to [`grade_take`].
pub fn import_clip(path: &Path, human: &Human, repair_feet: bool) -> Result<Take> {
    let people = Standalone::default();
    let source = read(path, None, None, &Controls::default(), &people)?;
    let mut source = match source {
        Source::Body(take) | Source::Seen(take) => take,
        Source::Walk(_) => bail!("{} is a walk parameter file, not a body clip take", path.display()),
        Source::Face { .. } => bail!("{} is a face-only recording with no body skeleton", path.display()),
    };
    ensure!(!source.poses.is_empty(), "{} contains no poses", path.display());

    let mut take = if same_skeleton(&source.skeleton, &human.skeleton) {
        source
    } else {
        let roles = Roles::of(&source.skeleton).with_context(|| format!("mapping skeleton roles for {}", path.display()))?;
        retarget::stand_up(&mut source, &roles).with_context(|| format!("standing up rest pose for {}", path.display()))?;
        retarget::retarget(&source, &roles, human)
    };

    if repair_feet {
        repair::ground(&mut take, human);
        repair::find_touches(&mut take, human);
        repair::plant(&mut take, human);
    } else if take.touches.is_empty() {
        repair::find_touches(&mut take, human);
    }

    Ok(take)
}
