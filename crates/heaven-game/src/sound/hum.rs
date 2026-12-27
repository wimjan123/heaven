//! What a motor sounds like, worked out from its tones. BuildData/Vehicles has them.

use std::f32::consts::TAU;

use anyhow::Result;

use super::{RATE, Wave};

/// Seconds after which it is at its beginning again. Every tone goes round a whole number of times in it, so nobody hears a seam.
const LONG: u32 = 6;

/// Hertz and loudness of each tone.
pub fn motor(tones: &[[f32; 2]]) -> Result<Wave> {
    let count = (RATE * LONG) as usize;
    let mut out = vec![0.0f32; count];
    let whole = |hertz: f32| (hertz * LONG as f32).round().max(1.0);
    for (index, [hertz, loud]) in tones.iter().enumerate() {
        let (late, own) = (index as f32 * 1.7, index as f32);
        // Two that lie a little apart beat, as two poles do that are not quite the same, and each swells in its own time.
        for (turns, share) in [(whole(*hertz), 0.62), (whole(*hertz) + 1.0 + own.min(3.0), 0.38)] {
            for (at, it) in out.iter_mut().enumerate() {
                let round = at as f32 / count as f32;
                let swells = 1.0 + 0.14 * (TAU * round * (2.0 + own % 4.0) + late).sin();
                // In two parts, or the numbers get too large to be exact.
                let phase = ((at as f64 * f64::from(turns) / count as f64).fract()) as f32;
                *it += loud * share * swells * (TAU * phase + late).sin();
            }
        }
    }
    let peak = out.iter().fold(1e-6f32, |most, it| most.max(it.abs()));
    Wave::made(&out.iter().map(|it| it / peak * 0.8).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_ends_where_it_begins() {
        let made = motor(&[[41.0, 0.5], [82.0, 1.0], [905.0, 0.1]]).unwrap();
        let step = (1..2000).map(|at| (made.mono(at) - made.mono(at - 1)).abs()).fold(0.0, f32::max);
        assert!((made.mono(0) - made.mono(made.len() - 1)).abs() <= 1.5 * step, "one hears where it begins again");
        assert!((0.75..0.85).contains(&made.peak()) && (made.seconds() - f64::from(LONG)).abs() < 1e-3);
    }
}
