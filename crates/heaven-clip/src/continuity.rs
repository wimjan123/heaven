//! A fast spin or a hard collision can change the velocity of a point on a body by
//! metres per picture. Check the actual integration steps behind all three
//! rendered poses. Never interpolate a path to justify a discontinuity.
use std::{collections::HashMap, fs, path::Path, sync::Arc};

use anyhow::{Result, ensure};
use glam::{Affine3A, Mat3, Vec3};
use serde::Deserialize;

/// Metres that a point of a thing may be off in one picture against how it was going, and that two shapes may lie apart when one takes over.
const JOLT: f32 = 0.09;
pub const LEAP: f32 = 0.25;
pub const TAKES_OVER: f32 = 0.035;

/// The two ends of a shape along its longest side, and a corner of it, so that a turn shows as well as a shift.
pub type Ends = [Vec3; 3];

fn apart(a: &Ends, b: &Ends) -> f32 {
    a.iter().zip(b).map(|(a, b)| a.distance(*b)).fold(0., f32::max)
}

/// The same for two shapes of one thing, of which one may lie the other way round in its file.
pub fn takes_over(a: &Ends, b: &Ends) -> f32 {
    let two = |x: usize, y: usize| a[0].distance(b[x]).max(a[1].distance(b[y]));
    two(0, 1).min(two(1, 0))
}

/// Distance from the predicted position and whether actual solver samples
/// prove that this apparent jump was continuous.
pub fn jolt(frame: usize, previous: Ends, now: Ends, last_step: Ends, step: Ends, paths: &[Arc<PathSamples>]) -> Option<(f32, bool)> {
    let far = apart(&step, &last_step);
    if far <= JOLT {
        return None;
    }
    let continuous = far > LEAP
        && paths.iter().any(|path| {
            let earlier = std::array::from_fn(|i| previous[i] - last_step[i]);
            path.follows(frame, [earlier, previous, now])
        });
    Some((far, continuous))
}

const PER_FRAME: usize = 8; // 240 Hz solver, 30 Hz scene

pub struct PathSamples {
    start: usize,
    poses: Vec<Affine3A>,
}

impl PathSamples {
    fn follows(&self, frame: usize, ends: [Ends; 3]) -> bool {
        let Some(first) = frame.checked_sub(self.start + 2) else { return false };
        let Some(samples) = self.poses.get(first * PER_FRAME..=(first + 2) * PER_FRAME) else { return false };
        let local = ends[0].map(|p| samples[0].inverse().transform_point3(p));
        let mut last = ends[0];
        let mut step = None;
        for (i, pose) in samples.iter().enumerate() {
            let at = local.map(|p| pose.transform_point3(p));
            // Millimetre agreement includes the mesh ends, not just its pivot.
            if i % PER_FRAME == 0 && apart(&at, &ends[i / PER_FRAME]) > 0.001 {
                return false;
            }
            if i > 0 {
                let delta = std::array::from_fn(|j| at[j] - last[j]);
                if apart(&at, &last) > LEAP || step.is_some_and(|v| apart(&delta, &v) > LEAP) {
                    return false;
                }
                step = Some(delta);
            }
            last = at;
        }
        true
    }
}

#[derive(Deserialize)]
struct Trace {
    start: usize,
    items: Vec<String>,
    file: String,
}

#[derive(Deserialize)]
struct Sources {
    #[serde(default)]
    substeps: Vec<Trace>,
}

pub fn read(folder: &Path) -> Result<HashMap<String, Vec<Arc<PathSamples>>>> {
    let source: Sources = serde_json::from_slice(&fs::read(folder.join("plan.json"))?)?;
    let mut paths = HashMap::<_, Vec<_>>::new();
    for row in source.substeps {
        let bytes = fs::read(folder.join(row.file))?;
        ensure!(bytes.len() % 48 == 0, "incomplete rigid body sample");
        let mut poses = Vec::new();
        for sample in bytes.chunks_exact(48) {
            let f = |i: usize| f32::from_le_bytes(sample[i * 4..i * 4 + 4].try_into().unwrap());
            let col = |i| Vec3::new(f(i), f(i + 4), f(i + 8));
            let axes = Mat3::from_cols(col(0), col(1), col(2));
            ensure!(col(3).is_finite() && (axes.transpose() * axes).abs_diff_eq(Mat3::IDENTITY, 1e-5) && axes.determinant() > 0., "invalid rigid body sample");
            poses.push(Affine3A::from_mat3_translation(axes, col(3)));
        }
        let path = Arc::new(PathSamples { start: row.start, poses });
        for name in row.items {
            paths.entry(name).or_default().push(path.clone());
        }
    }
    Ok(paths)
}

#[test]
fn a_collision_needs_a_continuous_path_matching_all_three_frames() {
    let mut path = PathSamples { start: 5, poses: (0..=16).map(|i| Affine3A::from_translation(Vec3::Y * (i.min(8) as f32 * 0.07))).collect() };
    let ends = [0, 8, 16].map(|i| [Vec3::ZERO, Vec3::X, Vec3::Y].map(|v| path.poses[i].transform_point3(v)));
    assert!(path.follows(7, ends));
    let before = std::array::from_fn(|i| ends[1][i] - ends[0][i]);
    let still = [Vec3::ZERO; 3];
    assert!(jolt(7, ends[1], ends[2], before, still, &[]).is_some_and(|(_, continuous)| !continuous));
    assert!(jolt(7, ends[1], ends[2], before, still, &[Arc::new(PathSamples { start: 5, poses: path.poses.clone() })]).unwrap().1);
    assert!(!path.follows(6, ends));
    let mut wrong = ends;
    wrong[1][1].x += 0.05;
    assert!(!path.follows(7, wrong));
    path.poses[3] = Affine3A::IDENTITY;
    path.poses[4] = Affine3A::from_translation(Vec3::Y * 0.5);
    assert!(!path.follows(7, ends));
}
