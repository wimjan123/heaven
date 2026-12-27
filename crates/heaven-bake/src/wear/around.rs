//! Where each point of a stocking lies around the leg and along it, for cloth that one looks through. A net has as many holes around
//! an ankle as around a thigh, so its pattern follows the leg and not the skin in centimetres. Down the foot the leg bends forwards.

use glam::{Vec2, Vec3};

use super::piece::Shell;

/// Metres around a thigh. One whole turn is so many metres of the pattern, everywhere on the leg.
pub const TURN: f32 = 0.52;
/// Metres between two places along the middle of a leg.
const STEP: f32 = 0.01;
/// From the ankle down the middle of the foot counts.
const ANKLE: f32 = 0.10;
/// Above this the height alone says how far down a leg something is.
const SHIN: f32 = 0.20;

/// The middle of the left leg from the waist to the toes. The right one is its mirror.
fn middle(points: &[Vec3]) -> Vec<Vec3> {
    let mean = |some: &mut dyn Iterator<Item = Vec3>| {
        let (sum, many) = some.fold((Vec3::ZERO, 0.0), |(sum, many), it| (sum + it, many + 1.0));
        (many > 0.0).then(|| sum / many)
    };
    let mirrored = |at: &Vec3| at.with_x(at.x.abs());
    let high = points.iter().map(|it| it.z).fold(f32::MIN, f32::max);
    let mut out: Vec<Vec3> = Vec::new();
    let mut z = high;
    while z > ANKLE {
        out.extend(mean(&mut points.iter().filter(|it| (it.z - z).abs() < STEP).map(mirrored)).map(|it| it.with_z(z)));
        z -= STEP;
    }
    // Along the foot in slices from the heel to the toes, and only what lies ahead of the ankle.
    let foot: Vec<Vec3> = points.iter().filter(|it| it.z < ANKLE).map(mirrored).collect();
    if let (Some(ankle), Some(ahead)) = (out.last().copied(), foot.iter().map(|it| it.y).reduce(f32::min)) {
        let mut y = ankle.y - 0.05;
        while y > ahead {
            out.extend(mean(&mut foot.iter().filter(|it| (it.y - y).abs() < STEP).copied()).map(|it| it.with_y(y)));
            y -= STEP;
        }
    }
    // Where the legs begin the middle goes aside slowly, or the pattern would bunch up at the top of a thigh. The heel is no corner.
    let leg = out.iter().take_while(|it| it.z > SHIN).count();
    for (rounds, end) in [(200, leg), (12, out.len())] {
        for _ in 0..rounds {
            let last = out.clone();
            for k in 1..end.max(1) - 1 {
                out[k] = (last[k - 1] + last[k] * 2.0 + last[k + 1]) / 4.0;
            }
        }
    }
    out
}

/// For each point of the cloth: how far around, in shares of a turn from the outside over the front, and how far down, in metres.
/// Both legs are mirrored, so what lies in the middle of her belongs to both of them.
pub fn legs(shell: &Shell) -> Vec<Vec2> {
    let line = middle(&shell.points);
    if line.len() < 3 {
        return vec![Vec2::ZERO; shell.points.len()];
    }
    // Around the leg, one frame carried along it without a twist: outwards, and to the front of that.
    let way = |k: usize| (line[(k + 1).min(line.len() - 1)] - line[k.saturating_sub(1)]).normalize_or(-Vec3::Z);
    let mut out = Vec3::X;
    let frames: Vec<[Vec3; 2]> = (0..line.len())
        .map(|k| {
            out = (out - way(k) * out.dot(way(k))).normalize_or(Vec3::X);
            [out, way(k).cross(out)]
        })
        .collect();
    let mut found: Vec<(usize, f32)> = shell
        .points
        .iter()
        .map(|at| {
            let at = at.with_x(at.x.abs());
            let away = |k: usize| if at.z > SHIN { (line[k].z - at.z).abs() } else { line[k].distance_squared(at) };
            let k = (0..line.len()).min_by(|a, b| away(*a).total_cmp(&away(*b))).unwrap_or(0);
            if at.z > SHIN {
                return (k, k as f32 + (line[k].z - at.z) / STEP);
            }
            (k, k as f32 + (at - line[k]).dot(way(k)) / STEP)
        })
        .collect();
    // How wide the leg is at each place, for how far the cloth is pulled out there.
    let mut wide = vec![(0.0f32, 0.0f32); line.len()];
    for (at, (k, _)) in shell.points.iter().zip(&found) {
        let off = at.with_x(at.x.abs()) - line[*k];
        wide[*k] = (wide[*k].0 + (off - way(*k) * off.dot(way(*k))).length(), wide[*k].1 + 1.0);
    }
    // A net that is pulled wide gets shorter, because its threads stay as long as they are.
    let mut down = vec![0.0f32; line.len()];
    let mut last = 0.7;
    for k in 0..line.len() {
        let round = if wide[k].1 > 0.0 { (wide[k].0 / wide[k].1 * std::f32::consts::TAU / TURN).clamp(0.3, 1.1) } else { last };
        last += (round - last) * 0.25;
        down[k] = if k == 0 { 0.0 } else { down[k - 1] + line[k].distance(line[k - 1]) / (1.6 - 0.9 * last * last).sqrt() };
    }
    // Between two places of the line, and evened out over the cloth where the foot bends.
    let along = |at: f32| {
        // Past the ends it goes on as it was, or the pattern would stand still on the toes.
        let k = (at.max(0.0) as usize).min(line.len() - 2);
        down[k] + (down[k + 1] - down[k]) * (at - k as f32)
    };
    let mut values: Vec<Vec3> = shell
        .points
        .iter()
        .zip(&mut found)
        .map(|(at, (k, share))| {
            let off = at.with_x(at.x.abs()) - line[*k];
            let [out, ahead] = frames[*k];
            let turn = Vec2::new(off.dot(out), off.dot(ahead)).normalize_or(Vec2::X);
            Vec3::new(turn.x, turn.y, along(*share))
        })
        .collect();
    for _ in 0..3 {
        shell.even(&mut values, 0.5);
    }
    values.iter().map(|it| Vec2::new(it.y.atan2(it.x) / std::f32::consts::TAU, it.z)).collect()
}

/// How far the cloth is pulled out around the leg at each point of `points`, against a thigh.
pub fn pulled(shell: &Shell, points: &[Vec3], lies: &[Vec2]) -> Vec<f32> {
    let mut sum = vec![(0.0f32, 0.0f32); points.len()];
    for t in &shell.triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let turn = |to: usize| {
            let it = lies[to].x - lies[a].x;
            it - it.round()
        };
        let (e, f) = (points[b] - points[a], points[c] - points[a]);
        let (u, v) = (turn(b), turn(c));
        // As long as a step around the leg that changes nothing of the turn is short: one over how steep the turn is.
        let (ee, ef, ff) = (e.dot(e), e.dot(f), f.dot(f));
        let whole = ee * ff - ef * ef;
        if whole < 1e-14 {
            continue;
        }
        let steep = ((ff * u * u - 2.0 * ef * u * v + ee * v * v) / whole).max(0.0).sqrt();
        let area = whole.sqrt();
        for k in [a, b, c] {
            sum[k] = (sum[k].0 + steep * area, sum[k].1 + area);
        }
    }
    let mut out: Vec<Vec3> =
        sum.iter().map(|(steep, area)| Vec3::X * if *area > 0.0 { (area / steep.max(1e-3) / TURN).clamp(0.0, 2.0) } else { 0.7 }).collect();
    for _ in 0..6 {
        shell.even(&mut out, 0.5);
    }
    out.iter().map(|it| it.x).collect()
}
