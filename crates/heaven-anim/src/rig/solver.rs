use std::f32::consts::{PI, TAU};

use anyhow::{Result, ensure};
use heaven_asset::pack::{self, Kernel, Metric};

/// The most bones one solver looks at. A neck has three.
const WIDEST: usize = 8;

/// Says how much of each known pose somebody is in, from the turns of a few bones. Between the known poses the weights go over
/// into each other, and on a known pose only that one counts.
///
/// An arc cosine near one loses half of its digits, and a weight just under the threshold counts as nothing. So this works in
/// the precision and the order of Epic's own solver. A better one would switch a muscle on where Unreal leaves it off.
pub struct Solver {
    asks: pack::Solver,
    /// The known poses as the metric sees them.
    targets: Vec<[f32; 4]>,
    /// Quaternions for each target.
    width: usize,
    /// What the closeness to all targets says about each of them, row after row.
    inverse: Vec<f32>,
    gives: Vec<u16>,
}

impl Solver {
    pub fn new(asks: &pack::Solver) -> Result<Self> {
        let width = asks.inputs.len() / 4;
        ensure!((1..=WIDEST).contains(&width) && asks.inputs.len() % 4 == 0 && asks.radius > 0.0, "a solver looks at {} numbers", asks.inputs.len());
        ensure!(asks.targets.iter().all(|target| target.turns.len() == asks.inputs.len()), "a pose of a solver is incomplete");
        let targets = asks.targets.iter().flat_map(|target| target.turns.as_chunks::<4>().0).map(|turn| seen(asks.metric, *turn)).collect();
        let mut gives: Vec<_> = asks.targets.iter().flat_map(|target| target.gives.iter().map(|give| give.0)).collect();
        gives.sort_unstable();
        gives.dedup();
        let mut made = Self { asks: asks.clone(), targets, width, inverse: Vec::new(), gives };
        let count = made.asks.targets.len();
        let closeness = (0..count * count).map(|i| made.closeness(made.target(i / count), made.target(i % count))).collect();
        made.inverse = invert(closeness, count)?;
        Ok(made)
    }

    fn target(&self, index: usize) -> &[[f32; 4]] {
        &self.targets[index * self.width..][..self.width]
    }

    fn closeness(&self, a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
        let square: f32 = a.iter().zip(b).map(|(a, b)| apart(self.asks.metric, a, b).powi(2)).sum();
        let (far, radius) = (square.sqrt(), self.asks.radius);
        match self.asks.kernel {
            Kernel::Gaussian => rounded(-far / (radius * radius), f64::exp),
            Kernel::Exponential => rounded(-2.0 * far / radius, f64::exp),
            Kernel::Linear => (1.0 - far / radius).max(0.0),
            Kernel::Cubic => (1.0 - (far / radius).powi(3)).max(0.0),
            Kernel::Quintic => (1.0 - (far / radius).powi(5)).max(0.0),
        }
    }

    /// Reads the turns out of the controls and writes how much of each pose there is. `room` holds two numbers for each target.
    pub fn solve(&self, controls: &mut [f32], room: &mut [f32]) {
        for give in &self.gives {
            controls[usize::from(*give)] = 0.0;
        }
        let mut now = [[0.0; 4]; WIDEST];
        let now = &mut now[..self.width];
        for (turn, inputs) in now.iter_mut().zip(self.asks.inputs.as_chunks::<4>().0) {
            *turn = seen(self.asks.metric, inputs.map(|input| controls[usize::from(input)]));
        }
        let count = self.asks.targets.len();
        let (close, weights) = room.split_at_mut(count);
        for (index, close) in close.iter_mut().enumerate() {
            *close = self.closeness(self.target(index), now);
        }
        for (weight, row) in weights.iter_mut().zip(self.inverse.chunks_exact(count)) {
            *weight = row.iter().zip(&*close).map(|(a, b)| a * b).sum::<f32>().clamp(0.0, 1.0);
        }
        let sum: f32 = weights[..count].iter().sum();
        let whole = if sum > 1.0 || (self.asks.always_whole && sum > 0.0) { 1.0 / sum } else { 1.0 };
        for (target, weight) in self.asks.targets.iter().zip(&*weights) {
            let weight = weight * whole * target.scale;
            if weight > self.asks.threshold {
                let needs: f32 = target.needs.iter().map(|need| controls[usize::from(*need)]).product();
                for &(give, share) in &target.gives {
                    controls[usize::from(give)] += share * weight * needs;
                }
            }
        }
    }
}

/// The same last digit on every computer. The libraries of an operating system differ there.
fn rounded(x: f32, of: fn(f64) -> f64) -> f32 {
    of(f64::from(x)) as f32
}

/// What the metric keeps of a turn: all of it, only where the axis points, or only the angle around the axis.
fn seen(metric: Metric, turn: [f32; 4]) -> [f32; 4] {
    let axis = match metric {
        Metric::Turn => return turn,
        Metric::Swing(axis) | Metric::Twist(axis) => usize::from(axis),
    };
    let (b, c, twist, w) = ((axis + 1) % 3, (axis + 2) % 3, turn[axis], turn[3]);
    let length = (twist * twist + w * w).sqrt();
    if matches!(metric, Metric::Twist(_)) {
        if length == 0.0 {
            return [0.0; 4];
        }
        let angle = 2.0 * f64::from(twist / length).atan2(f64::from(w / length)) as f32;
        let angle = if angle > PI {
            angle - TAU
        } else if angle < -PI {
            angle + TAU
        } else {
            angle
        };
        return [angle, 0.0, 0.0, 0.0];
    }
    if length == 0.0 {
        return turn;
    }
    let mut out = [0.0; 4];
    out[b] = (w * turn[b] - twist * turn[c]) / -length;
    out[c] = (w * turn[c] + twist * turn[b]) / -length;
    out[3] = -length;
    out
}

fn apart(metric: Metric, a: &[f32; 4], b: &[f32; 4]) -> f32 {
    if matches!(metric, Metric::Twist(_)) {
        // Not the short way around: poses on both sides of half a turn are far from each other.
        return a[0] - b[0];
    }
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    rounded(2.0 * (dot * dot).min(1.0) - 1.0, f64::acos)
}

/// Splits the matrix in two triangles with the largest pivot of each column, and solves it for every unit vector.
fn invert(mut m: Vec<f32>, n: usize) -> Result<Vec<f32>> {
    let mut scales: Vec<f32> = m.chunks_exact(n).map(|row| 1.0 / row.iter().fold(0.0f32, |most, x| most.max(x.abs()))).collect();
    let mut pivots = Vec::with_capacity(n);
    for column in 0..n {
        for row in 0..n {
            m[row * n + column] = (0..row.min(column)).fold(m[row * n + column], |sum, k| sum - m[row * n + k] * m[k * n + column]);
        }
        let weight = |row: usize| scales[row] * m[row * n + column].abs();
        let pivot = (column..n).max_by(|a, b| weight(*a).total_cmp(&weight(*b))).unwrap_or(column);
        for i in 0..n {
            m.swap(pivot * n + i, column * n + i);
        }
        scales.swap(pivot, column);
        pivots.push(pivot);
        let diagonal = m[column * n + column];
        ensure!(diagonal.is_finite() && diagonal.abs() > 1e-7, "a solver has the same pose twice");
        for row in column + 1..n {
            m[row * n + column] *= 1.0 / diagonal;
        }
    }
    let mut out = vec![0.0; n * n];
    for column in 0..n {
        let mut unit = vec![0.0; n];
        unit[column] = 1.0;
        for row in 0..n {
            unit.swap(pivots[row], row);
            unit[row] = (0..row).fold(unit[row], |sum, k| sum - m[row * n + k] * unit[k]);
        }
        for row in (0..n).rev() {
            unit[row] = (row + 1..n).fold(unit[row], |sum, k| sum - m[row * n + k] * unit[k]) / m[row * n + row];
        }
        for row in 0..n {
            out[row * n + column] = unit[row];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn solver(metric: Metric) -> Solver {
        let pose = |degrees: f32, give| pack::Target {
            turns: Quat::from_rotation_x(degrees.to_radians()).to_array().to_vec(),
            scale: 1.0,
            needs: vec![],
            gives: vec![(give, 1.0)],
        };
        let targets = vec![pose(0.0, 4), pose(60.0, 5), pose(-60.0, 6)];
        Solver::new(&pack::Solver { inputs: vec![0, 1, 2, 3], metric, kernel: Kernel::Linear, radius: 1.4, threshold: 0.001, always_whole: false, targets })
            .unwrap()
    }

    #[test]
    fn on_a_known_pose_only_that_pose_counts() {
        for metric in [Metric::Turn, Metric::Twist(0), Metric::Swing(1)] {
            let mut controls = [0.0; 7];
            controls[..4].copy_from_slice(&Quat::from_rotation_x(60f32.to_radians()).to_array());
            solver(metric).solve(&mut controls, &mut [0.0; 6]);
            assert!(controls[4].abs() < 1e-5 && (controls[5] - 1.0).abs() < 1e-5 && controls[6].abs() < 1e-5, "{metric:?} {controls:?}");
        }
    }

    #[test]
    fn an_inverse_undoes_its_matrix() {
        let m = vec![0.0, 2.0, 1.0, 1.0, 3.0, 0.5, 4.0, 0.0, 1.0];
        let back = invert(m.clone(), 3).unwrap();
        for i in 0..9 {
            let value: f32 = (0..3).map(|k| m[i / 3 * 3 + k] * back[k * 3 + i % 3]).sum();
            assert!((value - f32::from(u8::from(i / 3 == i % 3))).abs() < 1e-6);
        }
        assert!(invert(vec![1.0, 2.0, 2.0, 4.0], 2).is_err());
    }
}
